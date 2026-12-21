// --- 11-Language Localization + Persian/Arabic RTL Shaping ---

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const LANGUAGES: [(&str, &str); 12] = [
    ("auto", "Auto (System)"),
    ("en", "English"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("pl", "Polski"),
    ("pt-BR", "Português (Brasil)"),
    ("tr", "Türkçe"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("fa", "فارسی (Persian)"),
    ("ar", "العربية (Arabic)"),
];

// --- Catalogs (launcher/locales/<tag>.json, same schema as the runtime's locales/) ---
const SOURCES: [(&str, &str); 11] = [
    ("en", include_str!("../locales/en.json")),
    ("de", include_str!("../locales/de.json")),
    ("es", include_str!("../locales/es.json")),
    ("fr", include_str!("../locales/fr.json")),
    ("pl", include_str!("../locales/pl.json")),
    ("pt-BR", include_str!("../locales/pt-BR.json")),
    ("tr", include_str!("../locales/tr.json")),
    ("zh-CN", include_str!("../locales/zh-CN.json")),
    ("zh-TW", include_str!("../locales/zh-TW.json")),
    ("fa", include_str!("../locales/fa.json")),
    ("ar", include_str!("../locales/ar.json")),
];

#[derive(serde::Deserialize)]
struct CatalogFile {
    messages: HashMap<String, String>,
    #[serde(default)]
    ui: HashMap<String, String>,
}

struct LoadedCatalog {
    messages: HashMap<String, String>,
    ui: HashMap<String, String>,
}

fn catalogs() -> &'static [LoadedCatalog] {
    static CATALOGS: OnceLock<Vec<LoadedCatalog>> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        SOURCES
            .iter()
            .map(|(tag, src)| match serde_json::from_str::<CatalogFile>(src) {
                Ok(file) => LoadedCatalog { messages: file.messages, ui: file.ui },
                Err(e) => panic!("launcher/locales/{tag}.json: {e}"),
            })
            .collect()
    })
}

/// Index into `SOURCES` of the language the launcher shows (0 = English).
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

fn index_of(tag: &str) -> usize {
    SOURCES.iter().position(|(t, _)| *t == tag).unwrap_or(0)
}

/// Selects the display language; `"auto"` follows the Windows UI language like the runtime does.
pub fn set_language(choice: &str) {
    ACTIVE.store(index_of(effective_lang(choice)), Ordering::Relaxed);
}

/// Resolves `"auto"` or a user selection to one of the 11 canonical language tags.
pub fn effective_lang(choice: &str) -> &'static str {
    let t = choice.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("system") {
        return system_lang();
    }
    match_tag(t).unwrap_or("en")
}

fn match_tag(tag: &str) -> Option<&'static str> {
    if let Some(&(code, _)) = LANGUAGES[1..].iter().find(|(code, _)| code.eq_ignore_ascii_case(tag)) {
        return Some(code);
    }
    let low = tag.to_ascii_lowercase().replace('_', "-");
    let traditional = low.split(['-', '.']).any(|p| matches!(p, "tw" | "hant" | "hk" | "mo"));
    Some(match low.split(['-', '.']).next().unwrap_or_default() {
        "zh" if traditional => "zh-TW",
        "zh" => "zh-CN",
        "pt" => "pt-BR",
        "en" => "en",
        "de" => "de",
        "es" => "es",
        "fr" => "fr",
        "pl" => "pl",
        "tr" => "tr",
        "fa" => "fa",
        "ar" => "ar",
        _ => return None,
    })
}

fn system_lang() -> &'static str {
    static SYSTEM: OnceLock<&'static str> = OnceLock::new();
    SYSTEM.get_or_init(|| system_languages().iter().find_map(|t| match_tag(t)).unwrap_or("en"))
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, names: *mut u16, size: *mut u32) -> i32;
    }
    const MUI_LANGUAGE_NAME: u32 = 8;
    let (mut count, mut size) = (0u32, 0u32);
    // SAFETY: a null buffer queries the required UTF-16 length.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size) } == 0 {
        return Vec::new();
    }
    let mut names = vec![0u16; size as usize];
    // SAFETY: the buffer holds `size` UTF-16 units.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size) } == 0 {
        return Vec::new();
    }
    names.split(|&u| u == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

#[cfg(not(windows))]
fn system_languages() -> Vec<String> {
    std::env::var("LANG").into_iter().collect()
}

/// Returns true when the language uses right-to-left layout (`fa` or `ar`).
pub fn is_rtl(choice: &str) -> bool {
    matches!(effective_lang(choice), "fa" | "ar")
}

/// Whether the active display language is right-to-left.
pub fn rtl_active() -> bool {
    matches!(SOURCES[ACTIVE.load(Ordering::Relaxed)].0, "fa" | "ar")
}

// --- Lookup ---
fn raw<'a>(idx: usize, key: &'a str) -> &'a str {
    let cats = catalogs();
    cats[idx].messages.get(key).or_else(|| cats[0].messages.get(key)).map_or(key, String::as_str)
}

/// Translates an English UI literal via the active catalog's `ui` map (shaping RTL for `fa`/`ar`).
pub fn translate_ui(text: &str) -> String {
    let idx = ACTIVE.load(Ordering::Relaxed);
    if idx == 0 {
        return text.to_owned();
    }
    let cats = catalogs();
    let hit = cats[idx].ui.get(text).or_else(|| cats[idx].messages.get(text)).map_or(text, String::as_str);
    shape(hit)
}

/// Like [`translate_ui`], wrapping long paragraphs before RTL shaping.
pub fn translate_ui_wrapped(text: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    let idx = ACTIVE.load(Ordering::Relaxed);
    if idx == 0 {
        return text.to_owned();
    }
    let cats = catalogs();
    let hit = cats[idx].ui.get(text).or_else(|| cats[idx].messages.get(text)).map_or(text, String::as_str);
    wrapped(hit, max_w, measure)
}

fn fill(template: &str, args: &[&dyn Display]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        match after.split_once('}').and_then(|(n, tail)| Some((args.get(n.parse::<usize>().ok()?)?, tail))) {
            Some((value, tail)) => {
                let _ = write!(out, "{value}");
                rest = tail;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Unshaped (logical-order) text for `key` with `{n}` filled, for composing into other strings.
pub fn plain(key: &str, args: &[&dyn Display]) -> String {
    fill(raw(ACTIVE.load(Ordering::Relaxed), key), args)
}

/// Shapes logical text for egui when the active language is right-to-left.
pub fn shape(text: &str) -> String {
    if rtl_active() { shape_rtl(text) } else { text.to_owned() }
}

/// The active language's text for `key` (English, then the key itself, when missing), ready to draw.
pub fn t(key: &str) -> String {
    shape(raw(ACTIVE.load(Ordering::Relaxed), key))
}

/// Like [`t`], with `{0}`, `{1}`, ... replaced by `args`.
pub fn tf(key: &str, args: &[&dyn Display]) -> String {
    shape(&plain(key, args))
}

/// Long logical text ready to draw: RTL text is broken into lines of at most `max_w` before shaping,
/// because egui would otherwise wrap the reversed string from its logical end.
pub fn wrapped(text: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    if !rtl_active() {
        return text.to_owned();
    }
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if !line.is_empty() && measure(&shape_rtl(&candidate)) > max_w {
                lines.push(shape_rtl(&std::mem::replace(&mut line, word.to_owned())));
            } else {
                line = candidate;
            }
        }
        lines.push(shape_rtl(&line));
    }
    lines.join("\n")
}

/// The text for `key` in a given language choice instead of the active one.
pub fn tr(lang_choice: &str, key: &str) -> String {
    let tag = effective_lang(lang_choice);
    let text = raw(index_of(tag), key);
    if matches!(tag, "fa" | "ar") { shape_rtl(text) } else { text.to_owned() }
}

/// Shapes a literal Persian/Arabic display label (e.g. ComboBox options) regardless of the active language.
pub fn shape_display(text: &str) -> String {
    shape_rtl(text)
}

/// Joins Persian/Arabic and lays it out in visual order for egui (one shaper: `mivc_text`).
pub fn shape_rtl(text: &str) -> String {
    mivc_text::shape_rtl(text).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn eleven_languages_and_rtl_detection_are_consistent() {
        assert_eq!(LANGUAGES.len(), 12); // auto + 11 languages
        assert!(is_rtl("fa"));
        assert!(is_rtl("ar"));
        assert!(!is_rtl("tr"));
        assert!(!is_rtl("en"));
        assert_eq!(effective_lang("zh-cn"), "zh-CN");
        assert_eq!(effective_lang("zh-Hant-TW"), "zh-TW");
        assert_eq!(effective_lang("zh_HK"), "zh-TW");
        assert_eq!(effective_lang("pt-PT"), "pt-BR");
        assert_eq!(effective_lang("de-AT"), "de");
        assert_eq!(effective_lang("xx-YY"), "en");
        assert!(SOURCES.iter().any(|(t, _)| *t == effective_lang("auto")));
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        let mut rest = text;
        while let Some((_, after)) = rest.split_once('{') {
            let Some((token, tail)) = after.split_once('}') else { break };
            set.insert(token.to_owned());
            rest = tail;
        }
        set
    }

    #[test]
    fn every_catalog_has_the_english_keys_and_placeholders() {
        let cats = catalogs();
        let en = &cats[0];
        for ((tag, _), cat) in SOURCES.iter().zip(cats) {
            let missing: Vec<_> = en.messages.keys().filter(|k| !cat.messages.contains_key(*k)).collect();
            let extra: Vec<_> = cat.messages.keys().filter(|k| !en.messages.contains_key(*k)).collect();
            assert!(missing.is_empty() && extra.is_empty(), "{tag}: missing {missing:?}, extra {extra:?}");
            for (key, text) in &cat.messages {
                assert!(!text.trim().is_empty(), "{tag}: empty value for {key}");
                assert_eq!(placeholders(text), placeholders(&en.messages[key]), "{tag}: {key}");
            }
            let ui_missing: Vec<_> = en.ui.keys().filter(|k| !cat.ui.contains_key(*k)).collect();
            let ui_extra: Vec<_> = cat.ui.keys().filter(|k| !en.ui.contains_key(*k)).collect();
            assert!(ui_missing.is_empty() && ui_extra.is_empty(), "{tag} ui: missing {ui_missing:?}, extra {ui_extra:?}");
            for (key, text) in &cat.ui {
                assert!(!text.trim().is_empty(), "{tag} ui: empty value for {key}");
            }
        }
    }

    #[test]
    fn lookup_formats_and_falls_back() {
        assert_eq!(fill("{1} of {0} {x}", &[&"a", &2]), "2 of a {x}");
        assert_eq!(tr("en", "tab.home"), "Home");
        assert_eq!(tr("de", "no.such.key"), "no.such.key");
        assert_ne!(tr("de", "tab.home"), "Home");
    }

    #[test]
    fn persian_and_arabic_shaper_joins_reorders_and_mirrors() {
        let shaped = shape_rtl("سلام");
        assert_ne!(shaped, "سلام");
        assert!(!shape_rtl("می\u{200C}شود").contains('\u{200C}'));
        let br = shape_rtl("(سلام)");
        assert!(br.starts_with('(') && br.ends_with(')'));
        assert!(shape_rtl("فایل game_scarlett_master.exe را").contains("game_scarlett_master.exe"));
        assert!(shape_rtl("تولید فریم 2x–4x").contains("2x–4x"));
        assert_eq!(shape_rtl("سلام\nسلام").lines().count(), 2);
    }
}
