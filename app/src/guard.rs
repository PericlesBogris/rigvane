//! Keeps the settings safe from versions that cannot read them. Without this
//! the app would start with default settings and save them over the file, and
//! whatever was in it (the servers, the look) would be gone for good. That
//! happens when an older Rigvane starts (an old copy left to start with
//! Windows, say): it saves its defaults over a newer file it cannot read.

use std::collections::HashMap;
use std::path::Path;

use crate::settings::Settings;

const FILE: &str = "app.ron";
pub const KEPT: &str = "app.unreadable.ron";
/// The last settings file this version (or a newer one) saved.
pub const BACKUP: &str = "app.backup.ron";
/// A file that gave way to the backup.
pub const REPLACED: &str = "app.replaced.ron";

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    BackedUp,
    Restored,
}

/// Run before the app reads its settings. A file saved by Rigvane 1.5.1 or
/// later (it carries `saved_by`) is copied to `BACKUP`. A file without that
/// mark, or one that cannot be read, was last written by an older version:
/// when there is a backup, the file is put aside as `REPLACED` (or `KEPT`
/// when unreadable) and the backup takes its place. A missing file stays
/// missing, so removing the settings still starts afresh.
pub fn protect(dir: &Path) -> Outcome {
    let file = dir.join(FILE);
    let Ok(text) = std::fs::read_to_string(&file) else { return Outcome::Nothing };
    let stored = stored_settings(&text);
    if let Some(Ok(s)) = &stored {
        if !s.saved_by.is_empty() {
            return match std::fs::copy(&file, dir.join(BACKUP)) {
                Ok(_) => Outcome::BackedUp,
                Err(_) => Outcome::Nothing,
            };
        }
    }
    let unreadable = matches!(stored, Some(Err(_)));
    let backup_ok = std::fs::read_to_string(dir.join(BACKUP))
        .ok()
        .and_then(|b| stored_settings(&b))
        .is_some_and(|b| b.is_ok_and(|b| !b.saved_by.is_empty()));
    if unreadable {
        keep_unreadable(dir);
    }
    if !backup_ok {
        return Outcome::Nothing;
    }
    if !unreadable && std::fs::copy(&file, dir.join(REPLACED)).is_err() {
        return Outcome::Nothing;
    }
    match std::fs::copy(dir.join(BACKUP), &file) {
        Ok(_) => Outcome::Restored,
        Err(_) => Outcome::Nothing,
    }
}

/// The settings stored in the text of eframe's storage file: `None` when the
/// file holds none yet, `Some(Err)` when they are there but cannot be read.
pub fn stored_settings(file_text: &str) -> Option<Result<Settings, String>> {
    let map: HashMap<String, String> = match ron::from_str(file_text) {
        Ok(m) => m,
        Err(e) => return Some(Err(e.to_string())),
    };
    map.get(eframe::APP_KEY).map(|s| ron::from_str::<Settings>(s).map_err(|e| e.to_string()))
}

/// Copy an unreadable settings file aside before the app overwrites it.
/// Returns whether a copy was made.
pub fn keep_unreadable(dir: &Path) -> bool {
    let file = dir.join(FILE);
    let Ok(text) = std::fs::read_to_string(&file) else { return false };
    matches!(stored_settings(&text), Some(Err(_))) && std::fs::copy(&file, dir.join(KEPT)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_with(settings: &str) -> String {
        ron::to_string(&HashMap::from([(eframe::APP_KEY.to_string(), settings.to_string()), ("egui".to_string(), "()".to_string())])).unwrap()
    }
    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rigvane-guard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_the_settings_out_of_the_storage_file() {
        let text = file_with(&ron::to_string(&Settings { opacity: 0.4, ..Settings::default() }).unwrap());
        assert_eq!(stored_settings(&text).unwrap().unwrap().opacity, 0.4);
        assert!(stored_settings("{}").is_none());
        assert!(stored_settings(&file_with("(opacity:\"thick\")")).unwrap().is_err());
        assert!(stored_settings("{ \"app\": \"(cut off").unwrap().is_err());
    }
    #[test]
    fn an_unreadable_file_is_copied_aside_and_a_good_one_is_not() {
        let d = tmp("bad");
        let bad = file_with("(opacity:\"thick\")");
        std::fs::write(d.join(FILE), &bad).unwrap();
        assert!(keep_unreadable(&d));
        assert_eq!(std::fs::read_to_string(d.join(KEPT)).unwrap(), bad);
        let d = tmp("good");
        std::fs::write(d.join(FILE), file_with(&ron::to_string(&Settings::default()).unwrap())).unwrap();
        assert!(!keep_unreadable(&d) && !d.join(KEPT).exists());
        assert!(!keep_unreadable(&tmp("empty")));
    }
    fn saved(by: &str, opacity: f32) -> String {
        file_with(&ron::to_string(&Settings { saved_by: by.into(), opacity, ..Settings::default() }).unwrap())
    }
    fn opacity_in(path: &Path) -> f32 {
        stored_settings(&std::fs::read_to_string(path).unwrap()).unwrap().unwrap().opacity
    }

    #[test]
    fn a_file_this_app_saved_is_backed_up() {
        let d = tmp("backup");
        std::fs::write(d.join(FILE), saved("1.5.1", 0.4)).unwrap();
        assert_eq!(protect(&d), Outcome::BackedUp);
        assert_eq!(opacity_in(&d.join(BACKUP)), 0.4);
    }
    #[test]
    fn a_file_an_older_version_rewrote_gives_way_to_the_backup() {
        let d = tmp("older");
        std::fs::write(d.join(BACKUP), saved("1.5.1", 0.4)).unwrap();
        // an older version read nothing it knew and saved its defaults, without the mark
        let defaults = saved("", 0.88);
        std::fs::write(d.join(FILE), &defaults).unwrap();
        assert_eq!(protect(&d), Outcome::Restored);
        assert_eq!(opacity_in(&d.join(FILE)), 0.4);
        assert_eq!(std::fs::read_to_string(d.join(REPLACED)).unwrap(), defaults);
    }
    #[test]
    fn an_unreadable_file_gives_way_to_the_backup_and_is_kept() {
        let d = tmp("broken");
        std::fs::write(d.join(BACKUP), saved("1.5.1", 0.4)).unwrap();
        std::fs::write(d.join(FILE), "{ \"app\": \"(cut off").unwrap();
        assert_eq!(protect(&d), Outcome::Restored);
        assert_eq!(opacity_in(&d.join(FILE)), 0.4);
        assert_eq!(std::fs::read_to_string(d.join(KEPT)).unwrap(), "{ \"app\": \"(cut off");
    }
    #[test]
    fn without_a_backup_an_unmarked_file_is_left_alone() {
        // the first start after updating from a version without the mark
        let d = tmp("first");
        let old = saved("", 0.5);
        std::fs::write(d.join(FILE), &old).unwrap();
        assert_eq!(protect(&d), Outcome::Nothing);
        assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), old);
        assert!(!d.join(BACKUP).exists());
    }
    #[test]
    fn a_missing_file_is_not_brought_back() {
        // no file at all: a first start, or settings removed on purpose
        let d = tmp("missing");
        std::fs::write(d.join(BACKUP), saved("1.5.1", 0.4)).unwrap();
        assert_eq!(protect(&d), Outcome::Nothing);
        assert!(!d.join(FILE).exists());
    }
    #[test]
    fn fields_from_a_newer_version_are_skipped_not_fatal() {
        // a newer file may hold fields this version does not know: text, lists of names, maps
        let text = file_with("(opacity:0.4,saved_by_future:\"9.9.9\",future_list:[Net,Gpu,Moon],future_map:{\"a\":(x:1)})");
        assert_eq!(stored_settings(&text).unwrap().unwrap().opacity, 0.4);
    }
    #[test]
    fn saving_marks_the_file_with_this_version() {
        let mut s = Settings::default();
        assert!(s.saved_by.is_empty());
        s.stamp();
        assert_eq!(s.saved_by, env!("CARGO_PKG_VERSION"));
    }
    /// This PC's own file: `RIGVANE_FILE=<path to app.ron> cargo test -p rigvane real_file -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_file() {
        let text = std::fs::read_to_string(std::env::var("RIGVANE_FILE").unwrap()).unwrap();
        let s = stored_settings(&text).unwrap().unwrap();
        println!("style {:?}, theme {:?}, {} servers, order_card {:?}", s.style, s.theme, s.monitors.len(), s.order_card);
    }
}
