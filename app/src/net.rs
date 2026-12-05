use std::collections::VecDeque;
use crate::i18n::t;
use std::time::Instant;

use sysinfo::Networks;

use crate::settings::{Iface, Units};

const VIRTUAL_HINTS: &[&str] = &[
    "loopback",
    "vethernet",
    "virtual",
    "vmware",
    "virtualbox",
    "hyper-v",
    "tailscale",
    "wireguard",
    "zerotier",
    "tap-",
    "tun",
    "isatap",
    "teredo",
    "bluetooth",
    "wsl",
    "docker",
    "npcap",
    "pseudo",
    "wan miniport",
    "filter",
    "qos",
];

pub fn is_virtual(name: &str) -> bool {
    let n = name.to_lowercase();
    VIRTUAL_HINTS.iter().any(|h| n.contains(h))
}

pub struct NetMonitor {
    networks: Networks,
    last: Instant,
    pub down: f64,
    pub up: f64,
    pub history: VecDeque<(f32, f32)>,
    pub session_down: u64,
    pub session_up: u64,
    pub peak_down: f64,
    pub peak_up: f64,
    /// (name, total bytes) of every interface seen, for the settings list
    pub interfaces: Vec<(String, u64)>,
    pub active_label: String,
}

impl NetMonitor {
    pub fn new() -> Self {
        Self {
            networks: Networks::new_with_refreshed_list().unwrap_or_else(|_| {
                Networks::new().expect("network info unavailable")
            }),
            last: Instant::now(),
            down: 0.0,
            up: 0.0,
            history: VecDeque::new(),
            session_down: 0,
            session_up: 0,
            peak_down: 0.0,
            peak_up: 0.0,
            interfaces: Vec::new(),
            active_label: String::new(),
        }
    }

    pub fn reset(&mut self) {
        self.session_down = 0;
        self.session_up = 0;
        self.peak_down = 0.0;
        self.peak_up = 0.0;
        self.history.clear();
    }

    pub fn tick(&mut self, iface: &Iface, history_len: usize) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64().max(0.05);
        self.last = now;
        self.networks.refresh(true);

        let mut rx = 0u64;
        let mut tx = 0u64;
        let mut used: Vec<String> = Vec::new();
        self.interfaces.clear();
        for (os_name, data) in self.networks.iter() {
            let name = os_name.to_string_lossy().into_owned();
            let name = &name;
            self.interfaces
                .push((name.clone(), data.total_received() + data.total_transmitted()));
            let include = match iface {
                Iface::All => true,
                Iface::Auto => !is_virtual(name),
                Iface::Named(n) => n == name,
            };
            if include {
                rx += data.received();
                tx += data.transmitted();
                used.push(name.clone());
            }
        }
        self.interfaces.sort_by(|a, b| b.1.cmp(&a.1));

        self.active_label = match iface {
            Iface::Named(n) => n.clone(),
            Iface::All => t("All adapters", "Όλες οι κάρτες").into(),
            Iface::Auto => {
                // Show the busiest physical adapter's name.
                self.interfaces
                    .iter()
                    .find(|(n, _)| used.contains(n))
                    .map(|(n, _)| n.clone())
                    .unwrap_or_else(|| t("Automatic", "Αυτόματα").into())
            }
        };

        self.down = rx as f64 / dt;
        self.up = tx as f64 / dt;
        self.session_down += rx;
        self.session_up += tx;
        self.peak_down = self.peak_down.max(self.down);
        self.peak_up = self.peak_up.max(self.up);
        self.history.push_back((self.down as f32, self.up as f32));
        while self.history.len() > history_len.max(2) {
            self.history.pop_front();
        }
    }
}

/// Split a rate into (number, unit) so they can be drawn with different weights.
pub fn fmt_rate(bytes_per_sec: f64, units: Units) -> (String, &'static str) {
    match units {
        Units::Bytes => {
            let v = bytes_per_sec;
            let (n, u) = if v >= 1024.0 * 1024.0 * 1024.0 {
                (v / (1024.0 * 1024.0 * 1024.0), "GB/s")
            } else if v >= 1024.0 * 1024.0 {
                (v / (1024.0 * 1024.0), "MB/s")
            } else if v >= 1024.0 {
                (v / 1024.0, "KB/s")
            } else {
                (v, "B/s")
            };
            (fmt_num(n, u == "B/s"), u)
        }
        Units::Bits => {
            let v = bytes_per_sec * 8.0;
            let (n, u) = if v >= 1e9 {
                (v / 1e9, "Gbps")
            } else if v >= 1e6 {
                (v / 1e6, "Mbps")
            } else if v >= 1e3 {
                (v / 1e3, "Kbps")
            } else {
                (v, "bps")
            };
            (fmt_num(n, u == "bps"), u)
        }
    }
}

/// A round top for a speed graph, round in the units it is shown in (bytes per second in, and out).
pub fn rate_ceiling(max: f32, units: Units) -> f32 {
    match units {
        Units::Bits => crate::history::nice_ceiling(max * 8.0) / 8.0,
        Units::Bytes => {
            let mut scale = 1.0;
            while max / scale >= 1024.0 && scale < 1024f32.powi(3) {
                scale *= 1024.0;
            }
            // 1000–1023 KB tops out at 1 MB, not at "2000 KB".
            crate::history::nice_ceiling(max / scale).min(1024.0) * scale
        }
    }
}

fn fmt_num(n: f64, integer: bool) -> String {
    if integer || n >= 100.0 {
        format!("{:.0}", n)
    } else if n >= 10.0 {
        format!("{:.1}", n)
    } else {
        format!("{:.2}", n)
    }
}

pub fn fmt_total(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024f64.powi(4) {
        format!("{:.2} TB", b / 1024f64.powi(4))
    } else if b >= 1024f64.powi(3) {
        format!("{:.2} GB", b / 1024f64.powi(3))
    } else if b >= 1024f64.powi(2) {
        format!("{:.1} MB", b / 1024f64.powi(2))
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speed_graph_tops_are_round_in_the_shown_units() {
        let mb = 1024.0 * 1024.0;
        assert_eq!(rate_ceiling(40.2 * mb, Units::Bytes), 50.0 * mb);
        assert_eq!(rate_ceiling(600.0 * 1024.0, Units::Bytes), 1000.0 * 1024.0);
        assert_eq!(rate_ceiling(0.0, Units::Bytes), 1.0);
        assert_eq!(rate_ceiling(1010.0 * 1024.0, Units::Bytes), mb);
        // 30 Mbit/s is 3.75e6 bytes per second; the top is 50 Mbit/s
        assert_eq!(rate_ceiling(3.75e6, Units::Bits), 50e6 / 8.0);
    }
}
