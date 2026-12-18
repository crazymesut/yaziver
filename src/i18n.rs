//! Translations. One JSON file per language in assets/lang/, embedded by build.rs.

use serde_json::{Map, Value};

include!(concat!(env!("OUT_DIR"), "/langs.rs"));

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("language files are checked by a test")
}

/// Puts the translations into a page that has a `/*LANGS*/{}` placeholder.
pub fn page(html: &str) -> String {
    let all: Map<String, Value> = FILES
        .iter()
        .map(|(code, t)| (code.to_string(), parse(t)))
        .collect();
    // "<" is escaped so no translation can close the surrounding <script>.
    let json = Value::Object(all).to_string().replace('<', "\\u003c");
    html.replacen("/*LANGS*/{}", &json, 1)
}

/// Texts of the tray menu, in the language of the operating system.
#[cfg(any(windows, target_os = "macos"))]
pub struct Menu(Value, Value);

#[cfg(any(windows, target_os = "macos"))]
impl Menu {
    pub fn system() -> Self {
        let wanted = system_language().unwrap_or_default();
        let find = |code: &str| {
            FILES
                .iter()
                .find(|(c, _)| *c == code)
                .map(|(_, t)| parse(t))
        };
        let english = find("en").expect("en.json exists");
        Self(find(&wanted).unwrap_or_else(|| english.clone()), english)
    }

    pub fn get(&self, key: &str) -> String {
        let text = |v: &Value| v["menu"][key].as_str().map(String::from);
        text(&self.0)
            .or_else(|| text(&self.1))
            .unwrap_or_else(|| key.to_string())
    }
}

/// Two-letter code of the user's preferred language, e.g. "tr".
#[cfg(target_os = "macos")]
fn system_language() -> Option<String> {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first: String = text
        .chars()
        .skip_while(|c| !c.is_ascii_alphabetic())
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    (!first.is_empty()).then(|| first.to_ascii_lowercase())
}

#[cfg(windows)]
fn system_language() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Control Panel\International",
            "/v",
            "LocaleName",
        ])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let locale = text.split_whitespace().last()?;
    Some(locale.split('-').next()?.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn keys(v: &Value, prefix: &str, out: &mut BTreeSet<String>) {
        match v.as_object() {
            Some(o) => o
                .iter()
                .for_each(|(k, v)| keys(v, &format!("{prefix}.{k}"), out)),
            None => {
                out.insert(prefix.to_string());
            }
        }
    }

    #[test]
    fn every_language_has_the_same_texts() {
        let of = |code: &str, text: &str| {
            let v: Value =
                serde_json::from_str(text).unwrap_or_else(|e| panic!("{code}.json: {e}"));
            let mut k = BTreeSet::new();
            keys(&v, "", &mut k);
            k
        };
        let (_, en) = FILES.iter().find(|(c, _)| *c == "en").expect("en.json");
        let expected = of("en", en);
        for (code, text) in FILES {
            let got = of(code, text);
            let missing: Vec<_> = expected.difference(&got).collect();
            let extra: Vec<_> = got.difference(&expected).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "{code}.json: missing {missing:?}, extra {extra:?}"
            );
        }
    }
}
