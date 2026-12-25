// SPDX-License-Identifier: GPL-3.0-or-later
//! User-interface translations.
//!
//! English source strings are the lookup keys (gettext `msgid`s). Every
//! translation is a standard gettext file `po/<language>.po`; `build.rs`
//! embeds all of them into the binary, so nothing has to be installed next
//! to the executable and a new language needs no code change. Only the
//! catalog of the selected language is parsed, on first use.
//!
//! `po/thunar-image-converter.pot` is the template for translators. It is
//! generated from the `tr`, `trn` and `tr_in` calls in the sources; the
//! `template_is_up_to_date` test fails when it is stale.

mod po;

use std::fmt::Display;
use std::sync::OnceLock;

pub use po::Catalog;

include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));

/// Language codes of the embedded translations (`ro`, `fr`, ...).
pub fn available_languages() -> Vec<&'static str> {
    CATALOGS.iter().map(|(code, _)| *code).collect()
}

/// The parsed catalog of an embedded language. A file that cannot be
/// parsed is reported once on stderr and treated as missing (English).
pub fn catalog(code: &str) -> Option<&'static Catalog> {
    static LOADED: OnceLock<Vec<OnceLock<Option<Catalog>>>> = OnceLock::new();
    let loaded = LOADED.get_or_init(|| CATALOGS.iter().map(|_| OnceLock::new()).collect());
    let index = CATALOGS.iter().position(|(known, _)| *known == code)?;
    loaded[index]
        .get_or_init(|| match Catalog::parse(CATALOGS[index].1) {
            Ok(catalog) => Some(catalog),
            Err(error) => {
                eprintln!("{}: ignoring po/{code}.po: {error}", crate::APP_NAME);
                None
            }
        })
        .as_ref()
}

/// The catalog code for a locale such as `fr_BE.UTF-8@euro`: tries
/// `fr_BE@euro`, `fr_BE`, `fr@euro` and `fr`, case-insensitively.
pub fn match_locale<'a>(locale: &str, available: &[&'a str]) -> Option<&'a str> {
    let (base, modifier) = match locale.split_once('@') {
        Some((base, modifier)) => (base, Some(modifier)),
        None => (locale, None),
    };
    let base = base.split('.').next().unwrap_or("");
    let language = base.split('_').next().unwrap_or("");
    if language.is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    if let Some(modifier) = modifier {
        candidates.push(format!("{base}@{modifier}"));
    }
    candidates.push(base.to_owned());
    if let Some(modifier) = modifier {
        candidates.push(format!("{language}@{modifier}"));
    }
    candidates.push(language.to_owned());
    candidates.iter().find_map(|candidate| available.iter().find(|code| code.eq_ignore_ascii_case(candidate)).copied())
}

fn is_english(locale: &str) -> bool {
    let lower = locale.to_ascii_lowercase();
    lower.starts_with("en") || lower == "c" || lower.starts_with("c.") || lower == "posix"
}

/// Follows the usual Unix preference order: every entry of `LANGUAGE`
/// (when `use_language_list` is set), then the effective locale from
/// `LC_ALL`, `LC_MESSAGES` or `LANG`. The first entry that is English
/// (or `C`/`POSIX`) or has a catalog wins; None means English.
pub fn resolve_language<'a>(
    var: impl Fn(&str) -> Option<String>,
    use_language_list: bool,
    available: &[&'a str],
) -> Option<&'a str> {
    let mut candidates: Vec<String> = Vec::new();
    if use_language_list {
        if let Some(list) = var("LANGUAGE") {
            candidates.extend(list.split(':').filter(|s| !s.is_empty()).map(str::to_owned));
        }
    }
    if let Some(locale) =
        ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|name| var(name)).find(|value| !value.is_empty())
    {
        candidates.push(locale);
    }
    for candidate in candidates {
        if is_english(&candidate) {
            return None;
        }
        if let Some(code) = match_locale(&candidate, available) {
            return Some(code);
        }
    }
    None
}

/// The catalog selected by the process environment (cached).
fn active() -> Option<&'static Catalog> {
    static ACTIVE: OnceLock<Option<&'static Catalog>> = OnceLock::new();
    *ACTIVE.get_or_init(|| {
        resolve_language(|name| std::env::var(name).ok(), true, &available_languages()).and_then(catalog)
    })
}

/// Translates a plain string. Unknown strings are returned unchanged.
pub fn tr(source: &'static str) -> &'static str {
    tr_in(active(), source)
}

/// Translates a plain string with an explicit catalog (None = English).
pub fn tr_in(catalog: Option<&'static Catalog>, source: &'static str) -> &'static str {
    catalog.and_then(|c| c.get(source)).unwrap_or(source)
}

/// Translates a numerus string. `one` is also the catalog key; `%n` is
/// replaced with the count.
pub fn trn(one: &'static str, other: &'static str, n: u64) -> String {
    let english = if n == 1 { one } else { other };
    let template = active().and_then(|c| c.get_plural(one, n)).unwrap_or(english);
    template.replace("%n", &n.to_string())
}

/// Qt-style `%1`..`%9` placeholder substitution in a single pass, so text
/// inserted for one placeholder is never re-interpreted as another one.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            if let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
                if digit >= 1 && (digit as usize) <= args.len() {
                    chars.next();
                    out.push_str(&args[digit as usize - 1].to_string());
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap, HashSet};
    use std::path::{Path, PathBuf};

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    #[test]
    fn language_detection_follows_preference_order() {
        let available = ["fr", "pt_BR", "ro", "sr@latin"];
        let resolve = |pairs: &[(&str, &str)]| resolve_language(env(pairs), true, &available);
        assert_eq!(resolve(&[("LANG", "ro_RO.UTF-8")]), Some("ro"));
        assert_eq!(resolve(&[("LANG", "fr_BE.UTF-8")]), Some("fr"));
        assert_eq!(resolve(&[("LANG", "en_US.UTF-8")]), None);
        assert_eq!(resolve(&[("LANGUAGE", "en:ro"), ("LANG", "ro_RO.UTF-8")]), None);
        assert_eq!(resolve(&[("LANGUAGE", "de:ro")]), Some("ro"), "untranslated languages are skipped");
        assert_eq!(resolve(&[("LC_ALL", ""), ("LC_MESSAGES", "ro_RO"), ("LANG", "en_US")]), Some("ro"));
        assert_eq!(resolve(&[("LANG", "C.UTF-8")]), None);
        assert_eq!(resolve(&[]), None);
        assert_eq!(resolve(&[("LANG", "pt_BR.UTF-8")]), Some("pt_BR"));
        assert_eq!(resolve(&[("LANG", "pt_PT.UTF-8")]), None, "pt_BR is not used for pt_PT");
        assert_eq!(resolve(&[("LANG", "sr_RS.UTF-8@latin")]), Some("sr@latin"));
        // Thunar menu labels ignore LANGUAGE.
        assert_eq!(resolve_language(env(&[("LANGUAGE", "fr"), ("LANG", "ro_RO")]), false, &available), Some("ro"));
    }

    #[test]
    fn fill_is_single_pass() {
        assert_eq!(fill("%1: %2", &[&"a%2", &"b"]), "a%2: b");
        assert_eq!(fill("%1 of %3", &[&1, &2, &3]), "1 of 3");
        assert_eq!(fill("100%", &[&1]), "100%");
    }

    #[test]
    fn embedded_catalogs_translate() {
        let ro = catalog("ro").expect("Romanian catalog");
        assert_eq!(tr_in(Some(ro), "Cancel"), "Anulează");
        assert_eq!(tr_in(None, "Cancel"), "Cancel");
        assert_eq!(tr_in(Some(ro), "not a message"), "not a message");
        let forms: Vec<_> = [1, 0, 2, 20, 101, 120].iter().map(|&n| ro.get_plural("%n image selected", n)).collect();
        assert_eq!(
            forms,
            [
                Some("%n imagine selectată"),
                Some("%n imagini selectate"),
                Some("%n imagini selectate"),
                Some("%n de imagini selectate"),
                Some("%n imagini selectate"),
                Some("%n de imagini selectate")
            ]
        );
        let fr = catalog("fr").expect("French catalog");
        assert_eq!(fr.get_plural("%n image selected", 0), Some("%n image sélectionnée"));
        assert_eq!(fr.get_plural("%n image selected", 2), Some("%n images sélectionnées"));
        assert!(catalog("xx").is_none());
    }

    // ---- Template extraction ------------------------------------------

    /// A message found in the sources.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Message {
        id: String,
        plural: Option<String>,
        files: BTreeSet<String>,
    }

    fn manifest_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    /// Every `.rs` file below `src/` except the translation machinery.
    fn source_files() -> Vec<PathBuf> {
        fn walk(directory: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(directory).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let root = manifest_dir();
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        files.retain(|f| {
            let relative = f.strip_prefix(&root).unwrap();
            relative != Path::new("src/i18n.rs") && !relative.starts_with("src/i18n")
        });
        files.sort();
        files
    }

    /// Decodes the escapes of a (non-raw) Rust string literal body.
    fn rust_unescape(literal: &str) -> String {
        let mut out = String::new();
        let mut chars = literal.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                out.push(ch);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some('u') => {
                    let code: String = chars.by_ref().skip(1).take_while(|&c| c != '}').collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap());
                }
                Some('\n') => {
                    while chars.peek().is_some_and(|c| c.is_whitespace()) {
                        chars.next();
                    }
                }
                Some(other) => out.push(other),
                None => {}
            }
        }
        out
    }

    fn extract_messages() -> Vec<Message> {
        let literal = r#""((?:[^"\\]|\\.)*)""#;
        let call = regex::Regex::new(&format!(
            r"\b(trn?|tr_in)\(\s*(?:[A-Za-z_][A-Za-z0-9_.]*\s*,\s*)?{literal}(?:\s*,\s*{literal})?"
        ))
        .unwrap();
        let root = manifest_dir();
        let mut messages: Vec<Message> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for file in source_files() {
            let text = std::fs::read_to_string(&file).unwrap();
            let relative = file.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
            for captures in call.captures_iter(&text) {
                let id = rust_unescape(&captures[2]);
                let plural = (&captures[1] == "trn").then(|| rust_unescape(&captures[3]));
                match index.get(&id) {
                    Some(&i) => {
                        assert_eq!(messages[i].plural, plural, "{id:?} is used both as plain and plural message");
                        messages[i].files.insert(relative.clone());
                    }
                    None => {
                        index.insert(id.clone(), messages.len());
                        messages.push(Message { id, plural, files: BTreeSet::from([relative.clone()]) });
                    }
                }
            }
        }
        messages
    }

    fn uses_placeholders(text: &str) -> bool {
        text.contains("%n") || (1..=9).any(|d| text.contains(&format!("%{d}")))
    }

    fn render_template(messages: &[Message]) -> String {
        let mut out = String::from(
            "# Translation template for Thunar Image Converter.\n\
             # Generated from the sources; do not edit by hand. After changing\n\
             # user-interface strings, regenerate it with:\n\
             #   UPDATE_POT=1 cargo test --lib template_is_up_to_date\n\
             # Start a new language with: cp po/thunar-image-converter.pot po/<code>.po\n\
             # Update a translation with: msgmerge --update po/<code>.po po/thunar-image-converter.pot\n\
             msgid \"\"\n\
             msgstr \"\"\n\
             \"Project-Id-Version: thunar-image-converter\\n\"\n\
             \"Language: \\n\"\n\
             \"MIME-Version: 1.0\\n\"\n\
             \"Content-Type: text/plain; charset=UTF-8\\n\"\n\
             \"Content-Transfer-Encoding: 8bit\\n\"\n\
             \"Plural-Forms: nplurals=INTEGER; plural=EXPRESSION;\\n\"\n",
        );
        for message in messages {
            out.push('\n');
            if message.files.contains("src/uca.rs") {
                out.push_str("#. Thunar context menu (written into uca.xml at install time)\n");
            }
            out.push_str(&format!("#: {}\n", message.files.iter().cloned().collect::<Vec<_>>().join(" ")));
            if uses_placeholders(&message.id) || message.plural.is_some() {
                out.push_str("#, qt-format\n");
            }
            out.push_str(&po::quote("msgid", &message.id));
            match &message.plural {
                Some(plural) => {
                    out.push_str(&po::quote("msgid_plural", plural));
                    out.push_str("msgstr[0] \"\"\nmsgstr[1] \"\"\n");
                }
                None => out.push_str("msgstr \"\"\n"),
            }
        }
        out
    }

    #[test]
    fn template_is_up_to_date() {
        let messages = extract_messages();
        assert!(messages.len() > 100, "extraction found only {} messages", messages.len());
        let expected = render_template(&messages);
        let path = manifest_dir().join("po").join("thunar-image-converter.pot");
        if std::env::var_os("UPDATE_POT").is_some() {
            std::fs::write(&path, &expected).unwrap();
            return;
        }
        let actual = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            actual == expected,
            "po/thunar-image-converter.pot is out of date; run: UPDATE_POT=1 cargo test --lib template_is_up_to_date"
        );
    }

    // ---- Catalog validation --------------------------------------------

    fn placeholders(text: &str) -> BTreeSet<String> {
        (1..=9).map(|d| format!("%{d}")).filter(|p| text.contains(p.as_str())).collect()
    }

    /// Every embedded `.po` file must parse, declare UTF-8 and a working
    /// plural rule, give every plural message all its forms and keep the
    /// `%1`..`%9` placeholders of the English text.
    #[test]
    fn every_catalog_is_valid() {
        assert!(!CATALOGS.is_empty());
        for (code, text) in CATALOGS {
            let entries = po::parse_entries(text).unwrap_or_else(|e| panic!("po/{code}.po: {e}"));
            let header = &entries.iter().find(|e| e.id.is_empty()).expect("header entry").translations[0];
            assert!(header.contains("charset=UTF-8"), "po/{code}.po must be UTF-8");
            assert!(header.contains(&format!("Language: {code}\n")), "po/{code}.po: Language header must be {code}");
            let catalog = Catalog::parse(text).unwrap_or_else(|e| panic!("po/{code}.po: {e}"));
            for n in 0..1000 {
                assert!(catalog.plural_index(n).is_some(), "po/{code}.po: plural rule fails for n = {n}");
            }

            let mut seen = HashSet::new();
            for entry in entries.iter().filter(|e| !e.id.is_empty()) {
                let at = format!("po/{code}.po:{}", entry.line);
                assert!(seen.insert((&entry.context, &entry.id)), "{at}: duplicate msgid {:?}", entry.id);
                if entry.fuzzy || entry.translations.iter().all(|t| t.is_empty()) {
                    continue;
                }
                let mut expected = placeholders(&entry.id);
                if let Some(plural) = &entry.id_plural {
                    assert_eq!(entry.translations.len(), catalog.nplurals(), "{at}: wrong number of plural forms");
                    expected.extend(placeholders(plural));
                }
                for translation in &entry.translations {
                    assert!(!translation.is_empty(), "{at}: some plural forms are empty");
                    assert_eq!(placeholders(translation), expected, "{at}: placeholders differ in {translation:?}");
                }
            }
        }
    }

    /// Romanian is maintained together with the code and must be complete.
    #[test]
    fn romanian_translation_is_complete() {
        let ro = catalog("ro").unwrap();
        let missing: Vec<String> = extract_messages()
            .into_iter()
            .filter(|m| match &m.plural {
                Some(_) => ro.get_plural(&m.id, 2).is_none(),
                None => ro.get(&m.id).is_none(),
            })
            .map(|m| m.id)
            .collect();
        assert!(missing.is_empty(), "untranslated in po/ro.po: {missing:#?}");
    }
}
