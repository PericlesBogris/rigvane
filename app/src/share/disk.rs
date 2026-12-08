//! What Windows knows about files and folders.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Windows' note that a file came from the internet is a short text.
const LONGEST_MARK: u64 = 4096;
const PLAIN_MARK: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";

/// Modified time in steps of 100 ns from 1970, as exact as Windows keeps it.
pub fn mtime(m: &std::fs::Metadata) -> i64 {
    let ticks = |d: Duration| i64::try_from(d.as_nanos() / 100).unwrap_or(0);
    match m.modified().map(|t| t.duration_since(UNIX_EPOCH)) {
        Ok(Ok(d)) => ticks(d),
        Ok(Err(before)) => -ticks(before.duration()),
        Err(_) => 0,
    }
}

pub fn set_mtime(f: &File, t: i64) {
    let d = Duration::from_micros(t.unsigned_abs() / 10) + Duration::from_nanos(t.unsigned_abs() % 10 * 100);
    let at: Option<SystemTime> = if t < 0 { UNIX_EPOCH.checked_sub(d) } else { UNIX_EPOCH.checked_add(d) };
    if let Some(at) = at {
        let _ = f.set_modified(at);
    }
}

/// For files that are read or written from the beginning to the end.
pub fn in_order(o: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(o, windows_sys::Win32::Storage::FileSystem::FILE_FLAG_SEQUENTIAL_SCAN);
    o
}

fn mark_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    s.into()
}

pub fn mark(p: &Path) -> Option<String> {
    let mut b = Vec::new();
    File::open(mark_path(p)).ok()?.take(LONGEST_MARK + 1).read_to_end(&mut b).ok()?;
    if b.len() as u64 > LONGEST_MARK {
        return Some(PLAIN_MARK.into());
    }
    Some(String::from_utf8_lossy(&b).into_owned())
}

pub fn set_mark(p: &Path, mark: &str) {
    // (three bytes for what was one, at most, when it was no UTF-8)
    let mark = if mark.len() as u64 > LONGEST_MARK * 3 { PLAIN_MARK } else { mark };
    let _ = std::fs::write(mark_path(p), mark);
}

/// Write a small file so that it is there whole or not at all.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut w = io::BufWriter::new(File::create(&tmp)?);
    serde_json::to_writer(&mut w, value)?;
    w.flush()?;
    drop(w);
    std::fs::rename(&tmp, path)
}

#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain([0]).collect()
}

/// The path in the form that may be longer than 260 characters.
#[cfg(windows)]
fn long(p: &Path) -> Vec<u16> {
    use std::path::{Component, Prefix};
    let verbatim = match p.components().next() {
        Some(Component::Prefix(x)) if p.is_absolute() => match x.kind() {
            Prefix::Disk(_) => Some((r"\\?\", p.as_os_str().to_owned())),
            Prefix::UNC(..) => p.to_str().and_then(|s| s.get(2..)).map(|s| (r"\\?\UNC\", s.into())),
            _ => None,
        },
        _ => None,
    };
    match verbatim {
        Some((pre, rest)) => {
            let mut s = std::ffi::OsString::from(pre);
            s.push(rest);
            // (this form takes no forward slashes)
            wide(Path::new(&s)).into_iter().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).collect()
        }
        None => wide(p),
    }
}

/// Rename, but never over something that is there.
#[cfg(windows)]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    match unsafe { MoveFileExW(long(from).as_ptr(), long(to).as_ptr(), 0) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from)
}

/// Bytes this user may still write in the folder.
#[cfg(windows)]
pub fn free_space(dir: &Path) -> Option<u64> {
    let mut free = 0;
    let mut dir = dir.as_os_str().to_owned();
    dir.push("\\");
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide(Path::new(&dir)).as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(_dir: &Path) -> Option<u64> {
    None
}

/// The user's Downloads folder, also when it was moved.
#[cfg(windows)]
pub fn downloads() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    unsafe {
        let mut p = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut p);
        let path = (hr >= 0 && !p.is_null()).then(|| {
            let n = (0..).take_while(|&i| *p.add(i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, n)))
        });
        CoTaskMemFree(p as *const _);
        path
    }
}

#[cfg(not(windows))]
pub fn downloads() -> Option<PathBuf> {
    None
}

/// A folder for one test, deleted at its end.
#[cfg(test)]
pub struct Temp(pub PathBuf);

#[cfg(test)]
impl Temp {
    pub fn new(name: &str) -> Temp {
        let p = std::env::temp_dir().join(format!("rigvane-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}

#[cfg(test)]
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_replaces_nothing() {
        let t = Temp::new("rename");
        let (a, b) = (t.0.join("a"), t.0.join("b"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert_eq!(rename_new(&a, &b).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        // also where paths are longer than 260 characters
        let deep = t.0.join("x".repeat(200)).join("y".repeat(200));
        std::fs::create_dir_all(&deep).unwrap();
        rename_new(&a, &deep.join("c")).unwrap();
        assert_eq!(std::fs::read(deep.join("c")).unwrap(), b"a");
    }

    #[test]
    fn times_are_kept_exactly() {
        let t = Temp::new("times");
        let p = t.0.join("a");
        let f = File::create(&p).unwrap();
        for at in [17_000_000_000_000_007, 1, 0, -50_000_000_000_003] {
            set_mtime(&f, at);
            assert_eq!(mtime(&p.metadata().unwrap()), at);
        }
        // nonsense from the network does no harm
        set_mtime(&f, i64::MIN);
        set_mtime(&f, i64::MAX);
    }

    #[test]
    fn windows_answers() {
        assert!(free_space(&std::env::temp_dir()).is_some_and(|f| f > 0));
        assert!(downloads().is_some_and(|d| d.is_absolute()));
    }
}
