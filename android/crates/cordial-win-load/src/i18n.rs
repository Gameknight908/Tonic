//! The windows' words in other languages. English is written in the code, and
//! `assets/lang` has each other language's words, found by the English.

use serde_json::{json, Map, Value};

/// The languages on offer, each by its own name.
pub const LANGUAGES: [(&str, &str); 9] = [
    ("en", "English"),
    ("es", "Español"),
    ("pt-BR", "Português (Brasil)"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ru", "Русский"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-CN", "简体中文"),
];

const TABLES: [(&str, &str); 8] = [
    ("es", include_str!("../assets/lang/es.json")),
    ("pt-BR", include_str!("../assets/lang/pt-BR.json")),
    ("fr", include_str!("../assets/lang/fr.json")),
    ("de", include_str!("../assets/lang/de.json")),
    ("ru", include_str!("../assets/lang/ru.json")),
    ("ja", include_str!("../assets/lang/ja.json")),
    ("ko", include_str!("../assets/lang/ko.json")),
    ("zh-CN", include_str!("../assets/lang/zh-CN.json")),
];

fn parse(table: &str) -> Map<String, Value> {
    serde_json::from_str(table).unwrap_or_default()
}

/// Every language's words, for a page to pick from.
pub fn tables() -> Value {
    Value::Object(TABLES.iter().map(|(code, table)| ((*code).to_owned(), json!(parse(table)))).collect())
}

/// The language on offer closest to a Windows locale name such as `pt-PT`.
fn closest(locale: &str) -> &'static str {
    let start = locale.split(['-', '_']).next().unwrap_or("");
    LANGUAGES
        .iter()
        .map(|(code, _)| *code)
        .find(|code| code.split('-').next().is_some_and(|c| c.eq_ignore_ascii_case(start)))
        .unwrap_or("en")
}

/// The language Windows is in.
pub fn system() -> &'static str {
    #[cfg(windows)]
    {
        let mut name = [0u16; 85];
        // SAFETY: a buffer of the length given.
        let n = unsafe { windows_sys::Win32::Globalization::GetUserDefaultLocaleName(name.as_mut_ptr(), 85) };
        if n > 1 {
            return closest(&String::from_utf16_lossy(&name[..n as usize - 1]));
        }
    }
    "en"
}

/// The language to speak, going by what was chosen; "" follows Windows.
pub fn of(chosen: &str) -> &'static str {
    LANGUAGES.iter().map(|(code, _)| *code).find(|code| *code == chosen).unwrap_or_else(system)
}

/// `english` in the language `code`, or as it is.
pub fn tr(code: &str, english: &str) -> String {
    TABLES
        .iter()
        .find(|(c, _)| *c == code)
        .and_then(|(_, table)| parse(table).get(english)?.as_str().map(str::to_owned))
        .unwrap_or_else(|| english.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locale_finds_its_language() {
        assert_eq!(closest("pt-PT"), "pt-BR");
        assert_eq!(closest("es-MX"), "es");
        assert_eq!(closest("zh-TW"), "zh-CN");
        assert_eq!(closest("nl-NL"), "en");
        assert_eq!(of("fr"), "fr");
    }

    /// Every language says the same things, each with its blanks.
    #[test]
    fn the_tables_agree() {
        let tables: Vec<_> = TABLES.iter().map(|(code, t)| (code, parse(t))).collect();
        let first = &tables[0].1;
        for (code, table) in &tables {
            assert_eq!(table.len(), first.len(), "{code}");
            for (english, said) in table {
                assert!(first.contains_key(english), "{code}: {english}");
                let said = said.as_str().unwrap_or("");
                assert!(!said.is_empty(), "{code}: {english}");
                assert_eq!(said.matches("{}").count(), english.matches("{}").count(), "{code}: {english}");
            }
        }
    }
}
