use std::collections::BTreeMap;
use std::sync::OnceLock;

pub struct Locale {
    pub tag: &'static str,
    pub name: &'static str,
    catalog: &'static str,
    translations: OnceLock<Catalog>,
}

macro_rules! locale {
    ($tag:literal, $name:literal) => {
        Locale {
            tag: $tag,
            name: $name,
            catalog: include_str!(concat!("../i18n/", $tag, ".json")),
            translations: OnceLock::new(),
        }
    };
}

pub static LANGUAGES: [Locale; 59] = [
    locale!("ar", "العربية"),
    locale!("az", "azərbaycan"),
    locale!("be", "беларуская"),
    locale!("bg", "български"),
    locale!("bn", "বাংলা"),
    locale!("ca", "català"),
    locale!("cs", "čeština"),
    locale!("da", "dansk"),
    locale!("de", "Deutsch"),
    locale!("el", "Ελληνικά"),
    locale!("en-IN", "English (India)"),
    locale!("en", "English"),
    locale!("es-ES", "español (España)"),
    locale!("et", "eesti"),
    locale!("eu", "euskara"),
    locale!("fa", "فارسی"),
    locale!("fi", "suomi"),
    locale!("fil-PH", "Filipino (Pilipinas)"),
    locale!("fr", "français"),
    locale!("ga", "Gaeilge"),
    locale!("gl", "galego"),
    locale!("gu", "ગુજરાતી"),
    locale!("he", "עברית"),
    locale!("hi", "हिन्दी"),
    locale!("hu", "magyar"),
    locale!("hy", "հայերեն"),
    locale!("id", "Indonesia"),
    locale!("it", "italiano"),
    locale!("ja", "日本語"),
    locale!("km", "ខ្មែរ"),
    locale!("ko", "한국어"),
    locale!("ky", "кыргызча"),
    locale!("lo", "ລາວ"),
    locale!("ml", "മലയാളം"),
    locale!("mn", "монгол"),
    locale!("ms", "Melayu"),
    locale!("ne", "नेपाली"),
    locale!("nl", "Nederlands"),
    locale!("pl", "polski"),
    locale!("pt-BR", "português (Brasil)"),
    locale!("pt-PT", "português (Portugal)"),
    locale!("ro", "română"),
    locale!("ru", "русский"),
    locale!("si", "සිංහල"),
    locale!("sk", "slovenčina"),
    locale!("sl", "slovenščina"),
    locale!("sr-Cyrl", "Српски (ћирилица)"),
    locale!("sr", "Srpski (latinica)"),
    locale!("sv", "svenska"),
    locale!("ta", "தமிழ்"),
    locale!("th", "ไทย"),
    locale!("tr", "Türkçe"),
    locale!("uk", "українська"),
    locale!("ur", "اردو"),
    locale!("uz", "o‘zbek"),
    locale!("vi", "Tiếng Việt"),
    locale!("zh-CN", "简体中文（中国大陆）"),
    locale!("zh-HK", "繁體中文（香港）"),
    locale!("zh-TW", "繁體中文（台灣）"),
];

/// One text in a catalog: plain words, or a plural with one form per CLDR category
/// ("zero", "one", "two", "few", "many", "other"), of which only "other" is required.
#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
enum Entry {
    Text(String),
    Forms(BTreeMap<String, String>),
}

impl Entry {
    fn form(&self, category: &str) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Forms(forms) => {
                forms.get(category).or_else(|| forms.get("other")).map(String::as_str).unwrap_or_default()
            }
        }
    }
}

/// A language's texts by key (`i18n/<tag>.json`). `en.json` holds every key the app uses;
/// another language falls back to it for a key it does not have yet.
type Catalog = BTreeMap<String, Entry>;

impl Locale {
    fn texts(&self) -> &Catalog {
        self.translations
            .get_or_init(|| serde_json::from_str(self.catalog).expect("embedded translations are valid JSON"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiLang(&'static str);

impl UiLang {
    #[allow(non_upper_case_globals)]
    pub const Ar: Self = Self("ar");
    #[allow(non_upper_case_globals)]
    pub const En: Self = Self("en");

    pub fn from_tag(tag: &str) -> Option<Self> {
        LANGUAGES.iter().find(|l| l.tag.eq_ignore_ascii_case(tag)).map(|l| Self(l.tag))
    }

    pub fn from_system_tag(tag: &str) -> Option<Self> {
        let tag = tag.split(['.', '@']).next()?.replace('_', "-");
        // Android adds the user's regional preferences ("pt-BR-u-fw-mon").
        let tag = tag.split("-u-").next()?.to_string();
        if let Some(lang) = Self::from_tag(&tag) {
            return Some(lang);
        }
        let mut parts = tag.split('-');
        let language = parts.next()?.to_ascii_lowercase();
        let variant = parts.next().unwrap_or("").to_ascii_lowercase();
        let default = match (language.as_str(), variant.as_str()) {
            ("zh", "hans") => "zh-CN",
            ("zh", _) if tag.to_ascii_lowercase().ends_with("-hk") => "zh-HK",
            ("zh", "hant" | "mo" | "tw") => "zh-TW",
            ("zh", _) => "zh-CN",
            ("es", _) => "es-ES",
            ("fil" | "tl", _) => "fil-PH",
            ("pt", _) if tag.to_ascii_lowercase().ends_with("-br") => "pt-BR",
            ("pt", _) => "pt-PT",
            ("sr", "latn") => "sr",
            ("sr", _) => "sr-Cyrl",
            ("iw", _) => "he",
            _ => language.as_str(),
        };
        Self::from_tag(default)
    }

    pub fn tag(self) -> &'static str {
        self.0
    }

    pub fn direction(self) -> &'static str {
        match self.0 {
            "ar" | "fa" | "he" | "ur" => "rtl",
            _ => "ltr",
        }
    }

    fn locale(self) -> &'static Locale {
        LANGUAGES.iter().find(|l| l.tag == self.0).unwrap_or_else(|| Self::En.locale())
    }

    /// The entry for `key` and the language whose plural rules pick its form: this one's own,
    /// else English's.
    fn entry(self, key: &str) -> Option<(&'static Entry, Self)> {
        if let Some(entry) = self.locale().texts().get(key) {
            return Some((entry, self));
        }
        Self::En.locale().texts().get(key).map(|entry| (entry, Self::En))
    }

    /// The text named `key` in this language, else in English, else the key itself.
    pub fn t(self, key: &'static str) -> &'static str {
        self.entry(key).map(|(entry, _)| entry.form("other")).unwrap_or(key)
    }

    /// The text named `key` with each `{name}` in it replaced by its value from `arguments`.
    pub fn format(self, key: &'static str, arguments: &[(&'static str, String)]) -> String {
        fill(self.t(key), &self.isolated(arguments))
    }

    /// In a language written right to left, a device's or a file's name keeps its own order
    /// within the sentence (U+2068 … U+2069): "2024 report.pdf" would swap its two halves, and a
    /// name in Latin letters could turn the whole line around.
    fn isolated(self, arguments: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        const NAMES: [&str; 5] = ["alias", "name", "gone", "here", "detail"];
        let mark = self.direction() == "rtl";
        arguments
            .iter()
            .map(|(field, value)| {
                let name = mark && NAMES.contains(field) && !value.is_empty();
                (*field, if name { format!("\u{2068}{value}\u{2069}") } else { value.clone() })
            })
            .collect()
    }

    /// The form of `key` that suits `count` here (one file, two files, …), with `{count}` and
    /// the `arguments` filled in.
    pub fn plural(self, key: &'static str, count: u64, arguments: &[(&'static str, String)]) -> String {
        let template = match self.entry(key) {
            Some((entry, rules)) => entry.form(plural_category(rules.0, count)),
            None => key,
        };
        let mut all = Vec::with_capacity(arguments.len() + 1);
        all.push(("count", count.to_string()));
        all.extend(self.isolated(arguments));
        fill(template, &all)
    }
}

/// `template` with each `{name}` replaced by its value; unknown names stay as written.
fn fill(template: &str, arguments: &[(&str, String)]) -> String {
    let mut output = String::new();
    let mut rest = template;
    while let Some((head, field)) = rest.split_once('{') {
        output.push_str(head);
        let Some((key, tail)) = field.split_once('}') else {
            output.push('{');
            rest = field;
            break;
        };
        if let Some((_, value)) = arguments.iter().find(|(name, _)| *name == key) {
            output.push_str(value);
        } else {
            output.push('{');
            output.push_str(key);
            output.push('}');
        }
        rest = tail;
    }
    output.push_str(rest);
    output
}

/// The CLDR plural category of a whole number in a language (unicode.org/cldr, plurals).
fn plural_category(tag: &str, n: u64) -> &'static str {
    let (n10, n100) = (n % 10, n % 100);
    let slavic = |many: &'static str| match (n10, n100) {
        (1, 11) => many,
        (1, _) => "one",
        (2..=4, 12..=14) => many,
        (2..=4, _) => "few",
        _ => many,
    };
    match tag {
        "ar" => match (n, n100) {
            (0, _) => "zero",
            (1, _) => "one",
            (2, _) => "two",
            (_, 3..=10) => "few",
            (_, 11..=99) => "many",
            _ => "other",
        },
        "he" => match n {
            1 => "one",
            2 => "two",
            _ => "other",
        },
        "ru" | "uk" | "be" => slavic("many"),
        "sr" | "sr-Cyrl" => slavic("other"),
        "pl" => match (n, n10, n100) {
            (1, _, _) => "one",
            (_, 2..=4, 12..=14) => "many",
            (_, 2..=4, _) => "few",
            _ => "many",
        },
        "cs" | "sk" => match n {
            1 => "one",
            2..=4 => "few",
            _ => "other",
        },
        "sl" => match n100 {
            1 => "one",
            2 => "two",
            3 | 4 => "few",
            _ => "other",
        },
        "ga" => match n {
            1 => "one",
            2 => "two",
            3..=6 => "few",
            7..=10 => "many",
            _ => "other",
        },
        "ro" => match (n, n100) {
            (1, _) => "one",
            (0, _) | (_, 2..=19) => "few",
            _ => "other",
        },
        "fil-PH" => {
            if matches!(n10, 4 | 6 | 9) {
                "other"
            } else {
                "one"
            }
        }
        "fr" | "pt-BR" | "hy" | "hi" | "bn" | "gu" | "fa" | "si" => {
            if n <= 1 {
                "one"
            } else {
                "other"
            }
        }
        "ja" | "ko" | "zh-CN" | "zh-HK" | "zh-TW" | "vi" | "th" | "id" | "ms" | "km" | "lo" => "other",
        _ => {
            if n == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_language_is_found_under_its_older_and_longer_tags() {
        for (system, ours) in [
            ("zh-Hans-HK", "zh-CN"),
            ("zh-Hant-HK-u-ca-gregory", "zh-HK"),
            ("pt-BR-u-fw-mon", "pt-BR"),
            ("ar_EG.UTF-8", "ar"),
        ] {
            assert_eq!(UiLang::from_system_tag(system), UiLang::from_tag(ours), "{system}");
        }
    }

    #[test]
    fn a_name_keeps_its_own_order_in_an_arabic_sentence() {
        let name = [("alias", "2024 Mac".to_string())];
        assert!(UiLang::Ar.format("common.message_from_alias", &name).contains("\u{2068}2024 Mac\u{2069}"));
        assert!(UiLang::En.format("common.message_from_alias", &name).ends_with("2024 Mac"));
    }

    #[test]
    fn region_and_script_preferences_migrate_without_changing_old_settings() {
        assert_eq!(UiLang::from_system_tag("fr_CA").unwrap().tag(), "fr");
        assert_eq!(UiLang::from_system_tag("pt_BR.UTF-8").unwrap().tag(), "pt-BR");
        assert_eq!(UiLang::from_system_tag("zh-Hant-HK").unwrap().tag(), "zh-HK");
        assert_eq!(UiLang::from_system_tag("sr-Latn-RS").unwrap().tag(), "sr");
        assert_eq!(UiLang::from_system_tag("iw_IL").unwrap().tag(), "he");
        assert_eq!(UiLang::from_system_tag("ar-EG"), Some(UiLang::Ar));
        assert_eq!(UiLang::from_system_tag("en-US"), Some(UiLang::En));
        assert!(UiLang::from_system_tag("arn-CL").is_none());
    }

    fn named_fields(message: &str) -> Vec<&str> {
        let mut fields: Vec<_> = message
            .split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name))
            .filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .collect();
        fields.sort_unstable();
        fields.dedup();
        fields
    }

    fn forms(entry: &Entry) -> Vec<(&str, &str)> {
        match entry {
            Entry::Text(text) => vec![("other", text.as_str())],
            Entry::Forms(forms) => forms.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect(),
        }
    }

    #[test]
    fn every_catalog_matches_english_keys_and_fields() {
        let english = UiLang::En.locale().texts();
        for language in &LANGUAGES {
            let catalog: Catalog = serde_json::from_str(language.catalog).unwrap();
            for (key, entry) in &catalog {
                let base =
                    english.get(key).unwrap_or_else(|| panic!("{}: {key} is not in en.json", language.tag));
                let base_fields: Vec<&str> =
                    forms(base).into_iter().flat_map(|(_, text)| named_fields(text)).collect();
                for (category, text) in forms(entry) {
                    assert!(!text.trim().is_empty(), "empty translation for {}: {key}", language.tag);
                    // A counted text has plural forms for this: never "file(s)".
                    if matches!(base, Entry::Forms(_)) {
                        let hedged = text.match_indices('(').any(|(at, _)| {
                            text[..at].chars().next_back().is_some_and(|c| !c.is_whitespace())
                        });
                        assert!(!hedged, "{}: {key} hedges its plural: {text}", language.tag);
                    }
                    assert!(
                        ["zero", "one", "two", "few", "many", "other"].contains(&category),
                        "{}: {key} has an unknown plural form {category}",
                        language.tag
                    );
                    for field in named_fields(text) {
                        assert!(
                            base_fields.contains(&field) || field == "count",
                            "{}: {key} names {{{field}}}, which English does not",
                            language.tag
                        );
                    }
                }
                if let Entry::Forms(forms) = entry {
                    assert!(forms.contains_key("other"), "{}: {key} has no \"other\" form", language.tag);
                }
            }
        }
        for tag in ["ar", "fa", "he", "ur"] {
            assert_eq!(UiLang::from_tag(tag).unwrap().direction(), "rtl");
        }
    }

    #[test]
    fn values_are_filled_in_as_given_and_missing_keys_fall_back_to_english() {
        for language in &LANGUAGES {
            let lang = UiLang::from_tag(language.tag).unwrap();
            assert_eq!(fill("{alias}", &[("alias", "{device} <screen>".into())]), "{device} <screen>");
            assert_eq!(lang.t("no.such.key"), "no.such.key");
        }
        assert_eq!(plural_category("ar", 0), "zero");
        assert_eq!(plural_category("ar", 2), "two");
        assert_eq!(plural_category("ar", 103), "few");
        assert_eq!(plural_category("ar", 111), "many");
        assert_eq!(plural_category("ar", 100), "other");
        assert_eq!(plural_category("ru", 21), "one");
        assert_eq!(plural_category("ru", 12), "many");
        assert_eq!(plural_category("pl", 22), "few");
        assert_eq!(plural_category("en", 0), "other");
    }

    /// Every key the code asks for is in en.json and ar.json, and every key there is asked for.
    #[test]
    fn the_code_and_the_catalogs_name_the_same_keys() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut asked = std::collections::BTreeSet::new();
        let mut mentioned = std::collections::BTreeSet::new();
        // The interface's own folder (src/ui) too.
        let files = std::fs::read_dir(&src)
            .unwrap()
            .chain(std::fs::read_dir(src.join("ui")).unwrap())
            .map(|file| file.unwrap().path());
        for path in files {
            if path.extension().is_some_and(|e| e == "rs") {
                // This file's own tests ask for keys that are not there on purpose.
                if path.file_name().is_some_and(|name| name == "locale.rs") {
                    continue;
                }
                let code = std::fs::read_to_string(&path).unwrap();
                for call in ["tr(lang, \"", ".t(\"", ".format(\"", ".plural(\"", "text(lang, \""] {
                    for (at, _) in code.match_indices(call) {
                        let rest = &code[at + call.len()..];
                        asked.insert(rest[..rest.find('"').unwrap()].to_string());
                    }
                }
                // Any key-like word between quotes; char literals ('"') cannot throw this off.
                for (at, _) in code.match_indices('"') {
                    let rest = &code[at + 1..];
                    let word = &rest[..rest.find('"').unwrap_or(0)];
                    let key_like =
                        |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.';
                    if word.contains('.') && word.bytes().all(key_like) {
                        mentioned.insert(word.to_string());
                    }
                }
            }
        }
        let english = UiLang::En.locale().texts();
        let arabic = UiLang::Ar.locale().texts();
        for key in &asked {
            assert!(english.contains_key(key), "{key} is asked for but not in en.json");
        }
        for key in english.keys() {
            assert!(arabic.contains_key(key), "{key} is in en.json but not in ar.json");
            assert!(mentioned.contains(key), "{key} is in en.json but the code never uses it");
        }
    }
}
