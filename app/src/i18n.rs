//! Interface language.
//!
//! Texts are written in place as `t("English", "Ελληνικά")`. Every other
//! language has a table in `locales/`, keyed by the English text; a text
//! missing from a table shows in English. To add a language, add a variant
//! here and a file in `locales/` (see CONTRIBUTING.md).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[path = "locales/mod.rs"]
mod locales;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    En,
    El,
    De,
    Fr,
    Es,
    It,
    Pt,
    Pl,
    Tr,
    Ru,
    Uk,
}

impl Lang {
    pub const ALL: [Lang; 11] = [Lang::En, Lang::De, Lang::El, Lang::Es, Lang::Fr, Lang::It, Lang::Pl, Lang::Pt, Lang::Ru, Lang::Tr, Lang::Uk];

    /// The language's own name, the same in every interface language.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::El => "Ελληνικά",
            Lang::De => "Deutsch",
            Lang::Fr => "Français",
            Lang::Es => "Español",
            Lang::It => "Italiano",
            Lang::Pt => "Português (Brasil)",
            Lang::Pl => "Polski",
            Lang::Tr => "Türkçe",
            Lang::Ru => "Русский",
            Lang::Uk => "Українська",
        }
    }

    /// Two-letter code: "en", "el", "de"…
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::El => "el",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::It => "it",
            Lang::Pt => "pt",
            Lang::Pl => "pl",
            Lang::Tr => "tr",
            Lang::Ru => "ru",
            Lang::Uk => "uk",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code().eq_ignore_ascii_case(code.trim()))
    }

    /// The language for a Windows language ID (`GetUserDefaultUILanguage`),
    /// judged by its primary language; English when there is no table for it.
    pub fn from_windows(langid: u16) -> Lang {
        match langid & 0x3ff {
            0x08 => Lang::El,
            0x07 => Lang::De,
            0x0c => Lang::Fr,
            0x0a => Lang::Es,
            0x10 => Lang::It,
            0x16 => Lang::Pt,
            0x15 => Lang::Pl,
            0x1f => Lang::Tr,
            0x19 => Lang::Ru,
            0x22 => Lang::Uk,
            _ => Lang::En,
        }
    }

    /// The table for this language, keyed by the English text.
    fn table(self) -> Option<&'static [(&'static str, &'static str)]> {
        match self {
            Lang::En | Lang::El => None,
            Lang::De => Some(locales::de::TEXTS),
            Lang::Fr => Some(locales::fr::TEXTS),
            Lang::Es => Some(locales::es::TEXTS),
            Lang::It => Some(locales::it::TEXTS),
            Lang::Pt => Some(locales::pt::TEXTS),
            Lang::Pl => Some(locales::pl::TEXTS),
            Lang::Tr => Some(locales::tr::TEXTS),
            Lang::Ru => Some(locales::ru::TEXTS),
            Lang::Uk => Some(locales::uk::TEXTS),
        }
    }
}

#[cfg(not(test))]
static CURRENT: AtomicU8 = AtomicU8::new(0);
// each test has its own language: they run at the same time
#[cfg(test)]
thread_local!(static CURRENT: AtomicU8 = const { AtomicU8::new(0) });

pub fn set(lang: Lang) {
    let to = |c: &AtomicU8| c.store(lang as u8, Ordering::Relaxed);
    #[cfg(not(test))]
    to(&CURRENT);
    #[cfg(test)]
    CURRENT.with(to);
}

pub fn lang() -> Lang {
    let of = |c: &AtomicU8| c.load(Ordering::Relaxed);
    #[cfg(not(test))]
    let n = of(&CURRENT);
    #[cfg(test)]
    let n = CURRENT.with(of);
    Lang::ALL.into_iter().find(|l| *l as u8 == n).unwrap_or_default()
}

/// The text for the current language.
pub fn t(en: &'static str, el: &'static str) -> &'static str {
    pick(lang(), en, el)
}

pub fn pick(lang: Lang, en: &'static str, el: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::El => el,
        other => lookup(other, en).unwrap_or(en),
    }
}

fn lookup(lang: Lang, en: &str) -> Option<&'static str> {
    static MAPS: OnceLock<HashMap<Lang, HashMap<&'static str, &'static str>>> = OnceLock::new();
    let maps = MAPS.get_or_init(|| Lang::ALL.into_iter().filter_map(|l| Some((l, l.table()?.iter().copied().collect()))).collect());
    maps.get(&lang)?.get(en).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn default_is_english() {
        assert_eq!(Lang::default(), Lang::En);
    }
    #[test]
    fn pick_by_language() {
        assert_eq!(pick(Lang::En, "Settings", "Ρυθμίσεις"), "Settings");
        assert_eq!(pick(Lang::El, "Settings", "Ρυθμίσεις"), "Ρυθμίσεις");
        assert_eq!(pick(Lang::De, "Settings", "Ρυθμίσεις"), "Einstellungen");
        assert_eq!(pick(Lang::Ru, "Settings", "Ρυθμίσεις"), "Настройки");
    }
    #[test]
    fn a_text_missing_from_a_table_shows_in_english() {
        assert_eq!(pick(Lang::Fr, "not a text of the app", "όχι"), "not a text of the app");
    }
    #[test]
    fn every_language_survives_the_current_language_store() {
        for l in Lang::ALL {
            set(l);
            assert_eq!(lang(), l);
        }
        set(Lang::En);
    }
    #[test]
    fn windows_language_ids() {
        assert_eq!(Lang::from_windows(0x0407), Lang::De); // de-DE
        assert_eq!(Lang::from_windows(0x0807), Lang::De); // de-CH
        assert_eq!(Lang::from_windows(0x0416), Lang::Pt); // pt-BR
        assert_eq!(Lang::from_windows(0x0408), Lang::El);
        assert_eq!(Lang::from_windows(0x0422), Lang::Uk);
        assert_eq!(Lang::from_windows(0x0409), Lang::En);
        assert_eq!(Lang::from_windows(0x0411), Lang::En); // Japanese: no table yet
    }
    #[test]
    fn serde_names() {
        assert_eq!(serde_json::to_string(&Lang::El).unwrap(), "\"El\"");
        assert_eq!(serde_json::from_str::<Lang>("\"En\"").unwrap(), Lang::En);
        assert_eq!(serde_json::from_str::<Lang>("\"El\"").unwrap(), Lang::El);
    }
    /// The settings file is RON, where a language is written `El`, not `"El"`.
    /// (Reading it as a string failed there and reset every setting at each start.)
    #[test]
    fn reads_what_the_settings_file_holds() {
        assert_eq!(ron::to_string(&Lang::El).unwrap(), "El");
        for l in Lang::ALL {
            assert_eq!(ron::from_str::<Lang>(&ron::to_string(&l).unwrap()).unwrap(), l);
        }
    }

    /// Every English text the app passes to `t(…)` or `tr(…)`, read from the sources.
    pub(crate) fn source_texts() -> BTreeSet<String> {
        source_pairs().into_keys().collect()
    }

    /// Each English text with the Greek next to it in the code.
    fn source_pairs() -> BTreeMap<String, String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut out = BTreeMap::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".rs") || name == "i18n.rs" {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            out.extend(texts_in(&src));
        }
        out
    }

    /// The two string literals of each `t(` / `tr(` call in `src`.
    fn texts_in(src: &str) -> Vec<(String, String)> {
        let b = src.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            let call = if src[i..].starts_with("tr(") {
                Some(3)
            } else if src[i..].starts_with("t(") {
                Some(2)
            } else {
                None
            };
            let ident_before = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.' || b[i - 1] == b':');
            if let (Some(n), false) = (call, ident_before) {
                let mut j = i + n;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < b.len() && b[j] == b'"' {
                    let (en, mut end) = literal(src, j);
                    while end < b.len() && (b[end].is_ascii_whitespace() || b[end] == b',') {
                        end += 1;
                    }
                    let el = if end < b.len() && b[end] == b'"' {
                        let (el, e2) = literal(src, end);
                        end = e2;
                        el
                    } else {
                        String::new()
                    };
                    out.push((en, el));
                    i = end;
                    continue;
                }
            }
            i += src[i..].chars().next().map_or(1, |c| c.len_utf8());
        }
        out
    }

    /// The value of the string literal whose opening quote is at `start`, and where it ends.
    fn literal(src: &str, start: usize) -> (String, usize) {
        let mut s = String::new();
        let mut it = src[start + 1..].char_indices();
        while let Some((k, c)) = it.next() {
            match c {
                '"' => return (s, start + 1 + k + 1),
                '\\' => match it.next().map(|(_, e)| e) {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some('\'') => s.push('\''),
                    Some(other) => panic!("escape \\{other} in a t() text: add it to the test's parser"),
                    None => break,
                },
                c => s.push(c),
            }
        }
        panic!("unterminated text at byte {start}");
    }

    #[test]
    fn the_source_reader_finds_texts() {
        let v = texts_in("let a = t(\"Hello \\\"you\\\"\", \"x\"); b.t(\"no\"); alert(\"no\"); tr(\n  \"Two\", \"y\")");
        assert_eq!(v, vec![("Hello \"you\"".to_string(), "x".to_string()), ("Two".to_string(), "y".to_string())]);
        assert!(source_texts().len() > 250);
        assert!(source_texts().contains("Interface language"));
    }

    fn placeholders(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut rest = s;
        while let Some(a) = rest.find('{') {
            match rest[a..].find('}') {
                Some(z) => {
                    out.insert(rest[a..a + z + 1].to_string());
                    rest = &rest[a + z + 1..];
                }
                None => break,
            }
        }
        out
    }

    /// Each table translates every text of the app, nothing else, once, and
    /// keeps the `{placeholders}` the code fills in.
    #[test]
    fn every_table_matches_the_app() {
        let texts = source_texts();
        let mut problems = Vec::new();
        for l in Lang::ALL {
            let Some(table) = l.table() else { continue };
            let mut seen = BTreeSet::new();
            for (en, tx) in table {
                if !seen.insert(*en) {
                    problems.push(format!("{l:?}: twice: {en:?}"));
                }
                if !texts.contains(*en) {
                    problems.push(format!("{l:?}: not a text of the app (changed or removed?): {en:?}"));
                }
                if tx.trim().is_empty() {
                    problems.push(format!("{l:?}: empty: {en:?}"));
                }
                if placeholders(en) != placeholders(tx) {
                    problems.push(format!("{l:?}: placeholders differ: {en:?} -> {tx:?}"));
                }
            }
            for en in &texts {
                if !seen.contains(en.as_str()) {
                    problems.push(format!("{l:?}: missing: {en:?}"));
                }
            }
        }
        assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
    }

    /// `RIGVANE_DUMP=<file> cargo test -p rigvane dump_texts -- --ignored` writes
    /// every text with its Greek, one JSON object per line, for translators.
    #[test]
    #[ignore]
    fn dump_texts() {
        let path = std::env::var("RIGVANE_DUMP").expect("RIGVANE_DUMP");
        let mut lines = Vec::new();
        for (en, el) in source_pairs() {
            lines.push(serde_json::json!({ "en": en, "el": el }).to_string());
        }
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }
}
