pub mod keys {
    include!(concat!(env!("OUT_DIR"), "/keys.rs"));
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Locale {
    #[default]
    English,
    ChineseSimplified,
}

impl Locale {
    pub const ALL: [Self; 2] = [Self::English, Self::ChineseSimplified];
    pub const CODES: [&str; 3] = ["en", "zh", "zh-CN"];

    pub fn parse(language: &str) -> Option<Self> {
        if language.eq_ignore_ascii_case("en") {
            Some(Self::English)
        } else if language.eq_ignore_ascii_case("zh") || language.eq_ignore_ascii_case("zh-CN") {
            Some(Self::ChineseSimplified)
        } else {
            None
        }
    }

    pub fn from_language(language: &str) -> Self {
        Self::parse(language).unwrap_or_default()
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::ChineseSimplified => "zh-CN",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::ChineseSimplified => "简体中文",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key {
    en: &'static str,
    zh: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message {
    key: Key,
    args: Vec<(&'static str, String)>,
}

impl From<Key> for Message {
    fn from(key: Key) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }
}

pub fn t(message: impl Into<Message>, lang: &str) -> String {
    Locale::from_language(lang).t(message)
}

impl Locale {
    pub fn t(self, message: impl Into<Message>) -> String {
        let Message { key, args } = message.into();
        let mut text = match self {
            Locale::English => key.en,
            Locale::ChineseSimplified => key.zh,
        };
        let mut rendered = String::with_capacity(text.len());
        while let Some(index) = text.find(['{', '}']) {
            rendered.push_str(&text[..index]);
            let (brace, tail) = text[index..].split_at(1);
            if let Some(suffix) = tail.strip_prefix(brace) {
                rendered.push_str(brace);
                text = suffix;
                continue;
            }
            let (name, suffix) = tail.split_once('}').unwrap();
            let (_, value) = args.iter().find(|(arg, _)| *arg == name).unwrap();
            rendered.push_str(value);
            text = suffix;
        }
        rendered.push_str(text);
        rendered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_and_unknown_languages() {
        for locale in Locale::ALL {
            assert_eq!(Locale::parse(locale.code()), Some(locale));
        }
        assert_eq!(Locale::parse("zh"), Locale::parse("zh-CN"));
        assert_eq!(Locale::parse("fr"), None);
        assert_eq!(Locale::parse("EN"), Some(Locale::English));
        assert_eq!(Locale::parse("zh-cn"), Some(Locale::ChineseSimplified));
        assert_eq!(Locale::parse("ZH"), Some(Locale::ChineseSimplified));
        assert_eq!(Locale::parse("zh_CN"), None);
        assert_eq!(Locale::parse("en-US"), None);
        assert_eq!(t(keys::library::TOP_TRACKS, "fr"), "Top Tracks");
        assert_eq!(t(keys::library::TOP_TRACKS, "zh"), "热门曲目");
    }

    #[test]
    fn counts_follow_the_selected_language() {
        use keys::desktop::context::days_ago;
        assert_eq!(t(days_ago(0), "en"), "0 days ago");
        assert_eq!(t(days_ago(1), "en"), "1 day ago");
        assert_eq!(t(days_ago(2), "en"), "2 days ago");
        assert_eq!(t(days_ago(1), "zh"), "1 天前");
        assert_eq!(t(keys::artist::albums(1), "en"), "1 album");
        assert_eq!(t(keys::artist::albums(2), "zh"), "2 张专辑");
        assert_eq!(t(keys::artist::tracks(1), "en"), "1 track");
        assert_eq!(t(keys::artist::tracks(2), "zh"), "2 首歌曲");
    }

    #[test]
    fn interpolation_does_not_reinterpret_metadata() {
        let message = keys::desktop::duplicate_one("{playlist}", "Jazz");
        assert_eq!(t(message, "en"), "'{playlist}' is already in 'Jazz'");
    }

    #[test]
    fn translations_can_reorder_and_repeat_arguments() {
        let message = Message {
            key: Key {
                en: "{a} {b}",
                zh: "{b}{a}{b}",
            },
            args: vec![("a", "甲".into()), ("b", "乙".into())],
        };
        assert_eq!(t(message, "zh-CN"), "乙甲乙");
    }

    #[test]
    fn keyword_keys_are_generated() {
        assert_eq!(t(keys::desktop::help::MOVE, "en"), "Move down / up");
    }

    #[test]
    fn escaped_braces_render_literally() {
        let plain = Key {
            en: "{{literal}} }}{{",
            zh: "",
        };
        assert_eq!(t(plain, "en"), "{literal} }{");
        let templated = Message {
            key: Key {
                en: "{{{name}}} {{name}} {name}",
                zh: "",
            },
            args: vec![("name", "{{x}}".into())],
        };
        assert_eq!(t(templated, "en"), "{{{x}}} {name} {{x}}");
    }
}
