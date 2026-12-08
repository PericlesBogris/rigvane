//! The link between two paired PCs: keeps one connection, sends and receives
//! over it, and goes on after a break.
//!
//! Threads: `accept` (and `find::Answerer`) for who calls, `dial` to call the
//! other PC when there is no link, `keep` for everything that depends on time,
//! `disk` for what arrives in files, and `read` and `write` for each link.
//! They meet in `State`. Lock order: `run` before `state`.

use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver as Inbox, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::crypto::{self, Channel, Keys, Mode, PairError};
use super::find::{self, AnswerState, Answerer, Found, PeerTag, Way};
use super::incoming::Intake;
use super::outgoing::{Job, Run, SendError, Step};
use super::wire::{ClipKind, Msg, Why, CHUNK, VERSION};

const CODE_TIME: Duration = Duration::from_secs(120);
const CODE_TRIES: u8 = 5;
/// How long the other PC has to hang up after a goodbye.
const GOODBYE: Duration = Duration::from_secs(3);
/// Connections that have not proven themselves.
const STRANGERS: usize = 8;
const PING: Duration = Duration::from_secs(10);
/// How long a send waits for the other PC to be found.
const PATIENCE: Duration = Duration::from_secs(4);
/// No word for this long after a text was sent: the connection is dead.
const NO_ANSWER: Duration = Duration::from_secs(5);
/// Two connections this close were opened by both PCs at once.
const AT_ONCE: Duration = Duration::from_secs(3);
const MOST_WAITING: usize = 20;
/// After a break the PC is still kept awake for this long.
const AWAKE: Duration = Duration::from_secs(600);
/// A toast says that a transfer began only if it will take a while.
const LONG: u64 = 200 << 20;

/// What a game leaves for files, in bytes per second.
pub const IN_GAMES: u64 = 20_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub kind: ClipKind,
    pub bytes: Vec<u8>,
    /// Marked as not for the clipboard history.
    pub private: bool,
}

/// The longest text and the largest picture that are taken.
pub fn limit(kind: ClipKind) -> u64 {
    match kind {
        ClipKind::Text => 64 << 20,
        ClipKind::Picture => 256 << 20,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    NoPeer,
    NotFound { peer: String },
    TooBig,
    TooManyWaiting,
    ClipSent { peer: String, kind: ClipKind },
    /// It got there, but the other PC's clipboard did not take it.
    ClipFailed { peer: String },
    ClipIn { peer: String, kind: ClipKind },
    Sending { peer: String, first: String, more: usize },
    /// `left`: the first file that could not be read, and how many more.
    FilesSent { peer: String, first: String, more: usize, left: Option<(String, usize)> },
    FilesIn { peer: String, files: usize, roots: Vec<PathBuf>, clipboard: bool },
    CouldNotSend(SendError),
    Stopped { first: String, more: usize, why: Stop },
    Cancelled { peer: String, first: String, more: usize },
    Paired { peer: String },
    Forgotten { peer: String },
}

/// Why a transfer stands still.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Here(SendError),
    There(Why),
}

/// What the link needs from the rest of the app.
pub trait Host: Send + Sync + 'static {
    /// Put it on the clipboard; whether that worked.
    fn put_clip(&self, c: Clip) -> bool;
    fn put_files(&self, files: &[PathBuf]) -> bool;
    /// A number that changes with the clipboard.
    fn clip_stamp(&self) -> u32;
    fn full_screen(&self) -> bool;
    /// Always called from the same thread.
    fn keep_awake(&self, on: bool);
    fn notice(&self, n: Notice);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub name: String,
    pub key: [u8; 32],
    /// What the two recognise each other by when they look for each other.
    pub tag: [u8; 32],
    pub addr: SocketAddr,
}

pub struct Config {
    pub name: String,
    pub port: u16,
    pub keys: Keys,
    pub peer: Option<Peer>,
    /// The folder for received files.
    pub into: PathBuf,
    /// The folder for what is needed to go on after a restart.
    pub state: PathBuf,
    pub full_speed: bool,
    /// The address to listen at: all, except in tests.
    pub at: Ipv4Addr,
    pub in_games: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Pairing {
    #[default]
    Idle,
    Busy,
    /// The PC does not answer at this address.
    Unreachable,
    Failed(PairError),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transfer {
    pub id: String,
    pub first: String,
    pub more: usize,
    pub done: u64,
    pub bytes: u64,
    /// Bytes per second.
    pub speed: f64,
    /// What was there before a break is read again.
    pub checking: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interrupted {
    pub id: String,
    pub first: String,
    pub more: usize,
    pub why: Option<Stop>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub peer: Option<String>,
    pub linked: bool,
    /// The code that is shown, and for how long.
    pub code: Option<(String, Duration)>,
    pub addresses: Vec<Ipv4Addr>,
    pub found: Vec<Found>,
    pub looking: bool,
    pub pairing: Pairing,
    pub preparing: usize,
    pub waiting: usize,
    pub sending: Option<Transfer>,
    pub receiving: Option<Transfer>,
    pub interrupted: Vec<Interrupted>,
}

struct Code {
    text: String,
    until: Instant,
    /// How many links ended before it was there.
    tries: u8,
}

struct Live {
    number: u64,
    stream: TcpStream,
    since: Instant,
    ours: bool,
    /// Last messages, then the end.
    closing: bool,
    heard: Instant,
}

struct OutClip {
    clip: Arc<Clip>,
    /// Until when to wait for a link.
    until: Instant,
    /// How many links ended before it was there.
    tries: u8,
}

#[derive(Default)]
struct Speed {
    at: Option<(Instant, u64)>,
    now: f64,
}

#[derive(Default)]
struct State {
    peer: Option<Peer>,
    peer_changed: bool,
    code: Option<Code>,
    addresses: Vec<Ipv4Addr>,
    found: Vec<Found>,
    looking: bool,
    pairing: Pairing,

    link: Option<Live>,
    links: u64,
    /// Call the other PC now.
    urgent: bool,

    /// To the other PC, before anything else.
    answers: VecDeque<Msg>,
    clips: VecDeque<OutClip>,
    /// Sent whole, with the moment, but not confirmed.
    unsure: VecDeque<(OutClip, Instant)>,
    /// What the other PC said about the transfer that goes there.
    events: VecDeque<Msg>,
    preparing: usize,
    /// Files in line. With a moment: not yet taken, as there is no link.
    waiting: VecDeque<(Job, Option<Instant>)>,
    sending: Option<Transfer>,
    receiving: Option<Transfer>,
    receiving_active: bool,
    cancel_in: Vec<String>,
    clean_in: bool,
    interrupted: Vec<(Job, Option<Stop>)>,
    last_moved: Option<Instant>,

    slow_here: bool,
    slow_there: bool,
    full_speed: bool,
    folder: Option<PathBuf>,
    speeds: [Speed; 2],
}

enum ToDisk {
    /// A new link; what arrives belongs to it.
    Link(u64),
    Msg(u64, Msg),
    Wake,
}

struct Inner {
    name: String,
    port: u16,
    keys: Keys,
    state_dir: PathBuf,
    at: Ipv4Addr,
    in_games: u64,
    me: [u8; 16],
    host: Arc<dyn Host>,
    state: Mutex<State>,
    wake: Condvar,
    /// The transfer that is being sent.
    run: Mutex<Option<Run>>,
    answer: Arc<Mutex<AnswerState>>,
    disk: SyncSender<ToDisk>,
    strangers: AtomicUsize,
    stop: AtomicBool,
}

pub struct Node {
    inner: Arc<Inner>,
    answerer: Mutex<Option<Answerer>>,
    accept: Mutex<Option<JoinHandle<()>>>,
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(format!("share-{name}")).spawn(move || {
        lower_priority();
        f()
    })
}

/// A file must not take the processor from a game.
fn lower_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Node {
    pub fn start(c: Config, host: Arc<dyn Host>) -> io::Result<Node> {
        let listener = TcpListener::bind((c.at, c.port))?;
        let me = crypto::random::<16>().ok_or(io::ErrorKind::Other)?;
        let answer = Arc::new(Mutex::new(AnswerState { me, tcp_port: c.port, ..Default::default() }));
        let answerer = Answerer::start(c.at, c.port, answer.clone())?;
        std::fs::create_dir_all(&c.state)?;
        let (disk, inbox) = sync_channel(64);
        let intake = Intake::new(&c.into, &c.state);
        let state = State { peer: c.peer, full_speed: c.full_speed, interrupted: left_over(&c.state), urgent: true, ..Default::default() };
        let inner = Arc::new(Inner {
            name: c.name,
            port: c.port,
            keys: c.keys,
            state_dir: c.state,
            at: c.at,
            in_games: c.in_games,
            me,
            host,
            state: Mutex::new(state),
            wake: Condvar::new(),
            run: Mutex::new(None),
            answer,
            disk,
            strangers: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        inner.tell_answerer(&inner.st());
        let i = inner.clone();
        spawn("disk", move || i.disk_loop(intake, inbox))?;
        let i = inner.clone();
        spawn("keep", move || i.keep_loop())?;
        let i = inner.clone();
        spawn("dial", move || i.dial_loop())?;
        let i = inner.clone();
        let accept = spawn("accept", move || i.accept_loop(listener))?;
        Ok(Node { inner, answerer: Mutex::new(Some(answerer)), accept: Mutex::new(Some(accept)) })
    }

    pub fn send_clip(&self, clip: Clip) {
        let i = &self.inner;
        let mut st = i.st();
        if st.peer.is_none() {
            drop(st);
            return i.host.notice(Notice::NoPeer);
        }
        if clip.bytes.len() as u64 > limit(clip.kind) {
            drop(st);
            return i.host.notice(Notice::TooBig);
        }
        st.clips.push_back(OutClip { clip: Arc::new(clip), until: Instant::now() + PATIENCE, tries: 0 });
        st.urgent = true;
        i.wake.notify_all();
    }

    pub fn send_files(&self, paths: Vec<PathBuf>) {
        let i = self.inner.clone();
        let mut st = i.st();
        let no = if st.peer.is_none() {
            Some(Notice::NoPeer)
        } else if st.waiting.len() + st.preparing >= MOST_WAITING {
            Some(Notice::TooManyWaiting)
        } else {
            None
        };
        if let Some(n) = no {
            drop(st);
            return i.host.notice(n);
        }
        st.preparing += 1;
        st.urgent = true;
        i.wake.notify_all();
        drop(st);
        let i2 = i.clone();
        let listing = spawn("list", move || {
            let i = i2;
            let job = Job::collect(&paths, &i.stop).and_then(|j| j.save(&i.state_dir).map(|_| j).map_err(|e| SendError::Read { name: "Rigvane".into(), why: e.to_string() }));
            let mut st = i.st();
            st.preparing = st.preparing.saturating_sub(1);
            let n = match job {
                Ok(j) if st.peer.is_none() => {
                    Job::remove(&i.state_dir, &j.id);
                    Some(Notice::NoPeer)
                }
                Ok(j) => {
                    let until = st.link.is_none().then(|| Instant::now() + PATIENCE);
                    let long = until.is_none() && j.bytes > LONG;
                    let (first, more) = j.label();
                    st.waiting.push_back((j, until));
                    long.then(|| Notice::Sending { peer: st.peer_name(), first, more })
                }
                Err(SendError::Stopped) => None,
                Err(e) => Some(Notice::CouldNotSend(e)),
            };
            drop(st);
            i.wake.notify_all();
            if let Some(n) = n {
                i.host.notice(n);
            }
        });
        if listing.is_err() {
            let mut st = i.st();
            st.preparing = st.preparing.saturating_sub(1);
        }
    }

    /// Show a code for the other PC to type.
    pub fn show_code(&self) {
        let addresses = self.inner.ways().iter().map(|w| w.from).collect();
        let mut st = self.inner.st();
        st.addresses = addresses;
        st.pairing = Pairing::Idle;
        st.code = crypto::new_code().map(|text| Code { text, until: Instant::now() + CODE_TIME, tries: CODE_TRIES });
        self.inner.tell_answerer(&st);
        self.inner.wake.notify_all();
    }

    pub fn hide_code(&self) {
        let mut st = self.inner.st();
        st.code = None;
        st.pairing = Pairing::Idle;
        self.inner.tell_answerer(&st);
    }

    /// Look for PCs that show a code.
    pub fn look(&self) {
        let i = self.inner.clone();
        if std::mem::replace(&mut i.st().looking, true) {
            return;
        }
        let i2 = i.clone();
        let looking = spawn("look", move || {
            let found = find::ask_pairing(&i2.ways(), i2.port, &i2.me, Duration::from_secs(1));
            let mut st = i2.st();
            st.found = found;
            st.looking = false;
        });
        if looking.is_err() {
            i.st().looking = false;
        }
    }

    /// Pair with the PC at `addr`, which shows `code`.
    pub fn pair_with(&self, addr: SocketAddr, code: &str) {
        let i = self.inner.clone();
        if std::mem::replace(&mut i.st().pairing, Pairing::Busy) == Pairing::Busy {
            return;
        }
        let code = code.to_string();
        let i2 = i.clone();
        let pairing = spawn("pair", move || {
            let end = match TcpStream::connect_timeout(&addr, Duration::from_secs(4)) {
                Ok(s) => match i2.pair_dial(s, addr, &code) {
                    Ok(()) => Pairing::Idle,
                    Err(e) => Pairing::Failed(e),
                },
                Err(_) => Pairing::Unreachable,
            };
            i2.st().pairing = end;
        });
        if pairing.is_err() {
            i.st().pairing = Pairing::Idle;
        }
    }

    /// Forget the paired PC, and tell it if it is there.
    pub fn forget(&self) {
        self.inner.forget(true);
    }

    /// End a transfer, in either direction.
    pub fn cancel(&self, id: &str) {
        let (i, id) = (self.inner.clone(), id.to_string());
        // (the writer may be waiting for a slow disk with the lock)
        let _ = spawn("cancel", move || {
            if !i.cancel_out(&id, true) {
                let mut st = i.st();
                st.receiving = None;
                st.receiving_active = false;
                st.cancel_in.push(id.clone());
                st.say(Msg::Cancel { id });
                drop(st);
                let _ = i.disk.try_send(ToDisk::Wake);
                i.wake.notify_all();
            }
        });
    }

    /// Go on with an interrupted transfer.
    pub fn resume(&self, id: &str) {
        let mut st = self.inner.st();
        if let Some(n) = st.interrupted.iter().position(|(j, _)| j.id == id) {
            let (j, _) = st.interrupted.remove(n);
            // it waits for the other PC as long as it takes
            st.waiting.push_back((j, None));
            st.urgent = true;
            self.inner.wake.notify_all();
        }
    }

    pub fn set_full_speed(&self, on: bool) {
        self.inner.st().full_speed = on;
        self.inner.wake.notify_all();
    }

    pub fn set_folder(&self, into: PathBuf) {
        self.inner.st().folder = Some(into);
        let _ = self.inner.disk.try_send(ToDisk::Wake);
    }

    /// Files are on their way, in either direction.
    pub fn busy(&self) -> bool {
        self.inner.st().busy()
    }

    /// The paired PC, if it changed since the last call.
    pub fn take_peer_change(&self) -> Option<Option<Peer>> {
        let mut st = self.inner.st();
        std::mem::take(&mut st.peer_changed).then(|| st.peer.clone())
    }

    pub fn snapshot(&self) -> Snapshot {
        let st = self.inner.st();
        Snapshot {
            peer: st.peer.as_ref().map(|p| p.name.clone()),
            linked: st.link.is_some(),
            code: st.code.as_ref().map(|c| (c.text.clone(), c.until.saturating_duration_since(Instant::now()))),
            addresses: st.addresses.clone(),
            found: st.found.clone(),
            looking: st.looking,
            pairing: st.pairing.clone(),
            preparing: st.preparing,
            waiting: st.waiting.len(),
            sending: st.sending.clone(),
            receiving: st.receiving.clone().filter(|_| st.receiving_active),
            interrupted: st.interrupted.iter().map(|(j, why)| (j.label(), j, why)).map(|((first, more), j, why)| Interrupted { id: j.id.clone(), first, more, why: why.clone() }).collect(),
        }
    }

    /// Ends the link and frees the port. Transfers can go on at the next start.
    pub fn stop(&self) {
        let i = &self.inner;
        if i.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(l) = i.st().link.take() {
            let _ = l.stream.shutdown(std::net::Shutdown::Both);
        }
        i.wake.notify_all();
        let _ = i.disk.try_send(ToDisk::Wake);
        // wake `accept` up
        let at = if i.at.is_unspecified() { Ipv4Addr::LOCALHOST } else { i.at };
        let woken = TcpStream::connect_timeout(&(at, i.port).into(), Duration::from_secs(1)).is_ok();
        *lock(&self.answerer) = None;
        if let Some(t) = lock(&self.accept).take().filter(|_| woken) {
            let _ = t.join();
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The sends that did not end before the last start; old ones are deleted.
fn left_over(state: &std::path::Path) -> Vec<(Job, Option<Stop>)> {
    let old = |id: &str| {
        let t = state.join(format!("out-{id}.json")).metadata().and_then(|m| m.modified());
        t.is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > super::incoming::KEPT))
    };
    let (gone, kept): (Vec<Job>, Vec<Job>) = Job::saved(state).into_iter().partition(|j| old(&j.id));
    gone.iter().for_each(|j| Job::remove(state, &j.id));
    kept.into_iter().map(|j| (j, None)).collect()
}

impl State {
    fn peer_name(&self) -> String {
        self.peer.as_ref().map(|p| p.name.clone()).unwrap_or_default()
    }

    /// Say something to the other PC, if it is there.
    fn say(&mut self, m: Msg) {
        if self.link.is_some() {
            self.answers.push_back(m);
        }
    }

    fn live(&self, number: u64) -> bool {
        self.link.as_ref().is_some_and(|l| l.number == number)
    }

    fn busy(&self) -> bool {
        self.preparing > 0 || self.sending.is_some() || !self.waiting.is_empty() || (self.receiving_active && self.link.is_some())
    }

    fn slow(&self) -> bool {
        self.slow_here || self.slow_there
    }
}

impl Inner {
    fn st(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn ways(&self) -> Vec<Way> {
        if self.at.is_unspecified() {
            find::ways()
        } else {
            vec![Way { from: self.at, to: self.at }]
        }
    }

    fn tag_of(&self, p: &Peer) -> PeerTag {
        PeerTag { secret: p.tag, ours: self.keys.public, theirs: p.key }
    }

    fn tell_answerer(&self, st: &State) {
        let mut a = lock(&self.answer);
        a.pairing_name = st.code.as_ref().map(|_| self.name.clone());
        a.peer = st.peer.as_ref().map(|p| self.tag_of(p));
    }

    // -------------------------------------------------------------- who calls

    fn accept_loop(self: Arc<Self>, listener: TcpListener) {
        loop {
            let got = listener.accept();
            if self.stopped() {
                return;
            }
            let Ok((s, from)) = got else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if self.strangers.fetch_add(1, Ordering::SeqCst) >= STRANGERS {
                self.strangers.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let i = self.clone();
            let met = spawn("meet", move || {
                let _ = i.meet(s, from);
                i.strangers.fetch_sub(1, Ordering::SeqCst);
            });
            if met.is_err() {
                self.strangers.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    fn meet(self: &Arc<Self>, s: TcpStream, from: SocketAddr) -> io::Result<()> {
        match crypto::greeted(&s)? {
            Mode::Pair => {
                let _ = self.pair_answer(s, from);
                Ok(())
            }
            Mode::Link => {
                let Some(peer) = self.st().peer.clone() else { return Ok(()) };
                let ch = crypto::link_answer(s, &self.keys, &peer.key)?;
                self.establish(ch, &peer.key, None)
            }
        }
    }

    // -------------------------------------------------------------- pairing

    fn pair_answer(&self, s: TcpStream, from: SocketAddr) -> Result<(), PairError> {
        // each try is taken before it is made: several may come at once
        let code = {
            let mut st = self.st();
            match st.code.as_mut().filter(|c| c.tries > 0 && c.until > Instant::now()) {
                Some(c) => {
                    c.tries -= 1;
                    Some(c.text.clone())
                }
                None => None,
            }
        };
        let met = crypto::pair_answer(s, code.as_deref(), &self.keys);
        let mut st = self.st();
        let same = st.code.as_ref().is_some_and(|c| Some(&c.text) == code.as_ref());
        let (mut ch, key) = match met {
            Ok(x) if same => x,
            Ok(_) => return Err(PairError::NoCode),
            Err(e) => {
                if let Some(c) = st.code.as_mut().filter(|_| same) {
                    // (nothing was guessed)
                    if e == PairError::Lost {
                        c.tries += 1;
                    } else if c.tries == 0 {
                        st.code = None;
                        st.pairing = Pairing::Failed(PairError::WrongCode);
                        self.tell_answerer(&st);
                    }
                }
                return Err(e);
            }
        };
        // it works once
        st.code = None;
        self.tell_answerer(&st);
        drop(st);
        let Msg::Meet { name, port, tag } = ch.rx.recv(crypto::PROOF)? else { return Err(PairError::Lost) };
        let peer = Peer { name: find::clean_name(&name).ok_or(PairError::Lost)?, key, tag: crypto::unhex(&tag).ok_or(PairError::Lost)?, addr: SocketAddr::new(from.ip(), port) };
        ch.tx.send(&Msg::Meet { name: self.name.clone(), port: self.port, tag })?;
        self.paired(peer);
        Ok(())
    }

    fn pair_dial(&self, s: TcpStream, addr: SocketAddr, code: &str) -> Result<(), PairError> {
        let (mut ch, key) = crypto::pair_dial(s, code, &self.keys)?;
        let secret = crypto::random::<32>().ok_or(PairError::Lost)?;
        ch.tx.send(&Msg::Meet { name: self.name.clone(), port: self.port, tag: crypto::hex(&secret) })?;
        let Msg::Meet { name, port, .. } = ch.rx.recv(crypto::PROOF)? else { return Err(PairError::Lost) };
        self.paired(Peer { name: find::clean_name(&name).ok_or(PairError::Lost)?, key, tag: secret, addr: SocketAddr::new(addr.ip(), port) });
        Ok(())
    }

    fn paired(&self, peer: Peer) {
        self.forget(true);
        let name = peer.name.clone();
        let mut st = self.st();
        st.peer = Some(peer);
        st.peer_changed = true;
        st.code = None;
        st.found.clear();
        st.urgent = true;
        self.tell_answerer(&st);
        drop(st);
        self.wake.notify_all();
        self.host.notice(Notice::Paired { peer: name });
    }

    fn forget(&self, tell: bool) {
        // what was meant for that PC
        let run = lock(&self.run).take();
        let mut st = self.st();
        if st.peer.take().is_none() {
            return;
        }
        st.peer_changed = true;
        st.answers.clear();
        if let Some(l) = &mut st.link {
            l.closing = true;
            if tell {
                st.answers.push_back(Msg::Forget);
            }
        }
        let jobs = st.waiting.drain(..).map(|w| w.0).collect::<Vec<_>>().into_iter().chain(st.interrupted.drain(..).map(|x| x.0).collect::<Vec<_>>());
        for j in jobs.chain(run.map(|r| r.job)) {
            Job::remove(&self.state_dir, &j.id);
        }
        st.clips.clear();
        st.unsure.clear();
        st.events.clear();
        st.sending = None;
        st.receiving = None;
        st.receiving_active = false;
        st.clean_in = true;
        self.tell_answerer(&st);
        drop(st);
        let _ = self.disk.try_send(ToDisk::Wake);
        self.wake.notify_all();
    }

    // -------------------------------------------------------------- the link

    /// A connection that went through the handshake. It becomes the link once
    /// the other PC has said hello: the handshake alone could be a recording.
    fn establish(self: &Arc<Self>, mut ch: Channel, key: &[u8; 32], dialed: Option<SocketAddr>) -> io::Result<()> {
        let refused = || io::Error::from(io::ErrorKind::ConnectionRefused);
        ch.tx.send(&Msg::Hello { version: VERSION, name: self.name.clone() })?;
        let Msg::Hello { name, .. } = ch.rx.recv(crypto::PROOF)? else { return Err(refused()) };
        let stream = ch.tx.stream()?;
        let ours = dialed.is_some();
        let mut st = self.st();
        if self.stopped() {
            return Err(refused());
        }
        let Some(peer) = st.peer.as_mut().filter(|p| p.key == *key) else { return Err(refused()) };
        // both called at once: both keep the one from the smaller key
        let from_smaller = ours == (self.keys.public < *key);
        let mut changed = false;
        if let Some(name) = find::clean_name(&name).filter(|n| *n != peer.name) {
            peer.name = name;
            changed = true;
        }
        if let Some(a) = dialed.filter(|a| *a != peer.addr) {
            peer.addr = a;
            changed = true;
        }
        st.peer_changed |= changed;
        if let Some(l) = &st.link {
            if l.ours != ours && l.since.elapsed() < AT_ONCE && !from_smaller {
                return Ok(());
            }
            let _ = l.stream.shutdown(std::net::Shutdown::Both);
            self.lost(&mut st);
        }
        st.links += 1;
        let number = st.links;
        st.link = Some(Live { number, stream, since: Instant::now(), ours, closing: false, heard: Instant::now() });
        st.slow_there = false;
        st.slow_here = false;
        st.urgent = false;
        // what was waiting for the link is taken now
        st.waiting.iter_mut().for_each(|w| w.1 = None);
        drop(st);
        let Channel { tx, rx } = ch;
        let i = self.clone();
        let reader = spawn("read", move || {
            let _ = i.read_loop(number, rx);
            i.end(number);
        });
        let i = self.clone();
        let writer = spawn("write", move || {
            let mut clip = None;
            let _ = i.write_loop(number, tx, &mut clip);
            i.end(number);
            if let Some((c, _)) = clip {
                i.once_more(&mut i.st(), c);
                i.wake.notify_all();
            }
        });
        if reader.is_err() || writer.is_err() {
            self.end(number);
        }
        self.wake.notify_all();
        Ok(())
    }

    /// Link `number` is over, unless another took its place.
    fn end(&self, number: u64) {
        let mut st = self.st();
        if st.live(number) {
            if let Some(l) = &st.link {
                let _ = l.stream.shutdown(std::net::Shutdown::Both);
            }
            self.lost(&mut st);
            st.urgent = st.peer.is_some() && !self.stopped();
        }
        drop(st);
        self.wake.notify_all();
    }

    fn lost(&self, st: &mut State) {
        st.link = None;
        st.answers.clear();
        st.events.clear();
        while let Some((c, _)) = st.unsure.pop_back() {
            self.once_more(st, c);
        }
    }

    /// A text whose arrival is not sure, as its link ended.
    fn once_more(&self, st: &mut State, c: OutClip) {
        if st.peer.is_none() || self.stopped() {
            return;
        }
        // (one break can end two links, when both PCs call at once)
        if c.tries >= 10 {
            self.later(Notice::NotFound { peer: st.peer_name() });
        } else {
            st.clips.push_front(OutClip { until: Instant::now() + PATIENCE, tries: c.tries + 1, ..c });
            st.urgent = true;
        }
    }

    /// A notice from where the state is locked.
    fn later(&self, n: Notice) {
        let host = self.host.clone();
        let _ = spawn("notice", move || host.notice(n));
    }

    #[cfg(test)]
    fn cut(&self) {
        if let Some(l) = &self.st().link {
            let _ = l.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    // -------------------------------------------------------------- calling

    fn dial_loop(self: Arc<Self>) {
        let mut pause = Duration::ZERO;
        loop {
            // wait until there is a reason to call
            let peer = {
                let mut st = self.st();
                let mut since = Instant::now();
                loop {
                    if self.stopped() {
                        return;
                    }
                    let calling = st.peer.is_some() && st.link.is_none();
                    if !calling {
                        pause = Duration::ZERO;
                        st = self.wake.wait(st).unwrap_or_else(|e| e.into_inner());
                        since = Instant::now();
                        continue;
                    }
                    // the PC with the smaller key calls first, so that not both do
                    let second = st.peer.as_ref().is_some_and(|p| self.keys.public > p.key) && pause.is_zero() && st.clips.is_empty() && st.waiting.is_empty();
                    let wait = if second { Duration::from_secs(5) } else { pause };
                    let pressed = !st.clips.is_empty() || st.waiting.iter().any(|w| w.1.is_some()) || st.preparing > 0;
                    let wait = if st.urgent && pressed { Duration::ZERO } else { wait };
                    let left = wait.saturating_sub(since.elapsed());
                    if left.is_zero() {
                        st.urgent = false;
                        break st.peer.clone();
                    }
                    st = self.wake.wait_timeout(st, left).unwrap_or_else(|e| e.into_inner()).0;
                }
            };
            let Some(peer) = peer else { continue };
            let alone = || !self.stopped() && self.st().link.is_none();
            // the port may have been changed, on both PCs; since the last start, that is
            let ports = [peer.addr.port(), self.port];
            let ports = if ports[0] == ports[1] || self.st().links > 0 { &ports[..1] } else { &ports[..] };
            let met = ports.iter().any(|p| alone() && self.call(&peer, (peer.addr.ip(), *p).into()).is_ok());
            if !met {
                // it may have another address now
                for p in ports {
                    if !alone() {
                        break;
                    }
                    if let Some(a) = find::ask_peer(&self.ways(), *p, &self.tag_of(&peer), Duration::from_secs(1)) {
                        let _ = self.call(&peer, a);
                    }
                }
            }
            pause = (pause * 2).clamp(Duration::from_secs(1), Duration::from_secs(30));
        }
    }

    fn call(self: &Arc<Self>, peer: &Peer, addr: SocketAddr) -> io::Result<()> {
        let s = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))?;
        let ch = crypto::link_dial(s, &self.keys, &peer.key)?;
        self.establish(ch, &peer.key, Some(addr))
    }

    // -------------------------------------------------------------- reading

    fn read_loop(&self, number: u64, mut rx: crypto::Receiver) -> io::Result<()> {
        let gone = |_| io::Error::from(io::ErrorKind::BrokenPipe);
        let wrong = || io::Error::from(io::ErrorKind::InvalidData);
        self.disk.send(ToDisk::Link(number)).map_err(gone)?;
        let mut clip: Option<(Clip, u64)> = None;
        loop {
            let m = rx.recv(crypto::SILENCE)?;
            let mut st = self.st();
            match st.link.as_mut().filter(|l| l.number == number) {
                // the goodbye is on its way out; until it is there, what still comes
                // is read and dropped, as unread data would end the connection first
                Some(l) if l.closing => continue,
                Some(l) => l.heard = Instant::now(),
                None => return Ok(()),
            }
            let peer = st.peer_name();
            match m {
                Msg::Slow(on) => {
                    st.slow_there = on;
                    self.wake.notify_all();
                }
                Msg::Forget => {
                    drop(st);
                    self.forget(false);
                    self.host.notice(Notice::Forgotten { peer });
                    return Ok(());
                }
                Msg::Clip { kind, size, private } => {
                    // (it may be whole already, below)
                    drop(st);
                    if size > limit(kind) {
                        return Err(wrong());
                    }
                    clip = Some((Clip { kind, bytes: Vec::new(), private }, size));
                }
                Msg::ClipOk(ok) => {
                    if let Some((c, _)) = st.unsure.pop_front() {
                        drop(st);
                        let kind = c.clip.kind;
                        self.host.notice(if ok { Notice::ClipSent { peer, kind } } else { Notice::ClipFailed { peer } });
                    }
                }
                Msg::ClipData(b) => {
                    drop(st);
                    let (c, size) = clip.as_mut().ok_or_else(wrong)?;
                    if b.len() as u64 > *size - c.bytes.len() as u64 {
                        return Err(wrong());
                    }
                    c.bytes.extend_from_slice(&b);
                }
                // what the other PC says about the transfer that goes there
                m @ (Msg::Resume { .. } | Msg::Ready { .. } | Msg::Refuse { .. } | Msg::FileBad { .. } | Msg::Done { .. }) => {
                    st.events.push_back(m);
                    self.wake.notify_all();
                }
                Msg::Cancel { id } => {
                    drop(st);
                    if !self.cancel_out(&id, false) {
                        self.disk.send(ToDisk::Msg(number, Msg::Cancel { id })).map_err(gone)?;
                    }
                }
                m @ (Msg::Offer { .. } | Msg::Entry { .. } | Msg::OfferEnd | Msg::Again { .. } | Msg::FileStart { .. } | Msg::Data(_) | Msg::FileEnd { .. } | Msg::Skip { .. } | Msg::Pause { .. }) => {
                    drop(st);
                    // (waits while the disk is behind)
                    self.disk.send(ToDisk::Msg(number, m)).map_err(gone)?;
                }
                Msg::Hello { .. } | Msg::Ping | Msg::Meet { .. } => {}
            }
            if let Some((c, _)) = clip.take_if(|(c, size)| c.bytes.len() as u64 == *size) {
                let (peer, kind) = (self.st().peer_name(), c.kind);
                let ok = self.host.put_clip(c);
                let mut st = self.st();
                if st.live(number) {
                    st.say(Msg::ClipOk(ok));
                }
                drop(st);
                self.wake.notify_all();
                if ok {
                    self.host.notice(Notice::ClipIn { peer, kind });
                }
            }
        }
    }

    // -------------------------------------------------------------- writing

    /// `clip` is the text that was not sent whole when it ends.
    fn write_loop(&self, number: u64, mut tx: crypto::Sender, clip: &mut Option<(OutClip, usize)>) -> io::Result<()> {
        if let Some(r) = &mut *lock(&self.run) {
            r.connected();
        }
        let mut pinged = Instant::now();
        // when the next piece of a file may go, at reduced speed
        let mut due = Instant::now();
        loop {
            enum Next {
                Say(Msg),
                File,
            }
            let next = {
                let mut st = self.st();
                let Some(l) = st.link.as_ref().filter(|l| l.number == number && !self.stopped()) else { return Ok(()) };
                if l.closing && st.answers.is_empty() {
                    let _ = l.stream.shutdown(std::net::Shutdown::Write);
                    // the other PC hears it and hangs up
                    let start = Instant::now();
                    while st.live(number) && !self.stopped() && start.elapsed() < GOODBYE {
                        st = self.wake.wait_timeout(st, GOODBYE).unwrap_or_else(|e| e.into_inner()).0;
                    }
                    return Ok(());
                }
                if let Some(m) = st.answers.pop_front() {
                    Next::Say(m)
                } else if pinged.elapsed() >= PING {
                    pinged = Instant::now();
                    Next::Say(Msg::Ping)
                } else if let Some((c, at)) = clip {
                    let end = (*at + CHUNK).min(c.clip.bytes.len());
                    let piece = c.clip.bytes.get(*at..end).unwrap_or_default().to_vec();
                    *at = end;
                    Next::Say(Msg::ClipData(piece))
                } else if let Some(c) = st.clips.pop_front() {
                    let m = Msg::Clip { kind: c.clip.kind, size: c.clip.bytes.len() as u64, private: c.clip.private };
                    *clip = Some((c, 0));
                    Next::Say(m)
                } else {
                    Next::File
                }
            };
            let m = match next {
                Next::Say(m) => m,
                Next::File => {
                    let slow = self.st().slow();
                    let held = slow && due > Instant::now();
                    match if held { Step::Wait } else { self.file_step(number) } {
                        Step::Send(m) => {
                            if let (Msg::Data(b), true) = (&m, slow) {
                                let start = due.max(Instant::now().checked_sub(Duration::from_millis(100)).unwrap_or(due));
                                due = start + Duration::from_secs_f64(b.len() as f64 / self.in_games as f64);
                            }
                            m
                        }
                        Step::Working => continue,
                        Step::Wait => {
                            let st = self.st();
                            let idle = st.answers.is_empty() && st.clips.is_empty() && (held || (st.events.is_empty() && (st.sending.is_some() || st.waiting.is_empty())));
                            if idle && st.live(number) && !self.stopped() {
                                let mut t = PING.saturating_sub(pinged.elapsed());
                                if held {
                                    t = t.min(due.saturating_duration_since(Instant::now()));
                                }
                                drop(self.wake.wait_timeout(st, t.max(Duration::from_millis(1))));
                            }
                            continue;
                        }
                    }
                }
            };
            tx.send(&m)?;
            // (an empty text is whole with its first message)
            if clip.as_ref().is_some_and(|(c, at)| *at == c.clip.bytes.len()) {
                let mut st = self.st();
                if !st.live(number) {
                    return Ok(());
                }
                st.unsure.extend(clip.take().map(|(c, _)| (c, Instant::now())));
            }
        }
    }

    /// The next step of the transfer that goes out.
    fn file_step(&self, number: u64) -> Step {
        let mut slot = lock(&self.run);
        loop {
            let mut st = self.st();
            if !st.live(number) {
                return Step::Wait;
            }
            let Some(e) = st.events.pop_front() else { break };
            let Some(run) = slot.as_mut() else { continue };
            let mine = |id: &str| id == run.job.id;
            match e {
                Msg::Resume { id, index, offset } if mine(&id) => {
                    drop(st);
                    run.resume(index, offset);
                }
                Msg::Ready { id } if mine(&id) => run.ready(),
                Msg::FileBad { index } => run.bad(index),
                Msg::Done { id } if mine(&id) => {
                    let ((first, more), left) = (run.job.label(), run.job.left_out());
                    Job::remove(&self.state_dir, &id);
                    let peer = st.peer_name();
                    st.sending = None;
                    drop(st);
                    *slot = None;
                    self.later(Notice::FilesSent { peer, first, more, left });
                }
                Msg::Refuse { id, why } if mine(&id) => {
                    drop(st);
                    self.interrupt(&mut slot, Stop::There(why));
                }
                _ => {}
            }
        }
        if slot.is_none() {
            let mut st = self.st();
            let Some((job, _)) = st.waiting.pop_front() else { return Step::Wait };
            let (first, more) = job.label();
            st.sending = Some(Transfer { id: job.id.clone(), first, more, bytes: job.bytes, ..Default::default() });
            st.speeds[0] = Speed::default();
            drop(st);
            let mut run = Run::new(job, &self.state_dir);
            run.connected();
            *slot = Some(run);
        }
        let Some(run) = slot.as_mut() else { return Step::Wait };
        match run.next() {
            Ok(step) => {
                let (done, bytes, checking) = (run.done(), run.job.bytes, run.checking());
                let mut st = self.st();
                if let Some(t) = &mut st.sending {
                    (t.done, t.bytes, t.checking) = (done, bytes, checking);
                }
                step
            }
            Err(e) => {
                let id = run.job.id.clone();
                self.interrupt(&mut slot, Stop::Here(e));
                Step::Send(Msg::Pause { id })
            }
        }
    }

    /// The transfer cannot go on by itself.
    fn interrupt(&self, slot: &mut Option<Run>, why: Stop) {
        let Some(run) = slot.take() else { return };
        let (first, more) = run.job.label();
        let mut st = self.st();
        st.sending = None;
        if matches!(why, Stop::There(Why::Unknown | Why::BadName)) {
            Job::remove(&self.state_dir, &run.job.id);
        } else {
            st.interrupted.push((run.job, Some(why.clone())));
        }
        drop(st);
        self.later(Notice::Stopped { first, more, why });
    }

    /// Whether `id` was a transfer from here; it is ended. `by_us`: tell the other PC.
    fn cancel_out(&self, id: &str, by_us: bool) -> bool {
        let mut slot = lock(&self.run);
        let mut st = self.st();
        let job = if slot.as_ref().is_some_and(|r| r.job.id == id) {
            st.sending = None;
            slot.take().map(|r| r.job)
        } else if let Some(n) = st.waiting.iter().position(|w| w.0.id == id) {
            st.waiting.remove(n).map(|w| w.0)
        } else {
            st.interrupted.iter().position(|x| x.0.id == id).map(|n| st.interrupted.remove(n).0)
        };
        let Some(job) = job else { return false };
        Job::remove(&self.state_dir, id);
        if by_us {
            st.say(Msg::Cancel { id: id.into() });
        } else {
            let (first, more) = job.label();
            self.later(Notice::Cancelled { peer: st.peer_name(), first, more });
        }
        drop(st);
        self.wake.notify_all();
        true
    }

    // -------------------------------------------------------------- files that arrive

    fn disk_loop(&self, mut intake: Intake, inbox: Inbox<ToDisk>) {
        intake.clean(false);
        let mut link = 0;
        // the clipboard when a transfer began
        let mut began: Option<(String, u32)> = None;
        loop {
            let m = if intake.busy() {
                inbox.try_recv().ok()
            } else {
                match inbox.recv() {
                    Ok(m) => Some(m),
                    Err(_) => return,
                }
            };
            if self.stopped() {
                return;
            }
            let (cancel, clean, folder) = {
                let mut st = self.st();
                (std::mem::take(&mut st.cancel_in), std::mem::take(&mut st.clean_in), st.folder.take())
            };
            cancel.iter().for_each(|id| intake.cancel(id));
            if clean {
                intake.clean(true);
            }
            if let Some(f) = folder {
                intake.set_folder(f);
            }
            let answers = match m {
                Some(ToDisk::Link(n)) => {
                    link = n;
                    intake.disconnected();
                    intake.clean(false);
                    vec![]
                }
                Some(ToDisk::Msg(n, m)) if n == link => {
                    if let Msg::Offer { id, .. } = &m {
                        if began.as_ref().is_none_or(|b| b.0 != *id) {
                            began = Some((id.clone(), self.host.clip_stamp()));
                        }
                    }
                    intake.on(m)
                }
                Some(_) => vec![],
                None => intake.work(),
            };
            let progress = intake.progress();
            let mut st = self.st();
            if st.live(link) {
                let any = !answers.is_empty();
                st.answers.extend(answers);
                if any {
                    self.wake.notify_all();
                }
            }
            let was = st.receiving_active;
            st.receiving_active = progress.as_ref().is_some_and(|p| p.active);
            if st.receiving_active != was {
                self.wake.notify_all();
            }
            match progress {
                Some(p) => {
                    if st.receiving.as_ref().is_none_or(|t| t.id != p.id) {
                        st.speeds[1] = Speed::default();
                        st.receiving = None;
                    }
                    let t = st.receiving.get_or_insert_default();
                    let speed = t.speed;
                    *t = Transfer { id: p.id, first: p.first, more: p.more, done: p.done, bytes: p.bytes, speed, checking: p.checking };
                }
                None => st.receiving = None,
            }
            let peer = st.peer_name();
            drop(st);
            // (nothing, when every file was left out)
            if let Some(a) = intake.arrived().filter(|a| !a.roots.is_empty()) {
                // not over something that was copied meanwhile
                let free = began.take_if(|b| b.0 == a.id).is_some_and(|b| b.1 == self.host.clip_stamp());
                let clipboard = free && self.host.put_files(&a.roots);
                self.host.notice(Notice::FilesIn { peer, files: a.files, roots: a.roots, clipboard });
            }
        }
    }

    // -------------------------------------------------------------- time

    fn keep_loop(&self) {
        let mut awake = false;
        loop {
            let mut notices = Vec::new();
            let now = Instant::now();
            let mut st = self.st();
            if self.stopped() {
                drop(st);
                if awake {
                    self.host.keep_awake(false);
                }
                return;
            }
            if st.code.as_ref().is_some_and(|c| c.until <= now) {
                st.code = None;
                self.tell_answerer(&st);
            }
            if st.link.is_none() {
                let peer = st.peer_name();
                let (late, kept): (VecDeque<_>, _) = st.clips.drain(..).partition(|c| c.until <= now);
                st.clips = kept;
                let (gone, kept): (VecDeque<_>, _) = st.waiting.drain(..).partition(|w| w.1.is_some_and(|t| t <= now));
                st.waiting = kept;
                gone.iter().for_each(|w| Job::remove(&self.state_dir, &w.0.id));
                notices.extend((0..late.len() + gone.len()).map(|_| Notice::NotFound { peer: peer.clone() }));
            } else if let (Some((_, sent)), Some(l)) = (st.unsure.front(), &st.link) {
                if sent.elapsed() > NO_ANSWER && l.heard < *sent {
                    // the other PC is gone without a word; the reader ends the link
                    let _ = l.stream.shutdown(std::net::Shutdown::Both);
                }
            }
            let moving = st.link.is_some() && (st.sending.is_some() || st.receiving_active);
            if moving {
                st.last_moved = Some(now);
            }
            let unfinished = st.sending.is_some() || st.receiving_active;
            let stay = unfinished && st.last_moved.is_some_and(|t| t.elapsed() < AWAKE);
            let State { sending, receiving, speeds, .. } = &mut *st;
            for (t, s) in [sending, receiving].into_iter().zip(speeds) {
                if let Some(t) = t {
                    s.update(now, t.done, moving);
                    t.speed = s.now;
                }
            }
            let full_speed = st.full_speed;
            let soon = !st.unsure.is_empty() || (st.link.is_none() && (!st.clips.is_empty() || st.waiting.iter().any(|w| w.1.is_some())));
            let wait = if soon {
                Duration::from_millis(250)
            } else if unfinished || st.code.is_some() {
                Duration::from_secs(1)
            } else {
                Duration::from_secs(3600)
            };
            drop(st);

            if stay != awake {
                awake = stay;
                self.host.keep_awake(stay);
            }
            notices.into_iter().for_each(|n| self.host.notice(n));
            let slow = moving && !full_speed && self.host.full_screen();
            let mut st = self.st();
            if st.slow_here != slow && st.link.is_some() {
                st.slow_here = slow;
                st.say(Msg::Slow(slow));
                self.wake.notify_all();
            }
            if !self.stopped() {
                // not at every sign of the others: they come often during a transfer
                let quiet = if unfinished { Duration::from_millis(200) } else { Duration::ZERO };
                let st = if quiet.is_zero() {
                    st
                } else {
                    drop(st);
                    std::thread::sleep(quiet);
                    self.st()
                };
                if !self.stopped() {
                    drop(self.wake.wait_timeout(st, wait));
                }
            }
        }
    }
}

impl Speed {
    fn update(&mut self, now: Instant, done: u64, moving: bool) {
        match self.at {
            Some((t, _)) if now.duration_since(t) < Duration::from_millis(900) => return,
            Some((t, d)) if moving && done >= d => {
                let s = (done - d) as f64 / now.duration_since(t).as_secs_f64();
                self.now = if self.now > 0.0 { self.now * 0.7 + s * 0.3 } else { s };
            }
            _ => self.now = 0.0,
        }
        self.at = Some((now, done));
    }
}

#[cfg(test)]
mod tests {
    use super::super::disk::Temp;
    use super::*;
    use std::io::{Read, Write};

    #[derive(Default)]
    struct Fake {
        clips: Mutex<Vec<Clip>>,
        files: Mutex<Vec<Vec<PathBuf>>>,
        stamp: AtomicUsize,
        full_screen: AtomicBool,
        awake: AtomicBool,
        notices: Mutex<Vec<Notice>>,
    }

    impl Host for Fake {
        fn put_clip(&self, c: Clip) -> bool {
            self.stamp.fetch_add(1, Ordering::SeqCst);
            lock(&self.clips).push(c);
            true
        }
        fn put_files(&self, files: &[PathBuf]) -> bool {
            lock(&self.files).push(files.to_vec());
            true
        }
        fn clip_stamp(&self) -> u32 {
            self.stamp.load(Ordering::SeqCst) as u32
        }
        fn full_screen(&self) -> bool {
            self.full_screen.load(Ordering::SeqCst)
        }
        fn keep_awake(&self, on: bool) {
            self.awake.store(on, Ordering::SeqCst);
        }
        fn notice(&self, n: Notice) {
            lock(&self.notices).push(n);
        }
    }

    struct Pc {
        node: Node,
        host: Arc<Fake>,
        keys: Keys,
        port: u16,
        dir: PathBuf,
    }

    const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

    /// Not one of those that Windows gives to outgoing connections.
    fn free_port() -> u16 {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let port = 20_000 + ((std::process::id() as usize * 64 + NEXT.fetch_add(1, Ordering::SeqCst)) % 20_000) as u16;
            if TcpListener::bind((HERE, port)).is_ok() && std::net::UdpSocket::bind((HERE, port)).is_ok() {
                return port;
            }
        }
    }

    impl Pc {
        fn config(name: &str, dir: &std::path::Path, port: u16, keys: &Keys, peer: Option<Peer>) -> Config {
            Config { name: name.into(), port, keys: keys.clone(), peer, into: dir.join("into"), state: dir.join("state"), full_speed: false, at: HERE, in_games: 2_000_000 }
        }

        fn new(t: &Temp, name: &str) -> Pc {
            let (dir, port, keys, host) = (t.0.join(name), free_port(), Keys::new().unwrap(), Arc::new(Fake::default()));
            let node = Node::start(Self::config(name, &dir, port, &keys, None), host.clone()).unwrap();
            Pc { node, host, keys, port, dir }
        }

        /// Rigvane ends and starts again, with what it has on disk.
        fn restart(&mut self, name: &str) {
            let peer = self.node.inner.st().peer.clone();
            self.node.stop();
            self.host = Arc::new(Fake::default());
            self.node = Node::start(Self::config(name, &self.dir, self.port, &self.keys, peer), self.host.clone()).unwrap();
        }

        fn linked(&self) -> bool {
            self.node.snapshot().linked
        }

        fn addr(&self) -> SocketAddr {
            (HERE, self.port).into()
        }

        fn heard(&self, f: impl Fn(&Notice) -> bool) -> bool {
            lock(&self.host.notices).iter().any(f)
        }

        fn code(&self) -> String {
            self.node.show_code();
            self.node.snapshot().code.unwrap().0
        }

        fn got(&self, name: &str) -> Option<Vec<u8>> {
            std::fs::read(self.dir.join("into").join(name)).ok()
        }
    }

    #[track_caller]
    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(25), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn text(s: &str) -> Clip {
        Clip { kind: ClipKind::Text, bytes: s.into(), private: false }
    }

    #[track_caller]
    fn pair(a: &Pc, b: &Pc) {
        let code = a.code();
        b.node.pair_with(a.addr(), &code);
        until("both linked", || a.linked() && b.linked());
    }

    fn two(t: &Temp) -> (Pc, Pc) {
        let (a, b) = (Pc::new(t, "a"), Pc::new(t, "b"));
        pair(&a, &b);
        (a, b)
    }

    fn source(t: &Temp, name: &str, size: usize) -> (PathBuf, Vec<u8>) {
        let b: Vec<u8> = (0..size as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let p = t.0.join(name);
        std::fs::write(&p, &b).unwrap();
        (p, b)
    }

    #[test]
    fn two_pcs_pair_and_send_text() {
        let t = Temp::new("node-text");
        let (a, b) = two(&t);
        assert_eq!((a.node.snapshot().peer.as_deref(), b.node.snapshot().peer.as_deref()), (Some("b"), Some("a")));
        assert!(a.node.take_peer_change().is_some_and(|p| p.is_some_and(|p| p.addr == b.addr() && p.key == b.keys.public)));
        until("notices", || a.heard(|n| *n == Notice::Paired { peer: "b".into() }));
        a.node.send_clip(text("καλημέρα"));
        until("text", || lock(&b.host.clips)[..] == [text("καλημέρα")]);
        until("said so", || a.heard(|n| *n == Notice::ClipSent { peer: "b".into(), kind: ClipKind::Text }));
        assert!(b.heard(|n| *n == Notice::ClipIn { peer: "a".into(), kind: ClipKind::Text }));
        // the other way: a large picture, and nothing at all
        let pic = Clip { kind: ClipKind::Picture, bytes: vec![5; 3_000_000], private: true };
        b.node.send_clip(pic.clone());
        b.node.send_clip(text(""));
        until("picture", || lock(&a.host.clips)[..] == [pic.clone(), text("")]);
    }

    #[test]
    fn found_by_looking() {
        let t = Temp::new("node-look");
        let a = Pc::new(&t, "a");
        // (on one PC both need the same port to look; so ask for a's)
        assert_eq!(find::ask_pairing(&a.node.inner.ways(), a.port, &[1; 16], Duration::from_millis(300)), []);
        a.code();
        assert_eq!(find::ask_pairing(&a.node.inner.ways(), a.port, &[1; 16], Duration::from_millis(300)), [Found { name: "a".into(), addr: a.addr() }]);
        a.node.hide_code();
        assert_eq!(find::ask_pairing(&a.node.inner.ways(), a.port, &[1; 16], Duration::from_millis(300)), []);
    }

    #[test]
    fn five_wrong_codes_end_the_code() {
        let t = Temp::new("node-wrong");
        let (a, b) = (Pc::new(&t, "a"), Pc::new(&t, "b"));
        let code = a.code();
        let wrong = if code.starts_with("2222") { "3333-3333" } else { "2222-2222" };
        for i in 0..5 {
            assert!(a.node.snapshot().code.is_some(), "after {i}");
            b.node.pair_with(a.addr(), wrong);
            until("answer", || b.node.snapshot().pairing == Pairing::Failed(PairError::WrongCode));
        }
        until("code gone", || a.node.snapshot().code.is_none());
        b.node.pair_with(a.addr(), &code);
        until("answer", || b.node.snapshot().pairing == Pairing::Failed(PairError::NoCode));
        assert!(a.node.snapshot().peer.is_none() && b.node.snapshot().peer.is_none());
    }

    #[test]
    fn a_code_works_once() {
        let t = Temp::new("node-once");
        let (a, b, c) = (Pc::new(&t, "a"), Pc::new(&t, "b"), Pc::new(&t, "c"));
        let code = a.code();
        b.node.pair_with(a.addr(), &code);
        until("linked", || a.linked() && b.linked());
        c.node.pair_with(a.addr(), &code);
        until("answer", || c.node.snapshot().pairing == Pairing::Failed(PairError::NoCode));
        assert_eq!(a.node.snapshot().peer.as_deref(), Some("b"));
        // nobody there
        let nowhere = SocketAddr::from((HERE, free_port()));
        c.node.pair_with(nowhere, &code);
        until("answer", || c.node.snapshot().pairing == Pairing::Unreachable);
    }

    #[test]
    fn an_unproven_connection_does_not_replace_the_live_one() {
        let t = Temp::new("node-replay");
        let (a, b) = two(&t);
        std::thread::sleep(AT_ONCE);
        // a goes through the handshake again, but the connection says nothing, as a recording would
        let number = b.node.inner.st().links;
        let s = TcpStream::connect(b.addr()).unwrap();
        let silent = crypto::link_dial(s, &a.keys, &b.keys.public).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        a.node.send_clip(text("still here"));
        until("text", || lock(&b.host.clips).len() == 1);
        assert_eq!(b.node.inner.st().links, number);
        drop(silent);
        // a proven one does
        let s = TcpStream::connect(b.addr()).unwrap();
        let mut real = crypto::link_dial(s, &a.keys, &b.keys.public).unwrap();
        real.tx.send(&Msg::Hello { version: VERSION, name: "a".into() }).unwrap();
        until("replaced", || b.node.inner.st().links > number);
    }

    #[test]
    fn a_dropped_connection_goes_on_where_it_stopped() {
        let t = Temp::new("node-drop");
        let (a, b) = two(&t);
        let (p, bytes) = source(&t, "big.bin", 30 << 20);
        a.node.send_files(vec![p]);
        for part in [5 << 20, 15 << 20] {
            until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > part));
            a.node.inner.cut();
            until("noticed", || !a.linked() || !b.linked() || a.node.inner.st().links > 1);
        }
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(b.got("big.bin").unwrap() == bytes);
        until("on the clipboard", || lock(&b.host.files)[..] == [vec![b.dir.join("into").join("big.bin")]]);
        until("said so", || b.heard(|n| matches!(n, Notice::FilesIn { files: 1, clipboard: true, .. })));
        assert!(!a.node.busy() && a.node.snapshot().sending.is_none());
        assert_eq!(Job::saved(&a.dir.join("state")).len(), 0);
    }

    #[test]
    fn a_restarted_receiver_goes_on() {
        let t = Temp::new("node-restart");
        let (a, mut b) = two(&t);
        b.host.full_screen.store(true, Ordering::SeqCst);
        let (p, bytes) = source(&t, "big.bin", 20 << 20);
        a.node.send_files(vec![p]);
        until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 3 << 20));
        b.restart("b");
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(b.got("big.bin").unwrap() == bytes);
        // what was on the clipboard when it began is not known any more
        until("said so", || b.heard(|n| matches!(n, Notice::FilesIn { clipboard: false, .. })));
    }

    #[test]
    fn a_restarted_sender_goes_on_when_asked() {
        let t = Temp::new("node-continue");
        let (mut a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, bytes) = source(&t, "big.bin", 20 << 20);
        a.node.send_files(vec![p]);
        until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 3 << 20));
        a.restart("a");
        until("linked", || a.linked() && b.linked());
        until("at rest", || b.node.snapshot().receiving.is_none() && !b.node.busy());
        let left = a.node.snapshot().interrupted;
        assert_eq!((left.len(), left[0].first.as_str(), &left[0].why), (1, "big.bin", &None));
        assert!(b.got("big.bin").is_none());
        a.node.resume(&left[0].id);
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(b.got("big.bin").unwrap() == bytes);
        assert!(a.node.snapshot().interrupted.is_empty());
    }

    #[test]
    fn text_overtakes_a_file() {
        let t = Temp::new("node-overtake");
        let (a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "big.bin", 30 << 20);
        a.node.send_files(vec![p]);
        until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 0) && a.node.inner.st().slow_here);
        let start = Instant::now();
        a.node.send_clip(text("first"));
        b.node.send_clip(text("and back"));
        until("texts", || lock(&b.host.clips).len() == 1 && lock(&a.host.clips).len() == 1);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(b.got("big.bin").is_none());
        // cancelled over there
        let id = b.node.snapshot().receiving.unwrap().id;
        b.node.cancel(&id);
        until("cancelled", || a.heard(|n| matches!(n, Notice::Cancelled { .. })) && !a.node.busy() && !b.node.busy());
        until("part gone", || std::fs::read_dir(b.dir.join("into")).unwrap().count() == 0);
    }

    #[test]
    fn files_stay_off_a_clipboard_that_changed() {
        let t = Temp::new("node-clipboard");
        let (a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "some.bin", 5 << 20);
        a.node.send_files(vec![p]);
        until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 0));
        b.host.stamp.fetch_add(1, Ordering::SeqCst);
        until("arrived", || b.heard(|n| matches!(n, Notice::FilesIn { clipboard: false, .. })));
        assert!(lock(&b.host.files).is_empty());
    }

    #[test]
    fn a_game_slows_it_down() {
        let t = Temp::new("node-game");
        let (a, b) = two(&t);
        // on the PC that receives; 12 s at 2 MB/s
        b.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "some.bin", 24_000_000);
        a.node.send_files(vec![p]);
        until("slow", || a.node.inner.st().slow_there);
        let (start, from) = (Instant::now(), a.node.snapshot().sending.unwrap().done);
        assert!(b.host.awake.load(Ordering::SeqCst) || a.host.awake.load(Ordering::SeqCst));
        std::thread::sleep(Duration::from_secs(2));
        let sent = a.node.snapshot().sending.unwrap().done - from;
        let most = (start.elapsed().as_secs_f64() + 0.3) * 2_000_000.0;
        assert!(sent > 1_500_000 && (sent as f64) < most, "{sent} of {most}");
        // full speed was chosen
        b.node.set_full_speed(true);
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(start.elapsed() < Duration::from_secs(10));
        until("may sleep", || !b.host.awake.load(Ordering::SeqCst) && !a.host.awake.load(Ordering::SeqCst));
    }

    #[test]
    fn several_sends_wait_in_line() {
        let t = Temp::new("node-line");
        let (a, b) = two(&t);
        for i in 0..5 {
            let (p, _) = source(&t, &format!("{i}.bin"), 300_000 + i);
            a.node.send_files(vec![p]);
        }
        let (p, _) = source(&t, "back.bin", 400_000);
        b.node.send_files(vec![p]);
        until("all there", || (0..5).all(|i| b.got(&format!("{i}.bin")).is_some_and(|x| x.len() == 300_000 + i)) && a.got("back.bin").is_some());
        until("at rest", || !a.node.busy() && !b.node.busy());
    }

    #[test]
    fn a_file_that_cannot_be_read_stops_only_its_transfer() {
        let t = Temp::new("node-locked");
        let (a, b) = two(&t);
        let d = t.0.join("d");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("1.txt"), "1").unwrap();
        std::fs::write(d.join("2.txt"), "2").unwrap();
        // held by another program that shares it with nobody
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 0).open(d.join("2.txt")).unwrap();
        a.node.send_files(vec![d]);
        until("stopped", || a.heard(|n| matches!(n, Notice::Stopped { why: Stop::Here(SendError::Read { name, .. }), .. } if name == "2.txt")));
        until("at rest", || !b.node.busy() && !a.node.busy());
        let (p, _) = source(&t, "other.bin", 1000);
        a.node.send_files(vec![p]);
        until("other", || b.got("other.bin").is_some());
        drop(held);
        a.node.resume(&a.node.snapshot().interrupted[0].id);
        until("all", || b.got("d/2.txt").as_deref() == Some(b"2"));
        assert!(b.got("d (2)/1.txt").is_none());
        until("nothing left out", || a.heard(|n| matches!(n, Notice::FilesSent { first, left: None, .. } if first == "d")));
    }

    #[test]
    fn nobody_there() {
        let t = Temp::new("node-nobody");
        let (a, b) = two(&t);
        b.node.stop();
        until("noticed", || !a.linked());
        let (p, _) = source(&t, "x.bin", 1000);
        let start = Instant::now();
        a.node.send_clip(text("x"));
        a.node.send_files(vec![p]);
        until("said so", || lock(&a.host.notices).iter().filter(|n| **n == Notice::NotFound { peer: "b".into() }).count() == 2);
        assert!(start.elapsed() > Duration::from_secs(3) && start.elapsed() < Duration::from_secs(8));
        assert!(!a.node.busy());
        assert_eq!(Job::saved(&a.dir.join("state")).len(), 0);
        // without a paired PC it is said at once
        let c = Pc::new(&t, "c");
        c.node.send_clip(text("x"));
        assert!(c.heard(|n| *n == Notice::NoPeer));
    }

    #[test]
    fn a_text_finds_a_pc_that_just_came_back() {
        let t = Temp::new("node-back");
        let (a, mut b) = two(&t);
        b.restart("b");
        a.node.send_clip(text("x"));
        let start = Instant::now();
        while lock(&b.host.clips).is_empty() {
            assert!(start.elapsed() < Duration::from_secs(15), "{:?} {:?}", lock(&a.host.notices), a.node.snapshot());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_picture_survives_a_break() {
        let t = Temp::new("node-picture");
        let (a, b) = two(&t);
        let pic = Clip { kind: ClipKind::Picture, bytes: vec![5; 40_000_000], private: false };
        a.node.send_clip(pic.clone());
        std::thread::sleep(Duration::from_millis(60));
        assert!(lock(&b.host.clips).is_empty());
        a.node.inner.cut();
        // (twice, when only the answer was lost)
        until("picture", || lock(&b.host.clips).last() == Some(&pic));
        until("said so", || a.heard(|n| matches!(n, Notice::ClipSent { .. })));
        assert!(!a.heard(|n| matches!(n, Notice::NotFound { .. })));
    }

    /// As when both PCs call at once after a break, and one of the two links is dropped.
    #[test]
    fn a_picture_survives_two_breaks() {
        let t = Temp::new("node-picture-2");
        let (a, b) = two(&t);
        let pic = Clip { kind: ClipKind::Picture, bytes: vec![5; 40_000_000], private: false };
        a.node.send_clip(pic.clone());
        for _ in 0..2 {
            let links = a.node.inner.st().links;
            std::thread::sleep(Duration::from_millis(60));
            assert!(lock(&b.host.clips).is_empty());
            a.node.inner.cut();
            until("a new link", || a.node.inner.st().links > links);
        }
        // (twice, when only the answer was lost)
        until("picture", || lock(&b.host.clips).last() == Some(&pic));
        assert!(!a.heard(|n| matches!(n, Notice::NotFound { .. })));
    }

    #[test]
    fn found_again_at_another_address() {
        let t = Temp::new("node-moved");
        let (a, mut b) = two(&t);
        a.node.take_peer_change();
        b.node.stop();
        until("noticed", || !a.linked());
        // a remembers an address where nobody is; b cannot call by itself
        let other = Ipv4Addr::new(127, 0, 0, 9);
        a.node.inner.st().peer.as_mut().unwrap().addr = (other, b.port).into();
        let mut peer = b.node.inner.st().peer.clone().unwrap();
        peer.addr = (other, a.port).into();
        b.node = Node::start(Pc::config("b", &b.dir, b.port, &b.keys, Some(peer)), b.host.clone()).unwrap();
        a.node.send_clip(text("x"));
        until("linked", || a.linked() && b.linked());
    }

    #[test]
    fn forget_ends_it_on_both_sides() {
        let t = Temp::new("node-forget");
        let (a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "big.bin", 20 << 20);
        a.node.send_files(vec![p]);
        until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 0));
        a.node.take_peer_change();
        b.node.take_peer_change();
        a.node.forget();
        assert_eq!((a.node.take_peer_change(), a.node.busy()), (Some(None), false));
        until("heard", || b.heard(|n| *n == Notice::Forgotten { peer: "a".into() }));
        assert_eq!(b.node.take_peer_change(), Some(None));
        until("apart", || !a.linked() && !b.linked() && !b.node.busy());
        until("cleaned", || std::fs::read_dir(b.dir.join("into")).unwrap().count() == 0 && std::fs::read_dir(a.dir.join("state")).unwrap().count() == 0);
        // and they can meet again
        pair(&b, &a);
    }

    #[test]
    fn a_silent_stranger_is_dropped() {
        let t = Temp::new("node-stranger");
        let (a, b) = two(&t);
        let mut quiet: Vec<TcpStream> = (0..STRANGERS).map(|_| TcpStream::connect(a.addr()).unwrap()).collect();
        until("let in", || a.node.inner.strangers.load(Ordering::SeqCst) == STRANGERS);
        // one more is turned away at once
        let mut one = TcpStream::connect(a.addr()).unwrap();
        one.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert!(matches!(one.read(&mut [0]), Ok(0) | Err(_)));
        // something that is not Rigvane
        let _ = quiet[0].write_all(b"GET / HTTP/1.1\r\n\r\n");
        // the link does not care
        b.node.send_clip(text("x"));
        until("text", || lock(&a.host.clips).len() == 1);
        until("all dropped", || a.node.inner.strangers.load(Ordering::SeqCst) == 0);
        drop(quiet);
    }

    #[test]
    fn stop_frees_the_port() {
        let t = Temp::new("node-stop");
        let (a, _b) = two(&t);
        let start = Instant::now();
        a.node.stop();
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        let (tcp, udp) = (TcpListener::bind((HERE, a.port)), std::net::UdpSocket::bind((HERE, a.port)));
        assert!(tcp.is_ok() && udp.is_ok(), "{tcp:?} {udp:?}");
    }

    /// Processor time of this process, in seconds.
    #[cfg(windows)]
    fn cpu() -> f64 {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let mut t = [windows_sys::Win32::Foundation::FILETIME::default(); 4];
        let p = t.as_mut_ptr();
        unsafe { GetProcessTimes(GetCurrentProcess(), p, p.add(1), p.add(2), p.add(3)) };
        t[2..].iter().map(|f| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7).sum()
    }

    /// cargo test --release -p rigvane speed_and_rest -- --ignored --no-capture
    #[cfg(windows)]
    #[test]
    #[ignore = "measures for two minutes, and writes 6 GB"]
    fn speed_and_rest() {
        let t = Temp::new("node-speed");
        let (a, b) = two(&t);
        let rest = |what: &str| {
            let was = cpu();
            std::thread::sleep(Duration::from_secs(40));
            println!("{what}: {:.3}% of one core, both PCs together", (cpu() - was) / 40.0 * 100.0);
        };
        rest("linked");
        let (p, _) = source(&t, "big", 3_000_000_000);
        let (start, was) = (Instant::now(), cpu());
        a.node.send_files(vec![p]);
        while !a.heard(|n| matches!(n, Notice::FilesSent { .. })) {
            assert!(start.elapsed() < Duration::from_secs(300));
            std::thread::sleep(Duration::from_millis(20));
        }
        let secs = start.elapsed().as_secs_f64();
        println!("3 GB: {:.0} MB/s, {:.1} cores for both PCs together", 3000.0 / secs, (cpu() - was) / secs);
        b.node.stop();
        until("noticed", || !a.linked());
        rest("the other PC is off");
    }

    /// The page says: use the same port on both PCs.
    #[test]
    fn the_port_is_changed_on_both() {
        let t = Temp::new("node-port");
        let (a, b) = two(&t);
        let (mut pa, mut pb) = (a.node.inner.st().peer.clone().unwrap(), b.node.inner.st().peer.clone().unwrap());
        a.node.stop();
        b.node.stop();
        // two addresses, as two PCs have: the port can be the same
        let (there, port) = (Ipv4Addr::new(127, 0, 0, 2), free_port());
        (pa.addr, pb.addr) = ((there, a.port).into(), (HERE, b.port).into());
        let a2 = Node::start(Pc::config("a", &a.dir, port, &a.keys, Some(pa)), a.host.clone()).unwrap();
        let b2 = Node::start(Config { at: there, ..Pc::config("b", &b.dir, port, &b.keys, Some(pb)) }, b.host.clone()).unwrap();
        until("linked again", || a2.snapshot().linked && b2.snapshot().linked);
        a2.stop();
        b2.stop();
    }

    #[test]
    fn forget_while_receiving_tells_the_other() {
        for i in 0..12 {
            let t = Temp::new(&format!("node-forget{i}"));
            let (a, b) = two(&t);
            let (p, _) = source(&t, "big.bin", 60 << 20);
            a.node.send_files(vec![p]);
            until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 0));
            b.node.forget();
            until("told", || a.heard(|n| matches!(n, Notice::Forgotten { .. })));
            until("apart", || !a.node.busy() && !b.node.busy() && !a.linked() && !b.linked());
        }
    }

    #[test]
    fn what_was_left_out_is_said() {
        let t = Temp::new("node-left");
        let (a, b) = two(&t);
        let (big, _) = source(&t, "big.bin", 40 << 20);
        let (small, _) = source(&t, "small.txt", 10);
        a.node.send_files(vec![big, small.clone()]);
        until("some of it", || b.node.snapshot().receiving.is_some_and(|r| r.done > 0));
        std::fs::remove_file(small).unwrap();
        until("said so", || a.heard(|n| matches!(n, Notice::FilesSent { left: Some((first, 0)), .. } if first == "small.txt")));
        assert!(b.got("big.bin").is_some() && b.got("small.txt").is_none());
    }
}
