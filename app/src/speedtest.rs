//! Internet speed test against Cloudflare's speed test servers
//! (speed.cloudflare.com, the ones its own speed test page uses). It runs only
//! when the user starts it, and sends nothing but the test traffic.

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::i18n::t;

const DOWN_URL: &str = "https://speed.cloudflare.com/__down?bytes=";
const UP_URL: &str = "https://speed.cloudflare.com/__up";
const PINGS: usize = 6;
/// The first request of a phase; later ones are sized to take about
/// `REQUEST_SECS` at the speed measured so far, within these limits.
const FIRST_CHUNK: u64 = 2_000_000;
const MIN_CHUNK: u64 = 500_000;
// Larger single requests are often held back by the server.
const DOWN_CHUNK_MAX: u64 = 10_000_000;
const UP_CHUNK_MAX: u64 = 5_000_000;
const REQUEST_SECS: f64 = 2.0;
const DOWN_MAX: u64 = 50_000_000;
const UP_MAX: u64 = 20_000_000;
/// A phase keeps going (within its byte limit) until it has run this long,
/// so a fast connection is still measured over more than an instant.
const MIN_SECS: f64 = 4.0;
/// Results kept.
pub const KEEP: usize = 50;

/// One finished test.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Result {
    /// Unix seconds.
    pub at: i64,
    /// Bytes per second.
    pub down: f64,
    pub up: f64,
    pub ping_ms: f32,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Ping,
    Download,
    Upload,
    Done(Result),
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub phase: Phase,
    /// Speed so far in the current phase, bytes per second.
    pub live: f64,
    /// 0..1 within the current phase.
    pub progress: f32,
}

impl State {
    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Ping | Phase::Download | Phase::Upload)
    }
}

pub type Shared = Arc<Mutex<State>>;

/// Add a result, keeping the newest `KEEP`.
pub fn keep(list: &mut Vec<Result>, r: Result) {
    list.push(r);
    if list.len() > KEEP {
        list.drain(..list.len() - KEEP);
    }
}

/// Bytes per second; 0 when no time passed.
pub fn speed(bytes: u64, secs: f64) -> f64 {
    if secs > 0.0 {
        bytes as f64 / secs
    } else {
        0.0
    }
}

/// Middle value of the round trips, leaving out the first (it includes setting
/// up the connection).
pub fn ping_of(mut ms: Vec<f32>) -> Option<f32> {
    if ms.len() > 1 {
        ms.remove(0);
    }
    if ms.is_empty() {
        return None;
    }
    ms.sort_by(f32::total_cmp);
    Some(ms[ms.len() / 2])
}

/// Size of the next request: about `REQUEST_SECS` at the speed so far.
pub fn next_chunk(done: u64, secs: f64, cap: u64) -> u64 {
    ((speed(done, secs) * REQUEST_SECS) as u64).clamp(MIN_CHUNK, cap)
}

/// Whether to start another request: not before `MIN_SECS`, never past `max`.
pub fn another(done: u64, chunk: u64, max: u64, secs: f64) -> bool {
    secs < MIN_SECS && done + chunk <= max
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("VitalPane/", env!("CARGO_PKG_VERSION")))
        .tls_config(crate::update::tls_config())
        .build()
        .into()
}

fn set(shared: &Shared, f: impl FnOnce(&mut State)) {
    if let Ok(mut s) = shared.lock() {
        f(&mut s);
    }
}

fn net_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(403 | 429) => t("The test server turned the test down, usually after several tests in a short time. Try again in a few minutes.", "Ο server του τεστ το απέρριψε, συνήθως μετά από πολλά τεστ σε λίγο χρόνο. Ξαναδοκίμασε σε λίγα λεπτά.").into(),
        e => format!("{}: {e}", t("No connection to the test server", "Δεν υπάρχει σύνδεση με τον server του τεστ")),
    }
}

fn read_err(e: std::io::Error) -> String {
    format!("{}: {e}", t("No connection to the test server", "Δεν υπάρχει σύνδεση με τον server του τεστ"))
}

fn run(shared: &Shared) -> std::result::Result<Result, String> {
    let agent = agent();

    set(shared, |s| *s = State { phase: Phase::Ping, ..Default::default() });
    let mut rtts = Vec::new();
    for i in 0..PINGS {
        let start = Instant::now();
        let mut resp = agent.get(&format!("{DOWN_URL}0")).call().map_err(net_err)?;
        let _ = resp.body_mut().read_to_vec();
        rtts.push(start.elapsed().as_secs_f32() * 1000.0);
        set(shared, |s| s.progress = (i + 1) as f32 / PINGS as f32);
    }
    let ping_ms = ping_of(rtts).unwrap_or_default();

    set(shared, |s| *s = State { phase: Phase::Download, ..Default::default() });
    let start = Instant::now();
    let mut got: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    let mut chunk = FIRST_CHUNK;
    loop {
        let mut resp = agent.get(&format!("{DOWN_URL}{chunk}")).call().map_err(net_err)?;
        let mut body = resp.body_mut().with_config().limit(chunk + 1024).reader();
        loop {
            let n = body.read(&mut buf).map_err(read_err)?;
            if n == 0 {
                break;
            }
            got += n as u64;
            let secs = start.elapsed().as_secs_f64();
            set(shared, |s| {
                s.live = speed(got, secs);
                s.progress = (secs / MIN_SECS).max(got as f64 / DOWN_MAX as f64).min(1.0) as f32;
            });
        }
        let secs = start.elapsed().as_secs_f64();
        chunk = next_chunk(got, secs, DOWN_CHUNK_MAX);
        if !another(got, chunk, DOWN_MAX, secs) {
            break;
        }
    }
    let down = speed(got, start.elapsed().as_secs_f64());

    set(shared, |s| *s = State { phase: Phase::Upload, ..Default::default() });
    let zeros = vec![0u8; UP_CHUNK_MAX as usize];
    let start = Instant::now();
    let mut sent: u64 = 0;
    let mut chunk = FIRST_CHUNK;
    loop {
        let resp = agent.post(UP_URL).content_type("application/octet-stream").send(&zeros[..chunk as usize]).map_err(net_err)?;
        if resp.status().as_u16() >= 400 {
            return Err(format!("{}: HTTP {}", t("Upload", "Αποστολή"), resp.status().as_u16()));
        }
        sent += chunk;
        let secs = start.elapsed().as_secs_f64();
        set(shared, |s| {
            s.live = speed(sent, secs);
            s.progress = (secs / MIN_SECS).max(sent as f64 / UP_MAX as f64).min(1.0) as f32;
        });
        chunk = next_chunk(sent, secs, UP_CHUNK_MAX);
        if !another(sent, chunk, UP_MAX, secs) {
            break;
        }
    }
    let up = speed(sent, start.elapsed().as_secs_f64());

    Ok(Result { at: crate::ssl::now_unix(), down, up, ping_ms })
}

/// Start a test in the background; false when one is already running.
pub fn start(shared: &Shared) -> bool {
    {
        let Ok(mut s) = shared.lock() else { return false };
        if s.running() {
            return false;
        }
        *s = State { phase: Phase::Ping, ..Default::default() };
    }
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("vitalpane-speedtest".into())
        .spawn(move || {
            let phase = match run(&shared) {
                Ok(r) => Phase::Done(r),
                Err(e) => Phase::Failed(e),
            };
            set(&shared, |s| *s = State { phase, ..Default::default() });
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(at: i64) -> Result {
        Result { at, down: 1.0, up: 1.0, ping_ms: 1.0 }
    }

    #[test]
    fn only_the_newest_results_are_kept() {
        let mut v = Vec::new();
        for at in 0..(KEEP as i64 + 7) {
            keep(&mut v, r(at));
        }
        assert_eq!(v.len(), KEEP);
        assert_eq!((v[0].at, v[KEEP - 1].at), (7, KEEP as i64 + 6));
    }
    #[test]
    fn ping_is_the_middle_round_trip_without_the_first() {
        assert_eq!(ping_of(vec![300.0, 20.0, 18.0, 90.0, 19.0, 21.0]), Some(20.0));
        assert_eq!(ping_of(vec![25.0]), Some(25.0));
        assert_eq!(ping_of(vec![]), None);
    }
    #[test]
    fn a_phase_runs_at_least_four_seconds_within_its_limit() {
        // slow line: the requests so far took 5 s, stop
        assert!(!another(3_000_000, 1_000_000, 100_000_000, 5.0));
        // fast line: 25 MB in 0.3 s, fetch more
        assert!(another(25_000_000, 25_000_000, 100_000_000, 0.3));
        // but never past the limit
        assert!(!another(100_000_000, 25_000_000, 100_000_000, 1.0));
    }
    #[test]
    fn each_request_is_sized_to_about_two_seconds() {
        // 2 MB in 4 s (4 Mbit/s): the next asks for 1 MB
        assert_eq!(next_chunk(2_000_000, 4.0, DOWN_CHUNK_MAX), 1_000_000);
        // very slow: never below the floor
        assert_eq!(next_chunk(100_000, 4.0, DOWN_CHUNK_MAX), MIN_CHUNK);
        // very fast: never above the cap
        assert_eq!(next_chunk(2_000_000, 0.01, DOWN_CHUNK_MAX), DOWN_CHUNK_MAX);
    }
    #[test]
    fn speed_is_bytes_per_second() {
        assert_eq!(speed(10_000_000, 2.0), 5_000_000.0);
        assert_eq!(speed(10, 0.0), 0.0);
    }
    #[test]
    fn results_survive_a_round_trip_through_the_settings_file() {
        let v = vec![Result { at: 1_796_000_000, down: 12.5e6, up: 2.5e6, ping_ms: 14.5 }];
        let text = ron::to_string(&v).unwrap();
        assert_eq!(ron::from_str::<Vec<Result>>(&text).unwrap(), v);
    }
}

/// Runs a real test against Cloudflare: `cargo test live_speed_test -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn live_speed_test() {
    let shared = Shared::default();
    let r = match run(&shared) {
        Ok(r) => r,
        Err(e) => panic!("{e} during {:?}", shared.lock().unwrap()),
    };
    println!("down {:.1} Mbps, up {:.1} Mbps, ping {:.0} ms", r.down * 8e-6, r.up * 8e-6, r.ping_ms);
    assert!(r.down > 0.0 && r.up > 0.0 && r.ping_ms > 0.0);
}
