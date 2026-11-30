//! Follows the language picked under Omarchy's Setup > Language, live.
//! Catalogs are flat JSON objects from English text to translation, one per
//! Omarchy language code, compiled into the binary. A missing string falls
//! back from `pt-BR` to `pt` to English, one step at a time. Date formats are
//! translated strings too, so each language orders day and month its own way.

use chrono::{Datelike, Locale, NaiveDate};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const CATALOGS: &[(&str, &str)] = &[
    ("en", include_str!("../i18n/en.json")),
    ("de", include_str!("../i18n/de.json")),
    ("da", include_str!("../i18n/da.json")),
];

pub struct I18n {
    file: PathBuf,
    pub language: String,
    strings: HashMap<String, Value>,
    checked: Instant,
}

impl I18n {
    pub fn new(language_file: Option<PathBuf>) -> Self {
        let file = language_file.unwrap_or_else(|| crate::journal::home().join(".config/omarchy/language"));
        let mut i18n = Self { file, language: String::new(), strings: HashMap::new(), checked: Instant::now() };
        i18n.load(&read_language(&i18n.file));
        i18n
    }

    /// Re-reads the language file at most once a second; true when the
    /// language changed.
    pub fn refresh(&mut self) -> bool {
        if self.checked.elapsed() < Duration::from_secs(1) {
            return false;
        }
        self.checked = Instant::now();
        let language = read_language(&self.file);
        if language == self.language {
            return false;
        }
        self.load(&language);
        true
    }

    fn load(&mut self, language: &str) {
        let mut strings = HashMap::new();
        let base = language.split('-').next().unwrap_or(language);
        for code in ["en", base, language] {
            let Some((_, json)) = CATALOGS.iter().find(|(c, _)| *c == code) else { continue };
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) {
                for (k, v) in map {
                    if v.as_str().is_some_and(|s| !s.is_empty()) || v.is_object() {
                        strings.insert(k, v);
                    }
                }
            }
        }
        self.language = language.to_owned();
        self.strings = strings;
    }

    /// The translation of `text`, or `text` itself.
    pub fn tr(&self, text: &str) -> String {
        match self.strings.get(text) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Object(forms)) => forms.get("other").and_then(Value::as_str).unwrap_or(text).to_owned(),
            _ => text.to_owned(),
        }
    }

    /// A counted string such as `"%n entries"`, with the language's plural
    /// form and the count filled in.
    pub fn tr_n(&self, text: &str, n: usize) -> String {
        let form = match self.strings.get(text) {
            Some(Value::Object(forms)) => {
                let category = if n == 1 { "one" } else { "other" };
                forms.get(category).or_else(|| forms.get("other")).and_then(Value::as_str).unwrap_or(text).to_owned()
            }
            Some(Value::String(s)) => s.clone(),
            _ => text.to_owned(),
        };
        form.replace("%n", &n.to_string())
    }

    pub fn locale(&self) -> Locale {
        locale_for(&self.language)
    }

    /// A date in the language's own words, from a translatable strftime
    /// pattern such as `"%A, %B %-d"`.
    pub fn date(&self, date: NaiveDate, pattern: &str) -> String {
        date.format_localized(&self.tr(pattern), self.locale()).to_string()
    }

    /// "Today", "Yesterday", or the weekday and date.
    pub fn day_name(&self, date: NaiveDate, today: NaiveDate) -> String {
        if date == today {
            self.tr("Today")
        } else if Some(date) == today.pred_opt() {
            self.tr("Yesterday")
        } else if date.year() == today.year() {
            self.date(date, "%A, %B %-d")
        } else {
            self.date(date, "%A, %B %-d, %Y")
        }
    }
}

/// One registry code on the first line; anything else, or no file, is English.
fn read_language(path: &PathBuf) -> String {
    let code = std::fs::read_to_string(path).unwrap_or_default();
    let code = code.lines().next().unwrap_or("").trim().to_owned();
    let valid = !code.is_empty()
        && code.len() <= 6
        && code.split('-').next().is_some_and(|b| (2..=3).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_lowercase()));
    if valid { code } else { "en".into() }
}

/// The chrono locale for an Omarchy language code, for day and month names.
fn locale_for(language: &str) -> Locale {
    let region = match language {
        "en" => "en_US",
        "da" => "da_DK",
        "de" => "de_DE",
        "pt-BR" => "pt_BR",
        "zh-CN" => "zh_CN",
        "zh-TW" => "zh_TW",
        "es-MX" => "es_MX",
        "ja" => "ja_JP",
        "ko" => "ko_KR",
        "sv" => "sv_SE",
        "nb" | "no" => "nb_NO",
        "cs" => "cs_CZ",
        "uk" => "uk_UA",
        "he" => "he_IL",
        "el" => "el_GR",
        "fa" => "fa_IR",
        "hi" => "hi_IN",
        "vi" => "vi_VN",
        "ar" => "ar_SA",
        "ga" => "ga_IE",
        "sl" => "sl_SI",
        "et" => "et_EE",
        "ca" => "ca_ES",
        other => {
            let base = other.split('-').next().unwrap_or(other);
            return Locale::try_from(format!("{base}_{}", base.to_uppercase()).as_str()).unwrap_or(Locale::en_US);
        }
    };
    Locale::try_from(region).unwrap_or(Locale::en_US)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_language(code: &str) -> (tempfile::TempDir, I18n) {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("language");
        std::fs::write(&file, format!("{code}\n")).unwrap();
        let i18n = I18n::new(Some(file));
        (tmp, i18n)
    }

    #[test]
    fn falls_back_to_english() {
        let tmp = tempfile::tempdir().unwrap();
        let i18n = I18n::new(Some(tmp.path().join("missing")));
        assert_eq!(i18n.language, "en");
        assert_eq!(i18n.tr("Today"), "Today");
        assert_eq!(i18n.tr_n("%n entries", 1), "1 entry");
        assert_eq!(i18n.tr_n("%n entries", 3), "3 entries");
    }

    #[test]
    fn speaks_german() {
        let (_tmp, i18n) = with_language("de");
        assert_eq!(i18n.tr("Today"), "Heute");
        assert_eq!(i18n.tr_n("%n entries", 2), "2 Einträge");
        let today = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        assert_eq!(i18n.day_name(today.pred_opt().unwrap().pred_opt().unwrap(), today), "Samstag, 28. November");
        assert_eq!(i18n.day_name(NaiveDate::from_ymd_opt(2025, 3, 2).unwrap(), today), "Sonntag, 2. März 2025");
    }

    #[test]
    fn regional_codes_fall_back_to_their_base() {
        let (_tmp, i18n) = with_language("de-CH");
        assert_eq!(i18n.tr("Today"), "Heute");
        let (_tmp, i18n) = with_language("../../etc");
        assert_eq!(i18n.language, "en");
    }

    #[test]
    fn every_catalog_parses_and_keeps_placeholders() {
        let english: Vec<&str> = CATALOGS.iter().map(|(c, _)| *c).collect();
        assert!(english.contains(&"en"));
        for (code, json) in CATALOGS {
            let Value::Object(map) = serde_json::from_str::<Value>(json).unwrap_or_else(|e| panic!("{code}: {e}")) else {
                panic!("{code} is not an object")
            };
            for (key, value) in map {
                for placeholder in ["%1", "%2", "%n"] {
                    if key.contains(placeholder) {
                        let forms: Vec<String> = match &value {
                            Value::String(s) => vec![s.clone()],
                            Value::Object(o) => o.values().filter_map(|v| v.as_str().map(String::from)).collect(),
                            _ => vec![],
                        };
                        for form in forms {
                            assert!(form.contains(placeholder), "{code}: {key:?} lost {placeholder}");
                        }
                    }
                }
            }
        }
    }
}
