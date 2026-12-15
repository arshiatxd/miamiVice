use std::io::Cursor;
use std::time::Duration;

use egui::{ColorImage, FontData, FontDefinitions, FontFamily};
use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;

// --- Embedded Assets ---
#[cfg(has_embedded_icon)]
const ICON_BYTES: &[u8] = include_bytes!("../assets/miamivice.ico");
#[cfg(has_embedded_logo)]
const LOGO_BYTES: &[u8] = include_bytes!("../assets/logo.png");
#[cfg(has_embedded_github_icon)]
const GITHUB_ICON_BYTES: &[u8] = include_bytes!("../assets/github_icon.png");
#[cfg(has_embedded_bg_gif)]
const BG_GIF_BYTES: &[u8] = include_bytes!("../assets/bg_miami.gif");
#[cfg(has_embedded_tommy)]
const TOMMY_BYTES: &[u8] = include_bytes!("../assets/tommy_scooter.png");
#[cfg(has_embedded_palms)]
const PALMS_BYTES: &[u8] = include_bytes!("../assets/palms_bg.png");
#[cfg(has_embedded_fonts)]
const FONT_REGULAR_BYTES: &[u8] = include_bytes!("../assets/ui_regular.ttf");
#[cfg(has_embedded_fonts)]
const FONT_BOLD_BYTES: &[u8] = include_bytes!("../assets/ui_bold.ttf");
#[cfg(has_embedded_fonts)]
const FONT_SCRIPT_BYTES: &[u8] = include_bytes!("../assets/vc_script.ttf");
#[cfg(has_embedded_play_font)]
const FONT_PLAY_VICE_BYTES: &[u8] = include_bytes!("../assets/play_vice.otf");
#[cfg(has_embedded_save_icons)]
const CRIM_BYTES: [&[u8]; 5] = [
    include_bytes!("../assets/crim_0.png"),
    include_bytes!("../assets/crim_1.png"),
    include_bytes!("../assets/crim_2.png"),
    include_bytes!("../assets/crim_3.png"),
    include_bytes!("../assets/crim_4.png"),
];
#[cfg(has_embedded_save_icons)]
const LOVE_BYTES: [&[u8]; 4] = [
    include_bytes!("../assets/love_0.png"),
    include_bytes!("../assets/love_1.png"),
    include_bytes!("../assets/love_2.png"),
    include_bytes!("../assets/love_3.png"),
];
#[cfg(has_embedded_controllers)]
const CTRL_BYTES: [&[u8]; 4] = [
    include_bytes!("../assets/controllers/ps5_base.png"),
    include_bytes!("../assets/controllers/ps4_base.png"),
    include_bytes!("../assets/controllers/xb_base.png"),
    include_bytes!("../assets/controllers/xb360_base.png"),
];

// --- Font Registration ---
/// Registers UI regular/bold, script, and Play button fonts cleanly.
pub fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    #[cfg(has_embedded_fonts)]
    {
        defs.font_data.insert(
            "vice_regular".into(),
            std::sync::Arc::new(FontData::from_static(FONT_REGULAR_BYTES)),
        );
        defs.font_data.insert(
            "vice_bold".into(),
            std::sync::Arc::new(FontData::from_static(FONT_BOLD_BYTES)),
        );
        defs.font_data.insert(
            "vc_script".into(),
            std::sync::Arc::new(FontData::from_static(FONT_SCRIPT_BYTES)),
        );
        if let Some(prop) = defs.families.get_mut(&FontFamily::Proportional) {
            prop.insert(0, "vice_regular".into());
            prop.insert(1, "vice_bold".into());
        }
        defs.families.insert(
            FontFamily::Name("vc_script".into()),
            vec!["vc_script".into(), "vice_bold".into()],
        );
    }
    #[cfg(not(has_embedded_fonts))]
    {
        let prop = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        defs.families.insert(FontFamily::Name("vc_script".into()), prop);
    }
    // Load Windows system fallback fonts so Arabic, Persian, Turkish, Polish, and CJK glyphs render cleanly.
    for (id, file) in [
        ("win_tahoma", r"C:\Windows\Fonts\tahoma.ttf"),
        ("win_segoe", r"C:\Windows\Fonts\segoeui.ttf"),
        ("win_arial", r"C:\Windows\Fonts\arial.ttf"),
        ("win_msyh", r"C:\Windows\Fonts\msyh.ttc"),
    ] {
        if let Ok(bytes) = std::fs::read(file) {
            defs.font_data.insert(id.to_owned(), std::sync::Arc::new(FontData::from_owned(bytes)));
            if let Some(prop) = defs.families.get_mut(&FontFamily::Proportional) {
                prop.push(id.to_owned());
            }
            if let Some(mono) = defs.families.get_mut(&FontFamily::Monospace) {
                mono.push(id.to_owned());
            }
        }
    }
    #[cfg(has_embedded_play_font)]
    {
        defs.font_data.insert(
            "play_vice".into(),
            std::sync::Arc::new(FontData::from_static(FONT_PLAY_VICE_BYTES)),
        );
        defs.families.insert(
            FontFamily::Name("play_vice".into()),
            vec!["play_vice".into(), "vice_bold".into()],
        );
    }
    #[cfg(not(has_embedded_play_font))]
    {
        let prop = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        defs.families.insert(FontFamily::Name("play_vice".into()), prop);
    }
    ctx.set_fonts(defs);
}

// --- Image Loaders ---
/// Decodes an RGBA image slice into an egui ColorImage.
fn decode_rgba(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some(ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw()))
}

/// Builds a circular procedural fallback badge when assets are stripped.
fn circle_badge(rgb: [u8; 3]) -> ColorImage {
    let sz = 48usize;
    let mut px = vec![0u8; sz * sz * 4];
    let c = sz as f32 * 0.5;
    for y in 0..sz {
        for x in 0..sz {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            if (dx * dx + dy * dy).sqrt() <= c - 4.0 {
                let i = (y * sz + x) * 4;
                px[i] = rgb[0];
                px[i + 1] = rgb[1];
                px[i + 2] = rgb[2];
                px[i + 3] = 255;
            }
        }
    }
    ColorImage::from_rgba_unmultiplied([sz, sz], &px)
}

/// Loads the header logo bitmap.
pub fn load_logo() -> Option<ColorImage> {
    #[cfg(has_embedded_logo)]
    if let Some(img) = decode_rgba(LOGO_BYTES) {
        return Some(img);
    }
    None
}

/// Loads the monochrome GitHub badge bitmap.
pub fn load_github_icon() -> Option<ColorImage> {
    #[cfg(has_embedded_github_icon)]
    if let Some(img) = decode_rgba(GITHUB_ICON_BYTES) {
        return Some(img);
    }
    None
}

/// Loads the five transparent Criminal Status tier icons.
pub fn load_criminal_icons() -> Vec<ColorImage> {
    let fallbacks = [
        [247, 227, 168],
        [245, 186, 140],
        [176, 98, 234],
        [230, 72, 85],
        [143, 153, 171],
    ];
    #[cfg(has_embedded_save_icons)]
    {
        CRIM_BYTES
            .iter()
            .enumerate()
            .map(|(i, b)| decode_rgba(b).unwrap_or_else(|| circle_badge(fallbacks[i])))
            .collect()
    }
    #[cfg(not(has_embedded_save_icons))]
    {
        fallbacks.iter().map(|c| circle_badge(*c)).collect()
    }
}

/// Loads the four transparent Love Meter heart icons.
pub fn load_love_icons() -> Vec<ColorImage> {
    let fallbacks = [
        [155, 102, 212],
        [213, 120, 222],
        [255, 76, 152],
        [255, 122, 61],
    ];
    #[cfg(has_embedded_save_icons)]
    {
        LOVE_BYTES
            .iter()
            .enumerate()
            .map(|(i, b)| decode_rgba(b).unwrap_or_else(|| circle_badge(fallbacks[i])))
            .collect()
    }
    #[cfg(not(has_embedded_save_icons))]
    {
        fallbacks.iter().map(|c| circle_badge(*c)).collect()
    }
}

/// Loads real Drift-Lift controller base images [PS5, PS4, Xbox, Xbox 360].
pub fn load_controller_images() -> Vec<ColorImage> {
    #[cfg(has_embedded_controllers)]
    {
        CTRL_BYTES
            .iter()
            .map(|b| decode_rgba(b).unwrap_or_else(|| circle_badge([80, 72, 108])))
            .collect()
    }
    #[cfg(not(has_embedded_controllers))]
    {
        (0..4).map(|_| circle_badge([80, 72, 108])).collect()
    }
}

/// Loads the embedded ICO or returns a procedural Vice gradient icon.
pub fn load_icon() -> (ColorImage, Option<egui::IconData>) {
    #[cfg(has_embedded_icon)]
    {
        if let Ok(img) = image::load_from_memory(ICON_BYTES) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let pixels = rgba.into_raw();
            let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
            let icon = egui::IconData { rgba: pixels, width: w, height: h };
            return (color, Some(icon));
        }
    }

    let (w, h) = (64usize, 64usize);
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        let t = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            pixels[idx] = (255.0 * (1.0 - t) + 123.0 * t) as u8;
            pixels[idx + 1] = (92.0 * (1.0 - t) + 32.0 * t) as u8;
            pixels[idx + 2] = (168.0 * (1.0 - t) + 143.0 * t) as u8;
            pixels[idx + 3] = 255;
        }
    }
    let color = ColorImage::from_rgba_unmultiplied([w, h], &pixels);
    let icon = egui::IconData { rgba: pixels, width: w as u32, height: h as u32 };
    (color, Some(icon))
}

/// Loads animated background frames or generates a Vice sunset gradient sequence.
pub fn load_bg_frames() -> Vec<(ColorImage, Duration)> {
    #[cfg(has_embedded_bg_gif)]
    {
        if let Ok(decoder) = GifDecoder::new(Cursor::new(BG_GIF_BYTES))
            && let Ok(frames) = decoder.into_frames().collect_frames()
        {
            let mut out = Vec::with_capacity(frames.len());
            for frame in frames {
                let (num, den) = frame.delay().numer_denom_ms();
                let ms = (num / den.max(1)).clamp(40, 220) as u64;
                let buf = frame.into_buffer();
                let (w, h) = buf.dimensions();
                out.push((
                    ColorImage::from_rgba_unmultiplied([w as usize, h as usize], buf.as_raw()),
                    Duration::from_millis(ms),
                ));
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    let (w, h) = (640usize, 360usize);
    let mut frames = Vec::with_capacity(8);
    for f in 0..8 {
        let phase = (f as f32 / 8.0) * std::f32::consts::TAU;
        let mut pixels = vec![0u8; w * h * 4];
        for y in 0..h {
            let ny = y as f32 / (h - 1) as f32;
            for x in 0..w {
                let nx = x as f32 / (w - 1) as f32;
                let idx = (y * w + x) * 4;
                let sky = (ny + (phase + nx * 2.0).sin() * 0.025).clamp(0.0, 1.0);
                let (r, g, b) = if sky < 0.45 {
                    let t = sky / 0.45;
                    (59.0 + 142.0 * t, 20.0 + 32.0 * t, 107.0 + 48.0 * t)
                } else if sky < 0.78 {
                    let t = (sky - 0.45) / 0.33;
                    (201.0 + 47.0 * t, 52.0 + 65.0 * t, 155.0 - 41.0 * t)
                } else {
                    let t = (sky - 0.78) / 0.22;
                    (248.0 + 7.0 * t, 117.0 + 63.0 * t, 114.0 - 26.0 * t)
                };
                pixels[idx] = r as u8;
                pixels[idx + 1] = g as u8;
                pixels[idx + 2] = b as u8;
                pixels[idx + 3] = 255;
            }
        }
        frames.push((ColorImage::from_rgba_unmultiplied([w, h], &pixels), Duration::from_millis(120)));
    }
    frames
}

/// Loads the transparent scooter progress rider sprite.
pub fn load_tommy() -> ColorImage {
    #[cfg(has_embedded_tommy)]
    if let Some(img) = decode_rgba(TOMMY_BYTES) {
        return img;
    }

    let (w, h) = (64usize, 48usize);
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let body = (14..48).contains(&x) && (20..36).contains(&y);
            let head = (26..36).contains(&x) && (6..16).contains(&y);
            if body || head {
                pixels[idx] = if head { 50 } else { 255 };
                pixels[idx + 1] = if head { 217 } else { 92 };
                pixels[idx + 2] = if head { 203 } else { 168 };
                pixels[idx + 3] = 255;
            }
        }
    }
    ColorImage::from_rgba_unmultiplied([w, h], &pixels)
}

/// Loads the faded tropical palm backdrop overlay.
pub fn load_palms() -> ColorImage {
    #[cfg(has_embedded_palms)]
    if let Some(img) = decode_rgba(PALMS_BYTES) {
        return img;
    }
    ColorImage::from_rgba_unmultiplied([4, 4], &[0u8; 4 * 4 * 4])
}
