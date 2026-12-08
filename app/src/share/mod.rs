//! Send to PC: text, pictures and files to one paired PC on the same network.
//!
//! - `clip`: the Windows clipboard
//! - `crypto`: pairing and the encrypted connection
//! - `disk`: what Windows knows about files and folders
//! - `find`: finding the other PC on the network
//! - `incoming`, `outgoing`: the two ends of a transfer of files
//! - `names`: file names that come from the other PC
//! - `node`: the link between the two PCs, and everything that goes over it
//! - `wire`: the messages between the two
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
mod wire;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::secret::Secret;

pub use crypto::{clean_code, PairError};
#[cfg(test)]
pub use {find::Found, node::Interrupted};
pub use node::{Clip, Config, Host, Node, Notice, Pairing, Snapshot, Stop, Transfer, IN_GAMES};
pub use outgoing::SendError;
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

/// The paired PC, as the settings keep it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct SavedPeer {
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
    peer: Option<SavedPeer>,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self { on: false, shortcut: Shortcut::default(), folder: String::new(), port: PORT, full_speed: false, key: Secret::default(), peer: None }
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
        // the other PC knows this one by the old keys
        self.peer = None;
        let k = crypto::Keys::new()?;
        self.key = Secret(k.to_hex());
        Some(k)
    }

    fn peer(&self) -> Option<node::Peer> {
        let p = self.peer.as_ref()?;
        Some(node::Peer { name: find::clean_name(&p.name)?, key: crypto::unhex(&p.key)?, tag: crypto::unhex(p.tag.get())?, addr: p.addr.parse().ok()? })
    }

    pub fn set_peer(&mut self, p: Option<node::Peer>) {
        self.peer = p.map(|p| SavedPeer { name: p.name, key: crypto::hex(&p.key), tag: Secret(crypto::hex(&p.tag)), addr: p.addr.to_string() });
    }

    /// What the link needs to start.
    pub fn config(&mut self) -> Option<Config> {
        let keys = self.keys()?;
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        Some(Config {
            name: std::env::var("COMPUTERNAME").ok().and_then(|n| find::clean_name(&n)).unwrap_or_else(|| "PC".into()),
            port: self.port,
            keys,
            peer: self.peer(),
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
        let peer = node::Peer { name: "ΦΟΡΗΤΟ".into(), key: [7; 32], tag: [200; 32], addr: "192.168.1.5:47820".parse().unwrap() };
        s.set_peer(Some(peer.clone()));
        let text = ron::to_string(&s).unwrap();
        // neither secret is in the file as it is
        assert!(!text.contains(&crypto::hex(&mine.private)) && !text.contains(&crypto::hex(&peer.tag)));
        let mut back: ShareSettings = ron::from_str(&text).unwrap();
        let c = back.config().unwrap();
        assert!(c.keys == mine && c.peer == Some(peer));
        // a file from another PC: its keys cannot be read, so the pairing is void
        back.key = Secret::default();
        let c = back.config().unwrap();
        assert!(c.keys != mine && c.peer.is_none());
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
