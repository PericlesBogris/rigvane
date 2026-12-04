//! Interface language. English is the default; Greek is the other choice.
//! Texts are written in place as `t("English", "Ελληνικά")`.

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Lang {
    #[default]
    En,
    El,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::El];
    /// The language's own name, the same in every interface language.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::El => "Ελληνικά",
        }
    }
}

/// Unknown names (say, from a newer version) read as English instead of
/// failing, which would reset every other setting.
impl<'de> Deserialize<'de> for Lang {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(d)?.as_str() {
            "El" => Lang::El,
            _ => Lang::En,
        })
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::El,
        _ => Lang::En,
    }
}

/// The text for the current language.
pub fn t(en: &'static str, el: &'static str) -> &'static str {
    pick(lang(), en, el)
}

fn pick(lang: Lang, en: &'static str, el: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::El => el,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_english() {
        assert_eq!(Lang::default(), Lang::En);
    }
    #[test]
    fn pick_by_language() {
        assert_eq!(pick(Lang::En, "Settings", "Ρυθμίσεις"), "Settings");
        assert_eq!(pick(Lang::El, "Settings", "Ρυθμίσεις"), "Ρυθμίσεις");
    }
    #[test]
    fn serde_names() {
        assert_eq!(serde_json::to_string(&Lang::El).unwrap(), "\"El\"");
        assert_eq!(serde_json::from_str::<Lang>("\"En\"").unwrap(), Lang::En);
        assert_eq!(serde_json::from_str::<Lang>("\"El\"").unwrap(), Lang::El);
        assert_eq!(serde_json::from_str::<Lang>("\"Fr\"").unwrap(), Lang::En);
    }
}
