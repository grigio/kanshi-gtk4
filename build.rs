//! Compile the PO catalogs in `i18n/` into GNU MO files and generate the list
//! of catalogs embedded in the binary.
//!
//! This is deliberately a plain-Rust PO reader/MO writer: the build must not
//! depend on `msgfmt` being installed (Debian CI, for example, only has
//! build-essential). `i18n/update.sh` uses the usual gettext tools to refresh
//! the template and the translations, but compiling them needs no tools.

use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Default)]
struct Entry {
    msgid: String,
    msgstr: String,
    plural: Option<String>,
    plural_msgstrs: Vec<(usize, String)>,
    fuzzy: bool,
}

#[derive(Clone, Copy)]
enum Field {
    None,
    Id,
    Str,
    PluralId,
    PluralStr(usize),
}

fn unquote(line: &str) -> String {
    let line = line.trim();
    let Some(rest) = line.strip_prefix('"') else {
        return String::new();
    };
    let Some(end) = rest.rfind('"') else {
        return String::new();
    };
    unescape(&rest[..end])
}

fn unescape(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 >= bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        match bytes[i] {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'a' => out.push(7),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'v' => out.push(11),
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            c @ b'0'..=b'7' => {
                let mut value = u32::from(c - b'0');
                let mut consumed = 0;
                while consumed < 2 && i + 1 < bytes.len() {
                    let next = bytes[i + 1];
                    if !(b'0'..=b'7').contains(&next) {
                        break;
                    }
                    value = value * 8 + u32::from(next - b'0');
                    i += 1;
                    consumed += 1;
                }
                out.push(value as u8);
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_po(text: &str) -> (String, Vec<(String, String)>) {
    let mut entries: Vec<Entry> = Vec::new();
    let mut current: Option<Entry> = None;
    let mut field = Field::None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            if line.starts_with("#~") {
                continue;
            }
            if line.starts_with("#,") && line.split(',').any(|flag| flag.trim() == "fuzzy") {
                if let Some(entry) = &mut current {
                    entry.fuzzy = true;
                }
            }
            if line.is_empty() {
                if let Some(entry) = current.take() {
                    push_entry(&mut entries, entry);
                }
                field = Field::None;
            }
            continue;
        }
        if line.starts_with('"') {
            let value = unquote(line);
            if let Some(entry) = &mut current {
                match field {
                    Field::Id => entry.msgid.push_str(&value),
                    Field::Str => entry.msgstr.push_str(&value),
                    Field::PluralId => {
                        if let Some(plural) = &mut entry.plural {
                            plural.push_str(&value);
                        }
                    }
                    Field::PluralStr(index) => {
                        if let Some((_, text)) =
                            entry.plural_msgstrs.iter_mut().find(|(n, _)| *n == index)
                        {
                            text.push_str(&value);
                        }
                    }
                    Field::None => {}
                }
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("msgctxt ") {
            // Contexts are stored in the key as in a standard MO file. No
            // catalog currently uses them, but keep the reader honest.
            if let Some(entry) = current.take() {
                push_entry(&mut entries, entry);
            }
            let mut msgid = String::from("\x04");
            msgid.push_str(&unquote(rest));
            current = Some(Entry {
                msgid,
                ..Default::default()
            });
            field = Field::None;
        } else if let Some(rest) = line.strip_prefix("msgid_plural ") {
            if let Some(entry) = &mut current {
                entry.plural = Some(unquote(rest));
                field = Field::PluralId;
            }
        } else if let Some(rest) = line.strip_prefix("msgstr[") {
            if let Some(entry) = &mut current {
                if let Some((index, rest)) = rest.split_once(']') {
                    if let Ok(index) = index.trim().parse::<usize>() {
                        entry
                            .plural_msgstrs
                            .push((index, unquote(rest.trim_start())));
                        field = Field::PluralStr(index);
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("msgid ") {
            if let Some(entry) = current.take() {
                push_entry(&mut entries, entry);
            }
            current = Some(Entry {
                msgid: unquote(rest),
                ..Default::default()
            });
            field = Field::Id;
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            if let Some(entry) = &mut current {
                entry.msgstr = unquote(rest);
                field = Field::Str;
            }
        }
    }
    if let Some(entry) = current {
        push_entry(&mut entries, entry);
    }

    let mut header = String::new();
    let mut messages = Vec::new();
    for entry in entries {
        if entry.msgid.is_empty() {
            if !entry.fuzzy {
                header = entry.msgstr;
            }
            continue;
        }
        if entry.fuzzy {
            continue;
        }
        let (key, value) = if let Some(plural) = entry.plural {
            if entry.plural_msgstrs.is_empty() {
                continue;
            }
            let mut plural_msgstrs = entry.plural_msgstrs;
            plural_msgstrs.sort_by_key(|(index, _)| *index);
            let values: Vec<String> = plural_msgstrs
                .into_iter()
                .map(|(_, text)| text)
                .filter(|text| !text.is_empty())
                .collect();
            if values.is_empty() {
                continue;
            }
            (format!("{}\0{}", entry.msgid, plural), values.join("\0"))
        } else if entry.msgstr.is_empty() {
            continue;
        } else {
            (entry.msgid, entry.msgstr)
        };
        messages.push((key, value));
    }
    messages.sort_by(|a, b| a.0.cmp(&b.0));
    (header, messages)
}

fn push_entry(entries: &mut Vec<Entry>, entry: Entry) {
    if entry.msgid.is_empty() && entry.msgstr.is_empty() && entry.plural.is_none() {
        return;
    }
    entries.push(entry);
}

/// Write a little-endian GNU MO file. A single hash table is not needed for a
/// few hundred strings; offset 0 means "no hash table".
fn write_mo(header: &str, messages: &[(String, String)]) -> Vec<u8> {
    let count = messages.len() + usize::from(!header.is_empty());
    let originals_offset = 28;
    let translations_offset = originals_offset + 8 * count;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&0x9504_12deu32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes()); // revision
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    bytes.extend_from_slice(&(originals_offset as u32).to_le_bytes());
    bytes.extend_from_slice(&(translations_offset as u32).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes()); // hash table size
    bytes.extend_from_slice(&0u32.to_le_bytes()); // hash table offset
    bytes.resize(translations_offset + 8 * count, 0);

    let mut strings = Vec::new();
    let mut entries: Vec<(&str, &str)> = Vec::with_capacity(count);
    if !header.is_empty() {
        entries.push(("", header));
    }
    for (key, value) in messages {
        entries.push((key, value));
    }
    for (index, (key, value)) in entries.iter().enumerate() {
        let original_offset = translations_offset + 8 * count + strings.len();
        strings.extend_from_slice(key.as_bytes());
        strings.push(0);
        let translation_offset = translations_offset + 8 * count + strings.len();
        strings.extend_from_slice(value.as_bytes());
        strings.push(0);
        let table = originals_offset + 8 * index;
        bytes[table..table + 4].copy_from_slice(&(key.len() as u32).to_le_bytes());
        bytes[table + 4..table + 8].copy_from_slice(&(original_offset as u32).to_le_bytes());
        let table = translations_offset + 8 * index;
        bytes[table..table + 4].copy_from_slice(&(value.len() as u32).to_le_bytes());
        bytes[table + 4..table + 8].copy_from_slice(&(translation_offset as u32).to_le_bytes());
    }
    bytes.extend_from_slice(&strings);
    bytes
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=i18n");

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("out dir"));
    let mo_dir = out_dir.join("mo");
    fs::create_dir_all(&mo_dir).expect("create MO directory");

    let mut locales: Vec<String> = Vec::new();
    let source_dir = manifest_dir.join("i18n");
    if let Ok(files) = fs::read_dir(&source_dir) {
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|e| e.to_str()) != Some("po") {
                continue;
            }
            let Some(locale) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let text = fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("reading {}: {err}", path.display()));
            let (header, messages) = parse_po(text.trim_start_matches('\u{feff}'));
            let mo = write_mo(&header, &messages);
            fs::write(mo_dir.join(format!("{locale}.mo")), mo).expect("write MO file");
            locales.push(locale.to_string());
        }
    }
    locales.sort();

    let mut generated = String::from("// Generated by build.rs. Do not edit.\n");
    generated.push_str("pub static CATALOGS: &[(&str, &[u8])] = &[\n");
    for locale in &locales {
        generated.push_str(&format!(
            "    (\"{locale}\", include_bytes!(concat!(env!(\"OUT_DIR\"), \"/mo/{locale}.mo\"))),\n"
        ));
    }
    generated.push_str("];\n");
    fs::write(out_dir.join("catalogs.rs"), generated).expect("write catalogs.rs");
}
