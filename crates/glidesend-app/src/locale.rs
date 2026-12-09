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

type Catalog = BTreeMap<String, String>;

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
        if let Some(lang) = Self::from_tag(&tag) {
            return Some(lang);
        }
        let mut parts = tag.split('-');
        let language = parts.next()?.to_ascii_lowercase();
        let variant = parts.next().unwrap_or("").to_ascii_lowercase();
        let default = match (language.as_str(), variant.as_str()) {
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

    pub fn is_ar(self) -> bool {
        self == Self::Ar
    }

    pub fn direction(self) -> &'static str {
        match self.0 {
            "ar" | "fa" | "he" | "ur" => "rtl",
            _ => "ltr",
        }
    }

    pub fn text(self, ar: &'static str, en: &'static str) -> &'static str {
        if self.is_ar() {
            return ar;
        }
        self.t(en)
    }

    pub fn t(self, en: &'static str) -> &'static str {
        if self == Self::En || self == Self::Ar {
            return en;
        }
        LANGUAGES
            .iter()
            .find(|language| language.tag == self.0)
            .and_then(|language| {
                let translations = language.translations.get_or_init(|| {
                    serde_json::from_str(language.catalog).expect("embedded translations are valid JSON")
                });
                translations.get(en).map(String::as_str)
            })
            .unwrap_or(en)
    }

    pub fn format(self, template: &'static str, arguments: &[(&str, String)]) -> String {
        let mut output = String::new();
        let mut rest = self.t(template);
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        fields
    }

    #[test]
    fn locales_have_valid_catalogs_and_format_values_as_given() {
        for language in &LANGUAGES {
            let lang = UiLang::from_tag(language.tag).unwrap();
            let catalog: Catalog = serde_json::from_str(language.catalog).unwrap();
            for (key, value) in catalog {
                assert!(!value.trim().is_empty(), "empty translation for {}: {key}", language.tag);
                assert_eq!(
                    named_fields(&key),
                    named_fields(&value),
                    "invalid fields for {}: {key}",
                    language.tag
                );
            }
            assert_eq!(lang.format("{alias}", &[("alias", "{device} <screen>".into())]), "{device} <screen>",);
        }
        for tag in ["ar", "fa", "he", "ur"] {
            assert_eq!(UiLang::from_tag(tag).unwrap().direction(), "rtl");
        }
    }
}
