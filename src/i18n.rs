//! English and French UI text. Each piece of text is written in both languages where it is
//! used: `t!("Overview", "Vue d'ensemble")` for fixed text, `tf!("{n} min", "{n} min", ...)`
//! for formatted text (both literals are checked by the compiler like `format!`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static FRENCH: AtomicBool = AtomicBool::new(false);
/// Bumped on every switch so open windows know to rebuild their text.
static EPOCH: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    English,
    French,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::French => "fr",
        }
    }
    pub fn from_code(code: &str) -> Option<Lang> {
        match code {
            "en" => Some(Lang::English),
            "fr" => Some(Lang::French),
            _ => None,
        }
    }
    /// The system's preferred language when it is French, otherwise English.
    pub fn system() -> Lang {
        let french = sys_locale::get_locale().is_some_and(|l| l.to_ascii_lowercase().starts_with("fr"));
        if french { Lang::French } else { Lang::English }
    }
}

pub fn fr() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

pub fn set(lang: Lang) {
    if FRENCH.swap(lang == Lang::French, Ordering::Relaxed) != (lang == Lang::French) {
        EPOCH.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn epoch() -> u32 {
    EPOCH.load(Ordering::Relaxed)
}

/// Fixed text in the current language: `t!("English", "Français")`.
#[macro_export]
macro_rules! t {
    ($en:literal, $fr:literal) => {
        if $crate::i18n::fr() { $fr } else { $en }
    };
}

/// Formatted text in the current language; arguments are shared by both strings.
#[macro_export]
macro_rules! tf {
    ($en:literal, $fr:literal $(, $($arg:tt)*)?) => {
        if $crate::i18n::fr() { format!($fr $(, $($arg)*)?) } else { format!($en $(, $($arg)*)?) }
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn picks_the_language() {
        let n = 3;
        let url = "a.com";
        super::set(super::Lang::English);
        assert_eq!(t!("Overview", "Vue d'ensemble"), "Overview");
        assert_eq!(tf!("{n} issues on {url}", "{n} problèmes sur {url}"), "3 issues on a.com");
        assert_eq!(tf!("{} of {:.1}", "{1:.1} sur {0}", n, 2.0), "3 of 2.0");
        super::set(super::Lang::French);
        assert_eq!(tf!("{n} issues on {url}", "{n} problèmes sur {url}"), "3 problèmes sur a.com");
        assert_eq!(tf!("{} of {:.1}", "{1:.1} sur {0}", n, 2.0), "2.0 sur 3");
        super::set(super::Lang::English);
    }
}
