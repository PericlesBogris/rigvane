//! Finding the other PC on the network. The PC that looks asks everyone by UDP
//! broadcast, and the other one answers to it alone: Windows Firewall lets such
//! an answer in, so only the PC that answers must be reachable.
//!
//! Two questions: "who shows a code?", answered with the PC's name while a code
//! is shown, and "is my paired PC here?", which says nothing to anyone else.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::crypto;
use super::wire::VERSION;

const MAGIC: &[u8; 4] = b"RGVF";
const WHO_PAIRS: u8 = 0;
const I_PAIR: u8 = 1;
const WHERE_ARE_YOU: u8 = 2;
const HERE: u8 = 3;

/// Longest PC name that is sent or shown, in characters.
const LONGEST_NAME: usize = 64;

/// What this PC answers to.
#[derive(Clone, Default)]
pub struct AnswerState {
    /// Random, new at every start: a PC does not answer itself.
    pub me: [u8; 16],
    /// This PC's name while it shows a code, and until when.
    pub pairing: Option<(String, Instant)>,
    pub peers: Vec<PeerTag>,
    pub tcp_port: u16,
}

/// What the paired PCs recognise each other by.
#[derive(Clone)]
pub struct PeerTag {
    pub secret: [u8; 32],
    pub ours: [u8; 32],
    pub theirs: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub addr: SocketAddr,
}

// ------------------------------------------------------------------ packets

fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let pad = |with: u8| {
        let mut b = [with; 64];
        b.iter_mut().zip(key).for_each(|(b, k)| *b ^= k);
        b
    };
    let mut inner = Sha256::new_with_prefix(pad(0x36));
    parts.iter().for_each(|p| inner.update(p));
    let mut outer = Sha256::new_with_prefix(pad(0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Compares in the same time whatever the difference.
fn same(a: &[u8; 32], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn packet(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut b = [&MAGIC[..], &[VERSION, kind]].concat();
    parts.iter().for_each(|p| b.extend_from_slice(p));
    b
}

fn open(b: &[u8]) -> Option<(u8, &[u8])> {
    match b.strip_prefix(MAGIC)? {
        [VERSION, kind, rest @ ..] => Some((*kind, rest)),
        _ => None,
    }
}

fn ask_pairing_packet(me: &[u8; 16]) -> Vec<u8> {
    packet(WHO_PAIRS, &[me])
}

fn ask_peer_packet(t: &PeerTag, nonce: &[u8; 16]) -> Vec<u8> {
    packet(WHERE_ARE_YOU, &[nonce, &hmac(&t.secret, &[b"ask", nonce, &t.ours])])
}

/// The answer to a question, if it is one for this PC.
fn answer(question: &[u8], s: &AnswerState) -> Option<Vec<u8>> {
    let port = s.tcp_port.to_be_bytes();
    let (kind, rest) = open(question)?;
    let (nonce, tag) = rest.split_at_checked(16)?;
    match kind {
        WHO_PAIRS if tag.is_empty() && nonce != s.me => {
            let (name, _) = s.pairing.as_ref().filter(|p| p.1 > Instant::now())?;
            Some(packet(I_PAIR, &[nonce, &port, name.as_bytes()]))
        }
        WHERE_ARE_YOU => {
            let t = s.peers.iter().find(|t| same(&hmac(&t.secret, &[b"ask", nonce, &t.theirs]), tag))?;
            Some(packet(HERE, &[nonce, &port, &hmac(&t.secret, &[b"here", nonce, &port, &t.ours])]))
        }
        _ => None,
    }
}

fn read_pairing_answer(b: &[u8], me: &[u8; 16]) -> Option<(String, u16)> {
    let (I_PAIR, rest) = open(b)? else { return None };
    let [hi, lo, name @ ..] = rest.strip_prefix(me)? else { return None };
    Some((clean_name(std::str::from_utf8(name).ok()?)?, u16::from_be_bytes([*hi, *lo])))
}

fn read_peer_answer(b: &[u8], t: &PeerTag, nonce: &[u8; 16]) -> Option<u16> {
    let (HERE, rest) = open(b)? else { return None };
    let (port, tag) = rest.strip_prefix(nonce)?.split_at_checked(2)?;
    let port: [u8; 2] = port.try_into().ok()?;
    same(&hmac(&t.secret, &[b"here", nonce, &port, &t.theirs]), tag).then(|| u16::from_be_bytes(port))
}

/// A PC name fit to be shown: one short line, or none.
pub fn clean_name(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !c.is_control()).take(LONGEST_NAME).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

// ------------------------------------------------------------------ network

/// Where to ask: from this address of this PC, to that one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Way {
    pub from: Ipv4Addr,
    pub to: Ipv4Addr,
}

fn broadcast(ip: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    let hosts = u32::MAX.checked_shr(prefix.into()).filter(|_| (1..=30).contains(&prefix))?;
    Some((u32::from(ip) | hosts).into())
}

/// The IPv4 addresses of this PC in its networks.
pub fn ways() -> Vec<Way> {
    let Ok(nets) = sysinfo::Networks::new_with_refreshed_list() else { return Vec::new() };
    let mut v: Vec<Way> = Vec::new();
    for n in nets.values().flat_map(|d| d.ip_networks()) {
        let std::net::IpAddr::V4(ip) = n.addr else { continue };
        if ip.is_loopback() || ip.is_unspecified() {
            continue;
        }
        if let Some(to) = broadcast(ip, n.prefix) {
            let w = Way { from: ip, to };
            if !v.contains(&w) {
                v.push(w);
            }
        }
    }
    // (a network without a router comes last)
    v.sort_by_key(|w| w.from.is_link_local());
    v
}

/// Ask on every way, and hand each answer to `take` until it is content.
fn ask(ways: &[Way], port: u16, question: &[u8], wait: Duration, mut take: impl FnMut(&[u8], SocketAddr) -> bool) {
    let socks: Vec<(UdpSocket, SocketAddrV4)> = ways
        .iter()
        .filter_map(|w| {
            let s = UdpSocket::bind((w.from, 0)).ok()?;
            s.set_broadcast(true).ok()?;
            s.set_nonblocking(true).ok()?;
            Some((s, SocketAddrV4::new(w.to, port)))
        })
        .collect();
    let started = Instant::now();
    let mut asked = 0;
    let mut buf = [0; 512];
    while started.elapsed() < wait && !socks.is_empty() {
        // twice, as a broadcast over Wi-Fi may get lost
        if asked == 0 || (asked == 1 && started.elapsed() > wait / 3) {
            asked += 1;
            for (s, to) in &socks {
                let _ = s.send_to(question, to);
            }
        }
        for (s, _) in &socks {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                if take(buf.get(..n).unwrap_or_default(), from) {
                    return;
                }
                if started.elapsed() >= wait {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// The PCs that show a code now.
pub fn ask_pairing(ways: &[Way], port: u16, me: &[u8; 16], wait: Duration) -> Vec<Found> {
    let mut v: Vec<Found> = Vec::new();
    ask(ways, port, &ask_pairing_packet(me), wait, |b, from| {
        if let Some((name, port)) = read_pairing_answer(b, me) {
            let f = Found { name, addr: SocketAddr::new(from.ip(), port) };
            if !v.contains(&f) {
                v.push(f);
            }
        }
        v.len() >= 20
    });
    v
}

/// Where the paired PC is now.
pub fn ask_peer(ways: &[Way], port: u16, t: &PeerTag, wait: Duration) -> Option<SocketAddr> {
    let nonce = crypto::random::<16>()?;
    let mut at = None;
    ask(ways, port, &ask_peer_packet(t, &nonce), wait, |b, from| {
        at = read_peer_answer(b, t, &nonce).map(|port| SocketAddr::new(from.ip(), port));
        at.is_some()
    });
    at
}

/// Answers the questions of others, until dropped.
pub struct Answerer {
    at: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Answerer {
    pub fn start(at: Ipv4Addr, port: u16, state: Arc<Mutex<AnswerState>>) -> io::Result<Answerer> {
        let sock = UdpSocket::bind((at, port))?;
        sock.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut at = sock.local_addr()?;
        if at.ip().is_unspecified() {
            at.set_ip(Ipv4Addr::LOCALHOST.into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new().name("share-answer".into()).spawn(move || {
            let mut buf = [0; 512];
            while !stopped.load(Ordering::Relaxed) {
                match sock.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        let a = state.lock().ok().and_then(|s| answer(buf.get(..n)?, &s));
                        if let Some(a) = a {
                            let _ = sock.send_to(&a, from);
                        }
                    }
                    Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {}
                    // an earlier answer could not be delivered, or a packet was too long
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        })?;
        Ok(Answerer { at, stop, thread: Some(thread) })
    }
}

impl Drop for Answerer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // wake it up
        let _ = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|s| s.send_to(&[0], self.at));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [u8; 32] = [1; 32];
    const B: [u8; 32] = [2; 32];
    const NONCE: [u8; 16] = [9; 16];

    fn tags() -> (PeerTag, PeerTag) {
        (PeerTag { secret: [7; 32], ours: A, theirs: B }, PeerTag { secret: [7; 32], ours: B, theirs: A })
    }

    #[test]
    fn only_a_pc_showing_a_code_answers() {
        let mut s = AnswerState { me: [1; 16], tcp_port: 47820, ..Default::default() };
        let q = ask_pairing_packet(&NONCE);
        assert_eq!(answer(&q, &s), None);
        let soon = Instant::now() + Duration::from_secs(60);
        s.pairing = Some(("ΓΡΑΦΕΙΟ".into(), soon));
        let a = answer(&q, &s).unwrap();
        assert_eq!(read_pairing_answer(&a, &NONCE), Some(("ΓΡΑΦΕΙΟ".into(), 47820)));
        // an answer to someone else's question
        assert_eq!(read_pairing_answer(&a, &[3; 16]), None);
        // its own question
        assert_eq!(answer(&ask_pairing_packet(&s.me), &s), None);
        // the code is no longer shown
        s.pairing = Some(("ΓΡΑΦΕΙΟ".into(), Instant::now()));
        assert_eq!(answer(&q, &s), None);
    }

    #[test]
    fn a_paired_pc_answers_only_its_own_tag() {
        let (a, b) = tags();
        // (b has another PC too)
        let other = PeerTag { secret: [8; 32], ours: B, theirs: [3; 32] };
        let at_b = AnswerState { peers: vec![other.clone(), b], tcp_port: 5, ..Default::default() };
        let q = ask_peer_packet(&a, &NONCE);
        let got = answer(&q, &at_b).unwrap();
        assert_eq!(read_peer_answer(&got, &a, &NONCE), Some(5));
        // a PC paired with another, one that is not paired, and the asker itself
        assert_eq!(answer(&q, &AnswerState { peers: vec![other], ..Default::default() }), None);
        assert_eq!(answer(&q, &AnswerState::default()), None);
        assert_eq!(answer(&q, &AnswerState { peers: vec![a], ..Default::default() }), None);
    }

    #[test]
    fn a_wrong_answer_tag_is_ignored() {
        let (a, b) = tags();
        let at_b = AnswerState { peers: vec![b], tcp_port: 5, ..Default::default() };
        let good = answer(&ask_peer_packet(&a, &NONCE), &at_b).unwrap();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 1;
            assert_eq!(read_peer_answer(&bad, &a, &NONCE), None, "byte {i}");
            assert_eq!(read_peer_answer(&good[..i], &a, &NONCE), None, "cut at {i}");
        }
        assert_eq!(read_peer_answer(&good, &a, &[1; 16]), None);
    }

    #[test]
    fn hmac_as_in_the_standard() {
        // RFC 4231, case 2 ("Jefe"; a shorter key is filled up with zeros)
        let mut key = [0; 32];
        key[..4].copy_from_slice(b"Jefe");
        assert_eq!(crypto::hex(&hmac(&key, &[b"what do ya want ", b"for nothing?"])), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn garbage_gets_no_answer() {
        let s = AnswerState { pairing: Some(("x".into(), Instant::now() + Duration::from_secs(60))), peers: vec![tags().0], ..Default::default() };
        let q = ask_pairing_packet(&NONCE);
        for i in 0..q.len() {
            assert_eq!(answer(&q[..i], &s), None);
        }
        assert_eq!(answer(&[0xff; 512], &s), None);
        assert_eq!(answer(&packet(9, &[&NONCE]), &s), None);
    }

    #[test]
    fn broadcast_of_a_network() {
        let b = |ip: &str, p| broadcast(ip.parse().unwrap(), p).map(|b| b.to_string());
        assert_eq!(b("192.168.1.23", 24).as_deref(), Some("192.168.1.255"));
        assert_eq!(b("10.1.2.3", 8).as_deref(), Some("10.255.255.255"));
        assert_eq!(b("172.16.5.1", 20).as_deref(), Some("172.16.15.255"));
        for p in [0, 31, 32, 33, 255] {
            assert_eq!(b("10.0.0.1", p), None);
        }
    }

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(clean_name(" DESKTOP\n\u{7}1 ").as_deref(), Some("DESKTOP1"));
        assert_eq!(clean_name(" \n"), None);
        assert_eq!(clean_name(&"a".repeat(500)).unwrap().len(), LONGEST_NAME);
    }

    #[test]
    fn found_over_the_network() {
        let local = Ipv4Addr::LOCALHOST;
        let ways = [Way { from: local, to: local }];
        let port = UdpSocket::bind((local, 0)).unwrap().local_addr().unwrap().port();
        let (a, b) = tags();
        let state = Arc::new(Mutex::new(AnswerState { me: [1; 16], pairing: Some(("B".into(), Instant::now() + Duration::from_secs(60))), peers: vec![b], tcp_port: 77 }));
        let answerer = Answerer::start(local, port, state).unwrap();
        let at = SocketAddr::from((local, 77));
        let wait = Duration::from_millis(400);
        assert_eq!(ask_pairing(&ways, port, &NONCE, wait), [Found { name: "B".into(), addr: at }]);
        assert_eq!(ask_peer(&ways, port, &a, wait), Some(at));
        drop(answerer);
        assert_eq!(ask_peer(&ways, port, &a, wait), None);
    }
}
