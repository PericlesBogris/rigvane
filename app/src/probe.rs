//! Ping (ICMP) and server / site monitoring, each on its own background thread.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

// ------------------------------------------------------------------ ICMP

#[cfg(windows)]
pub fn icmp_ping(ip: Ipv4Addr, timeout_ms: u32) -> Option<f32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY,
    };
    unsafe {
        let h = IcmpCreateFile();
        if h.is_null() || h as isize == -1 {
            return None;
        }
        let data = *b"vitalpane-ping-32-byte-payload!!";
        let mut buf = vec![0u8; std::mem::size_of::<ICMP_ECHO_REPLY>() + data.len() + 8];
        let n = IcmpSendEcho(
            h,
            u32::from_ne_bytes(ip.octets()),
            data.as_ptr() as *const _,
            data.len() as u16,
            std::ptr::null(),
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            timeout_ms,
        );
        IcmpCloseHandle(h);
        if n == 0 {
            return None;
        }
        let reply = &*(buf.as_ptr() as *const ICMP_ECHO_REPLY);
        if reply.Status == 0 {
            Some(reply.RoundTripTime as f32)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
pub fn icmp_ping(_ip: Ipv4Addr, _timeout_ms: u32) -> Option<f32> {
    None
}

fn resolve_v4(host: &str) -> Option<Ipv4Addr> {
    if let Ok(IpAddr::V4(ip)) = host.parse::<IpAddr>() {
        return Some(ip);
    }
    (host, 0)
        .to_socket_addrs()
        .ok()?
        .find_map(|a| match a.ip() {
            IpAddr::V4(v4) => Some(v4),
            _ => None,
        })
}

// ------------------------------------------------------------------ ping thread

#[derive(Clone, Default)]
pub struct PingState {
    pub target: String,
    pub last: Option<f32>,
    /// None = timeout
    pub history: VecDeque<Option<f32>>,
    pub loss_pct: f32,
    pub avg: Option<f32>,
    pub resolved: bool,
    pub samples: u64,
}

pub fn spawn_ping(target: Arc<Mutex<String>>) -> Arc<Mutex<PingState>> {
    let out = Arc::new(Mutex::new(PingState::default()));
    let shared = out.clone();
    std::thread::Builder::new()
        .name("vitalpane-ping".into())
        .spawn(move || {
            let mut cache: Option<(String, Option<Ipv4Addr>, Instant)> = None;
            let mut st = PingState::default();
            loop {
                let started = Instant::now();
                let t = target.lock().unwrap().trim().to_string();
                if t != st.target {
                    st = PingState { target: t.clone(), ..Default::default() };
                }
                // Re-resolve every 5 minutes or when the target changes.
                let fresh = matches!(&cache, Some((h, _, at)) if *h == t && at.elapsed() < Duration::from_secs(300));
                if !fresh {
                    cache = Some((t.clone(), resolve_v4(&t), Instant::now()));
                }
                let ip = cache.as_ref().and_then(|c| c.1);
                st.resolved = ip.is_some();
                let rtt = ip.and_then(|ip| icmp_ping(ip, 1000));
                st.last = rtt;
                st.samples += 1;
                st.history.push_back(rtt);
                while st.history.len() > 60 {
                    st.history.pop_front();
                }
                let recent: Vec<&Option<f32>> = st.history.iter().rev().take(20).collect();
                let lost = recent.iter().filter(|r| r.is_none()).count();
                st.loss_pct = lost as f32 / recent.len().max(1) as f32 * 100.0;
                let ok: Vec<f32> = recent.iter().filter_map(|r| **r).collect();
                st.avg = if ok.is_empty() { None } else { Some(ok.iter().sum::<f32>() / ok.len() as f32) };
                *shared.lock().unwrap() = st.clone();
                let spent = started.elapsed();
                std::thread::sleep(Duration::from_millis(1000).saturating_sub(spent));
            }
        })
        .ok();
    out
}

// ------------------------------------------------------------------ monitors

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct MonitorCfg {
    pub name: String,
    /// `https://site.com` → HTTP check, `host:port` → TCP connect, `host` → ping
    pub target: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Http,
    Tcp,
    Ping,
}

pub fn kind_of(target: &str) -> Kind {
    let t = target.trim().to_lowercase();
    if t.starts_with("http://") || t.starts_with("https://") {
        Kind::Http
    } else if t.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) {
        Kind::Tcp
    } else {
        Kind::Ping
    }
}

/// What the last check of a server found. Kept as a fact, not as text, so the
/// status line follows the interface language as soon as it changes.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    None,
    Waiting,
    Http(u16),
    /// 401/403/429…: the server answered but blocks bots, so it counts as up.
    Blocked(u16),
    TcpOk,
    PingOk,
    PingTimeout,
    DnsNotFound,
    /// An error from the network library, which comes in English only.
    Error(String),
}

impl Detail {
    pub fn text(&self) -> String {
        self.text_in(crate::i18n::lang())
    }

    pub fn text_in(&self, lang: crate::i18n::Lang) -> String {
        let tr = |en, el| crate::i18n::pick(lang, en, el);
        match self {
            Detail::None => String::new(),
            Detail::Waiting => tr("waiting…", "αναμονή…").into(),
            Detail::Http(code) => format!("HTTP {code}"),
            Detail::Blocked(code) => format!("HTTP {code} · {}", tr("bot protection; the server is responding", "προστασία bot, ο server απαντά")),
            Detail::TcpOk => "TCP ok".into(),
            Detail::PingOk => "ping ok".into(),
            Detail::PingTimeout => "ping timeout".into(),
            Detail::DnsNotFound => tr("DNS: not found", "DNS: δεν βρέθηκε").into(),
            Detail::Error(e) => e.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MonState {
    pub name: String,
    pub target: String,
    pub kind: Kind,
    /// Confirmed state (a "down" needs 2 failed checks in a row)
    pub up: Option<bool>,
    pub ms: Option<f32>,
    pub detail: Detail,
    pub fails: u32,
    /// Every check of the last day. Shared, so the copies the UI takes several
    /// times a second cost a pointer, not the whole day.
    pub log: Arc<crate::uptime::Log>,
    /// Days until the TLS certificate expires (https targets), or why it could not be read.
    pub ssl: Option<Result<i64, String>>,
    ssl_checked: Option<Instant>,
    /// When the last expiry notification went out (unix seconds).
    ssl_warned: Option<i64>,
}

impl MonState {
    fn new(m: &MonitorCfg, detail: Detail) -> Self {
        Self {
            name: m.name.clone(),
            target: m.target.clone(),
            kind: kind_of(&m.target),
            up: None,
            ms: None,
            detail,
            fails: 0,
            log: Default::default(),
            ssl: None,
            ssl_checked: None,
            ssl_warned: None,
        }
    }
}

/// Days before expiry from which a certificate is reported.
pub const SSL_WARN_DAYS: i64 = 14;
const SSL_EVERY: Duration = Duration::from_secs(6 * 3600);
const SSL_RETRY: Duration = Duration::from_secs(30 * 60);
const SSL_REMIND: Duration = Duration::from_secs(24 * 3600);

/// Whether the certificate should be read again now.
fn ssl_due(checked: Option<Instant>, last: &Option<Result<i64, String>>, now: Instant) -> bool {
    let wait = if matches!(last, Some(Ok(_))) { SSL_EVERY } else { SSL_RETRY };
    checked.is_none_or(|c| now.saturating_duration_since(c) >= wait)
}

/// Whether to notify about an expiring certificate: at most once a day.
fn ssl_warn_due(days: i64, warned: Option<i64>, now: i64) -> bool {
    let remind = SSL_REMIND.as_secs() as i64;
    // A last warning "in the future" means the clock was set back: do not wait on it.
    days < SSL_WARN_DAYS && warned.is_none_or(|w| now - w >= remind || w > now)
}

/// When this server was last warned about, this run or (saved in the settings) an earlier one.
fn last_warned(st: &MonState, saved: &HashMap<String, i64>, key: &str) -> Option<i64> {
    st.ssl_warned.or_else(|| saved.get(key).copied())
}

#[derive(Clone, Debug)]
pub enum MonEvent {
    Down { name: String, detail: String },
    Up { name: String, ms: Option<f32> },
    /// The certificate expires in `days` days (negative: it has expired).
    /// `target` and `at` (unix seconds) are kept in the settings, so a restart does not repeat it.
    SslExpiring { name: String, target: String, days: i64, at: i64 },
}

#[derive(Default)]
pub struct MonShared {
    pub states: Vec<MonState>,
    pub events: Vec<MonEvent>,
    pub last_run: Option<Instant>,
}

pub struct MonConfig {
    pub list: Vec<MonitorCfg>,
    pub interval_s: u64,
    pub enabled: bool,
    pub run_now: bool,
    /// Last expiry notification per target (unix seconds), from the settings.
    pub ssl_warned: HashMap<String, i64>,
}

fn check(target: &str, agent: &ureq::Agent) -> (bool, Option<f32>, Detail) {
    let t = target.trim();
    let start = Instant::now();
    match kind_of(t) {
        Kind::Http => match agent
            .get(t)
            // Look like a normal browser: Cloudflare and WAF rules often answer
            // 403 to unknown clients even when the site is fine.
            .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
            .header("Accept-Language", "el-GR,el;q=0.9,en;q=0.8")
            .header("Cache-Control", "no-cache")
            .call()
        {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let ms = start.elapsed().as_secs_f32() * 1000.0;
                match code {
                    200..=399 => (true, Some(ms), Detail::Http(code)),
                    // The server answered, it just won't serve a bot: the site is up.
                    401 | 403 | 405 | 406 | 429 => (true, Some(ms), Detail::Blocked(code)),
                    _ => (false, Some(ms), Detail::Http(code)),
                }
            }
            Err(e) => (false, None, Detail::Error(short_err(&e.to_string()))),
        },
        Kind::Tcp => {
            let addrs = t.to_socket_addrs();
            match addrs.ok().and_then(|mut a| a.next()) {
                Some(addr) => match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
                    Ok(_) => (true, Some(start.elapsed().as_secs_f32() * 1000.0), Detail::TcpOk),
                    Err(e) => (false, None, Detail::Error(short_err(&e.to_string()))),
                },
                None => (false, None, Detail::DnsNotFound),
            }
        }
        Kind::Ping => match resolve_v4(t) {
            Some(ip) => {
                // up if any of 3 pings answers
                let mut best: Option<f32> = None;
                for _ in 0..3 {
                    if let Some(r) = icmp_ping(ip, 1500) {
                        best = Some(best.map_or(r, |b: f32| b.min(r)));
                        break;
                    }
                }
                match best {
                    Some(r) => (true, Some(r), Detail::PingOk),
                    None => (false, None, Detail::PingTimeout),
                }
            }
            None => (false, None, Detail::DnsNotFound),
        },
    }
}

fn short_err(e: &str) -> String {
    let e = e.lines().next().unwrap_or(e);
    if e.chars().count() > 60 {
        e.chars().take(59).collect::<String>() + "…"
    } else {
        e.to_string()
    }
}

fn monitor_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 VitalPane")
        .tls_config(crate::update::tls_config())
        .build()
        .into()
}

pub fn spawn_monitors(cfg: Arc<Mutex<MonConfig>>) -> Arc<Mutex<MonShared>> {
    let out = Arc::new(Mutex::new(MonShared::default()));
    let shared = out.clone();
    std::thread::Builder::new()
        .name("vitalpane-monitors".into())
        .spawn(move || {
            let agent = monitor_agent();
            let mut memory: HashMap<String, MonState> = HashMap::new();
            let ssl_done: Arc<Mutex<Vec<(String, Result<i64, String>)>>> = Default::default();
            let mut last: Option<Instant> = None;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let (list, interval, enabled, run_now, ssl_warned) = {
                    let mut c = cfg.lock().unwrap();
                    let r = (c.list.clone(), c.interval_s.max(15), c.enabled, c.run_now, c.ssl_warned.clone());
                    c.run_now = false;
                    r
                };
                if !enabled || list.is_empty() {
                    shared.lock().unwrap().states.clear();
                    continue;
                }
                let due = run_now || last.is_none_or(|l| l.elapsed() >= Duration::from_secs(interval));
                if !due {
                    // keep names/order in sync with edits even between runs
                    let mut sh = shared.lock().unwrap();
                    sh.states = list
                        .iter()
                        .map(|m| {
                            memory.get(m.target.trim()).cloned().map(|mut s| {
                                s.name = m.name.clone();
                                s
                            }).unwrap_or_else(|| MonState::new(m, Detail::Waiting))
                        })
                        .collect();
                    continue;
                }
                last = Some(Instant::now());

                // Servers that were removed from the list are forgotten.
                memory.retain(|k, _| list.iter().any(|m| m.target.trim() == k));
                // Certificates read since the last round.
                {
                    let mut done = ssl_done.lock().unwrap();
                    for (key, r) in std::mem::take(&mut *done) {
                        match memory.get_mut(&key) {
                            Some(st) => st.ssl = Some(r),
                            // A new server whose first check has not finished yet: keep it for the next round.
                            None if list.iter().any(|m| m.target.trim() == key) => done.push((key, r)),
                            None => {}
                        }
                    }
                }

                // Certificates that are due (every 6 h) are read in their own
                // threads, so a slow TLS host never delays the site checks.
                let now = Instant::now();
                let mut ssl_started = std::collections::HashSet::new();
                for m in &list {
                    let key = m.target.trim().to_string();
                    let due = memory.get(&key).is_none_or(|p| ssl_due(p.ssl_checked, &p.ssl, now));
                    if let Some((host, port)) = crate::ssl::https_host_port(&m.target).filter(|_| due) {
                        ssl_started.insert(key.clone());
                        let done = ssl_done.clone();
                        let _ = std::thread::Builder::new().name("vitalpane-cert".into()).spawn(move || {
                            let r = crate::ssl::fetch_not_after(&host, port).map(|t| crate::ssl::days_left(t, crate::ssl::now_unix())).map_err(|e| short_err(&e));
                            done.lock().unwrap().push((key, r));
                        });
                    }
                }

                // run checks in parallel
                let results: Vec<(MonitorCfg, (bool, Option<f32>, Detail))> = std::thread::scope(|sc| {
                    let handles: Vec<_> = list
                        .iter()
                        .map(|m| {
                            let agent = &agent;
                            sc.spawn(move || (m.clone(), check(&m.target, agent)))
                        })
                        .collect();
                    handles.into_iter().filter_map(|h| h.join().ok()).collect()
                });

                let mut events = Vec::new();
                let mut states = Vec::new();
                for (m, (ok, ms, detail)) in results {
                    let key = m.target.trim().to_string();
                    let prev = memory.get(&key).cloned();
                    let mut st = prev.clone().unwrap_or_else(|| MonState::new(&m, Detail::None));
                    Arc::make_mut(&mut st.log).push(now, ok, ms);
                    if ssl_started.contains(&key) {
                        st.ssl_checked = Some(now);
                    }
                    if let Some(Ok(days)) = st.ssl {
                        let unix = crate::ssl::now_unix();
                        if ssl_warn_due(days, last_warned(&st, &ssl_warned, &key), unix) {
                            st.ssl_warned = Some(unix);
                            events.push(MonEvent::SslExpiring { name: m.name.clone(), target: key.clone(), days, at: unix });
                        }
                    }
                    st.name = m.name.clone();
                    st.kind = kind_of(&m.target);
                    st.ms = ms;
                    st.detail = detail.clone();
                    if ok {
                        st.fails = 0;
                        if st.up == Some(false) {
                            events.push(MonEvent::Up { name: st.name.clone(), ms });
                        }
                        st.up = Some(true);
                    } else {
                        st.fails += 1;
                        if st.fails >= 2 && st.up != Some(false) {
                            if st.up == Some(true) || st.up.is_none() {
                                events.push(MonEvent::Down { name: st.name.clone(), detail: detail.text() });
                            }
                            st.up = Some(false);
                        } else if st.up.is_none() && st.fails < 2 {
                            // unknown yet; keep None until confirmed
                        }
                    }
                    memory.insert(key, st.clone());
                    states.push(st);
                }
                let mut sh = shared.lock().unwrap();
                sh.states = states;
                sh.events.extend(events);
                sh.last_run = last;
            }
        })
        .ok();
    out
}

#[cfg(test)]
mod detail_tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn status_texts_are_made_in_the_language_asked_for() {
        // The check stores what happened; the words come when it is drawn (issue #1).
        assert_eq!(Detail::DnsNotFound.text_in(Lang::En), "DNS: not found");
        assert_eq!(Detail::DnsNotFound.text_in(Lang::El), "DNS: δεν βρέθηκε");
        assert_eq!(Detail::Waiting.text_in(Lang::En), "waiting…");
        assert_eq!(Detail::Waiting.text_in(Lang::El), "αναμονή…");
        assert_eq!(Detail::Blocked(403).text_in(Lang::En), "HTTP 403 · bot protection; the server is responding");
        assert_eq!(Detail::Blocked(403).text_in(Lang::El), "HTTP 403 · προστασία bot, ο server απαντά");
        assert_eq!(Detail::Http(200).text_in(Lang::El), "HTTP 200");
        assert_eq!(Detail::TcpOk.text_in(Lang::En), "TCP ok");
        assert_eq!(Detail::PingOk.text_in(Lang::En), "ping ok");
        assert_eq!(Detail::PingTimeout.text_in(Lang::En), "ping timeout");
        assert_eq!(Detail::Error("connection refused".into()).text_in(Lang::El), "connection refused");
        assert_eq!(Detail::None.text_in(Lang::En), "");
    }
}

#[cfg(test)]
mod ssl_timing_tests {
    use super::*;
    #[test]
    fn certificates_are_read_every_6_hours_and_retried_sooner_after_an_error() {
        let t0 = Instant::now();
        let h = |n: u64| t0 + Duration::from_secs(n * 60);
        assert!(ssl_due(None, &None, t0));
        assert!(!ssl_due(Some(t0), &Some(Ok(40)), h(359)));
        assert!(ssl_due(Some(t0), &Some(Ok(40)), h(360)));
        assert!(!ssl_due(Some(t0), &Some(Err("x".into())), h(29)));
        assert!(ssl_due(Some(t0), &Some(Err("x".into())), h(30)));
    }
    #[test]
    fn an_expiring_certificate_is_reported_once_a_day() {
        // Unix seconds, so a warning given before a restart still counts after it.
        let t0: i64 = 1_800_000_000;
        assert!(!ssl_warn_due(SSL_WARN_DAYS, None, t0));
        assert!(ssl_warn_due(SSL_WARN_DAYS - 1, None, t0));
        assert!(ssl_warn_due(-3, None, t0));
        assert!(!ssl_warn_due(5, Some(t0), t0 + 23 * 3600));
        assert!(ssl_warn_due(5, Some(t0), t0 + 24 * 3600));
        // A clock set back does not silence it for longer than a day.
        assert!(ssl_warn_due(5, Some(t0 + 10 * 24 * 3600), t0));
    }
    #[test]
    fn a_warning_saved_before_a_restart_is_remembered() {
        let t0: i64 = 1_800_000_000;
        let saved: HashMap<String, i64> = [("https://x.org".to_string(), t0)].into();
        let st = MonState::new(&MonitorCfg { name: "x".into(), target: " https://x.org ".into() }, Detail::None);
        assert_eq!(last_warned(&st, &saved, "https://x.org"), Some(t0));
        assert_eq!(last_warned(&st, &HashMap::new(), "https://x.org"), None);
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    /// Needs the internet: `cargo test -p vitalpane live_site -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_site() {
        let target = std::env::var("VP_SITE").unwrap_or_else(|_| "https://github.com".into());
        let r = check(&target, &monitor_agent());
        println!("{target}: {r:?}");
        assert!(r.0, "{r:?}");
    }
}
