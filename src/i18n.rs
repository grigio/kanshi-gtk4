//! UI localisation.
//!
//! Messages are written in English and wrapped in [`tr!`], which is also the
//! keyword `i18n/update.sh` extracts into `i18n/kanshi-gtk4.pot`. At runtime
//! GNU gettext is asked first, so a distribution that installs the compiled
//! catalogs into `/usr/share/locale` gets the usual behaviour. On a plain
//! `cargo run` there are no installed catalogs, so we fall back to the MO files
//! that `build.rs` generated from `i18n/*.po` and embedded in the binary.

use gettextrs::{bind_textdomain_codeset, gettext, setlocale, textdomain, LocaleCategory};
use std::collections::HashMap;
use std::env;
use std::sync::OnceLock;

/// Gettext domain used for the installed catalogs (`<locale>/LC_MESSAGES/kanshi-gtk4.mo`).
pub const DOMAIN: &str = "kanshi-gtk4";

include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

static INIT: OnceLock<()> = OnceLock::new();
static EMBEDDED: OnceLock<Vec<Catalog>> = OnceLock::new();

struct Catalog {
    locale: String,
    messages: HashMap<String, String>,
}

/// Initialise gettext. Safe to call repeatedly; it runs once.
pub fn init() {
    INIT.get_or_init(|| {
        // `setlocale` is unsafe only because it mutates process-wide state;
        // this runs before any UI or background thread is started.
        unsafe {
            let _ = setlocale(LocaleCategory::LcAll, "");
        }
        let _ = textdomain(DOMAIN);
        let _ = bind_textdomain_codeset(DOMAIN, "UTF-8");
    });
}

/// Translate a message, falling back to the English msgid.
///
/// This also works for a dynamic string that happens to be an exact msgid
/// (for example a warning produced in the backend layer).
pub fn translate(msgid: &str) -> String {
    init();
    let system = gettext(msgid);
    if system != msgid {
        return system;
    }
    lookup_embedded(msgid).unwrap_or_else(|| msgid.to_owned())
}

/// Translate a message and substitute `{name}` placeholders.
pub fn translate_with(msgid: &str, args: &[(&str, String)]) -> String {
    let template = translate(msgid);
    substitute(&template, args)
}

/// Helper used by [`tr!`] so values of different types can share one slice.
pub fn to_arg<T: ToString>(value: T) -> String {
    value.to_string()
}

/// Look up an already-composed string. No-op when it is not a known msgid.
pub fn translate_str(message: &str) -> String {
    translate(message)
}

/// Wrap a translatable message.
///
/// ```
/// use kanshi_gtk4::tr;
///
/// let _ = tr!("Apply");
/// let name = "DP-1";
/// let _ = tr!("{name}: no mode selected.", name = name);
/// ```
#[macro_export]
macro_rules! tr {
    ($msgid:expr) => {
        $crate::i18n::translate($msgid)
    };
    ($msgid:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::translate_with(
            $msgid,
            &[$((stringify!($name), $crate::i18n::to_arg($value))),+],
        )
    };
}

fn substitute(template: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            break;
        };
        let name = &after[..end];
        out.push_str(&rest[..start]);
        if let Some((_, value)) = args.iter().find(|(arg, _)| *arg == name) {
            out.push_str(value);
        } else {
            out.push('{');
            out.push_str(name);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn embedded() -> &'static Vec<Catalog> {
    EMBEDDED.get_or_init(|| {
        CATALOGS
            .iter()
            .map(|(locale, bytes)| Catalog {
                locale: (*locale).to_owned(),
                messages: parse_mo(bytes),
            })
            .collect()
    })
}

fn lookup_embedded(msgid: &str) -> Option<String> {
    lookup_embedded_for(msgid, &current_languages())
}

fn lookup_embedded_for(msgid: &str, languages: &[String]) -> Option<String> {
    let catalogs = embedded();
    for language in languages {
        for candidate in [language.as_str(), language.split('_').next().unwrap_or("")] {
            if candidate.is_empty() {
                continue;
            }
            if let Some(catalog) = catalogs.iter().find(|c| c.locale == candidate) {
                if let Some(text) = catalog.messages.get(msgid) {
                    return Some(text.clone());
                }
            }
        }
    }
    None
}

/// Language priorities in the same order as GNU gettext: `LANGUAGE` overrides
/// the locale categories, then `LC_ALL`, `LC_MESSAGES` and `LANG`.
fn current_languages() -> Vec<String> {
    let mut languages = Vec::new();
    for variable in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let Ok(value) = env::var(variable) else {
            continue;
        };
        for part in value.split(':') {
            let code = part
                .split('.')
                .next()
                .unwrap_or(part)
                .split('@')
                .next()
                .unwrap_or(part);
            if code.is_empty() || code == "C" || code == "POSIX" {
                continue;
            }
            if !languages.iter().any(|seen| seen == code) {
                languages.push(code.to_owned());
            }
        }
    }
    languages
}

/// Minimal GNU MO reader for the catalogs embedded by `build.rs`.
fn parse_mo(bytes: &[u8]) -> HashMap<String, String> {
    let mut messages = HashMap::new();
    if bytes.len() < 28 {
        return messages;
    }
    let word = |offset: usize| {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
    };
    let magic = word(0);
    let little = match magic {
        0x9504_12de => true,
        0xde12_0495 => false,
        _ => return messages,
    };
    let read = |offset: usize| {
        let value = word(offset);
        if little {
            value
        } else {
            value.swap_bytes()
        }
    };
    let count = read(8) as usize;
    let originals = read(12) as usize;
    let translations = read(16) as usize;
    if bytes.len() < originals + 8 * count || bytes.len() < translations + 8 * count {
        return messages;
    }
    for index in 0..count {
        let original = originals + 8 * index;
        let translated = translations + 8 * index;
        let (id_len, id_offset) = (read(original) as usize, read(original + 4) as usize);
        let (text_len, text_offset) = (read(translated) as usize, read(translated + 4) as usize);
        if bytes.len() < id_offset + id_len || bytes.len() < text_offset + text_len {
            continue;
        }
        let Ok(id) = std::str::from_utf8(&bytes[id_offset..id_offset + id_len]) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes[text_offset..text_offset + text_len]) else {
            continue;
        };
        messages.insert(id.to_owned(), text.to_owned());
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_fallback_keeps_the_msgid() {
        assert_eq!(
            translate("A string no catalog knows"),
            "A string no catalog knows"
        );
    }

    #[test]
    fn placeholders_are_substituted() {
        // Use a msgid no catalog knows, so the result does not depend on the
        // language of the environment running the tests.
        let args = [("name", "DP-1".to_string())];
        assert_eq!(
            translate_with("A string no catalog knows: {name}.", &args),
            "A string no catalog knows: DP-1."
        );
        let args = [("a", "1".to_string()), ("b", "2".to_string())];
        assert_eq!(substitute("x {b} y {a}", &args), "x 2 y 1");
    }

    #[test]
    fn embedded_italian_catalog_is_readable() {
        let catalog = embedded()
            .iter()
            .find(|catalog| catalog.locale == "it")
            .expect("Italian catalog");
        assert_eq!(
            catalog.messages.get("Apply").map(String::as_str),
            Some("Applica")
        );
    }

    #[test]
    fn embedded_lookup_uses_language_priority() {
        let languages = ["it_IT".to_string(), "en".to_string()];
        assert_eq!(
            lookup_embedded_for("Apply", &languages).as_deref(),
            Some("Applica")
        );
        assert_eq!(lookup_embedded_for("Apply", &["en".to_string()]), None);
    }
}
