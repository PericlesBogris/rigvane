//! Send to PC: text, pictures and files to the paired PCs on the same network.
//!
//! - `clip`: the Windows clipboard
//! - `crypto`: pairing and the encrypted connection
//! - `disk`: what Windows knows about files and folders
//! - `find`: finding the other PC on the network
//! - `incoming`, `outgoing`: the two ends of a transfer of files
//! - `names`: file names that come from the other PC
//! - `node`: what all paired PCs share, and pairing
//! - `partner`: the link to one paired PC, and everything that goes over it
//! - `wire`: the messages between two PCs
//!
//! `share_app.rs` connects it to the rest of Rigvane.

pub mod clip;
mod crypto;
mod disk;
mod find;
mod incoming;
mod names;
mod node;
mod outgoing;
mod partner;
mod wire;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::secret::Secret;

pub use crypto::{clean_code, PairError};
#[cfg(test)]
pub use {disk::Temp, find::Found, partner::Interrupted};
pub use node::{Config, Node, Pairing, Snapshot, IN_GAMES, MOST_PCS};
pub use outgoing::SendError;
pub use partner::{Clip, Host, Notice, PcView, Peer, Stop, Transfer};
pub use wire::{ClipKind, Why};

pub const PORT: u16 = 47820;

/// A shortcut for all of Windows. Two modifiers at least, and never only those
/// of AltGr (Windows reports it as Ctrl+Alt), which types letters on many keyboards.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// A letter or a digit.
    pub key: char,
}

impl Default for Shortcut {
    fn default() -> Self {
        Self { ctrl: false, alt: true, shift: false, win: true, key: 'C' }
    }
}

impl Shortcut {
    pub const KEYS: &'static str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

    pub fn allowed(&self) -> bool {
        let n = [self.ctrl, self.alt, self.shift, self.win].into_iter().filter(|m| *m).count();
        n >= 2 && !(self.ctrl && self.alt && !self.win) && Self::KEYS.contains(self.key)
    }

    pub fn hotkey(&self) -> Option<global_hotkey::hotkey::HotKey> {
        use global_hotkey::hotkey::{Code, HotKey, Modifiers};
        if !self.allowed() {
            return None;
        }
        let code: Code = format!("{}{}", if self.key.is_ascii_digit() { "Digit" } else { "Key" }, self.key).parse().ok()?;
        let mut m = Modifiers::empty();
        for (on, x) in [(self.ctrl, Modifiers::CONTROL), (self.alt, Modifiers::ALT), (self.shift, Modifiers::SHIFT), (self.win, Modifiers::META)] {
            m.set(x, on);
        }
        Some(HotKey::new(Some(m), code))
    }

    /// The keys as they are called: Win, Alt, C.
    pub fn parts(&self) -> Vec<String> {
        let mods = [(self.ctrl, "Ctrl"), (self.win, "Win"), (self.alt, "Alt"), (self.shift, "Shift")];
        mods.into_iter().filter(|m| m.0).map(|m| m.1.to_string()).chain([self.key.to_string()]).collect()
    }
}

/// A paired PC, as the settings keep it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct SavedPeer {
    id: String,
    name: String,
    key: String,
    tag: Secret,
    addr: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct ShareSettings {
    pub on: bool,
    pub shortcut: Shortcut,
    /// Where files arrive; empty means a folder in Downloads.
    pub folder: String,
    pub port: u16,
    /// Do not slow down for a full-screen program.
    pub full_speed: bool,
    /// This PC's own keys.
    key: Secret,
    peers: Vec<SavedPeer>,
    /// The PC that the shortcut sends to; empty: ask when there are several.
    pub shortcut_to: String,
    /// An entry in the right-click menu of files and folders.
    pub menu: bool,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self { on: false, shortcut: Shortcut::default(), folder: String::new(), port: PORT, full_speed: false, key: Secret::default(), peers: Vec::new(), shortcut_to: String::new(), menu: true }
    }
}

/// PCs with the same name get a number: a PC with a new Windows is another one.
fn tell_apart<'a>(names: impl Iterator<Item = &'a mut String>) {
    let mut seen: Vec<String> = Vec::new();
    for n in names {
        let before = seen.iter().filter(|x| **x == *n).count();
        seen.push(n.clone());
        if before > 0 {
            *n = format!("{n} ({})", before + 1);
        }
    }
}

impl ShareSettings {
    pub fn folder(&self) -> PathBuf {
        let p = PathBuf::from(self.folder.trim());
        if p.is_absolute() {
            return p;
        }
        disk::downloads().unwrap_or_else(std::env::temp_dir).join("Rigvane")
    }

    /// This PC's keys, made the first time. None when Windows gives no random numbers.
    fn keys(&mut self) -> Option<crypto::Keys> {
        if let Some(k) = crypto::Keys::from_hex(self.key.get()) {
            return Some(k);
        }
        // the other PCs know this one by the old keys
        self.peers.clear();
        let k = crypto::Keys::new()?;
        self.key = Secret(k.to_hex());
        Some(k)
    }

    fn peers(&self) -> Vec<Peer> {
        // (the id is the name of a folder)
        let good = |id: &str| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit());
        let read = |p: &SavedPeer| Some(Peer { id: Some(p.id.clone()).filter(|i| good(i))?, name: find::clean_name(&p.name)?, key: crypto::unhex(&p.key)?, tag: crypto::unhex(p.tag.get())?, addr: p.addr.parse().ok()? });
        self.peers.iter().filter_map(read).take(MOST_PCS).collect()
    }

    /// The ids and names of the paired PCs.
    pub fn pcs(&self) -> Vec<crate::explorer::Pc> {
        let mut v: Vec<_> = self.peers().into_iter().map(|p| (p.id, p.name)).collect();
        tell_apart(v.iter_mut().map(|p| &mut p.1));
        v
    }

    pub fn set_peers(&mut self, v: Vec<Peer>) {
        self.peers = v.into_iter().map(|p| SavedPeer { id: p.id, name: p.name, key: crypto::hex(&p.key), tag: Secret(crypto::hex(&p.tag)), addr: p.addr.to_string() }).collect();
    }

    /// What the link needs to start.
    pub fn config(&mut self) -> Option<Config> {
        let keys = self.keys()?;
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        Some(Config {
            name: std::env::var("COMPUTERNAME").ok().and_then(|n| find::clean_name(&n)).unwrap_or_else(|| "PC".into()),
            port: self.port,
            keys,
            peers: self.peers(),
            into: self.folder(),
            state: local.join("Rigvane").join("share"),
            full_speed: self.full_speed,
            at: std::net::Ipv4Addr::UNSPECIFIED,
            in_games: IN_GAMES,
        })
    }
}

/// An address as typed: `192.168.1.5`, with or without a port.
pub fn read_address(typed: &str, port: u16) -> Option<std::net::SocketAddr> {
    let typed = typed.trim();
    let with_port = typed.parse::<std::net::SocketAddrV4>().ok();
    with_port.or_else(|| Some(std::net::SocketAddrV4::new(typed.parse().ok()?, port))).map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};

    fn keys(ctrl: bool, alt: bool, shift: bool, win: bool) -> Shortcut {
        Shortcut { ctrl, alt, shift, win, key: 'C' }
    }

    #[test]
    fn the_default_shortcut_is_win_alt_c() {
        let s = Shortcut::default();
        assert_eq!(s.hotkey(), Some(HotKey::new(Some(Modifiers::META | Modifiers::ALT), Code::KeyC)));
        assert_eq!(s.parts(), ["Win", "Alt", "C"]);
        for key in Shortcut::KEYS.chars() {
            assert!(Shortcut { key, ..s.clone() }.hotkey().is_some(), "{key}");
        }
        assert!(Shortcut { key: 'ά', ..s }.hotkey().is_none());
    }

    #[test]
    fn ctrl_alt_alone_is_refused() {
        // AltGr, and AltGr+Shift
        assert!(!keys(true, true, false, false).allowed() && !keys(true, true, true, false).allowed());
        assert!(keys(true, true, false, true).allowed() && keys(true, false, true, false).allowed());
    }

    #[test]
    fn one_modifier_is_not_enough() {
        for s in [keys(false, false, false, false), keys(true, false, false, false), keys(false, false, false, true)] {
            assert!(s.hotkey().is_none());
        }
    }

    #[test]
    fn old_settings_have_it_off() {
        let s: Settings = ron::from_str("(scale: 1.5)").unwrap();
        assert!(!s.share.on && s.scale == 1.5 && s.share == ShareSettings::default());
        assert_eq!(s.share.port, 47820);
    }

    #[test]
    fn a_paired_pc_survives_the_settings_file() {
        let mut s = ShareSettings::default();
        let mine = s.config().unwrap().keys;
        let peer = Peer { id: "0123456789abcdef".into(), name: "ΦΟΡΗΤΟ".into(), key: [7; 32], tag: [200; 32], addr: "192.168.1.5:47820".parse().unwrap() };
        let other = Peer { id: "fedcba9876543210".into(), key: [8; 32], ..peer.clone() };
        // (as someone could write it into the file)
        let outside = Peer { id: r"..\..\Documents".into(), key: [9; 32], ..peer.clone() };
        s.set_peers(vec![peer.clone(), outside, other.clone()]);
        let text = ron::to_string(&s).unwrap();
        // neither secret is in the file as it is
        assert!(!text.contains(&crypto::hex(&mine.private)) && !text.contains(&crypto::hex(&peer.tag)));
        let mut back: ShareSettings = ron::from_str(&text).unwrap();
        let c = back.config().unwrap();
        assert!(c.keys == mine && c.peers == [peer, other]);
        // a file from another PC: its keys cannot be read, so the pairing is void
        back.key = Secret::default();
        let c = back.config().unwrap();
        assert!(c.keys != mine && c.peers.is_empty());
    }

    #[test]
    fn pcs_with_the_same_name_are_told_apart() {
        let pc = |i: u8, name: &str| Peer { id: format!("{i:016x}"), name: name.into(), key: [i; 32], tag: [i; 32], addr: "10.0.0.2:47820".parse().unwrap() };
        let mut s = ShareSettings::default();
        s.set_peers(vec![pc(1, "LAPTOP"), pc(2, "OFFICE"), pc(3, "LAPTOP")]);
        assert_eq!(s.pcs().into_iter().map(|p| p.1).collect::<Vec<_>>(), ["LAPTOP", "OFFICE", "LAPTOP (2)"]);
    }

    #[test]
    fn addresses_as_people_type_them() {
        let a = |s| read_address(s, 47820).map(|a| a.to_string());
        assert_eq!(a(" 192.168.1.5 ").as_deref(), Some("192.168.1.5:47820"));
        assert_eq!(a("192.168.1.5:5000").as_deref(), Some("192.168.1.5:5000"));
        for bad in ["", "laptop", "192.168.1", "192.168.1.5:99999"] {
            assert_eq!(a(bad), None);
        }
    }
}
