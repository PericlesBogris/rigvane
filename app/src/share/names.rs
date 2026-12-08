//! File names that come from the other PC. They are not trusted: each part of
//! a path must be a plain name that Windows keeps as it is.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Ending of a file that has not arrived whole.
const PART: &str = ".rigvane-part";

/// Longest name Windows takes, in UTF-16 units.
const LONGEST: usize = 255;
/// Deepest path that is taken.
const DEEPEST: usize = 64;

/// Whether `part` is a name Windows uses exactly as written.
pub fn check(part: &str) -> bool {
    if part.is_empty() || part == "." || part == ".." || part.encode_utf16().count() > LONGEST {
        return false;
    }
    // Windows drops these at the end, so the name would mean another file
    if part.ends_with(['.', ' ']) {
        return false;
    }
    if part.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')) {
        return false;
    }
    !is_device(part)
}

/// Names that mean a device, also with an ending: `CON`, `nul.txt`.
fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or("").trim_end().to_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let digit = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    digit.is_some_and(|d| {
        let mut c = d.chars();
        matches!((c.next(), c.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
    })
}

/// A path as its parts, relative to the folder it goes to.
pub fn check_path(parts: &[String]) -> bool {
    (1..=DEEPEST).contains(&parts.len()) && parts.iter().all(|p| check(p))
}

/// What `name` is called while it arrives. Two names never share one, also
/// when they are too long for the ending.
pub fn part(name: &str) -> String {
    if name.encode_utf16().count() + PART.len() <= LONGEST {
        return format!("{name}{PART}");
    }
    // (to Windows, capital and small letters are the same)
    let hash: [u8; 32] = Sha256::digest(name.to_lowercase()).into();
    let tail = format!("~{}{PART}", &super::crypto::hex(&hash)[..12]);
    let mut stem = name.to_string();
    while stem.encode_utf16().count() + tail.len() > LONGEST && stem.pop().is_some() {}
    stem + &tail
}

/// `name` in `dir`, or `name (2)`, `name (3)`… when something is there,
/// also something that is still arriving.
pub fn free(dir: &Path, name: &str) -> PathBuf {
    let taken = |n: &str| dir.join(n).symlink_metadata().is_ok() || dir.join(part(n)).symlink_metadata().is_ok();
    if !taken(name) {
        return dir.join(name);
    }
    // the dot of ".gitignore" does not start an ending
    let (stem, end) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (2u32..100_000)
        .map(|i| {
            let tail = format!(" ({i}){end}");
            let mut stem = stem.to_string();
            while stem.encode_utf16().count() + tail.encode_utf16().count() > LONGEST && stem.pop().is_some() {}
            format!("{stem}{tail}")
        })
        .find(|n| !taken(n))
        .map(|n| dir.join(n))
        .unwrap_or_else(|| dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_windows_or_a_path_would_twist_are_refused() {
        let long = "a".repeat(256);
        for n in [
            "", ".", "..", "a/b", r"a\b", "C:", "a:b", "a*b", "a?", "a\"b", "a<b", "a>b", "a|b", "CON", "con.txt", "Aux", "nul", "PRN.tar.gz", "LPT1", "com9.log", "COM¹", "lpt³.txt", "CONIN$", "conout$", "CON .txt", "a.", "a ", "a\nb", "a\0b", "a\u{7f}b", &long,
        ] {
            assert!(!check(n), "{n:?}");
        }
    }

    #[test]
    fn greek_and_dotted_names_are_fine() {
        for n in ["Διακοπές 2026.mp4", ".gitignore", "a.b.c", "COM", "COM10", "CONSOLE.txt", "lpt", " a", "a (2).txt", "日本.txt", "🎮.png", &"a".repeat(255)] {
            assert!(check(n), "{n:?}");
        }
    }

    #[test]
    fn a_path_is_as_good_as_its_worst_part() {
        let p = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(check_path(&p(&["folder", "sub", "file.txt"])));
        assert!(!check_path(&p(&["folder", "..", "file.txt"])));
        assert!(!check_path(&[]));
        assert!(check_path(&vec!["a".to_string(); 64]));
        assert!(!check_path(&vec!["a".to_string(); 65]));
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("rigvane-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder.d")).unwrap();
        let name = |n: &str| free(&dir, n).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name("a.txt"), "a.txt");
        std::fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(name("a.txt"), "a (2).txt");
        assert_eq!(name("A.TXT"), "A (2).TXT");
        // one that is still arriving counts too
        std::fs::write(dir.join("a (2).txt.rigvane-part"), "").unwrap();
        assert_eq!(name("a.txt"), "a (3).txt");
        std::fs::write(dir.join(".gitignore"), "").unwrap();
        assert_eq!(name(".gitignore"), ".gitignore (2)");
        assert_eq!(name("folder.d"), "folder (2).d");
        // a long name stays within what Windows allows
        let long = format!("{}.txt", "α".repeat(251));
        std::fs::write(dir.join(&long), "").unwrap();
        let n = name(&long);
        assert!(check(&n) && n.ends_with(" (2).txt"), "{n}");
        assert!(check(&part(&long)) && part(&long).ends_with(PART));
        assert_eq!(part("a.txt"), "a.txt.rigvane-part");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_name_next_to_its_unfinished_part() {
        let dir = std::env::temp_dir().join(format!("rigvane-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!("{}.mp4", "a".repeat(245));
        std::fs::write(dir.join(part(&name)), "unfinished").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (d, n) = (dir.clone(), name.clone());
        std::thread::spawn(move || tx.send(free(&d, &n)));
        let got = rx.recv_timeout(std::time::Duration::from_secs(20));
        let _ = std::fs::remove_dir_all(&dir);
        let got = got.expect("still looking for a name");
        assert!(got.to_string_lossy().ends_with(" (2).mp4"));
        // also in other letters it is the same file to Windows
        assert_eq!(part(&name.to_uppercase()).to_lowercase(), part(&name).to_lowercase());
    }
}
