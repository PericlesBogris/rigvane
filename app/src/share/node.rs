//! Everything the paired PCs share: the port, who calls there, and pairing.
//! What goes on with each of them is in `partner`.
//!
//! Lock order: `answer`, `partners`, then the state of a partner, `desk` or `into`.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::crypto::{self, Keys, Mode, PairError};
use super::find::{self, AnswerState, Answerer, Found, PeerTag, Way};
use super::incoming::Intake;
use super::partner::{lock, spawn, Clip, Host, Notice, Partner, PcView, Peer};
use super::wire::Msg;

const CODE_TIME: Duration = Duration::from_secs(120);
const CODE_TRIES: u8 = 5;
/// Connections that have not proven themselves.
const STRANGERS: usize = 8;

/// Windows shows no more in a submenu of the right-click menu.
pub const MOST_PCS: usize = 16;

/// What a game leaves for files, in bytes per second.
pub const IN_GAMES: u64 = 20_000_000;

pub struct Config {
    pub name: String,
    pub port: u16,
    pub keys: Keys,
    pub peers: Vec<Peer>,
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
pub struct Snapshot {
    pub pcs: Vec<PcView>,
    /// The code that is shown, and for how long.
    pub code: Option<(String, Duration)>,
    pub addresses: Vec<Ipv4Addr>,
    pub found: Vec<Found>,
    pub looking: bool,
    pub pairing: Pairing,
}

struct Code {
    text: String,
    until: Instant,
    tries: u8,
}

/// Where PCs are paired.
#[derive(Default)]
struct Desk {
    code: Option<Code>,
    addresses: Vec<Ipv4Addr>,
    found: Vec<Found>,
    looking: bool,
    pairing: Pairing,
}

pub(super) struct Hub {
    pub(super) name: String,
    pub(super) port: u16,
    pub(super) keys: Keys,
    pub(super) state_dir: PathBuf,
    at: Ipv4Addr,
    pub(super) in_games: u64,
    /// When the next piece of a file may go at that speed, to whichever PC.
    pub(super) due: Mutex<Instant>,
    /// The writer is held up after each message.
    #[cfg(test)]
    pub(super) dawdle: AtomicBool,
    me: [u8; 16],
    pub(super) host: Arc<dyn Host>,
    into: Mutex<PathBuf>,
    pub(super) full_speed: AtomicBool,
    desk: Mutex<Desk>,
    partners: Mutex<Vec<Arc<Partner>>>,
    /// The paired PCs, their names or addresses are not as they were.
    pub(super) changed: AtomicBool,
    answer: Arc<Mutex<AnswerState>>,
    strangers: AtomicUsize,
    pub(super) stop: AtomicBool,
}

pub struct Node {
    hub: Arc<Hub>,
    answerer: Mutex<Option<Answerer>>,
    accept: Mutex<Option<JoinHandle<()>>>,
}

impl Node {
    pub fn start(c: Config, host: Arc<dyn Host>) -> io::Result<Node> {
        let listener = TcpListener::bind((c.at, c.port))?;
        let me = crypto::random::<16>().ok_or(io::ErrorKind::Other)?;
        let answer = Arc::new(Mutex::new(AnswerState { me, tcp_port: c.port, ..Default::default() }));
        let answerer = Answerer::start(c.at, c.port, answer.clone())?;
        std::fs::create_dir_all(&c.state)?;
        tidy(&c.state, &c.into, &c.peers);
        let hub = Arc::new(Hub {
            name: c.name,
            port: c.port,
            keys: c.keys,
            state_dir: c.state,
            at: c.at,
            in_games: c.in_games,
            due: Mutex::new(Instant::now()),
            #[cfg(test)]
            dawdle: AtomicBool::new(false),
            me,
            host,
            into: Mutex::new(c.into.clone()),
            full_speed: AtomicBool::new(c.full_speed),
            desk: Default::default(),
            partners: Default::default(),
            changed: AtomicBool::new(false),
            answer,
            strangers: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let h = hub.clone();
        let accept = spawn("accept", move || h.accept_loop(listener))?;
        // (from here on a drop ends what was started)
        let node = Node { hub, answerer: Mutex::new(Some(answerer)), accept: Mutex::new(Some(accept)) };
        for p in c.peers {
            let p = Partner::start(&node.hub, p, c.into.clone())?;
            lock(&node.hub.partners).push(p);
        }
        node.hub.tell_answerer();
        Ok(node)
    }

    fn partner(&self, pc: &str) -> Option<Arc<Partner>> {
        lock(&self.hub.partners).iter().find(|p| p.id == pc).cloned()
    }

    fn to(&self, pc: &str) -> Option<Arc<Partner>> {
        let p = self.partner(pc);
        if p.is_none() {
            self.hub.host.notice(Notice::NoPeer);
        }
        p
    }

    /// Send a text or a picture to the PC with the id `pc`.
    pub fn send_clip(&self, pc: &str, clip: Clip) {
        if let Some(p) = self.to(pc) {
            p.send_clip(clip);
        }
    }

    pub fn send_files(&self, pc: &str, paths: Vec<PathBuf>) {
        if let Some(p) = self.to(pc) {
            p.send_files(paths);
        }
    }

    /// Show a code for the other PC to type.
    pub fn show_code(&self) {
        if self.hub.full() {
            return;
        }
        let addresses = self.hub.ways().iter().map(|w| w.from).collect();
        let mut d = lock(&self.hub.desk);
        d.addresses = addresses;
        d.pairing = Pairing::Idle;
        d.code = crypto::new_code().map(|text| Code { text, until: Instant::now() + CODE_TIME, tries: CODE_TRIES });
        drop(d);
        self.hub.tell_answerer();
    }

    pub fn hide_code(&self) {
        let mut d = lock(&self.hub.desk);
        d.code = None;
        d.pairing = Pairing::Idle;
        drop(d);
        self.hub.tell_answerer();
    }

    /// Look for PCs that show a code.
    pub fn look(&self) {
        let h = self.hub.clone();
        if std::mem::replace(&mut lock(&h.desk).looking, true) {
            return;
        }
        let h2 = h.clone();
        let looking = spawn("look", move || {
            let found = find::ask_pairing(&h2.ways(), h2.port, &h2.me, Duration::from_secs(1));
            let mut d = lock(&h2.desk);
            d.found = found;
            d.looking = false;
        });
        if looking.is_err() {
            lock(&h.desk).looking = false;
        }
    }

    /// Pair with the PC at `addr`, which shows `code`.
    pub fn pair_with(&self, addr: SocketAddr, code: &str) {
        let h = self.hub.clone();
        if h.full() || std::mem::replace(&mut lock(&h.desk).pairing, Pairing::Busy) == Pairing::Busy {
            return;
        }
        let code = code.to_string();
        let h2 = h.clone();
        let pairing = spawn("pair", move || {
            let end = match TcpStream::connect_timeout(&addr, Duration::from_secs(4)) {
                Ok(s) => match h2.pair_dial(s, addr, &code) {
                    Ok(()) => Pairing::Idle,
                    Err(e) => Pairing::Failed(e),
                },
                Err(_) => Pairing::Unreachable,
            };
            lock(&h2.desk).pairing = end;
        });
        if pairing.is_err() {
            lock(&h.desk).pairing = Pairing::Idle;
        }
    }

    /// Forget a paired PC, and tell it if it is there.
    pub fn forget(&self, pc: &str) {
        self.hub.forget(pc, true);
    }

    /// End a transfer with that PC, in either direction.
    pub fn cancel(&self, pc: &str, id: &str) {
        if let Some(p) = self.partner(pc) {
            p.cancel(id);
        }
    }

    /// Go on with an interrupted transfer.
    pub fn resume(&self, pc: &str, id: &str) {
        if let Some(p) = self.partner(pc) {
            p.resume(id);
        }
    }

    pub fn set_full_speed(&self, on: bool) {
        self.hub.full_speed.store(on, Ordering::SeqCst);
        lock(&self.hub.partners).iter().for_each(|p| p.wake_up());
    }

    pub fn set_folder(&self, into: PathBuf) {
        let all = lock(&self.hub.partners);
        all.iter().for_each(|p| p.set_folder(into.clone()));
        *lock(&self.hub.into) = into;
    }

    /// Files are on their way, in either direction.
    pub fn busy(&self) -> bool {
        lock(&self.hub.partners).iter().any(|p| p.busy())
    }

    /// The paired PCs, if something about them changed since the last call.
    pub fn take_peer_change(&self) -> Option<Vec<Peer>> {
        self.hub.changed.swap(false, Ordering::SeqCst).then(|| self.hub.peers())
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut pcs: Vec<PcView> = lock(&self.hub.partners).iter().map(|p| p.view()).collect();
        super::tell_apart(pcs.iter_mut().map(|p| &mut p.name));
        let mut d = lock(&self.hub.desk);
        d.code.take_if(|c| c.until <= Instant::now());
        Snapshot {
            pcs,
            code: d.code.as_ref().map(|c| (c.text.clone(), c.until.saturating_duration_since(Instant::now()))),
            addresses: d.addresses.clone(),
            found: d.found.clone(),
            looking: d.looking,
            pairing: d.pairing.clone(),
        }
    }

    /// Ends the links and frees the port. Transfers can go on at the next start.
    pub fn stop(&self) {
        let h = &self.hub;
        if h.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        let all = std::mem::take(&mut *lock(&h.partners));
        all.iter().for_each(|p| p.shut());
        // wake `accept` up, unless another caller already has
        let at = if h.at.is_unspecified() { Ipv4Addr::LOCALHOST } else { h.at };
        if let Some(t) = lock(&self.accept).take() {
            let woken = (0..10).any(|_| t.is_finished() || TcpStream::connect_timeout(&(at, h.port).into(), Duration::from_millis(100)).is_ok());
            if woken {
                let _ = t.join();
            }
        }
        *lock(&self.answerer) = None;
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Deletes what is left of PCs that are no longer paired: Rigvane may have
/// ended before that was done.
fn tidy(state: &Path, into: &Path, peers: &[Peer]) {
    let known = |n: &std::ffi::OsStr| peers.iter().any(|p| n == p.id.as_str());
    let old: Vec<PathBuf> = std::fs::read_dir(state).into_iter().flatten().flatten().filter(|e| e.path().is_dir() && !known(&e.file_name())).map(|e| e.path()).collect();
    if old.is_empty() {
        return;
    }
    let into = into.to_path_buf();
    let _ = spawn("tidy", move || {
        for dir in old {
            Intake::new(&into, &dir).clean(true);
            let _ = std::fs::remove_dir_all(dir);
        }
    });
}

impl Hub {
    pub(super) fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub(super) fn ways(&self) -> Vec<Way> {
        if self.at.is_unspecified() {
            find::ways()
        } else {
            vec![Way { from: self.at, to: self.at }]
        }
    }

    pub(super) fn tag_of(&self, p: &Peer) -> PeerTag {
        PeerTag { secret: p.tag, ours: self.keys.public, theirs: p.key }
    }

    fn peers(&self) -> Vec<Peer> {
        lock(&self.partners).iter().filter_map(|p| p.peer()).collect()
    }

    fn full(&self) -> bool {
        lock(&self.partners).len() >= MOST_PCS
    }

    /// Tell `find::Answerer` whom to answer.
    fn tell_answerer(&self) {
        let mut a = lock(&self.answer);
        a.peers = self.peers().iter().map(|p| self.tag_of(p)).collect();
        a.pairing = lock(&self.desk).code.as_ref().map(|c| (self.name.clone(), c.until));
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
            let h = self.clone();
            let met = spawn("meet", move || {
                let _ = h.meet(s, from);
                h.strangers.fetch_sub(1, Ordering::SeqCst);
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
                let all = lock(&self.partners).clone();
                let keys: Vec<[u8; 32]> = all.iter().map(|p| p.key).collect();
                let (ch, n) = crypto::link_answer(s, &self.keys, &keys)?;
                all.get(n).map_or(Ok(()), |p| p.establish(ch, None))
            }
        }
    }

    // -------------------------------------------------------------- pairing

    fn pair_answer(self: &Arc<Self>, s: TcpStream, from: SocketAddr) -> Result<(), PairError> {
        // each try is taken before it is made: several may come at once
        let code = {
            let mut d = lock(&self.desk);
            match d.code.as_mut().filter(|c| c.tries > 0 && c.until > Instant::now()) {
                Some(c) => {
                    c.tries -= 1;
                    Some(c.text.clone())
                }
                None => None,
            }
        };
        let met = crypto::pair_answer(s, code.as_deref(), &self.keys);
        let mut d = lock(&self.desk);
        let same = d.code.as_ref().is_some_and(|c| Some(&c.text) == code.as_ref());
        let met = match met {
            Ok(x) if same => {
                // it works once
                d.code = None;
                Ok(x)
            }
            Ok(_) => Err(PairError::NoCode),
            Err(e) => {
                if let Some(c) = d.code.as_mut().filter(|_| same) {
                    // (nothing was guessed)
                    if e == PairError::Lost {
                        c.tries += 1;
                    } else if c.tries == 0 {
                        d.code = None;
                        d.pairing = Pairing::Failed(PairError::WrongCode);
                    }
                }
                Err(e)
            }
        };
        drop(d);
        self.tell_answerer();
        let (mut ch, key) = met?;
        let Msg::Meet { name, port, tag } = ch.rx.recv(crypto::PROOF)? else { return Err(PairError::Lost) };
        let peer = self.met(&name, key, crypto::unhex(&tag).ok_or(PairError::Lost)?, SocketAddr::new(from.ip(), port))?;
        ch.tx.send(&Msg::Meet { name: self.name.clone(), port: self.port, tag })?;
        self.paired(peer)
    }

    fn pair_dial(self: &Arc<Self>, s: TcpStream, addr: SocketAddr, code: &str) -> Result<(), PairError> {
        let (mut ch, key) = crypto::pair_dial(s, code, &self.keys)?;
        let secret = crypto::random::<32>().ok_or(PairError::Lost)?;
        ch.tx.send(&Msg::Meet { name: self.name.clone(), port: self.port, tag: crypto::hex(&secret) })?;
        let Msg::Meet { name, port, .. } = ch.rx.recv(crypto::PROOF)? else { return Err(PairError::Lost) };
        self.paired(self.met(&name, key, secret, SocketAddr::new(addr.ip(), port))?)
    }

    fn met(&self, name: &str, key: [u8; 32], tag: [u8; 32], addr: SocketAddr) -> Result<Peer, PairError> {
        // (this PC itself, by its own address)
        if key == self.keys.public {
            return Err(PairError::Lost);
        }
        let id = crypto::hex(&crypto::random::<8>().ok_or(PairError::Lost)?);
        Ok(Peer { id, name: find::clean_name(name).ok_or(PairError::Lost)?, key, tag, addr })
    }

    fn paired(self: &Arc<Self>, peer: Peer) -> Result<(), PairError> {
        let name = peer.name.clone();
        let mut all = lock(&self.partners);
        if self.stopped() {
            return Err(PairError::Lost);
        }
        match all.iter().find(|p| p.key == peer.key) {
            Some(p) => p.renew(peer),
            None => {
                let into = lock(&self.into).clone();
                all.push(Partner::start(self, peer, into)?);
            }
        }
        drop(all);
        self.changed.store(true, Ordering::SeqCst);
        let mut d = lock(&self.desk);
        d.code = None;
        d.found.clear();
        drop(d);
        self.tell_answerer();
        self.host.notice(Notice::Paired { peer: name });
        Ok(())
    }

    pub(super) fn forget(&self, pc: &str, tell: bool) {
        let mut all = lock(&self.partners);
        let Some(n) = all.iter().position(|p| p.id == pc) else { return };
        let p = all.remove(n);
        drop(all);
        self.changed.store(true, Ordering::SeqCst);
        p.retire(tell);
        self.tell_answerer();
    }
}

#[cfg(test)]
mod tests {
    use super::super::disk::Temp;
    use super::super::outgoing::{Job, SendError};
    use super::super::partner::{Stop, AT_ONCE};
    use super::super::wire::{ClipKind, VERSION};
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
        fn config(name: &str, dir: &std::path::Path, port: u16, keys: &Keys, peers: Vec<Peer>) -> Config {
            Config { name: name.into(), port, keys: keys.clone(), peers, into: dir.join("into"), state: dir.join("state"), full_speed: false, at: HERE, in_games: 2_000_000 }
        }

        fn new(t: &Temp, name: &str) -> Pc {
            let (dir, port, keys, host) = (t.0.join(name), free_port(), Keys::new().unwrap(), Arc::new(Fake::default()));
            let node = Node::start(Self::config(name, &dir, port, &keys, vec![]), host.clone()).unwrap();
            Pc { node, host, keys, port, dir }
        }

        /// Rigvane ends and starts again, with what it has on disk.
        fn restart(&mut self, name: &str) {
            let peers = self.node.hub.peers();
            self.node.stop();
            self.host = Arc::new(Fake::default());
            self.node = Node::start(Self::config(name, &self.dir, self.port, &self.keys, peers), self.host.clone()).unwrap();
        }

        /// The first paired PC.
        fn one(&self) -> Arc<Partner> {
            lock(&self.node.hub.partners)[0].clone()
        }

        fn pc(&self) -> PcView {
            self.node.snapshot().pcs.first().cloned().unwrap_or_default()
        }

        fn linked(&self) -> bool {
            self.pc().linked
        }

        fn send_clip(&self, c: Clip) {
            self.node.send_clip(&self.pc().id, c);
        }

        fn send_files(&self, v: Vec<PathBuf>) {
            self.node.send_files(&self.pc().id, v);
        }

        /// The id of the paired PC with that name.
        fn id(&self, name: &str) -> String {
            self.node.snapshot().pcs.into_iter().find(|p| p.name == name).unwrap().id
        }

        fn state(&self) -> PathBuf {
            self.dir.join("state").join(self.pc().id)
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
        linked(&[a, b], || a.linked() && b.linked());
    }

    #[track_caller]
    fn linked(pcs: &[&Pc], f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(25), "not linked: {:#?}", pcs.iter().map(|p| (p.port, p.node.snapshot(), lock(&p.host.notices).clone())).collect::<Vec<_>>());
            std::thread::sleep(Duration::from_millis(10));
        }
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
        assert_eq!((a.pc().name, b.pc().name), ("b".into(), "a".into()));
        assert!(a.node.take_peer_change().is_some_and(|p| p.len() == 1 && p[0].addr == b.addr() && p[0].key == b.keys.public));
        until("notices", || a.heard(|n| *n == Notice::Paired { peer: "b".into() }));
        a.send_clip(text("καλημέρα"));
        until("text", || lock(&b.host.clips)[..] == [text("καλημέρα")]);
        until("said so", || a.heard(|n| *n == Notice::ClipSent { peer: "b".into(), kind: ClipKind::Text }));
        assert!(b.heard(|n| *n == Notice::ClipIn { peer: "a".into(), kind: ClipKind::Text }));
        // the other way: a large picture, and nothing at all
        let pic = Clip { kind: ClipKind::Picture, bytes: vec![5; 3_000_000], private: true };
        b.send_clip(pic.clone());
        b.send_clip(text(""));
        until("picture", || lock(&a.host.clips)[..] == [pic.clone(), text("")]);
    }

    #[test]
    fn found_by_looking() {
        let t = Temp::new("node-look");
        let a = Pc::new(&t, "a");
        // (on one PC both need the same port to look; so ask for a's)
        assert_eq!(find::ask_pairing(&a.node.hub.ways(), a.port, &[1; 16], Duration::from_millis(300)), []);
        a.code();
        assert_eq!(find::ask_pairing(&a.node.hub.ways(), a.port, &[1; 16], Duration::from_millis(300)), [Found { name: "a".into(), addr: a.addr() }]);
        a.node.hide_code();
        assert_eq!(find::ask_pairing(&a.node.hub.ways(), a.port, &[1; 16], Duration::from_millis(300)), []);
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
        assert!(a.node.snapshot().pcs.is_empty() && b.node.snapshot().pcs.is_empty());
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
        assert_eq!((a.node.snapshot().pcs.len(), a.pc().name), (1, "b".into()));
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
        let number = b.one().st().links;
        let s = TcpStream::connect(b.addr()).unwrap();
        let silent = crypto::link_dial(s, &a.keys, &b.keys.public).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        a.send_clip(text("still here"));
        until("text", || lock(&b.host.clips).len() == 1);
        assert_eq!(b.one().st().links, number);
        drop(silent);
        // a proven one does
        let s = TcpStream::connect(b.addr()).unwrap();
        let mut real = crypto::link_dial(s, &a.keys, &b.keys.public).unwrap();
        real.tx.send(&Msg::Hello { version: VERSION, name: "a".into() }).unwrap();
        until("replaced", || b.one().st().links > number);
    }

    #[test]
    fn a_dropped_connection_goes_on_where_it_stopped() {
        let t = Temp::new("node-drop");
        let (a, b) = two(&t);
        let (p, bytes) = source(&t, "big.bin", 30 << 20);
        a.send_files(vec![p]);
        for part in [5 << 20, 15 << 20] {
            until("some of it", || b.pc().receiving.is_some_and(|r| r.done > part));
            a.one().cut();
            until("noticed", || !a.linked() || !b.linked() || a.one().st().links > 1);
        }
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(b.got("big.bin").unwrap() == bytes);
        until("on the clipboard", || lock(&b.host.files)[..] == [vec![b.dir.join("into").join("big.bin")]]);
        until("said so", || b.heard(|n| matches!(n, Notice::FilesIn { files: 1, clipboard: true, .. })));
        assert!(!a.node.busy() && a.pc().sending.is_none());
        assert_eq!(Job::saved(&a.state()).len(), 0);
    }

    #[test]
    fn a_restarted_receiver_goes_on() {
        let t = Temp::new("node-restart");
        let (a, mut b) = two(&t);
        b.host.full_screen.store(true, Ordering::SeqCst);
        let (p, bytes) = source(&t, "big.bin", 20 << 20);
        a.send_files(vec![p]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 3 << 20));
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
        a.send_files(vec![p]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 3 << 20));
        a.restart("a");
        until("linked", || a.linked() && b.linked());
        until("at rest", || b.pc().receiving.is_none() && !b.node.busy());
        let left = a.pc().interrupted;
        assert_eq!((left.len(), left[0].first.as_str(), &left[0].why), (1, "big.bin", &None));
        assert!(b.got("big.bin").is_none());
        a.node.resume(&a.pc().id, &left[0].id);
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(b.got("big.bin").unwrap() == bytes);
        assert!(a.pc().interrupted.is_empty());
    }

    #[test]
    fn text_overtakes_a_file() {
        let t = Temp::new("node-overtake");
        let (a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "big.bin", 30 << 20);
        a.send_files(vec![p]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 0) && a.one().st().slow_here);
        let start = Instant::now();
        a.send_clip(text("first"));
        b.send_clip(text("and back"));
        until("texts", || lock(&b.host.clips).len() == 1 && lock(&a.host.clips).len() == 1);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(b.got("big.bin").is_none());
        // cancelled over there
        let id = b.pc().receiving.unwrap().id;
        b.node.cancel(&b.pc().id, &id);
        until("cancelled", || a.heard(|n| matches!(n, Notice::Cancelled { .. })) && !a.node.busy() && !b.node.busy());
        until("part gone", || std::fs::read_dir(b.dir.join("into")).unwrap().count() == 0);
    }

    #[test]
    fn files_stay_off_a_clipboard_that_changed() {
        let t = Temp::new("node-clipboard");
        let (a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "some.bin", 5 << 20);
        a.send_files(vec![p]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 0));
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
        a.send_files(vec![p]);
        until("slow", || a.one().st().slow_there);
        let (start, from) = (Instant::now(), a.pc().sending.unwrap().done);
        assert!(b.host.awake.load(Ordering::SeqCst) || a.host.awake.load(Ordering::SeqCst));
        std::thread::sleep(Duration::from_secs(2));
        let sent = a.pc().sending.unwrap().done - from;
        let most = (start.elapsed().as_secs_f64() + 0.3) * 2_000_000.0;
        assert!(sent > 1_500_000 && (sent as f64) < most, "{sent} of {most}: {:?} {:?}", a.pc(), b.pc());
        // full speed was chosen
        b.node.set_full_speed(true);
        until("sent", || a.heard(|n| matches!(n, Notice::FilesSent { .. })));
        assert!(start.elapsed() < Duration::from_secs(10));
        until("may sleep", || !b.host.awake.load(Ordering::SeqCst) && !a.host.awake.load(Ordering::SeqCst));
    }

    /// Two PCs together get no more than one would.
    #[test]
    fn a_game_slows_all_of_them_together() {
        let t = Temp::new("node-game-two");
        let (a, b, c) = three(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        for pc in ["b", "c"] {
            let (p, _) = source(&t, &format!("{pc}.bin"), 24_000_000);
            a.node.send_files(&a.id(pc), vec![p]);
        }
        let done = || a.node.snapshot().pcs.iter().map(|p| p.sending.as_ref().map(|x| x.done)).collect::<Option<Vec<u64>>>();
        until("slow", || lock(&a.node.hub.partners).iter().all(|p| p.st().slow_here) && done().is_some());
        let (start, from) = (Instant::now(), done().unwrap());
        std::thread::sleep(Duration::from_secs(3));
        let sent: Vec<u64> = done().unwrap().iter().zip(&from).map(|(x, y)| x - y).collect();
        let most = (start.elapsed().as_secs_f64() + 0.4) * 2_000_000.0;
        assert!(sent.iter().all(|x| *x > 1_000_000) && (sent.iter().sum::<u64>() as f64) < most, "{sent:?} of {most}");
        drop((b, c));
    }

    #[test]
    fn several_sends_wait_in_line() {
        let t = Temp::new("node-line");
        let (a, b) = two(&t);
        for i in 0..5 {
            let (p, _) = source(&t, &format!("{i}.bin"), 300_000 + i);
            a.send_files(vec![p]);
        }
        let (p, _) = source(&t, "back.bin", 400_000);
        b.send_files(vec![p]);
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
        a.send_files(vec![d]);
        until("stopped", || a.heard(|n| matches!(n, Notice::Stopped { why: Stop::Here(SendError::Read { name, .. }), .. } if name == "2.txt")));
        until("at rest", || !b.node.busy() && !a.node.busy());
        let (p, _) = source(&t, "other.bin", 1000);
        a.send_files(vec![p]);
        until("other", || b.got("other.bin").is_some());
        drop(held);
        a.node.resume(&a.pc().id, &a.pc().interrupted[0].id);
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
        a.send_clip(text("x"));
        a.send_files(vec![p]);
        until("said so", || lock(&a.host.notices).iter().filter(|n| **n == Notice::NotFound { peer: "b".into() }).count() == 2);
        assert!(start.elapsed() > Duration::from_secs(3) && start.elapsed() < Duration::from_secs(8));
        assert!(!a.node.busy());
        assert_eq!(Job::saved(&a.state()).len(), 0);
        // without a paired PC it is said at once
        let c = Pc::new(&t, "c");
        c.send_clip(text("x"));
        assert!(c.heard(|n| *n == Notice::NoPeer));
    }

    #[test]
    fn a_text_finds_a_pc_that_just_came_back() {
        let t = Temp::new("node-back");
        let (a, mut b) = two(&t);
        b.restart("b");
        a.send_clip(text("x"));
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
        // (or it would be there before the break)
        a.node.hub.dawdle.store(true, Ordering::SeqCst);
        a.send_clip(pic.clone());
        std::thread::sleep(Duration::from_millis(60));
        assert!(lock(&b.host.clips).is_empty());
        a.one().cut();
        a.node.hub.dawdle.store(false, Ordering::SeqCst);
        // (twice, when only the answer was lost)
        until("picture", || lock(&b.host.clips).last() == Some(&pic));
        until("said so", || a.heard(|n| matches!(n, Notice::ClipSent { .. })));
        assert!(!a.heard(|n| matches!(n, Notice::NotFound { .. })));
    }

    /// The answer may be here before the writer has gone on.
    #[test]
    fn a_fast_answer_is_not_missed() {
        let t = Temp::new("node-answer");
        let (a, b) = two(&t);
        let sent = || lock(&a.host.notices).iter().filter(|n| matches!(n, Notice::ClipSent { .. })).count();
        a.node.hub.dawdle.store(true, Ordering::SeqCst);
        // (an empty one goes in one message)
        for (i, s) in ["x", "", "y"].iter().enumerate() {
            a.send_clip(text(s));
            let start = Instant::now();
            while sent() <= i {
                assert!(start.elapsed() < Duration::from_secs(5), "no answer to {s:?}; {} arrived", lock(&b.host.clips).len());
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // nor is one sent again after a break
        a.one().cut();
        until("a new link", || a.one().st().links > 1 && a.linked());
        a.send_clip(text("z"));
        until("the last", || sent() == 4);
        assert_eq!(lock(&b.host.clips)[..], [text("x"), text(""), text("y"), text("z")]);
    }

    /// As when both PCs call at once after a break, and one of the two links is dropped.
    #[test]
    fn a_picture_survives_two_breaks() {
        let t = Temp::new("node-picture-2");
        let (a, b) = two(&t);
        let pic = Clip { kind: ClipKind::Picture, bytes: vec![5; 40_000_000], private: false };
        a.node.hub.dawdle.store(true, Ordering::SeqCst);
        a.send_clip(pic.clone());
        for _ in 0..2 {
            let links = a.one().st().links;
            std::thread::sleep(Duration::from_millis(60));
            assert!(lock(&b.host.clips).is_empty());
            a.one().cut();
            until("a new link", || a.one().st().links > links);
        }
        a.node.hub.dawdle.store(false, Ordering::SeqCst);
        // (twice, when only the answer was lost)
        until("picture", || lock(&b.host.clips).last() == Some(&pic));
        assert!(!a.heard(|n| matches!(n, Notice::NotFound { .. })));
    }

    #[test]
    fn found_again_at_another_address() {
        let t = Temp::new("node-moved");
        let (a, mut b) = two(&t);
        a.node.take_peer_change();
        let mut peer = b.one().st().peer.clone().unwrap();
        b.node.stop();
        until("noticed", || !a.linked());
        // a remembers an address where nobody is; b cannot call by itself
        let other = Ipv4Addr::new(127, 0, 0, 9);
        a.one().st().peer.as_mut().unwrap().addr = (other, b.port).into();
        peer.addr = (other, a.port).into();
        b.node = Node::start(Pc::config("b", &b.dir, b.port, &b.keys, vec![peer]), b.host.clone()).unwrap();
        a.send_clip(text("x"));
        until("linked", || a.linked() && b.linked());
    }

    #[test]
    fn forget_ends_it_on_both_sides() {
        let t = Temp::new("node-forget");
        let (a, b) = two(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "big.bin", 20 << 20);
        a.send_files(vec![p]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 0));
        a.node.take_peer_change();
        b.node.take_peer_change();
        a.node.forget(&a.pc().id);
        assert_eq!((a.node.take_peer_change(), a.node.busy()), (Some(vec![]), false));
        until("heard", || b.heard(|n| *n == Notice::Forgotten { peer: "a".into() }));
        assert_eq!(b.node.take_peer_change(), Some(vec![]));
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
        until("let in", || a.node.hub.strangers.load(Ordering::SeqCst) == STRANGERS);
        // one more is turned away at once
        let mut one = TcpStream::connect(a.addr()).unwrap();
        one.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert!(matches!(one.read(&mut [0]), Ok(0) | Err(_)));
        // something that is not Rigvane
        let _ = quiet[0].write_all(b"GET / HTTP/1.1\r\n\r\n");
        // the link does not care
        b.send_clip(text("x"));
        until("text", || lock(&a.host.clips).len() == 1);
        until("all dropped", || a.node.hub.strangers.load(Ordering::SeqCst) == 0);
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

    /// The other PC may call in the moment when this one ends: then nobody has
    /// to be woken.
    #[test]
    fn a_caller_does_not_hold_up_the_end() {
        let t = Temp::new("node-end");
        let a = Pc::new(&t, "a");
        a.node.hub.stop.store(true, Ordering::SeqCst);
        drop(TcpStream::connect(a.addr()).unwrap());
        until("ended", || lock(&a.node.accept).as_ref().unwrap().is_finished());
        a.node.hub.stop.store(false, Ordering::SeqCst);
        let start = Instant::now();
        a.node.stop();
        assert!(start.elapsed() < Duration::from_millis(700), "{:?}", start.elapsed());
        assert!(TcpListener::bind((HERE, a.port)).is_ok());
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
        a.send_files(vec![p]);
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
        let (mut pa, mut pb) = (a.one().st().peer.clone().unwrap(), b.one().st().peer.clone().unwrap());
        a.node.stop();
        b.node.stop();
        // two addresses, as two PCs have: the port can be the same
        let (there, port) = (Ipv4Addr::new(127, 0, 0, 2), free_port());
        (pa.addr, pb.addr) = ((there, a.port).into(), (HERE, b.port).into());
        let a2 = Node::start(Pc::config("a", &a.dir, port, &a.keys, vec![pa]), a.host.clone()).unwrap();
        let b2 = Node::start(Config { at: there, ..Pc::config("b", &b.dir, port, &b.keys, vec![pb]) }, b.host.clone()).unwrap();
        until("linked again", || a2.snapshot().pcs[0].linked && b2.snapshot().pcs[0].linked);
        a2.stop();
        b2.stop();
    }

    #[test]
    fn forget_while_receiving_tells_the_other() {
        for i in 0..12 {
            let t = Temp::new(&format!("node-forget{i}"));
            let (a, b) = two(&t);
            let (p, _) = source(&t, "big.bin", 60 << 20);
            a.send_files(vec![p]);
            until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 0));
            b.node.forget(&b.pc().id);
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
        a.send_files(vec![big, small.clone()]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 0));
        std::fs::remove_file(small).unwrap();
        until("said so", || a.heard(|n| matches!(n, Notice::FilesSent { left: Some((first, 0)), .. } if first == "small.txt")));
        assert!(b.got("big.bin").is_some() && b.got("small.txt").is_none());
    }

    /// `a` with two paired PCs.
    fn three(t: &Temp) -> (Pc, Pc, Pc) {
        let (a, b, c) = (Pc::new(t, "a"), Pc::new(t, "b"), Pc::new(t, "c"));
        pair(&a, &b);
        // (the one that has a PC already types this time)
        let code = c.code();
        a.node.pair_with(c.addr(), &code);
        linked(&[&a, &b, &c], || b.linked() && c.linked() && a.node.snapshot().pcs.iter().filter(|p| p.linked).count() == 2);
        (a, b, c)
    }

    #[test]
    fn each_pc_gets_what_is_sent_to_it() {
        let t = Temp::new("node-three");
        let (mut a, b, c) = three(&t);
        assert_eq!(a.node.take_peer_change().map(|p| p.len()), Some(2));
        for _ in 0..2 {
            lock(&b.host.clips).clear();
            lock(&c.host.clips).clear();
            let (p, bytes) = source(&t, "for b.bin", 3_000_000);
            let (q, _) = source(&t, "for c.bin", 2_000_000);
            a.node.send_files(&a.id("b"), vec![p]);
            a.node.send_files(&a.id("c"), vec![q]);
            a.node.send_clip(&a.id("b"), text("b"));
            a.node.send_clip(&a.id("c"), text("c"));
            until("texts", || lock(&b.host.clips)[..] == [text("b")] && lock(&c.host.clips)[..] == [text("c")]);
            until("files", || a.node.hub.peers().len() == 2 && !a.node.busy() && b.got("for b.bin").is_some() && c.got("for c.bin").is_some());
            assert!(b.got("for b.bin") == Some(bytes) && b.got("for c.bin").is_none() && c.got("for b.bin").is_none());
            let _ = std::fs::remove_file(b.dir.join("into/for b.bin"));
            let _ = std::fs::remove_file(c.dir.join("into/for c.bin"));
            // and the same after a restart
            a.restart("a");
            until("linked again", || a.node.snapshot().pcs.iter().all(|p| p.linked) && b.linked() && c.linked());
        }
        // one that does not exist
        a.node.send_clip("0", text("x"));
        assert!(a.heard(|n| *n == Notice::NoPeer));
    }

    #[test]
    fn the_same_name_from_two_pcs() {
        let t = Temp::new("node-same");
        let (a, b, c) = three(&t);
        for d in ["b", "c"] {
            for i in 0..60 {
                std::fs::create_dir_all(t.0.join(d).join("photos")).unwrap();
                std::fs::write(t.0.join(d).join(format!("photos/{i}.jpg")), format!("{d} {i}")).unwrap();
            }
        }
        let files = |d: &str| (0..60).map(|i| t.0.join(d).join(format!("photos/{i}.jpg"))).collect::<Vec<_>>();
        b.send_files(files("b"));
        c.send_files(files("c"));
        until("sent", || [&b, &c].iter().all(|p| p.heard(|n| matches!(n, Notice::FilesSent { left: None, .. }))));
        for i in 0..60 {
            let mut got = [a.got(&format!("{i}.jpg")).unwrap(), a.got(&format!("{i} (2).jpg")).unwrap()];
            got.sort();
            assert_eq!(got, [format!("b {i}").into_bytes(), format!("c {i}").into_bytes()]);
        }
        assert_eq!(std::fs::read_dir(a.dir.join("into")).unwrap().count(), 120);
        assert!(!b.heard(|n| matches!(n, Notice::Stopped { .. })) && !c.heard(|n| matches!(n, Notice::Stopped { .. })));
    }

    #[test]
    fn forgetting_one_leaves_the_other_alone() {
        let t = Temp::new("node-forget-one");
        let (a, b, c) = three(&t);
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, bytes) = source(&t, "big.bin", 8 << 20);
        a.node.send_files(&a.id("b"), vec![p.clone()]);
        a.node.send_files(&a.id("c"), vec![p]);
        until("some of it", || [&b, &c].iter().all(|x| x.pc().receiving.is_some_and(|r| r.done > 0)));
        a.node.forget(&a.id("b"));
        until("b heard", || b.heard(|n| *n == Notice::Forgotten { peer: "a".into() }));
        assert_eq!(a.node.take_peer_change().map(|p| p.into_iter().map(|p| p.name).collect::<Vec<_>>()), Some(vec!["c".into()]));
        until("sent to c", || a.heard(|n| matches!(n, Notice::FilesSent { peer, .. } if peer == "c")));
        assert!(c.got("big.bin") == Some(bytes) && b.got("big.bin").is_none());
        // what was kept for b is gone, on both
        until("cleaned", || std::fs::read_dir(a.dir.join("state")).unwrap().count() == 1 && std::fs::read_dir(b.dir.join("into")).unwrap().count() == 0);
        // b cannot come back by itself
        assert!(b.node.snapshot().pcs.is_empty());
        assert_eq!(a.node.snapshot().pcs.len(), 1);
    }

    /// One side forgot the other while that was off.
    #[test]
    fn pairing_again_renews_it() {
        let t = Temp::new("node-renew");
        let (mut a, b) = two(&t);
        let id = a.pc().id;
        a.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "big.bin", 20 << 20);
        a.send_files(vec![p.clone()]);
        until("some of it", || b.pc().receiving.is_some_and(|r| r.done > 0));
        a.restart("a");
        until("linked", || a.linked() && b.linked());
        pair(&a, &b);
        assert_eq!((a.node.snapshot().pcs.len(), b.node.snapshot().pcs.len(), a.pc().id), (1, 1, id));
        let left = a.pc().interrupted;
        assert_eq!(left.len(), 1);
        a.node.resume(&a.pc().id, &left[0].id);
        until("sent", || b.got("big.bin").is_some());
        // with b's memory gone
        let peers = b.node.hub.peers();
        b.node.hub.forget(&peers[0].id, false);
        until("apart", || !a.linked());
        pair(&b, &a);
        assert_eq!((a.node.snapshot().pcs.len(), b.node.snapshot().pcs.len()), (1, 1));
        a.send_clip(text("x"));
        until("text", || !lock(&b.host.clips).is_empty());
    }

    #[test]
    fn a_pc_does_not_pair_with_itself() {
        let t = Temp::new("node-self");
        let a = Pc::new(&t, "a");
        let code = a.code();
        a.node.pair_with(a.addr(), &code);
        until("refused", || matches!(a.node.snapshot().pairing, Pairing::Failed(_)));
        assert!(a.node.snapshot().pcs.is_empty());
    }

    #[test]
    fn what_is_left_of_a_forgotten_pc_is_deleted_at_the_start() {
        let t = Temp::new("node-tidy");
        let (mut a, b) = two(&t);
        b.host.full_screen.store(true, Ordering::SeqCst);
        let (p, _) = source(&t, "big.bin", 20 << 20);
        b.send_files(vec![p]);
        until("some of it", || a.pc().receiving.is_some_and(|r| r.done > 0));
        a.node.stop();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!((std::fs::read_dir(a.dir.join("into")).unwrap().count(), std::fs::read_dir(a.dir.join("state")).unwrap().count()), (1, 1));
        a.node = Node::start(Pc::config("a", &a.dir, a.port, &a.keys, vec![]), a.host.clone()).unwrap();
        until("clean", || std::fs::read_dir(a.dir.join("into")).unwrap().count() == 0 && std::fs::read_dir(a.dir.join("state")).unwrap().count() == 0);
    }
}
