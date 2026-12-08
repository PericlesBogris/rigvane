//! The messages between the two PCs. The first byte says how the rest is
//! written: JSON for everything but the contents of files and the clipboard.

use serde::{Deserialize, Serialize};

/// Version of this protocol, in the greeting and before the encryption.
pub const VERSION: u8 = 1;
/// The most one encrypted message can carry (Noise: 65,535 with its 16-byte tag).
pub const MAX_PLAIN: usize = 65_519;
/// Contents per message.
pub const CHUNK: usize = 61_440;
/// A transfer goes on from a whole number of these.
pub const BLOCK: u64 = 1 << 20;

const JSON: u8 = 0;
const CLIP_DATA: u8 = 1;
const DATA: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    /// UTF-8
    Text,
    /// A Windows DIB: header and pixels
    Picture,
}

/// Why a transfer was not taken, or ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Why {
    NoSpace { need: u64, free: u64 },
    BadName,
    /// The other PC no longer knows this transfer.
    Unknown,
    /// Contents that do not match, twice.
    Damaged,
    Disk(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Msg {
    /// First message both ways; it proves the link.
    Hello { version: u8, name: String },
    Ping,
    /// A full-screen program is in front here: send files slower.
    Slow(bool),
    Forget,
    /// Both ways right after pairing. `tag` comes from the PC that typed the code.
    Meet { name: String, port: u16, tag: String },
    /// Text or a picture, its contents in `ClipData`.
    Clip { kind: ClipKind, size: u64, private: bool },
    /// The text or picture is on the clipboard, or could not be put there.
    ClipOk(bool),
    /// A transfer of files. New: its entries follow, then `OfferEnd`.
    Offer { id: String, files: u32, bytes: u64 },
    Entry { path: Vec<String>, dir: bool, size: u64, mtime: i64 },
    OfferEnd,
    /// Go on with a transfer whose entries the other PC has.
    Again { id: String },
    /// The answer to `OfferEnd` and `Again`: send from here, but not before
    /// `Ready`. Meanwhile both read again what is already there.
    Resume { id: String, index: u32, offset: u64 },
    Ready { id: String },
    Refuse { id: String, why: Why },
    /// Contents of entry `index` follow, from `offset`. `mark` is Windows' note
    /// that the file came from the internet.
    FileStart { index: u32, offset: u64, size: u64, mtime: i64, mark: Option<String> },
    FileEnd { index: u32, sha256: String },
    /// Entry `index` does not come: it is gone, or could not be read.
    Skip { index: u32 },
    /// It did not arrive as it was sent: go on from its beginning.
    FileBad { index: u32 },
    /// Everything has arrived.
    Done { id: String },
    Cancel { id: String },
    /// The sender cannot go on now; it may later.
    Pause { id: String },
    #[serde(skip)]
    ClipData(Vec<u8>),
    #[serde(skip)]
    Data(Vec<u8>),
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, body) = match self {
            Msg::ClipData(b) => (CLIP_DATA, b),
            Msg::Data(b) => (DATA, b),
            m => {
                let mut out = vec![JSON];
                // (writing plain data into memory does not fail)
                let _ = serde_json::to_writer(&mut out, m);
                return out;
            }
        };
        let mut out = Vec::with_capacity(body.len() + 1);
        out.push(kind);
        out.extend_from_slice(body);
        out
    }

    /// None for anything that is not a message of this version.
    pub fn decode(b: &[u8]) -> Option<Msg> {
        let (kind, body) = b.split_first()?;
        match *kind {
            JSON => serde_json::from_slice(body).ok(),
            CLIP_DATA => Some(Msg::ClipData(body.to_vec())),
            DATA => Some(Msg::Data(body.to_vec())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_survives_the_trip() {
        let id = || "00ff".to_string();
        for m in [
            Msg::Hello { version: 1, name: "ΓΡΑΦΕΙΟ".into() },
            Msg::Ping,
            Msg::Slow(true),
            Msg::Forget,
            Msg::Meet { name: "a".into(), port: 47820, tag: "00".into() },
            Msg::Clip { kind: ClipKind::Picture, size: 5, private: true },
            Msg::ClipOk(true),
            Msg::Pause { id: id() },
            Msg::Offer { id: id(), files: 2, bytes: u64::MAX },
            Msg::Entry { path: vec!["φ".into(), "a \"b\".txt".into()], dir: false, size: 7, mtime: -5 },
            Msg::OfferEnd,
            Msg::Again { id: id() },
            Msg::Resume { id: id(), index: 1, offset: BLOCK },
            Msg::Refuse { id: id(), why: Why::NoSpace { need: 2, free: 1 } },
            Msg::FileStart { index: 0, offset: 0, size: 3, mtime: 1, mark: Some("[ZoneTransfer]\r\nZoneId=3".into()) },
            Msg::FileEnd { index: 0, sha256: "ab".into() },
            Msg::Ready { id: id() },
            Msg::FileBad { index: 0 },
            Msg::Done { id: id() },
            Msg::Cancel { id: id() },
            Msg::ClipData(vec![0, 1, 2]),
            Msg::Data(vec![]),
            Msg::Data(vec![7; CHUNK]),
        ] {
            let b = m.encode();
            assert!(b.len() <= MAX_PLAIN);
            assert_eq!(Msg::decode(&b).as_ref(), Some(&m));
        }
    }

    #[test]
    fn garbage_is_no_message() {
        for b in [&b""[..], b"\x00", b"\x00{", b"\x00{\"Nope\":1}", b"\x03abc", b"\xff", b"\x00\"Data\"", b"{}"] {
            assert_eq!(Msg::decode(b), None, "{b:?}");
        }
    }
}
