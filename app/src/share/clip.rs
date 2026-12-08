//! The Windows clipboard: what is on it to send, and putting there what arrives.

use std::path::PathBuf;

use super::partner::{limit, Clip};
use super::wire::ClipKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Files(Vec<PathBuf>),
    Clip(Clip),
    /// There is something, but too much of it.
    TooBig,
}

// ------------------------------------------------------------------ layouts

/// A `DROPFILES` header, then the paths, each with a zero, and one zero more.
fn file_list(files: &[PathBuf]) -> Vec<u8> {
    let mut b = Vec::new();
    // offset of the list, a point, not in a window's frame, UTF-16
    for v in [20u32, 0, 0, 0, 1] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for f in files {
        f.as_os_str().encode_wide().chain([0]).for_each(|c| b.extend_from_slice(&c.to_le_bytes()));
    }
    b.extend_from_slice(&[0, 0]);
    b
}

fn read_file_list(b: &[u8]) -> Option<Vec<PathBuf>> {
    let list = b.get(u32_at(b, 0)? as usize..)?;
    let units: Vec<u16> = if u32_at(b, 16)? != 0 {
        utf16(list)
    } else {
        // an old program, with one byte per character
        list.iter().map(|&c| c as u16).collect()
    };
    let v: Vec<PathBuf> = units.split(|&c| c == 0).take_while(|p| !p.is_empty()).map(|p| std::ffi::OsString::from_wide(p).into()).collect();
    (!v.is_empty()).then_some(v)
}

fn utf16(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Whether a picture from the other PC is what its header says. The program
/// that pastes it may not check.
pub fn dib_ok(b: &[u8]) -> bool {
    dib_size(b).is_some_and(|n| n <= b.len() as u64)
}

/// The size of a picture without compression, by its header.
fn dib_size(b: &[u8]) -> Option<u64> {
    const PLAIN: u32 = 0;
    const MASKS: u32 = 3;
    let header = u32_at(b, 0)?;
    let (w, h) = (u32_at(b, 4)? as i32, u32_at(b, 8)? as i32);
    let (planes, bits) = (u32_at(b, 12)? & 0xffff, u32_at(b, 12)? >> 16);
    let (packing, colors) = (u32_at(b, 16)?, u32_at(b, 32)?);
    let most = 1 << 16;
    if ![40, 108, 124].contains(&header) || w <= 0 || w > most || h == 0 || h.unsigned_abs() > most as u32 || planes != 1 {
        return None;
    }
    let table = match (bits, packing) {
        (1 | 4 | 8, PLAIN) if colors <= 1 << bits => if colors == 0 { 1 << bits } else { colors },
        (16 | 24 | 32, PLAIN) | (16 | 32, MASKS) if colors <= 256 => colors,
        _ => return None,
    };
    let masks = if packing == MASKS && header == 40 { 12 } else { 0 };
    let line = (w as u64 * bits as u64).div_ceil(32) * 4;
    Some(header as u64 + masks + table as u64 * 4 + line * h.unsigned_abs() as u64)
}

// ------------------------------------------------------------------ Windows

#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};
#[cfg(windows)]
pub use win::{read, stamp, write, write_files};

#[cfg(windows)]
mod win {
    use std::sync::Mutex;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};

    use super::*;

    const DIB: u32 = 8;
    const TEXT: u32 = 13;
    const FILES: u32 = 15;

    /// "Not for the clipboard history", in the ways programs say it.
    const EXCLUDE: &str = "ExcludeClipboardContentFromMonitorProcessing";
    const HISTORY: &str = "CanIncludeInClipboardHistory";
    const CLOUD: &str = "CanUploadToCloudClipboard";
    const EFFECT: &str = "Preferred DropEffect";
    const MOVE: u32 = 2;

    fn format(name: &str) -> u32 {
        let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
        unsafe { RegisterClipboardFormatW(w.as_ptr()) }
    }

    /// The clipboard, open until dropped. One thread of ours at a time.
    struct Open(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl Open {
        fn new() -> Option<Open> {
            static ONE: Mutex<()> = Mutex::new(());
            let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
            // another program may have it for a moment
            for _ in 0..30 {
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Some(Open(guard));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            None
        }

        fn has(&self, format: u32) -> bool {
            unsafe { IsClipboardFormatAvailable(format) != 0 }
        }

        /// The contents in this format: `Err` when there are more than `most` bytes.
        fn get(&self, format: u32, most: u64) -> Option<Result<Vec<u8>, ()>> {
            if !self.has(format) {
                return None;
            }
            unsafe {
                let h = GetClipboardData(format);
                if h.is_null() {
                    return None;
                }
                let n = GlobalSize(h);
                if n as u64 > most {
                    return Some(Err(()));
                }
                let p = GlobalLock(h) as *const u8;
                if p.is_null() {
                    return None;
                }
                let b = std::slice::from_raw_parts(p, n).to_vec();
                GlobalUnlock(h);
                Some(Ok(b))
            }
        }

        fn put(&self, format: u32, b: &[u8]) -> bool {
            unsafe {
                let h = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1));
                if h.is_null() {
                    return false;
                }
                let p = GlobalLock(h) as *mut u8;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
                    GlobalUnlock(h);
                    if !SetClipboardData(format, h).is_null() {
                        // it belongs to Windows now
                        return true;
                    }
                }
                GlobalFree(h);
                false
            }
        }

        fn private(&self) -> bool {
            let zero = |name| matches!(self.get(format(name), 64), Some(Ok(b)) if u32_at(&b, 0) == Some(0));
            self.has(format(EXCLUDE)) || zero(HISTORY)
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }

    /// What can be sent: files, or else text, or else a picture.
    pub fn read() -> Option<Content> {
        let c = Open::new()?;
        if let Some(Ok(b)) = c.get(FILES, 256 << 20) {
            if let Some(v) = read_file_list(&b) {
                return Some(Content::Files(v));
            }
        }
        let private = c.private();
        match c.get(TEXT, limit(ClipKind::Text) * 2) {
            Some(Ok(b)) => {
                let units = utf16(&b);
                let s = String::from_utf16_lossy(units.split(|&c| c == 0).next().unwrap_or_default());
                if !s.is_empty() {
                    return Some(Content::Clip(Clip { kind: ClipKind::Text, bytes: s.into(), private }));
                }
            }
            Some(Err(())) => return Some(Content::TooBig),
            None => {}
        }
        match c.get(DIB, limit(ClipKind::Picture))? {
            Ok(bytes) => dib_ok(&bytes).then_some(Content::Clip(Clip { kind: ClipKind::Picture, bytes, private })),
            Err(()) => Some(Content::TooBig),
        }
    }

    pub fn write(clip: &Clip) -> bool {
        let (f, b) = match clip.kind {
            ClipKind::Text => {
                let Ok(s) = std::str::from_utf8(&clip.bytes) else { return false };
                (TEXT, s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
            }
            ClipKind::Picture if dib_ok(&clip.bytes) => (DIB, clip.bytes.clone()),
            ClipKind::Picture => return false,
        };
        let Some(c) = Open::new() else { return false };
        unsafe { EmptyClipboard() };
        // the marks first, so that nobody sees the contents without them
        if clip.private {
            for name in [EXCLUDE, HISTORY, CLOUD] {
                c.put(format(name), &0u32.to_le_bytes());
            }
        }
        c.put(f, &b)
    }

    /// Files that the user can paste in a folder, which moves them there.
    pub fn write_files(files: &[PathBuf]) -> bool {
        let Some(c) = Open::new() else { return false };
        unsafe { EmptyClipboard() };
        c.put(format(EFFECT), &MOVE.to_le_bytes()) && c.put(FILES, &file_list(files))
    }

    /// Changes with every change of the clipboard.
    pub fn stamp() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_list_survives_the_trip() {
        let v: Vec<PathBuf> = [r"C:\Users\x\Διακοπές 2026.mp4", r"D:\a"].map(PathBuf::from).into();
        let b = file_list(&v);
        assert_eq!(read_file_list(&b), Some(v));
        // the zeros at the end may be missing
        assert_eq!(read_file_list(&b[..b.len() - 4]).map(|v| v.len()), Some(2));
        for n in 0..22 {
            assert_eq!(read_file_list(&b[..n]), None);
        }
        let mut far = b.clone();
        far[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(read_file_list(&far), None);
    }

    fn dib(w: i32, h: i32, bits: u16, packing: u32, colors: u32, rest: usize) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(40u32.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(bits.to_le_bytes());
        for v in [packing, 0, 0, 0, colors, 0] {
            b.extend(v.to_le_bytes());
        }
        b.resize(40 + rest, 7);
        b
    }

    #[test]
    fn a_picture_with_a_wrong_header_is_refused() {
        // lines are filled up to four bytes
        assert!(dib_ok(&dib(3, 2, 24, 0, 0, 24)) && !dib_ok(&dib(3, 2, 24, 0, 0, 23)));
        assert!(dib_ok(&dib(3, -2, 32, 3, 0, 36)) && !dib_ok(&dib(3, -2, 32, 3, 0, 35)));
        assert!(dib_ok(&dib(1, 1, 8, 0, 0, 1028)) && !dib_ok(&dib(1, 1, 8, 0, 0, 1027)));
        for b in [dib(0, 1, 24, 0, 0, 99), dib(-1, 1, 24, 0, 0, 99), dib(1, 0, 24, 0, 0, 99), dib(1, i32::MIN, 32, 0, 0, 99), dib(i32::MAX, i32::MAX, 32, 0, 0, 99), dib(1, 1, 7, 0, 0, 99), dib(1, 1, 32, 5, 0, 99), dib(1, 1, 8, 1, 0, 2000), dib(1, 1, 32, 0, u32::MAX, 99), dib(1, 1, 8, 0, 257, 2000)] {
            assert!(!dib_ok(&b));
        }
        for n in 0..40 {
            assert!(!dib_ok(&dib(1, 1, 24, 0, 0, 4)[..n]));
        }
    }

    /// With the real functions, but on a clipboard of its own: each window
    /// station has one. By hand and alone, as it moves the whole process there.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn clipboard_round_trip() {
        use windows_sys::Win32::System::StationsAndDesktops::{CreateWindowStationW, GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation, UOI_NAME};
        let name = || unsafe {
            let mut b = [0u16; 128];
            GetUserObjectInformationW(GetProcessWindowStation() as _, UOI_NAME, b.as_mut_ptr() as _, 256, std::ptr::null_mut());
            String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap())
        };
        unsafe {
            let ws = CreateWindowStationW(std::ptr::null(), 0, 0x37f, std::ptr::null());
            assert!(!ws.is_null() && SetProcessWindowStation(ws) != 0, "{}", std::io::Error::last_os_error());
        }
        assert!(!name().is_empty() && name() != "WinSta0", "this is the user's clipboard");
        for private in [false, true] {
            for c in [Clip { kind: ClipKind::Text, bytes: "Καλημέρα\r\n🎮".into(), private }, Clip { kind: ClipKind::Picture, bytes: dib(3, 2, 24, 0, 0, 24), private }] {
                let before = stamp();
                assert!(write(&c));
                assert_ne!(stamp(), before);
                assert_eq!(read(), Some(Content::Clip(c)));
            }
        }
        let v = vec![PathBuf::from(r"C:\α.txt"), PathBuf::from(r"C:\b")];
        assert!(write_files(&v));
        assert_eq!(read(), Some(Content::Files(v)));
        assert!(!write(&Clip { kind: ClipKind::Picture, bytes: vec![0; 50], private: false }));
    }
}
