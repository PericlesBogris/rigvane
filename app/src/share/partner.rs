//! One paired PC: keeps one connection to it, sends and receives over it, and
//! goes on after a break.
//!
//! Threads: `dial` to call the other PC when there is no link, `keep` for
//! everything that depends on time, `disk` for what arrives in files, and `read`
//! and `write` for each link. They meet in `State`, and end when the PC is
//! forgotten. Lock order: `run` before `state`.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{sync_channel, Receiver as Inbox, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::crypto::{self, Channel};
use super::find;
use super::incoming::Intake;
use super::node::Hub;
use super::outgoing::{Job, Run, SendError, Step};
use super::wire::{ClipKind, Msg, Why, CHUNK, VERSION};

/// How long the other PC has to hang up after a goodbye.
const GOODBYE: Duration = Duration::from_secs(3);
const PING: Duration = Duration::from_secs(10);
/// How long a send waits for the other PC to be found.
const PATIENCE: Duration = Duration::from_secs(4);
/// No word for this long after a text was sent: the connection is dead.
const NO_ANSWER: Duration = Duration::from_secs(5);
/// Two connections this close were opened by both PCs at once.
pub(super) const AT_ONCE: Duration = Duration::from_secs(3);
const MOST_WAITING: usize = 20;
/// After a break the PC is still kept awake for this long.
const AWAKE: Duration = Duration::from_secs(600);
/// A toast says that a transfer began only if it will take a while.
const LONG: u64 = 200 << 20;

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

/// What the links need from the rest of the app.
pub trait Host: Send + Sync + 'static {
    /// Put it on the clipboard; whether that worked.
    fn put_clip(&self, c: Clip) -> bool;
    fn put_files(&self, files: &[PathBuf]) -> bool;
    /// A number that changes with the clipboard.
    fn clip_stamp(&self) -> u32;
    fn full_screen(&self) -> bool;
    /// Counts for the calling thread, which is always the same for one PC.
    fn keep_awake(&self, on: bool);
    fn notice(&self, n: Notice);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Given by this PC, for its settings and folders.
    pub id: String,
    pub name: String,
    pub key: [u8; 32],
    /// What the two recognise each other by when they look for each other.
    pub tag: [u8; 32],
    pub addr: SocketAddr,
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

/// A paired PC, as the page shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PcView {
    pub id: String,
    pub name: String,
    pub linked: bool,
    pub preparing: usize,
    pub waiting: usize,
    pub sending: Option<Transfer>,
    pub receiving: Option<Transfer>,
    pub interrupted: Vec<Interrupted>,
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
pub(super) struct State {
    /// None once it is forgotten.
    pub(super) peer: Option<Peer>,

    link: Option<Live>,
    pub(super) links: u64,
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
    interrupted: Vec<(Job, Option<Stop>)>,
    last_moved: Option<Instant>,

    pub(super) slow_here: bool,
    pub(super) slow_there: bool,
    folder: Option<PathBuf>,
    speeds: [Speed; 2],
}

enum ToDisk {
    /// A new link; what arrives belongs to it.
    Link(u64),
    Msg(u64, Msg),
    Wake,
}

pub(super) struct Partner {
    pub(super) id: String,
    pub(super) key: [u8; 32],
    hub: Arc<Hub>,
    /// For what is needed to go on after a restart.
    state_dir: PathBuf,
    state: Mutex<State>,
    wake: Condvar,
    /// The transfer that is being sent.
    run: Mutex<Option<Run>>,
    disk: SyncSender<ToDisk>,
}

pub(super) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<JoinHandle<()>> {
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

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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

impl Partner {
    pub(super) fn start(hub: &Arc<Hub>, peer: Peer, into: PathBuf) -> io::Result<Arc<Partner>> {
        let state_dir = hub.state_dir.join(&peer.id);
        std::fs::create_dir_all(&state_dir)?;
        let (disk, inbox) = sync_channel(64);
        let intake = Intake::new(&into, &state_dir);
        let p = Arc::new(Partner {
            id: peer.id.clone(),
            key: peer.key,
            hub: hub.clone(),
            state: Mutex::new(State { peer: Some(peer), interrupted: left_over(&state_dir), urgent: true, ..Default::default() }),
            state_dir,
            wake: Condvar::new(),
            run: Mutex::new(None),
            disk,
        });
        let threads = || -> io::Result<()> {
            let i = p.clone();
            spawn("disk", move || i.disk_loop(intake, inbox))?;
            let i = p.clone();
            spawn("keep", move || i.keep_loop())?;
            let i = p.clone();
            spawn("dial", move || i.dial_loop())?;
            Ok(())
        };
        if let Err(e) = threads() {
            // those that did start end
            p.st().peer = None;
            p.wake_up();
            return Err(e);
        }
        Ok(p)
    }

    pub(super) fn st(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn stopped(&self) -> bool {
        self.hub.stopped()
    }

    /// Something changed that the threads should look at.
    pub(super) fn wake_up(&self) {
        let _ = self.disk.try_send(ToDisk::Wake);
        self.wake.notify_all();
    }

    /// The end of the program, or of its use: transfers can go on at the next start.
    pub(super) fn shut(&self) {
        if let Some(l) = self.st().link.take() {
            let _ = l.stream.shutdown(std::net::Shutdown::Both);
        }
        self.wake_up();
    }

    pub(super) fn busy(&self) -> bool {
        self.st().busy()
    }

    pub(super) fn peer(&self) -> Option<Peer> {
        self.st().peer.clone()
    }

    pub(super) fn set_folder(&self, into: PathBuf) {
        self.st().folder = Some(into);
        self.wake_up();
    }

    /// Paired once more: what is on its way stays.
    pub(super) fn renew(&self, peer: Peer) {
        let mut st = self.st();
        st.peer = Some(Peer { id: self.id.clone(), ..peer });
        st.urgent = true;
        drop(st);
        self.wake.notify_all();
    }

    pub(super) fn view(&self) -> PcView {
        let st = self.st();
        PcView {
            id: self.id.clone(),
            name: st.peer_name(),
            linked: st.link.is_some(),
            preparing: st.preparing,
            waiting: st.waiting.len(),
            sending: st.sending.clone(),
            receiving: st.receiving.clone().filter(|_| st.receiving_active),
            interrupted: st.interrupted.iter().map(|(j, why)| (j.label(), j, why)).map(|((first, more), j, why)| Interrupted { id: j.id.clone(), first, more, why: why.clone() }).collect(),
        }
    }

    // -------------------------------------------------------------- what the user asks for

    pub(super) fn send_clip(&self, clip: Clip) {
        if clip.bytes.len() as u64 > limit(clip.kind) {
            return self.hub.host.notice(Notice::TooBig);
        }
        let mut st = self.st();
        st.clips.push_back(OutClip { clip: Arc::new(clip), until: Instant::now() + PATIENCE, tries: 0 });
        st.urgent = true;
        self.wake.notify_all();
    }

    pub(super) fn send_files(self: &Arc<Self>, paths: Vec<PathBuf>) {
        let mut st = self.st();
        if st.waiting.len() + st.preparing >= MOST_WAITING {
            drop(st);
            return self.hub.host.notice(Notice::TooManyWaiting);
        }
        st.preparing += 1;
        st.urgent = true;
        self.wake.notify_all();
        drop(st);
        let i = self.clone();
        let listing = spawn("list", move || {
            let job = Job::collect(&paths, &i.hub.stop).and_then(|j| j.save(&i.state_dir).map(|_| j).map_err(|e| SendError::Read { name: "Rigvane".into(), why: e.to_string() }));
            let mut st = i.st();
            st.preparing = st.preparing.saturating_sub(1);
            let n = match job {
                // forgotten meanwhile
                j if st.peer.is_none() => {
                    j.iter().for_each(|j| Job::remove(&i.state_dir, &j.id));
                    None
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
                i.hub.host.notice(n);
            }
        });
        if listing.is_err() {
            let mut st = self.st();
            st.preparing = st.preparing.saturating_sub(1);
        }
    }

    /// End a transfer, in either direction.
    pub(super) fn cancel(self: &Arc<Self>, id: &str) {
        let (i, id) = (self.clone(), id.to_string());
        // (the writer may be waiting for a slow disk with the lock)
        let _ = spawn("cancel", move || {
            if !i.cancel_out(&id, true) {
                let mut st = i.st();
                st.receiving = None;
                st.receiving_active = false;
                st.cancel_in.push(id.clone());
                st.say(Msg::Cancel { id });
                drop(st);
                i.wake_up();
            }
        });
    }

    /// Go on with an interrupted transfer.
    pub(super) fn resume(&self, id: &str) {
        let mut st = self.st();
        if let Some(n) = st.interrupted.iter().position(|(j, _)| j.id == id) {
            let (j, _) = st.interrupted.remove(n);
            // it waits for the other PC as long as it takes
            st.waiting.push_back((j, None));
            st.urgent = true;
            self.wake.notify_all();
        }
    }

    /// The end of it, after `Hub::forget` took it off the list. `tell`: the other PC too.
    pub(super) fn retire(&self, tell: bool) {
        // what was meant for that PC
        let run = lock(&self.run).take();
        let mut st = self.st();
        if st.peer.take().is_none() {
            return;
        }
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
        drop(st);
        self.wake_up();
    }

    // -------------------------------------------------------------- the link

    /// A connection that went through the handshake. It becomes the link once
    /// the other PC has said hello: the handshake alone could be a recording.
    pub(super) fn establish(self: &Arc<Self>, mut ch: Channel, dialed: Option<SocketAddr>) -> io::Result<()> {
        let refused = || io::Error::from(io::ErrorKind::ConnectionRefused);
        ch.tx.send(&Msg::Hello { version: VERSION, name: self.hub.name.clone() })?;
        let Msg::Hello { name, .. } = ch.rx.recv(crypto::PROOF)? else { return Err(refused()) };
        let stream = ch.tx.stream()?;
        let ours = dialed.is_some();
        let mut st = self.st();
        if self.stopped() {
            return Err(refused());
        }
        let Some(peer) = st.peer.as_mut() else { return Err(refused()) };
        // both called at once: both keep the one from the smaller key
        let from_smaller = ours == (self.hub.keys.public < self.key);
        let mut changed = false;
        if let Some(name) = find::clean_name(&name).filter(|n| *n != peer.name) {
            peer.name = name;
            changed = true;
        }
        if let Some(a) = dialed.filter(|a| *a != peer.addr) {
            peer.addr = a;
            changed = true;
        }
        if changed {
            self.hub.changed.store(true, Ordering::SeqCst);
        }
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
        let host = self.hub.host.clone();
        let _ = spawn("notice", move || host.notice(n));
    }

    #[cfg(test)]
    pub(super) fn cut(&self) {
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
                    if self.stopped() || st.peer.is_none() {
                        return;
                    }
                    if st.link.is_some() {
                        pause = Duration::ZERO;
                        st = self.wake.wait(st).unwrap_or_else(|e| e.into_inner());
                        since = Instant::now();
                        continue;
                    }
                    // the PC with the smaller key calls first, so that not both do
                    let second = st.peer.as_ref().is_some_and(|p| self.hub.keys.public > p.key) && pause.is_zero() && st.clips.is_empty() && st.waiting.is_empty();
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
            let ports = [peer.addr.port(), self.hub.port];
            let ports = if ports[0] == ports[1] || self.st().links > 0 { &ports[..1] } else { &ports[..] };
            let met = ports.iter().any(|p| alone() && self.call(&peer, (peer.addr.ip(), *p).into()).is_ok());
            if !met {
                // it may have another address now
                for p in ports {
                    if !alone() {
                        break;
                    }
                    if let Some(a) = find::ask_peer(&self.hub.ways(), *p, &self.hub.tag_of(&peer), Duration::from_secs(1)) {
                        let _ = self.call(&peer, a);
                    }
                }
            }
            pause = (pause * 2).clamp(Duration::from_secs(1), Duration::from_secs(30));
        }
    }

    fn call(self: &Arc<Self>, peer: &Peer, addr: SocketAddr) -> io::Result<()> {
        let s = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))?;
        let ch = crypto::link_dial(s, &self.hub.keys, &peer.key)?;
        self.establish(ch, Some(addr))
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
                    self.hub.forget(&self.id, false);
                    self.hub.host.notice(Notice::Forgotten { peer });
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
                        self.hub.host.notice(if ok { Notice::ClipSent { peer, kind } } else { Notice::ClipFailed { peer } });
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
                let ok = self.hub.host.put_clip(c);
                let mut st = self.st();
                if st.live(number) {
                    st.say(Msg::ClipOk(ok));
                }
                drop(st);
                self.wake.notify_all();
                if ok {
                    self.hub.host.notice(Notice::ClipIn { peer, kind });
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
                    let held = slow && *lock(&self.hub.due) > Instant::now();
                    match if held { Step::Wait } else { self.file_step(number) } {
                        Step::Send(m) => {
                            if let (Msg::Data(b), true) = (&m, slow) {
                                let mut due = lock(&self.hub.due);
                                let start = (*due).max(Instant::now().checked_sub(Duration::from_millis(100)).unwrap_or(*due));
                                *due = start + Duration::from_secs_f64(b.len() as f64 / self.hub.in_games as f64);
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
                                    t = t.min(lock(&self.hub.due).saturating_duration_since(Instant::now()));
                                }
                                drop(self.wake.wait_timeout(st, t.max(Duration::from_millis(1))));
                            }
                            continue;
                        }
                    }
                }
            };
            // Before its last piece goes, as the answer may be here at once.
            // (an empty text is whole with its first message)
            if clip.as_ref().is_some_and(|(c, at)| *at == c.clip.bytes.len()) {
                let mut st = self.st();
                if !st.live(number) {
                    return Ok(());
                }
                st.unsure.extend(clip.take().map(|(c, _)| (c, Instant::now())));
            }
            tx.send(&m)?;
            #[cfg(test)]
            if self.hub.dawdle.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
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
            let (forgotten, cancel, folder) = {
                let mut st = self.st();
                (st.peer.is_none(), std::mem::take(&mut st.cancel_in), st.folder.take())
            };
            if forgotten {
                intake.clean(true);
                // what still comes is dropped, until the goodbye is out
                while self.st().link.is_some() && !self.stopped() {
                    let _ = inbox.recv_timeout(Duration::from_millis(100));
                }
                let _ = std::fs::remove_dir_all(&self.state_dir);
                return;
            }
            cancel.iter().for_each(|id| intake.cancel(id));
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
                            began = Some((id.clone(), self.hub.host.clip_stamp()));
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
                let free = began.take_if(|b| b.0 == a.id).is_some_and(|b| b.1 == self.hub.host.clip_stamp());
                let clipboard = free && self.hub.host.put_files(&a.roots);
                self.hub.host.notice(Notice::FilesIn { peer, files: a.files, roots: a.roots, clipboard });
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
            if self.stopped() || (st.peer.is_none() && st.link.is_none()) {
                drop(st);
                if awake {
                    self.hub.host.keep_awake(false);
                }
                return;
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
            let full_speed = self.hub.full_speed.load(Ordering::SeqCst);
            let soon = !st.unsure.is_empty() || (st.link.is_none() && (!st.clips.is_empty() || st.waiting.iter().any(|w| w.1.is_some())));
            let wait = if soon {
                Duration::from_millis(250)
            } else if unfinished {
                Duration::from_secs(1)
            } else {
                Duration::from_secs(3600)
            };
            drop(st);

            if stay != awake {
                awake = stay;
                self.hub.host.keep_awake(stay);
            }
            notices.into_iter().for_each(|n| self.hub.host.notice(n));
            let slow = moving && !full_speed && self.hub.host.full_screen();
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
