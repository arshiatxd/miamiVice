// --- 11-Language Localization + Persian/Arabic RTL Shaping ---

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

/// Resolves `"auto"` or user selection to one of the 11 canonical language tags.
pub fn effective_lang(choice: &str) -> &'static str {
    let t = choice.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return "en";
    }
    for &(code, _) in &LANGUAGES[1..] {
        if code.eq_ignore_ascii_case(t) {
            return code;
        }
    }
    let low = t.to_ascii_lowercase();
    if low.starts_with("fa") {
        "fa"
    } else if low.starts_with("ar") {
        "ar"
    } else if low.starts_with("tr") {
        "tr"
    } else if low.starts_with("de") {
        "de"
    } else if low.starts_with("es") {
        "es"
    } else if low.starts_with("fr") {
        "fr"
    } else if low.starts_with("pl") {
        "pl"
    } else if low.starts_with("pt") {
        "pt-BR"
    } else if low.contains("tw") || low.contains("hant") {
        "zh-TW"
    } else if low.starts_with("zh") {
        "zh-CN"
    } else {
        "en"
    }
}

/// Returns true when the active UI language uses right-to-left layout (`fa` or `ar`).
pub fn is_rtl(choice: &str) -> bool {
    matches!(effective_lang(choice), "fa" | "ar")
}

/// Translates core launcher navigation, headers, and action buttons for the 11 languages,
/// automatically applying contextual shaping & RTL reordering when needed.
pub fn tr(lang_choice: &str, key: &str) -> String {
    let lang = effective_lang(lang_choice);
    let raw = translate_raw(lang, key);
    if matches!(lang, "fa" | "ar") {
        shape_rtl(raw)
    } else {
        raw.to_owned()
    }
}

/// Shapes a literal Persian/Arabic display label (e.g. for ComboBox options) regardless of current active UI language.
pub fn shape_display(text: &str) -> String {
    if text.chars().any(is_arabic_char) {
        shape_rtl(text)
    } else {
        text.to_owned()
    }
}

fn translate_raw(lang: &str, key: &str) -> &'static str {
    match (lang, key) {
        // Sidebar tabs
        ("de", "tab.home") => "Startseite",
        ("es", "tab.home") => "Inicio",
        ("fr", "tab.home") => "Accueil",
        ("pl", "tab.home") => "Start",
        ("pt-BR", "tab.home") => "Início",
        ("tr", "tab.home") => "Ana Sayfa",
        ("zh-CN", "tab.home") => "主页",
        ("zh-TW", "tab.home") => "首頁",
        ("fa", "tab.home") => "خانه",
        ("ar", "tab.home") => "الرئيسية",
        (_, "tab.home") => "Home",

        ("de", "tab.graphics") => "Grafik & Anzeige",
        ("es", "tab.graphics") => "Gráficos y Pantalla",
        ("fr", "tab.graphics") => "Graphismes et Affichage",
        ("pl", "tab.graphics") => "Grafika i Ekran",
        ("pt-BR", "tab.graphics") => "Gráficos e Tela",
        ("tr", "tab.graphics") => "Grafik ve Ekran",
        ("zh-CN", "tab.graphics") => "图形与显示",
        ("zh-TW", "tab.graphics") => "圖形與顯示",
        ("fa", "tab.graphics") => "گرافیک و نمایش",
        ("ar", "tab.graphics") => "الرسوميات والعرض",
        (_, "tab.graphics") => "Graphics & Display",

        ("de", "tab.performance") => "Leistung",
        ("es", "tab.performance") => "Rendimiento",
        ("fr", "tab.performance") => "Performances",
        ("pl", "tab.performance") => "Wydajność",
        ("pt-BR", "tab.performance") => "Desempenho",
        ("tr", "tab.performance") => "Performans",
        ("zh-CN", "tab.performance") => "性能",
        ("zh-TW", "tab.performance") => "效能",
        ("fa", "tab.performance") => "عملکرد",
        ("ar", "tab.performance") => "الأداء",
        (_, "tab.performance") => "Performance",

        ("de", "tab.game") => "Spiel & Pfade",
        ("es", "tab.game") => "Juego y Rutas",
        ("fr", "tab.game") => "Jeu et Chemins",
        ("pl", "tab.game") => "Gra i Ścieżki",
        ("pt-BR", "tab.game") => "Jogo e Caminhos",
        ("tr", "tab.game") => "Oyun ve Yollar",
        ("zh-CN", "tab.game") => "游戏与路径",
        ("zh-TW", "tab.game") => "遊戲與路徑",
        ("fa", "tab.game") => "بازی و مسیرها",
        ("ar", "tab.game") => "اللعبة والمسارات",
        (_, "tab.game") => "Game & Paths",

        ("de", "tab.controls") => "Steuerung",
        ("es", "tab.controls") => "Controles",
        ("fr", "tab.controls") => "Contrôles",
        ("pl", "tab.controls") => "Sterowanie",
        ("pt-BR", "tab.controls") => "Controles",
        ("tr", "tab.controls") => "Kontroller",
        ("zh-CN", "tab.controls") => "控制",
        ("zh-TW", "tab.controls") => "控制",
        ("fa", "tab.controls") => "کنترل‌ها",
        ("ar", "tab.controls") => "التحكم",
        (_, "tab.controls") => "Controls",

        ("de", "tab.saves") => "Spielstände",
        ("es", "tab.saves") => "Partidas",
        ("fr", "tab.saves") => "Sauvegardes",
        ("pl", "tab.saves") => "Zapisy",
        ("pt-BR", "tab.saves") => "Saves",
        ("tr", "tab.saves") => "Kayıt Yöneticisi",
        ("zh-CN", "tab.saves") => "存档管理",
        ("zh-TW", "tab.saves") => "存檔管理",
        ("fa", "tab.saves") => "مدیریت ذخیره‌ها",
        ("ar", "tab.saves") => "إدارة الحفظ",
        (_, "tab.saves") => "Save Manager",

        ("de", "tab.mods") => "Mods & Hooks",
        ("es", "tab.mods") => "Mods",
        ("fr", "tab.mods") => "Mods",
        ("pl", "tab.mods") => "Mody",
        ("pt-BR", "tab.mods") => "Mods",
        ("tr", "tab.mods") => "Mod Yöneticisi",
        ("zh-CN", "tab.mods") => "模组管理",
        ("zh-TW", "tab.mods") => "模組管理",
        ("fa", "tab.mods") => "مدیریت مادها",
        ("ar", "tab.mods") => "إدارة التعديلات",
        (_, "tab.mods") => "Mod Manager",

        ("de", "tab.others") => "Sonstiges",
        ("es", "tab.others") => "Otros",
        ("fr", "tab.others") => "Autres",
        ("pl", "tab.others") => "Inne",
        ("pt-BR", "tab.others") => "Outros",
        ("tr", "tab.others") => "Diğer",
        ("zh-CN", "tab.others") => "其他",
        ("zh-TW", "tab.others") => "其他",
        ("fa", "tab.others") => "سایر",
        ("ar", "tab.others") => "أخرى",
        (_, "tab.others") => "Others",

        // Common buttons & Others panel
        ("de", "btn.save_all") => "Alle speichern",
        ("es", "btn.save_all") => "Guardar todo",
        ("fr", "btn.save_all") => "Tout enregistrer",
        ("pl", "btn.save_all") => "Zapisz wszystko",
        ("pt-BR", "btn.save_all") => "Salvar tudo",
        ("tr", "btn.save_all") => "Tümünü Kaydet",
        ("zh-CN", "btn.save_all") => "全部保存",
        ("zh-TW", "btn.save_all") => "全部儲存",
        ("fa", "btn.save_all") => "ذخیره همه",
        ("ar", "btn.save_all") => "حفظ الكل",
        (_, "btn.save_all") => "Save All",

        ("de", "btn.revert") => "↺ Zurücksetzen",
        ("es", "btn.revert") => "↺ Revertir",
        ("fr", "btn.revert") => "↺ Annuler",
        ("pl", "btn.revert") => "↺ Cofnij",
        ("pt-BR", "btn.revert") => "↺ Reverter",
        ("tr", "btn.revert") => "↺ Geri Al",
        ("zh-CN", "btn.revert") => "↺ 还原",
        ("zh-TW", "btn.revert") => "↺ 還原",
        ("fa", "btn.revert") => "بازگردانی تغییرات",
        ("ar", "btn.revert") => "التراجع عن التغييرات",
        (_, "btn.revert") => "↺ Revert",

        ("de", "others.header") => "Launcher & Verknüpfungen",
        ("es", "others.header") => "Lanzador y Accesos",
        ("fr", "others.header") => "Lanceur et Raccourcis",
        ("pl", "others.header") => "Launcher i Skróty",
        ("pt-BR", "others.header") => "Inicializador e Atalhos",
        ("tr", "others.header") => "Başlatıcı ve Kısayollar",
        ("zh-CN", "others.header") => "启动器与快捷方式",
        ("zh-TW", "others.header") => "啟動器與捷徑",
        ("fa", "others.header") => "لانچر و میانبرها",
        ("ar", "others.header") => "المشغل والاختصارات",
        (_, "others.header") => "Launcher & Shortcuts",

        ("de", "others.language") => "Sprache / Language",
        ("es", "others.language") => "Idioma / Language",
        ("fr", "others.language") => "Langue / Language",
        ("pl", "others.language") => "Język / Language",
        ("pt-BR", "others.language") => "Idioma / Language",
        ("tr", "others.language") => "Dil / Language",
        ("zh-CN", "others.language") => "界面语言 / Language",
        ("zh-TW", "others.language") => "介面語言 / Language",
        ("fa", "others.language") => "زبان لانچر و بازی",
        ("ar", "others.language") => "لغة المشغل واللعبة",
        (_, "others.language") => "Language",

        ("tr", "ps.tooltip") => "PlayStation DualSense / DualShock 4 Ayarları",
        ("fa", "ps.tooltip") => "تنظیمات دسته پلی‌استیشن",
        ("ar", "ps.tooltip") => "إعدادات يد بلايستيشن",
        (_, "ps.tooltip") => "PlayStation DualSense / DualShock 4 Settings",

        _ => "",
    }
}

// --- Lightweight Arabic/Persian Contextual Shaper & Visual RTL ---
fn is_arabic_char(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

fn glyph_forms(c: char) -> Option<[char; 4]> {
    // [isolated, final, initial, medial] — initial==isolated & medial==final for right-only joiners.
    Some(match c {
        'ا' => ['\u{FE8D}', '\u{FE8E}', '\u{FE8D}', '\u{FE8E}'],
        'آ' => ['\u{FE81}', '\u{FE82}', '\u{FE81}', '\u{FE82}'],
        'أ' => ['\u{FE83}', '\u{FE84}', '\u{FE83}', '\u{FE84}'],
        'إ' => ['\u{FE87}', '\u{FE88}', '\u{FE87}', '\u{FE88}'],
        'ب' => ['\u{FE8F}', '\u{FE90}', '\u{FE91}', '\u{FE92}'],
        'پ' => ['\u{FB56}', '\u{FB57}', '\u{FB58}', '\u{FB59}'],
        'ت' => ['\u{FE95}', '\u{FE96}', '\u{FE97}', '\u{FE98}'],
        'ث' => ['\u{FE99}', '\u{FE9A}', '\u{FE9B}', '\u{FE9C}'],
        'ج' => ['\u{FE9D}', '\u{FE9E}', '\u{FE9F}', '\u{FEA0}'],
        'چ' => ['\u{FB7A}', '\u{FB7B}', '\u{FB7C}', '\u{FB7D}'],
        'ح' => ['\u{FEA1}', '\u{FEA2}', '\u{FEA3}', '\u{FEA4}'],
        'خ' => ['\u{FEA5}', '\u{FEA6}', '\u{FEA7}', '\u{FEA8}'],
        'د' => ['\u{FEA9}', '\u{FEAA}', '\u{FEA9}', '\u{FEAA}'],
        'ذ' => ['\u{FEAB}', '\u{FEAC}', '\u{FEAB}', '\u{FEAC}'],
        'ر' => ['\u{FEAD}', '\u{FEAE}', '\u{FEAD}', '\u{FEAE}'],
        'ز' => ['\u{FEAF}', '\u{FEB0}', '\u{FEAF}', '\u{FEB0}'],
        'ژ' => ['\u{FB8A}', '\u{FB8B}', '\u{FB8A}', '\u{FB8B}'],
        'س' => ['\u{FEB1}', '\u{FEB2}', '\u{FEB3}', '\u{FEB4}'],
        'ش' => ['\u{FEB5}', '\u{FEB6}', '\u{FEB7}', '\u{FEB8}'],
        'ص' => ['\u{FEB9}', '\u{FEBA}', '\u{FEBB}', '\u{FEBC}'],
        'ض' => ['\u{FEBD}', '\u{FEBE}', '\u{FEBF}', '\u{FEC0}'],
        'ط' => ['\u{FEC1}', '\u{FEC2}', '\u{FEC3}', '\u{FEC4}'],
        'ظ' => ['\u{FEC5}', '\u{FEC6}', '\u{FEC7}', '\u{FEC8}'],
        'ع' => ['\u{FEC9}', '\u{FECA}', '\u{FECB}', '\u{FECC}'],
        'غ' => ['\u{FECD}', '\u{FECE}', '\u{FECF}', '\u{FED0}'],
        'ف' => ['\u{FED1}', '\u{FED2}', '\u{FED3}', '\u{FED4}'],
        'ق' => ['\u{FED5}', '\u{FED6}', '\u{FED7}', '\u{FED8}'],
        'ك' => ['\u{FED9}', '\u{FEDA}', '\u{FEDB}', '\u{FEDC}'],
        'ک' => ['\u{FB8E}', '\u{FB8F}', '\u{FB90}', '\u{FB91}'],
        'گ' => ['\u{FB92}', '\u{FB93}', '\u{FB94}', '\u{FB95}'],
        'ل' => ['\u{FEDD}', '\u{FEDE}', '\u{FEDF}', '\u{FEE0}'],
        'م' => ['\u{FEE1}', '\u{FEE2}', '\u{FEE3}', '\u{FEE4}'],
        'ن' => ['\u{FEE5}', '\u{FEE6}', '\u{FEE7}', '\u{FEE8}'],
        'ه' => ['\u{FEE9}', '\u{FEEA}', '\u{FEEB}', '\u{FEEC}'],
        'ة' => ['\u{FE93}', '\u{FE94}', '\u{FE93}', '\u{FE94}'],
        'و' => ['\u{FEED}', '\u{FEEE}', '\u{FEED}', '\u{FEEE}'],
        'ؤ' => ['\u{FE85}', '\u{FE86}', '\u{FE85}', '\u{FE86}'],
        'ي' => ['\u{FEF1}', '\u{FEF2}', '\u{FEF3}', '\u{FEF4}'],
        'ی' => ['\u{FBFC}', '\u{FBFD}', '\u{FBFE}', '\u{FBFF}'],
        'ئ' => ['\u{FE89}', '\u{FE8A}', '\u{FE8B}', '\u{FE8C}'],
        'ى' => ['\u{FEEF}', '\u{FEF0}', '\u{FEEF}', '\u{FEF0}'],
        _ => return None,
    })
}

fn joins_left(c: char) -> bool {
    !matches!(c, 'ا' | 'آ' | 'أ' | 'إ' | 'د' | 'ذ' | 'ر' | 'ز' | 'ژ' | 'و' | 'ؤ' | 'ة' | 'ى')
        && glyph_forms(c).is_some()
}

/// Joins Persian/Arabic characters to presentation forms and reverses RTL runs for LTR-only renderers (`egui`).
pub fn shape_rtl(input: &str) -> String {
    if !input.chars().any(is_arabic_char) {
        return input.to_owned();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut shaped = String::with_capacity(input.len() + 8);
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\u{200C}' {
            i += 1;
            continue;
        }
        // Ligature لا / لأ / لإ / لآ
        if c == 'ل' && i + 1 < chars.len() {
            let lig = match chars[i + 1] {
                'ا' => Some(('\u{FEFB}', '\u{FEFC}')),
                'أ' => Some(('\u{FEF7}', '\u{FEF8}')),
                'إ' => Some(('\u{FEF9}', '\u{FEFA}')),
                'آ' => Some(('\u{FEF5}', '\u{FEF6}')),
                _ => None,
            };
            if let Some((iso, fin)) = lig {
                let prev_joins = i > 0 && joins_left(chars[i - 1]);
                shaped.push(if prev_joins { fin } else { iso });
                i += 2;
                continue;
            }
        }
        if let Some(forms) = glyph_forms(c) {
            let prev_joins = i > 0 && joins_left(chars[i - 1]);
            let next_exists = i + 1 < chars.len() && glyph_forms(chars[i + 1]).is_some();
            let can_left = joins_left(c) && next_exists;
            let form_idx = match (prev_joins, can_left) {
                (false, false) => 0, // isolated
                (true, false) => 1,  // final
                (false, true) => 2,  // initial
                (true, true) => 3,   // medial
            };
            shaped.push(forms[form_idx]);
        } else {
            shaped.push(c);
        }
        i += 1;
    }

    // Visual reordering for LTR painter: split into RTL-run chunks and LTR chunks, reverse RTL chunks and line chunks.
    let mut runs: Vec<(bool, String)> = Vec::new();
    for ch in shaped.chars() {
        let rtl = is_arabic_char(ch) || matches!(ch, ' ');
        if let Some((last_rtl, buf)) = runs.last_mut()
            && *last_rtl == rtl
        {
            buf.push(ch);
        } else {
            runs.push((rtl, ch.to_string()));
        }
    }
    let mut out = String::with_capacity(shaped.len());
    for (rtl, chunk) in runs.into_iter().rev() {
        if rtl {
            for c in chunk.chars().rev() {
                out.push(c);
            }
        } else {
            out.push_str(&chunk);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eleven_languages_and_rtl_detection_are_consistent() {
        assert_eq!(LANGUAGES.len(), 12); // auto + 11 languages
        assert!(is_rtl("fa"));
        assert!(is_rtl("ar"));
        assert!(!is_rtl("tr"));
        assert!(!is_rtl("en"));
        assert_eq!(effective_lang("zh-cn"), "zh-CN");
    }

    #[test]
    fn persian_and_arabic_shaper_joins_and_reorders() {
        let shaped = shape_rtl("سلام");
        assert_ne!(shaped, "سلام");
        assert!(!shaped.contains('\u{200C}'));
        let zwnj = shape_rtl("می‌شود");
        assert!(!zwnj.contains('\u{200C}'));
    }
}
