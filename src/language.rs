//! The language of the interface. Both versions of a text stand side by side in
//! the code, in `t!` and `tf!`, so that neither can be forgotten.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "zh-Hant")]
    Chinese,
    #[serde(rename = "en")]
    English,
}

/// Until the app chooses, which it does before it shows anything.
static ENGLISH: AtomicBool = AtomicBool::new(false);

impl Language {
    /// The language of the system, or English if Cue does not speak it.
    pub fn of_system() -> Self {
        sys_locale::get_locale().map_or(Self::English, |tag| Self::of(&tag))
    }

    /// Simplified Chinese is a different script, which Cue does not have.
    fn of(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase().replace('_', "-");
        let mut parts = tag.split(['-', '.', '@']);
        if parts.next() != Some("zh") {
            return Self::English;
        }
        let parts: Vec<_> = parts.collect();
        let traditional = if parts.contains(&"hans") {
            false
        } else {
            ["hant", "tw", "hk", "mo"].iter().any(|p| parts.contains(p))
        };
        if traditional {
            Self::Chinese
        } else {
            Self::English
        }
    }

    pub fn current() -> Self {
        #[cfg(any(test, feature = "ui-tests"))]
        if let Some(language) = HERE.get() {
            return language;
        }
        if ENGLISH.load(Ordering::Relaxed) {
            Self::English
        } else {
            Self::Chinese
        }
    }

    /// Use this language from now on. Texts that are already stored stay as they are.
    pub fn apply(self) {
        // Tests run side by side, each in a thread of its own.
        #[cfg(any(test, feature = "ui-tests"))]
        HERE.set(Some(self));
        #[cfg(not(any(test, feature = "ui-tests")))]
        ENGLISH.store(self == Self::English, Ordering::Relaxed);
    }
}

#[cfg(any(test, feature = "ui-tests"))]
thread_local! {
    static HERE: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) };
}

/// A text in Traditional Chinese and in English, whichever is in use.
#[macro_export]
macro_rules! t {
    ($chinese:expr, $english:expr $(,)?) => {
        match $crate::language::Language::current() {
            $crate::language::Language::Chinese => $chinese,
            $crate::language::Language::English => $english,
        }
    };
}

/// Like `t!`, with values to fill in as in `format!`.
#[macro_export]
macro_rules! tf {
    ($chinese:literal, $english:literal $(, $($value:tt)*)?) => {
        match $crate::language::Language::current() {
            $crate::language::Language::Chinese => format!($chinese $(, $($value)*)?),
            $crate::language::Language::English => format!($english $(, $($value)*)?),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_that_cue_does_not_speak_become_english() {
        for tag in [
            "zh-Hant-TW",
            "zh-TW",
            "zh_TW.UTF-8",
            "zh-Hant",
            "zh-HK",
            "zh-Hant-US",
        ] {
            assert_eq!(Language::of(tag), Language::Chinese, "{tag}");
        }
        for tag in [
            "en-US",
            "ja-JP",
            "zh-Hans-CN",
            "zh-CN",
            "zh-Hans-HK",
            "zh",
            "C",
            "",
        ] {
            assert_eq!(Language::of(tag), Language::English, "{tag}");
        }
    }

    #[test]
    fn texts_follow_the_language() {
        let n = 2;
        let texts = || (t!("好", "OK"), tf!("{n} 個 {}", "{n} of {}", 3));
        assert_eq!(texts(), ("好", "2 個 3".into()));
        Language::English.apply();
        assert_eq!(texts(), ("OK", "2 of 3".into()));
    }
}
