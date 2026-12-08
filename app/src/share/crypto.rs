//! The encrypted connection between the two PCs, with the Noise protocol.
//!
//! Pairing: one PC shows a code, the other types it. The code, stretched with
//! random bytes of both PCs, is the shared key of an `XXpsk0` handshake in
//! which they learn each other's permanent key. Afterwards every connection is
//! a `KK` handshake with those two keys.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::wire::{self, Msg};

const PAIR: &str = "Noise_XXpsk0_25519_ChaChaPoly_SHA256";
const LINK: &str = "Noise_KK_25519_ChaChaPoly_SHA256";
const ROUNDS: u64 = 600_000;

/// How long a stranger has to prove itself.
pub const PROOF: Duration = Duration::from_secs(5);
/// The same when the other PC first has to make the key from the code, which can
/// take seconds on a slow or busy one.
const PROOF_WITH_CODE: Duration = Duration::from_secs(15);
/// How long the other PC may say nothing before the connection counts as lost.
pub const SILENCE: Duration = Duration::from_secs(30);

/// How long a message may take to go out. Longer than `SILENCE`, as the other
/// PC's disk may be busy while the PC is well.
const STUCK: Duration = Duration::from_secs(120);

const MAGIC: [u8; 4] = *b"RGVN";
/// Sent first by the PC that connects: what it is, and what for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Pair,
    Link,
}

fn opening(mode: Mode) -> [u8; 6] {
    let [a, b, c, d] = MAGIC;
    [a, b, c, d, wire::VERSION, mode as u8]
}

// ------------------------------------------------------------------ keys and code

#[derive(Clone, PartialEq, Eq)]
pub struct Keys {
    pub private: [u8; 32],
    pub public: [u8; 32],
}

impl Keys {
    pub fn new() -> Option<Keys> {
        let k = snow::Builder::new(LINK.parse().ok()?).generate_keypair().ok()?;
        Some(Keys { private: k.private.try_into().ok()?, public: k.public.try_into().ok()? })
    }

    /// Private and public key, one after the other.
    pub fn to_hex(&self) -> String {
        hex(&self.private) + &hex(&self.public)
    }

    pub fn from_hex(s: &str) -> Option<Keys> {
        Some(Keys { private: unhex(s.get(..64)?)?, public: unhex(s.get(64..)?)? })
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Without 0, O, 1 and I, which look alike.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// A new code, as it is shown: `K7QM-4TXD`.
pub fn new_code() -> Option<String> {
    let mut s: String = random::<8>()?.iter().map(|b| LETTERS[(b & 31) as usize] as char).collect();
    s.insert(4, '-');
    Some(s)
}

/// The eight characters of a typed code, or none if it cannot be one.
pub fn clean_code(typed: &str) -> Option<String> {
    let s: String = typed.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect();
    (s.len() == 8 && s.bytes().all(|b| LETTERS.contains(&b))).then_some(s)
}

#[cfg(windows)]
pub fn random<const N: usize>() -> Option<[u8; N]> {
    use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut b = [0u8; N];
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), N as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    (status >= 0).then_some(b)
}

#[cfg(not(windows))]
pub fn random<const N: usize>() -> Option<[u8; N]> {
    None
}

/// The code as a key. Every guess costs `ROUNDS`, and the salt is new each time.
#[cfg(windows)]
fn stretch(code: &str, salt: &[u8]) -> Option<[u8; 32]> {
    use windows_sys::Win32::Security::Cryptography::{BCryptDeriveKeyPBKDF2, BCRYPT_HMAC_SHA256_ALG_HANDLE};
    let mut key = [0u8; 32];
    let status = unsafe { BCryptDeriveKeyPBKDF2(BCRYPT_HMAC_SHA256_ALG_HANDLE, code.as_ptr(), code.len() as u32, salt.as_ptr(), salt.len() as u32, ROUNDS, key.as_mut_ptr(), 32, 0) };
    (status >= 0).then_some(key)
}

#[cfg(not(windows))]
fn stretch(_code: &str, _salt: &[u8]) -> Option<[u8; 32]> {
    None
}

// ------------------------------------------------------------------ handshakes

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairError {
    WrongCode,
    /// The other PC shows no code (any more).
    NoCode,
    /// The other PC runs a Rigvane this one cannot talk to.
    Version,
    Lost,
}

impl From<io::Error> for PairError {
    fn from(_: io::Error) -> Self {
        PairError::Lost
    }
}

impl From<snow::Error> for PairError {
    fn from(_: snow::Error) -> Self {
        PairError::Lost
    }
}

fn bad(what: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

const OK: u8 = 0;
const WRONG_CODE: u8 = 1;
const NO_CODE: u8 = 2;
const OTHER_VERSION: u8 = 3;

/// Reads that must all be done by one moment, however slowly the bytes come.
struct By<'a>(&'a TcpStream, Instant);

impl By<'_> {
    fn bytes(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < buf.len() {
            let left = self.1.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.0.set_read_timeout(Some(left))?;
            match self.0.read(&mut buf[done..]) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        self.bytes(&mut b)?;
        Ok(b)
    }

    /// A handshake message. The longest one is under 200 bytes.
    fn frame(&mut self) -> io::Result<Vec<u8>> {
        let n = u16::from_be_bytes(self.array()?) as usize;
        if n > 512 {
            return Err(bad("handshake"));
        }
        let mut b = vec![0; n];
        self.bytes(&mut b)?;
        Ok(b)
    }
}

fn write_frame(mut s: &TcpStream, body: &[u8]) -> io::Result<()> {
    let mut b = (body.len() as u16).to_be_bytes().to_vec();
    b.extend_from_slice(body);
    s.write_all(&b)
}

fn step(hs: &mut snow::HandshakeState) -> Result<Vec<u8>, snow::Error> {
    let mut b = vec![0; 512];
    let n = hs.write_message(&[], &mut b)?;
    b.truncate(n);
    Ok(b)
}

fn take(hs: &mut snow::HandshakeState, m: &[u8]) -> Result<(), snow::Error> {
    hs.read_message(m, &mut [0; 512]).map(|_| ())
}

fn remote_key(hs: &snow::HandshakeState) -> Result<[u8; 32], PairError> {
    hs.get_remote_static().and_then(|k| k.try_into().ok()).ok_or(PairError::Lost)
}

fn pairing(code: &str, ours: &Keys, dialer: &[u8; 32], answerer: &[u8; 32], dials: bool) -> Result<snow::HandshakeState, PairError> {
    let salt = [&dialer[..], &answerer[..]].concat();
    #[cfg(test)]
    if code == tests::SLOW {
        std::thread::sleep(Duration::from_millis(3500));
    }
    let psk = stretch(code, &salt).ok_or(PairError::Lost)?;
    let prologue = [&opening(Mode::Pair)[..], &salt].concat();
    let b = snow::Builder::new(PAIR.parse().map_err(|_| PairError::Lost)?).psk(0, &psk)?.local_private_key(&ours.private)?.prologue(&prologue)?;
    Ok(if dials { b.build_initiator()? } else { b.build_responder()? })
}

/// Pair with the PC at the other end, which shows `code`. Gives its permanent key.
pub fn pair_dial(mut s: TcpStream, code: &str, ours: &Keys) -> Result<(Channel, [u8; 32]), PairError> {
    let code = clean_code(code).ok_or(PairError::WrongCode)?;
    let salt = random::<32>().ok_or(PairError::Lost)?;
    s.set_write_timeout(Some(PROOF))?;
    s.write_all(&[&opening(Mode::Pair)[..], &salt].concat())?;
    let reader = s.try_clone()?;
    let mut by = By(&reader, Instant::now() + PROOF);
    said(by.array::<1>()?)?;
    let theirs = by.array::<32>()?;
    let mut hs = pairing(&code, ours, &salt, &theirs, true)?;
    write_frame(&s, &step(&mut hs)?)?;
    let mut by = By(&reader, Instant::now() + PROOF_WITH_CODE);
    said(by.array::<1>()?)?;
    take(&mut hs, &by.frame()?)?;
    write_frame(&s, &step(&mut hs)?)?;
    let key = remote_key(&hs)?;
    Ok((Channel::new(s, hs)?, key))
}

fn said([b]: [u8; 1]) -> Result<(), PairError> {
    match b {
        OK => Ok(()),
        WRONG_CODE => Err(PairError::WrongCode),
        NO_CODE => Err(PairError::NoCode),
        OTHER_VERSION => Err(PairError::Version),
        _ => Err(PairError::Lost),
    }
}

/// What a PC that just connected wants. Anything else that connects is dropped.
pub fn greeted(mut s: &TcpStream) -> io::Result<Mode> {
    let [a, b, c, d, version, mode] = By(s, Instant::now() + PROOF).array::<6>()?;
    if [a, b, c, d] != MAGIC {
        return Err(bad("not Rigvane"));
    }
    if version != wire::VERSION {
        let _ = s.write_all(&[OTHER_VERSION]);
        return Err(bad("version"));
    }
    match mode {
        0 => Ok(Mode::Pair),
        1 => Ok(Mode::Link),
        _ => Err(bad("mode")),
    }
}

/// The side that shows the code, after `greeted` said `Pair`.
pub fn pair_answer(mut s: TcpStream, code: Option<&str>, ours: &Keys) -> Result<(Channel, [u8; 32]), PairError> {
    s.set_write_timeout(Some(PROOF))?;
    let reader = s.try_clone()?;
    let theirs = By(&reader, Instant::now() + PROOF).array::<32>()?;
    let Some(code) = code.and_then(clean_code) else {
        let _ = s.write_all(&[NO_CODE]);
        return Err(PairError::NoCode);
    };
    let salt = random::<32>().ok_or(PairError::Lost)?;
    s.write_all(&[&[OK][..], &salt].concat())?;
    let first = By(&reader, Instant::now() + PROOF_WITH_CODE).frame()?;
    let mut hs = pairing(&code, ours, &theirs, &salt, false)?;
    if take(&mut hs, &first).is_err() {
        let _ = s.write_all(&[WRONG_CODE]);
        return Err(PairError::WrongCode);
    }
    s.write_all(&[OK])?;
    write_frame(&s, &step(&mut hs)?)?;
    take(&mut hs, &By(&reader, Instant::now() + PROOF).frame()?)?;
    let key = remote_key(&hs)?;
    Ok((Channel::new(s, hs)?, key))
}

fn linking(ours: &Keys, peer: &[u8; 32], dials: bool) -> Result<snow::HandshakeState, snow::Error> {
    let prologue = opening(Mode::Link);
    let b = snow::Builder::new(LINK.parse()?).local_private_key(&ours.private)?.remote_public_key(peer)?.prologue(&prologue)?;
    if dials {
        b.build_initiator()
    } else {
        b.build_responder()
    }
}

/// Connect to the paired PC.
pub fn link_dial(mut s: TcpStream, ours: &Keys, peer: &[u8; 32]) -> io::Result<Channel> {
    s.set_write_timeout(Some(PROOF))?;
    let mut hs = linking(ours, peer, true).map_err(bad)?;
    s.write_all(&opening(Mode::Link))?;
    write_frame(&s, &step(&mut hs).map_err(bad)?)?;
    let answer = By(&s, Instant::now() + PROOF).frame()?;
    take(&mut hs, &answer).map_err(bad)?;
    Channel::new(s, hs)
}

/// The answering side, after `greeted` said `Link`. The other end has proven
/// itself only when its first message has been read: what it sent so far could
/// be a recording. Which of `peers` it is comes with the channel: only the
/// right key opens the first message.
pub fn link_answer(s: TcpStream, ours: &Keys, peers: &[[u8; 32]]) -> io::Result<(Channel, usize)> {
    s.set_write_timeout(Some(PROOF))?;
    let first = By(&s, Instant::now() + PROOF).frame()?;
    let open = |peer: &[u8; 32]| {
        let mut hs = linking(ours, peer, false).ok()?;
        take(&mut hs, &first).ok()?;
        Some(hs)
    };
    let (n, mut hs) = peers.iter().enumerate().find_map(|(n, p)| Some((n, open(p)?))).ok_or_else(|| bad("not a paired PC"))?;
    write_frame(&s, &step(&mut hs).map_err(bad)?)?;
    Ok((Channel::new(s, hs)?, n))
}

// ------------------------------------------------------------------ after the handshake

pub struct Channel {
    pub tx: Sender,
    pub rx: Receiver,
}

pub struct Sender {
    stream: TcpStream,
    noise: Arc<snow::StatelessTransportState>,
    count: u64,
    buf: Vec<u8>,
}

pub struct Receiver {
    stream: TcpStream,
    noise: Arc<snow::StatelessTransportState>,
    count: u64,
    buf: Vec<u8>,
    plain: Vec<u8>,
}

impl Channel {
    fn new(stream: TcpStream, hs: snow::HandshakeState) -> io::Result<Channel> {
        let noise = Arc::new(hs.into_stateless_transport_mode().map_err(bad)?);
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(STUCK))?;
        let rx = Receiver { stream: stream.try_clone()?, noise: noise.clone(), count: 0, buf: Vec::new(), plain: vec![0; wire::MAX_PLAIN] };
        Ok(Channel { tx: Sender { stream, noise, count: 0, buf: vec![0; 2 + 65_535] }, rx })
    }
}

impl Sender {
    pub fn send(&mut self, m: &Msg) -> io::Result<()> {
        let plain = m.encode();
        if plain.len() > wire::MAX_PLAIN {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let n = self.noise.write_message(self.count, &plain, &mut self.buf[2..]).map_err(bad)?;
        self.count += 1;
        self.buf[..2].copy_from_slice(&(n as u16).to_be_bytes());
        self.stream.write_all(&self.buf[..2 + n])
    }

    /// Another handle of the connection, to end it from outside.
    pub fn stream(&self) -> io::Result<TcpStream> {
        self.stream.try_clone()
    }
}

impl Receiver {
    /// The next message, which must be here whole within `wait`.
    pub fn recv(&mut self, wait: Duration) -> io::Result<Msg> {
        let mut by = By(&self.stream, Instant::now() + wait);
        let n = u16::from_be_bytes(by.array()?) as usize;
        self.buf.resize(n, 0);
        by.bytes(&mut self.buf)?;
        let n = self.noise.read_message(self.count, &self.buf, &mut self.plain).map_err(bad)?;
        self.count += 1;
        self.plain.get(..n).and_then(Msg::decode).ok_or_else(|| bad("message"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    fn pipe() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        (a, l.accept().unwrap().0)
    }

    type Paired = Result<(Channel, [u8; 32]), PairError>;

    fn pair(shown: Option<&str>, typed: &str, a: &Keys, b: &Keys) -> (Paired, Paired) {
        let (x, y) = pipe();
        let (shown, b) = (shown.map(str::to_string), b.clone());
        let answer = std::thread::spawn(move || {
            assert_eq!(greeted(&y).map_err(|_| PairError::Lost)?, Mode::Pair);
            pair_answer(y, shown.as_deref(), &b)
        });
        (pair_dial(x, typed, a), answer.join().unwrap())
    }

    fn link(a: &Keys, a_knows: &[u8; 32], b: &Keys, b_knows: &[u8; 32]) -> (io::Result<Channel>, io::Result<Channel>) {
        let (x, y) = pipe();
        let (b, b_knows) = (b.clone(), *b_knows);
        let answer = std::thread::spawn(move || {
            assert_eq!(greeted(&y)?, Mode::Link);
            // (b knows another PC too)
            let (ch, n) = link_answer(y, &b, &[Keys::new().unwrap().public, b_knows])?;
            assert_eq!(n, 1);
            Ok(ch)
        });
        (link_dial(x, a, a_knows), answer.join().unwrap())
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn the_right_code_pairs() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let (x, y) = pair(Some("K7QM-4TXD"), "k7qm 4txd", &a, &b);
        let ((mut x, key_b), (mut y, key_a)) = (x.ok().unwrap(), y.ok().unwrap());
        assert_eq!((key_a, key_b), (a.public, b.public));
        x.tx.send(&Msg::Ping).unwrap();
        assert_eq!(y.rx.recv(WAIT).unwrap(), Msg::Ping);
        y.tx.send(&Msg::Slow(true)).unwrap();
        assert_eq!(x.rx.recv(WAIT).unwrap(), Msg::Slow(true));
    }

    /// With this code both PCs take long for the key, as slow or busy ones do.
    pub(super) const SLOW: &str = "77777777";

    #[test]
    fn slow_pcs_pair_too() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let (x, y) = pair(Some(SLOW), SLOW, &a, &b);
        assert_eq!((x.err(), y.err()), (None, None));
    }

    #[test]
    fn a_wrong_code_does_not() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let (x, y) = pair(Some("K7QM-4TXD"), "K7QM-4TXE", &a, &b);
        assert_eq!((x.err(), y.err()), (Some(PairError::WrongCode), Some(PairError::WrongCode)));
        let (x, _) = pair(None, "K7QM-4TXD", &a, &b);
        assert_eq!(x.err(), Some(PairError::NoCode));
    }

    /// What a PC sent while pairing is worth nothing a second time.
    #[test]
    fn each_pairing_has_its_own_salt() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let code = "K7QM4TXD";
        // the dialer's side by hand, keeping what it sends
        let (salt, first) = {
            let (mut x, y) = pipe();
            let b2 = b.clone();
            let t = std::thread::spawn(move || {
                greeted(&y).unwrap();
                pair_answer(y, Some(code), &b2).is_ok()
            });
            let salt = random::<32>().unwrap();
            x.write_all(&[&opening(Mode::Pair)[..], &salt].concat()).unwrap();
            let r = x.try_clone().unwrap();
            let mut by = By(&r, Instant::now() + WAIT);
            assert_eq!(by.array::<1>().unwrap(), [OK]);
            let mut hs = pairing(code, &a, &salt, &by.array().unwrap(), true).ok().unwrap();
            let first = step(&mut hs).unwrap();
            write_frame(&x, &first).unwrap();
            assert_eq!(by.array::<1>().unwrap(), [OK]);
            drop((x, r));
            assert!(!t.join().unwrap());
            (salt, first)
        };
        let (mut x, y) = pipe();
        let t = std::thread::spawn(move || {
            greeted(&y).unwrap();
            pair_answer(y, Some(code), &b).err()
        });
        x.write_all(&[&opening(Mode::Pair)[..], &salt].concat()).unwrap();
        write_frame(&x, &first).unwrap();
        assert_eq!(t.join().unwrap(), Some(PairError::WrongCode));
    }

    #[test]
    fn a_link_needs_the_paired_key() {
        let (a, b, other) = (Keys::new().unwrap(), Keys::new().unwrap(), Keys::new().unwrap());
        let (x, y) = link(&a, &b.public, &b, &a.public);
        let (mut x, mut y) = (x.unwrap(), y.unwrap());
        x.tx.send(&Msg::Ping).unwrap();
        assert_eq!(y.rx.recv(WAIT).unwrap(), Msg::Ping);
        // a stranger who knows both public keys
        let (x, y) = link(&other, &b.public, &b, &a.public);
        assert!(x.is_err() && y.is_err());
        // a stranger that answers in place of b
        let (x, _) = link(&a, &b.public, &other, &a.public);
        assert!(x.is_err());
    }

    #[test]
    fn a_changed_byte_ends_the_link() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let (x, y) = link(&a, &b.public, &b, &a.public);
        let (mut x, mut y) = (x.unwrap(), y.unwrap());
        let n = x.tx.noise.write_message(0, &Msg::Ping.encode(), &mut x.tx.buf[2..]).unwrap();
        x.tx.buf[2] ^= 1;
        x.tx.buf[..2].copy_from_slice(&(n as u16).to_be_bytes());
        x.tx.stream.write_all(&x.tx.buf[..2 + n]).unwrap();
        assert!(y.rx.recv(WAIT).is_err());
    }

    #[test]
    fn slow_bytes_do_not_buy_time() {
        let (mut x, y) = pipe();
        let t = std::thread::spawn(move || {
            for b in opening(Mode::Pair) {
                if x.write_all(&[b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
        });
        let started = Instant::now();
        assert!(By(&y, Instant::now() + Duration::from_millis(150)).array::<6>().is_err());
        assert!(started.elapsed() < Duration::from_millis(300));
        t.join().unwrap();
    }

    #[test]
    fn codes_are_read_loosely() {
        assert_eq!(clean_code(" k7qm-4txd "), Some("K7QM4TXD".into()));
        for c in ["", "K7QM-4TX", "K7QM-4TXDD", "K0QM-4TXD", "KΑQM-4TXD"] {
            assert_eq!(clean_code(c), None, "{c}");
        }
        let c = new_code().unwrap();
        assert!(c.len() == 9 && clean_code(&c).is_some() && c != new_code().unwrap());
    }

    #[test]
    fn keys_survive_the_settings_file() {
        let k = Keys::new().unwrap();
        assert!(Keys::from_hex(&k.to_hex()) == Some(k));
        for s in ["", "zz", &"0".repeat(127), &"0".repeat(129), &"é".repeat(64)] {
            assert!(Keys::from_hex(s).is_none());
        }
    }
}
