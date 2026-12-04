//! Ping (ICMP) and server / site monitoring, each on its own background thread.

use crate::i18n::t as tr;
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

#[derive(Clone, Debug)]
pub struct MonState {
    pub name: String,
    pub target: String,
    pub kind: Kind,
    /// Confirmed state (a "down" needs 2 failed checks in a row)
    pub up: Option<bool>,
    pub ms: Option<f32>,
    pub detail: String,
    pub fails: u32,
}

#[derive(Clone, Debug)]
pub enum MonEvent {
    Down { name: String, detail: String },
    Up { name: String, ms: Option<f32> },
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
}

fn check(target: &str, agent: &ureq::Agent) -> (bool, Option<f32>, String) {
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
                    200..=399 => (true, Some(ms), format!("HTTP {code}")),
                    // The server answered, it just won't serve a bot: the site is up.
                    401 | 403 | 405 | 406 | 429 => (true, Some(ms), format!("HTTP {code} · {}", tr("bot protection; the server is responding", "προστασία bot, ο server απαντά"))),
                    _ => (false, Some(ms), format!("HTTP {code}")),
                }
            }
            Err(e) => (false, None, short_err(&e.to_string())),
        },
        Kind::Tcp => {
            let addrs = t.to_socket_addrs();
            match addrs.ok().and_then(|mut a| a.next()) {
                Some(addr) => match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
                    Ok(_) => (true, Some(start.elapsed().as_secs_f32() * 1000.0), "TCP ok".into()),
                    Err(e) => (false, None, short_err(&e.to_string())),
                },
                None => (false, None, tr("DNS: not found", "DNS: δεν βρέθηκε").into()),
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
                    Some(r) => (true, Some(r), "ping ok".into()),
                    None => (false, None, "ping timeout".into()),
                }
            }
            None => (false, None, tr("DNS: not found", "DNS: δεν βρέθηκε").into()),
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

pub fn spawn_monitors(cfg: Arc<Mutex<MonConfig>>) -> Arc<Mutex<MonShared>> {
    let out = Arc::new(Mutex::new(MonShared::default()));
    let shared = out.clone();
    std::thread::Builder::new()
        .name("vitalpane-monitors".into())
        .spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(10)))
                .http_status_as_error(false)
                .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 VitalPane")
                .tls_config(
                    ureq::tls::TlsConfig::builder()
                        .provider(ureq::tls::TlsProvider::NativeTls)
                        .build(),
                )
                .build()
                .into();
            let mut memory: HashMap<String, MonState> = HashMap::new();
            let mut last: Option<Instant> = None;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let (list, interval, enabled, run_now) = {
                    let mut c = cfg.lock().unwrap();
                    let r = (c.list.clone(), c.interval_s.max(15), c.enabled, c.run_now);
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
                            }).unwrap_or(MonState {
                                name: m.name.clone(),
                                target: m.target.clone(),
                                kind: kind_of(&m.target),
                                up: None,
                                ms: None,
                                detail: tr("waiting…", "αναμονή…").into(),
                                fails: 0,
                            })
                        })
                        .collect();
                    continue;
                }
                last = Some(Instant::now());

                // run checks in parallel
                let results: Vec<(MonitorCfg, (bool, Option<f32>, String))> = std::thread::scope(|sc| {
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
                    let mut st = prev.clone().unwrap_or(MonState {
                        name: m.name.clone(),
                        target: m.target.clone(),
                        kind: kind_of(&m.target),
                        up: None,
                        ms: None,
                        detail: String::new(),
                        fails: 0,
                    });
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
                                events.push(MonEvent::Down { name: st.name.clone(), detail });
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
