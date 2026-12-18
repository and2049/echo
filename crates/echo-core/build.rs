use serde_json::Value;
use std::{env, fmt::Write, fs, path::PathBuf};

fn catalog(locale: &str) -> Value {
    let path = format!("../../locales/{locale}.json");
    println!("cargo:rerun-if-changed={path}");
    serde_json::from_str(&fs::read_to_string(&path).unwrap())
        .unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// Generated names are emitted as raw identifiers so keys such as `move` or `type` compile;
/// the path keywords below cannot be raw identifiers and are rejected instead.
fn rust_name(path: &str, name: &str) -> String {
    assert!(
        !matches!(name, "crate" | "self" | "super"),
        "{path}: {name:?} cannot be used as a module, function or placeholder name"
    );
    format!("r#{name}")
}

fn placeholders<'a>(path: &str, text: &'a str) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find(['{', '}']) {
        let (brace, tail) = rest[index..].split_at(1);
        if let Some(suffix) = tail.strip_prefix(brace) {
            rest = suffix;
            continue;
        }
        assert!(brace == "{", "{path}: unmatched closing brace in {text:?}");
        let Some((name, suffix)) = tail.split_once('}') else {
            panic!("{path}: unmatched opening brace in {text:?}");
        };
        assert!(identifier(name), "{path}: invalid template {text:?}");
        rust_name(path, name);
        if !names.contains(&name) {
            names.push(name);
        }
        rest = suffix;
    }
    names
}

fn generate(out: &mut String, path: &str, en: &Value, zh: &Value) {
    let (Some(en), Some(zh)) = (en.as_object(), zh.as_object()) else {
        panic!("{path}: expected a section in both locales");
    };
    for name in zh.keys() {
        assert!(en.contains_key(name), "missing English key: {path}.{name}");
    }
    for (name, value) in en {
        let path = format!("{path}.{name}");
        assert!(identifier(name), "invalid translation key: {path}");
        let translated = zh
            .get(name)
            .unwrap_or_else(|| panic!("missing zh-CN key: {path}"));
        let singular = value.get("one").and_then(Value::as_str);
        if value.is_object() && singular.is_none() {
            writeln!(out, "pub mod {} {{", rust_name(&path, name)).unwrap();
            generate(out, &path, value, translated);
            out.push_str("}\n");
            continue;
        }
        let plural = if singular.is_some() {
            assert_eq!(
                value.as_object().unwrap().len(),
                2,
                "{path}: expected one and other"
            );
            value.get("other").and_then(Value::as_str)
        } else {
            value.as_str()
        };
        let (Some(en), Some(zh)) = (plural, translated.as_str()) else {
            panic!("{path}: expected text in both locales");
        };
        let args = placeholders(&path, en);
        let other = placeholders(&path, zh);
        assert!(
            args.len() == other.len() && args.iter().all(|arg| other.contains(arg)),
            "{path}: incompatible placeholders {args:?} and {other:?}"
        );
        let en = if let Some(one) = singular {
            let names = placeholders(&path, one);
            assert!(
                args.contains(&"count")
                    && names.len() == args.len()
                    && args.iter().all(|arg| names.contains(arg)),
                "{path}: expected matching plural arguments including count"
            );
            format!("if count == 1 {{ {one:?} }} else {{ {en:?} }}")
        } else {
            format!("{en:?}")
        };
        let key = format!("crate::i18n::Key {{ en: {en}, zh: {zh:?} }}");
        if args.is_empty() {
            writeln!(
                out,
                "pub const {}: crate::i18n::Key = {key};",
                name.to_ascii_uppercase()
            )
            .unwrap();
        } else {
            write!(out, "pub fn {}(", rust_name(&path, name)).unwrap();
            for arg in &args {
                let ident = rust_name(&path, arg);
                if singular.is_some() && *arg == "count" {
                    write!(out, "{ident}: usize,").unwrap();
                } else {
                    write!(out, "{ident}: impl std::fmt::Display,").unwrap();
                }
            }
            write!(
                out,
                ") -> crate::i18n::Message {{ crate::i18n::Message {{ key: {key}, args: vec!["
            )
            .unwrap();
            for arg in args {
                write!(out, "({arg:?}, {}.to_string()),", rust_name(&path, arg)).unwrap();
            }
            out.push_str("] } }\n");
        }
    }
}

fn main() {
    let mut keys = String::new();
    generate(&mut keys, "keys", &catalog("en"), &catalog("zh-CN"));
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("keys.rs"),
        keys,
    )
    .unwrap();
}
