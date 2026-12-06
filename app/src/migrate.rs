//! One-time move from the app's old names, VitalPane and before it NetPulse:
//! settings, autostart and the notification name.

use std::path::Path;

/// File eframe keeps the settings in, inside its storage directory.
const FILE: &str = "app.ron";

/// Copy the old settings file into the new storage directory, once: only when
/// the old file exists and the new one does not. Returns whether it copied.
pub fn import_settings(old_dir: &Path, new_dir: &Path) -> std::io::Result<bool> {
    let (old, new) = (old_dir.join(FILE), new_dir.join(FILE));
    if new.exists() || !old.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(new_dir)?;
    std::fs::copy(&old, &new)?;
    Ok(true)
}

/// The settings of the first old folder that has any, once: nothing when
/// `new_dir` already has its own. Returns which folder they came from.
pub fn import_first(old_dirs: &[&Path], new_dir: &Path) -> std::io::Result<Option<usize>> {
    if new_dir.join(FILE).exists() {
        return Ok(None);
    }
    for (i, old) in old_dirs.iter().enumerate() {
        if import_settings(old, new_dir)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Bring settings and autostart over from the old names. Runs before the UI
/// starts. Fields the app no longer has (NetPulse's GitHub token) are ignored
/// when loading and dropped on the first save.
pub fn run() {
    if let Some(new) = eframe::storage_dir("Rigvane") {
        let olds: Vec<_> = ["VitalPane", "NetPulse"].into_iter().filter_map(eframe::storage_dir).collect();
        let olds: Vec<&Path> = olds.iter().map(|p| p.as_path()).collect();
        let _ = import_first(&olds, &new);
    }
    let _ = crate::platform::migrate_autostart();
    crate::notify::forget_old_name();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn the_newest_old_name_wins() {
        let (vp, np, new) = (tmp("from-vp"), tmp("from-np"), tmp("to-rv"));
        std::fs::remove_dir_all(&new).unwrap();
        std::fs::write(vp.join(FILE), "vitalpane").unwrap();
        std::fs::write(np.join(FILE), "netpulse").unwrap();
        assert_eq!(import_first(&[&vp, &np], &new).unwrap(), Some(0));
        assert_eq!(std::fs::read_to_string(new.join(FILE)).unwrap(), "vitalpane");
    }

    #[test]
    fn netpulse_settings_come_over_when_there_are_no_vitalpane_ones() {
        let (vp, np, new) = (tmp("none-vp"), tmp("only-np"), tmp("to-rv2"));
        std::fs::remove_dir_all(&new).unwrap();
        std::fs::write(np.join(FILE), "netpulse").unwrap();
        assert_eq!(import_first(&[&vp, &np], &new).unwrap(), Some(1));
        assert_eq!(std::fs::read_to_string(new.join(FILE)).unwrap(), "netpulse");
        // and only once: the next start finds its own file
        std::fs::write(vp.join(FILE), "vitalpane").unwrap();
        assert_eq!(import_first(&[&vp, &np], &new).unwrap(), None);
        assert_eq!(std::fs::read_to_string(new.join(FILE)).unwrap(), "netpulse");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rigvane-migrate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn import_copies_when_new_missing() {
        let d = tmp("copy");
        let (old, new) = (d.join("old"), d.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("app.ron"), "X").unwrap();
        assert!(import_settings(&old, &new).unwrap());
        assert_eq!(std::fs::read_to_string(new.join("app.ron")).unwrap(), "X");
    }

    #[test]
    fn import_skips_when_new_exists() {
        let d = tmp("skip");
        let (old, new) = (d.join("old"), d.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("app.ron"), "X").unwrap();
        std::fs::write(new.join("app.ron"), "Y").unwrap();
        assert!(!import_settings(&old, &new).unwrap());
        assert_eq!(std::fs::read_to_string(new.join("app.ron")).unwrap(), "Y");
    }

    #[test]
    fn import_skips_when_old_missing() {
        let d = tmp("missing");
        assert!(!import_settings(&d.join("old"), &d.join("new")).unwrap());
    }
}
