//! Copies VitalPane Sensor into Program Files and removes it again. Runs in the
//! elevated `--self-install` / `--self-uninstall` copy that VitalPane starts
//! from a temporary folder through UAC.

use std::path::Path;
use std::time::Duration;

pub const SENSOR_FILE: &str = "VitalPaneSensor.exe";
pub const MODULE_FILE: &str = "AMDFamily17.bin";

/// The signed AMDFamily17 PawnIO module, embedded in the sensor.
pub const MODULE_BIN: &[u8] = include_bytes!("../../third_party/PawnIO/AMDFamily17.bin");

/// Files of ours in the install folder, temporary `.new` copies included.
/// Copy of the previous sensor kept during an upgrade.
pub const BACKUP_FILE: &str = "VitalPaneSensor.old";

/// Files of ours in the install folder, temporary copies included.
const OURS: [&str; 7] = [SENSOR_FILE, MODULE_FILE, "VitalPaneSensor.new", "AMDFamily17.new", BACKUP_FILE, "PawnIO_setup.exe", "PawnIO_setup.new"];

/// True when `bytes` hash to `expected` (hex SHA-256, any case).
pub fn sha256_matches(bytes: &[u8], expected: &str) -> bool {
    !expected.is_empty() && vitalpane_proto::sha256_hex(bytes).eq_ignore_ascii_case(expected.trim())
}

/// Write via `<name>.new` and rename, retrying while the old file is in use.
pub fn write_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, bytes)?;
    let mut last = Ok(());
    for _ in 0..10 {
        last = std::fs::rename(&tmp, path);
        if last.is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let _ = std::fs::remove_file(&tmp);
    last
}

/// Delete only our files in `dir`, then `dir` itself if nothing else is left.
pub fn remove_install_files(dir: &Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for name in OURS {
        let p = dir.join(name);
        if p.exists() {
            std::fs::remove_file(&p)?;
        }
    }
    if std::fs::read_dir(dir)?.next().is_none() {
        std::fs::remove_dir(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vitalpane-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in OURS {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        d
    }
    #[test]
    fn remove_keeps_foreign_files() {
        let d = temp_dir("keep");
        std::fs::write(d.join("notes.txt"), b"user").unwrap();
        remove_install_files(&d).unwrap();
        assert!(d.join("notes.txt").exists());
        for f in OURS {
            assert!(!d.join(f).exists(), "{f}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn remove_deletes_empty_folder() {
        let d = temp_dir("empty");
        remove_install_files(&d).unwrap();
        assert!(!d.exists());
    }
    #[test]
    fn remove_missing_folder_is_ok() {
        assert!(remove_install_files(&std::env::temp_dir().join("vitalpane-missing-folder-test")).is_ok());
    }
    #[test]
    fn write_replace_overwrites() {
        let d = std::env::temp_dir().join(format!("vitalpane-wr-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(SENSOR_FILE);
        std::fs::write(&p, b"old").unwrap();
        write_replace(&p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert!(!d.join("VitalPaneSensor.new").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn sha256_matches_only_the_right_bytes() {
        let h = vitalpane_proto::sha256_hex(b"sensor");
        assert!(sha256_matches(b"sensor", &h));
        assert!(sha256_matches(b"sensor", &h.to_uppercase()));
        assert!(!sha256_matches(b"swapped", &h));
        assert!(!sha256_matches(b"sensor", ""));
    }
    #[test]
    fn module_is_embedded() {
        assert!(MODULE_BIN.len() > 1000);
    }
}
