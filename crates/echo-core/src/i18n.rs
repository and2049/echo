use std::collections::HashMap;
use std::sync::LazyLock;

/// Every node of a locale by dotted key. `None` marks a node that is not a string (a section,
/// say), which resolves to the key itself rather than falling back to English.
type Strings = HashMap<String, Option<String>>;

static EN: LazyLock<Strings> = LazyLock::new(|| flatten(include_str!("../../../locales/en.json")));
static ZH: LazyLock<Strings> =
    LazyLock::new(|| flatten(include_str!("../../../locales/zh-CN.json")));

fn flatten(json: &str) -> Strings {
    fn walk(prefix: &str, node: &serde_json::Map<String, serde_json::Value>, out: &mut Strings) {
        for (name, value) in node {
            let key = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            if let serde_json::Value::Object(children) = value {
                walk(&key, children, out);
            }
            out.insert(key, value.as_str().map(str::to_owned));
        }
    }
    let root: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json).unwrap();
    let mut out = Strings::new();
    walk("", &root, &mut out);
    out
}

/// Parses the bundled locales up front; [`t`] would otherwise do so on first use.
pub fn init() {
    LazyLock::force(&EN);
    LazyLock::force(&ZH);
}

/// Looks `key` up in `lang`, falling back to English and then to the key itself. Unknown
/// languages read English.
pub fn t(key: &str, lang: &str) -> String {
    let strings: &Strings = match lang {
        "zh" | "zh-CN" => &ZH,
        _ => &EN,
    };
    match strings.get(key) {
        Some(Some(text)) => text.clone(),
        None if !std::ptr::eq(strings, &*EN) => t(key, "en"),
        _ => key.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_locale_has_the_same_keys() {
        let en: BTreeSet<_> = EN.keys().collect();
        let zh: BTreeSet<_> = ZH.keys().collect();
        assert!(
            en.is_subset(&zh),
            "missing from zh-CN: {:?}",
            en.difference(&zh)
        );
        assert!(
            zh.is_subset(&en),
            "missing from en: {:?}",
            zh.difference(&en)
        );
    }

    #[test]
    fn lookups_fall_back_to_english_then_to_the_key() {
        assert_eq!(
            t("desktop.tray.show", "en"),
            EN["desktop.tray.show"].clone().unwrap()
        );
        assert_eq!(
            t("desktop.tray.show", "zh"),
            t("desktop.tray.show", "zh-CN")
        );
        assert_ne!(t("desktop.tray.show", "zh"), t("desktop.tray.show", "en"));
        assert_eq!(t("desktop.tray.show", "fr"), t("desktop.tray.show", "en"));
        assert_eq!(t("desktop.no.such.key", "zh"), "desktop.no.such.key");
        assert_eq!(t("desktop.tray", "zh"), "desktop.tray");
        assert_eq!(t("", "en"), "");
    }
}
