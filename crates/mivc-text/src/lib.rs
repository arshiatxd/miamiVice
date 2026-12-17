//! Persian/Arabic shaping for painters without a text shaper (egui, the overlay's glyph grid).

use std::borrow::Cow;

/// Arabic-script letters, marks and presentation forms.
pub fn is_arabic(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

fn glyph_forms(c: char) -> Option<[char; 4]> {
    // [isolated, final, initial, medial]; right-only joiners repeat isolated/final.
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
    !matches!(c, 'ا' | 'آ' | 'أ' | 'إ' | 'د' | 'ذ' | 'ر' | 'ز' | 'ژ' | 'و' | 'ؤ' | 'ة' | 'ى') && glyph_forms(c).is_some()
}

/// `Some(true)` RTL, `Some(false)` LTR (digits included), `None` neutral.
fn strong_rtl(c: char) -> Option<bool> {
    if c.is_ascii_digit() || matches!(c as u32, 0x0660..=0x0669 | 0x06F0..=0x06F9) {
        Some(false)
    } else if is_arabic(c) {
        Some(true)
    } else if c.is_alphanumeric() {
        Some(false)
    } else {
        None
    }
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => c,
    }
}

/// Joins Persian/Arabic letters into presentation forms and lays each line out in left-to-right
/// visual order: LTR runs (GPU, 4x, {0}, file names) keep their order, brackets mirror.
pub fn shape_rtl(text: &str) -> Cow<'_, str> {
    if !text.chars().any(is_arabic) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.split('\n').map(shape_line).collect::<Vec<_>>().join("\n"))
}

fn shape_line(text: &str) -> String {
    if !text.chars().any(is_arabic) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().filter(|&c| c != '\u{200C}').collect();
    let mut shaped: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let prev_joins = i > 0 && joins_left(chars[i - 1]);
        let lam_alef = match chars.get(i + 1) {
            Some('ا') if c == 'ل' => Some(['\u{FEFB}', '\u{FEFC}']),
            Some('أ') if c == 'ل' => Some(['\u{FEF7}', '\u{FEF8}']),
            Some('إ') if c == 'ل' => Some(['\u{FEF9}', '\u{FEFA}']),
            Some('آ') if c == 'ل' => Some(['\u{FEF5}', '\u{FEF6}']),
            _ => None,
        };
        if let Some(lig) = lam_alef {
            shaped.push(lig[usize::from(prev_joins)]);
            i += 2;
            continue;
        }
        shaped.push(match glyph_forms(c) {
            Some(forms) => {
                let can_left = joins_left(c) && chars.get(i + 1).is_some_and(|&n| glyph_forms(n).is_some());
                forms[usize::from(prev_joins) | (usize::from(can_left) << 1)]
            }
            None => c,
        });
        i += 1;
    }
    // Neutrals join the LTR side only when LTR text is on both sides of them.
    let dirs: Vec<bool> = (0..shaped.len())
        .map(|i| {
            strong_rtl(shaped[i]).unwrap_or_else(|| {
                let prev = shaped[..i].iter().rev().find_map(|&c| strong_rtl(c));
                let next = shaped[i + 1..].iter().find_map(|&c| strong_rtl(c));
                !(prev == Some(false) && next == Some(false))
            })
        })
        .collect();
    let mut out = String::with_capacity(text.len() + 8);
    let mut end = shaped.len();
    while end > 0 {
        let rtl = dirs[end - 1];
        let mut start = end - 1;
        while start > 0 && dirs[start - 1] == rtl {
            start -= 1;
        }
        if rtl {
            out.extend(shaped[start..end].iter().rev().map(|&c| mirror(c)));
        } else {
            out.extend(&shaped[start..end]);
        }
        end = start;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_and_cjk_pass_through_borrowed() {
        assert!(matches!(shape_rtl("Settings {0}"), Cow::Borrowed(_)));
        assert!(matches!(shape_rtl("设置 F3"), Cow::Borrowed(_)));
    }

    #[test]
    fn joins_and_reorders_persian_and_arabic() {
        // Initial sin, final lam-alef ligature, isolated mim, in visual order.
        assert_eq!(shape_rtl("سلام"), "\u{FEE1}\u{FEFC}\u{FEB3}");
        let ar = shape_rtl("التحكم");
        assert!(!ar.chars().any(|c| matches!(c as u32, 0x0600..=0x06FF)), "{ar}");
        assert!(!shape_rtl("می\u{200C}شود").contains('\u{200C}'));
    }

    #[test]
    fn ltr_runs_keep_order_and_brackets_mirror() {
        let mixed = shape_rtl("کارت GPU 4x و {0}");
        assert!(mixed.contains("GPU 4x") && mixed.contains("{0}"), "{mixed}");
        assert!(mixed.find("{0}") < mixed.find("GPU"), "{mixed}");
        let br = shape_rtl("(سلام)");
        assert!(br.starts_with('(') && br.ends_with(')'), "{br}");
        assert!(shape_rtl("فایل game_scarlett_master.exe را").contains("game_scarlett_master.exe"));
        assert!(shape_rtl("تولید فریم 2x–4x").contains("2x–4x"));
    }

    #[test]
    fn lines_are_shaped_one_by_one() {
        let two = shape_rtl("سلام\nHello.");
        assert_eq!(two.lines().count(), 2);
        assert_eq!(two.lines().nth(1), Some("Hello."));
    }
}
