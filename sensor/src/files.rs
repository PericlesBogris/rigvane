//! Copies Rigvane Sensor into Program Files and removes it again. Runs in the
//! elevated `--self-install` / `--self-uninstall` copy that Rigvane starts
//! from a temporary folder through UAC.

use std::path::Path;
use std::time::Duration;

pub const SENSOR_FILE: &str = "RigvaneSensor.exe";
pub const AMD_MODULE_FILE: &str = "AMDFamily17.bin";
pub const INTEL_MODULE_FILE: &str = "IntelMSR.bin";

/// The signed PawnIO modules embedded in the sensor: (file name, bytes).
/// Both are installed; the service loads the one for this PC's CPU.
pub const MODULES: [(&str, &[u8]); 2] = [
    (AMD_MODULE_FILE, include_bytes!("../../third_party/PawnIO/AMDFamily17.bin")),
    (INTEL_MODULE_FILE, include_bytes!("../../third_party/PawnIO/IntelMSR.bin")),
];

/// The module file for a CPU (the AMD one when the CPU is not supported, as before).
pub fn module_file(kind: Option<rigvane_proto::cpu::CpuKind>) -> &'static str {
    match kind {
        Some(rigvane_proto::cpu::CpuKind::Intel) => INTEL_MODULE_FILE,
        _ => AMD_MODULE_FILE,
    }
}

/// Files of ours in the install folder, temporary `.new` copies included.
/// Copy of the previous sensor kept during an upgrade.
pub const BACKUP_FILE: &str = "RigvaneSensor.old";

/// Files of ours in the install folder, temporary copies included.
const OURS: [&str; 9] = [
    SENSOR_FILE,
    AMD_MODULE_FILE,
    INTEL_MODULE_FILE,
    "RigvaneSensor.new",
    "AMDFamily17.new",
    "IntelMSR.new",
    BACKUP_FILE,
    "PawnIO_setup.exe",
    "PawnIO_setup.new",
];

/// Files of the sensor from before the app was renamed (VitalPane), in its
/// own folder (`OLD_INSTALL_DIR`).
const OLD_OURS: [&str; 9] = [
    "VitalPaneSensor.exe",
    AMD_MODULE_FILE,
    INTEL_MODULE_FILE,
    "VitalPaneSensor.new",
    "AMDFamily17.new",
    "IntelMSR.new",
    "VitalPaneSensor.old",
    "PawnIO_setup.exe",
    "PawnIO_setup.new",
];

/// True when `bytes` hash to `expected` (hex SHA-256, any case).
pub fn sha256_matches(bytes: &[u8], expected: &str) -> bool {
    !expected.is_empty() && rigvane_proto::sha256_hex(bytes).eq_ignore_ascii_case(expected.trim())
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
    remove_files(dir, &OURS)
}

/// The same for the folder of the old VitalPane Sensor.
pub fn remove_old_install_files(dir: &Path) -> std::io::Result<()> {
    remove_files(dir, &OLD_OURS)
}

fn remove_files(dir: &Path, ours: &[&str]) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for name in ours {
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
        let d = std::env::temp_dir().join(format!("rigvane-{name}-{}", std::process::id()));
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
    fn the_old_vitalpane_folder_loses_only_its_sensor_files() {
        let d = std::env::temp_dir().join(format!("rigvane-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for f in ["VitalPaneSensor.exe", "VitalPaneSensor.old", "AMDFamily17.bin", "IntelMSR.bin", "notes.txt"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        remove_old_install_files(&d).unwrap();
        for f in ["VitalPaneSensor.exe", "VitalPaneSensor.old", "AMDFamily17.bin", "IntelMSR.bin"] {
            assert!(!d.join(f).exists(), "{f}");
        }
        assert!(d.join("notes.txt").exists());
        std::fs::remove_dir_all(&d).unwrap();
        // emptied of our files, the folder goes too
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("VitalPaneSensor.exe"), b"x").unwrap();
        remove_old_install_files(&d).unwrap();
        assert!(!d.exists());
    }
    #[test]
    fn remove_deletes_empty_folder() {
        let d = temp_dir("empty");
        remove_install_files(&d).unwrap();
        assert!(!d.exists());
    }
    #[test]
    fn remove_missing_folder_is_ok() {
        assert!(remove_install_files(&std::env::temp_dir().join("rigvane-missing-folder-test")).is_ok());
    }
    #[test]
    fn write_replace_overwrites() {
        let d = std::env::temp_dir().join(format!("rigvane-wr-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(SENSOR_FILE);
        std::fs::write(&p, b"old").unwrap();
        write_replace(&p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert!(!d.join("RigvaneSensor.new").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn sha256_matches_only_the_right_bytes() {
        let h = rigvane_proto::sha256_hex(b"sensor");
        assert!(sha256_matches(b"sensor", &h));
        assert!(sha256_matches(b"sensor", &h.to_uppercase()));
        assert!(!sha256_matches(b"swapped", &h));
        assert!(!sha256_matches(b"sensor", ""));
    }
    #[test]
    fn modules_are_the_pinned_official_builds() {
        // PawnIO.Modules 0.2.12; see third_party/PawnIO/README.md
        let expected = [
            (AMD_MODULE_FILE, "dae74615761b78bdf064dfb3e136252ddcc6fc727d88f14738d0e5800d427a91"),
            (INTEL_MODULE_FILE, "30a5a302283de1e080dfee99e686eca91d7e53e911095cb91a320fb961f1ce12"),
        ];
        for ((name, bytes), (want_name, want_hash)) in MODULES.iter().zip(expected) {
            assert_eq!(*name, want_name);
            assert!(sha256_matches(bytes, want_hash), "{name}");
        }
    }
    #[test]
    fn each_cpu_gets_its_module() {
        use rigvane_proto::cpu::CpuKind;
        assert_eq!(module_file(Some(CpuKind::Intel)), "IntelMSR.bin");
        assert_eq!(module_file(Some(CpuKind::Amd17)), "AMDFamily17.bin");
        assert_eq!(module_file(None), "AMDFamily17.bin");
    }
}
