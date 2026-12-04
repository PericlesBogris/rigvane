//! One-time move from NetPulse (the app's old name): settings and autostart.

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

/// Bring settings and autostart over from NetPulse. Runs before the UI starts.
/// The stored GitHub token is dropped on the first save: `Settings` no longer
/// has that field, and unknown fields are ignored when loading.
pub fn run() {
    if let (Some(old), Some(new)) = (eframe::storage_dir("NetPulse"), eframe::storage_dir("VitalPane")) {
        let _ = import_settings(&old, &new);
    }
    let _ = crate::platform::migrate_autostart();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vitalpane-migrate-{name}-{}", std::process::id()));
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
