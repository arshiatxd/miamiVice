// Upstream attribution: Built originally for the MiamiVice launcher overhaul
// (forked ecosystem around Marvisak/VIctory, trustno1-coder/VIctory-NVIDIA,
// fxceless/victory-fork, edsuuu/VI-BR-PORT, and TaynanGT/Vice-Tay; GPL-3.0).
//! Embedded animated background frames, transparent Tommy Vercetti progress
//! rider, faded palm overlay, app icon, and soft/script fonts — with clean
//! procedural fallbacks when built from the public source-only GitHub export.

use std::io::Cursor;
use std::time::Duration;

use egui::{ColorImage, FontData, FontDefinitions, FontFamily};
use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;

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
        defs.families
            .insert(FontFamily::Name("vc_script".into()), prop);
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
        defs.families
            .insert(FontFamily::Name("play_vice".into()), prop);
    }
    ctx.set_fonts(defs);
}

/// Loads the high-DPI MiamiVice titlebar logo (`assets/logo.png`).
pub fn load_logo() -> Option<ColorImage> {
    #[cfg(has_embedded_logo)]
    {
        if let Ok(img) = image::load_from_memory(LOGO_BYTES) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return Some(ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                rgba.as_raw(),
            ));
        }
    }
    None
}

/// Loads the monochrome white-on-alpha GitHub Octocat icon (`assets/github_icon.png`).
pub fn load_github_icon() -> Option<ColorImage> {
    #[cfg(has_embedded_github_icon)]
    {
        if let Ok(img) = image::load_from_memory(GITHUB_ICON_BYTES) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return Some(ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                rgba.as_raw(),
            ));
        }
    }
    None
}

/// Loads the embedded `.ico` (or falls back to a Vice City neon monogram badge).
pub fn load_icon() -> (ColorImage, Option<egui::IconData>) {
    #[cfg(has_embedded_icon)]
    {
        if let Ok(img) = image::load_from_memory(ICON_BYTES) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let pixels = rgba.into_raw();
            let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
            let icon = egui::IconData {
                rgba: pixels,
                width: w,
                height: h,
            };
            return (color, Some(icon));
        }
    }

    let (w, h) = (64usize, 64usize);
    let mut pixels = vec![0u8; w * h * 4];
    for y in 0..h {
        let t = y as f32 / (h - 1) as f32;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let r = (255.0 * (1.0 - t) + 123.0 * t) as u8;
            let g = (92.0 * (1.0 - t) + 32.0 * t) as u8;
            let b = (168.0 * (1.0 - t) + 143.0 * t) as u8;
            pixels[idx] = r;
            pixels[idx + 1] = g;
            pixels[idx + 2] = b;
            pixels[idx + 3] = 255;
        }
    }
    let color = ColorImage::from_rgba_unmultiplied([w, h], &pixels);
    let icon = egui::IconData {
        rgba: pixels,
        width: w as u32,
        height: h as u32,
    };
    (color, Some(icon))
}

/// Loads animated GIF frames `(ColorImage, Duration)` for the Home background.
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

    // Procedural animated Vice sunset gradient fallback for clean open-source builds.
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
                let sway = (phase + nx * 2.0).sin() * 0.025;
                let sky = (ny + sway).clamp(0.0, 1.0);
                // Deep Violet #3B146B -> Magenta #C9349B -> Coral #F87572 -> Warm Yellow #FFB458
                let (r, g, b) = if sky < 0.45 {
                    let t = sky / 0.45;
                    (
                        59.0 + (201.0 - 59.0) * t,
                        20.0 + (52.0 - 20.0) * t,
                        107.0 + (155.0 - 107.0) * t,
                    )
                } else if sky < 0.78 {
                    let t = (sky - 0.45) / 0.33;
                    (
                        201.0 + (248.0 - 201.0) * t,
                        52.0 + (117.0 - 52.0) * t,
                        155.0 + (114.0 - 155.0) * t,
                    )
                } else {
                    let t = (sky - 0.78) / 0.22;
                    (
                        248.0 + (255.0 - 248.0) * t,
                        117.0 + (180.0 - 117.0) * t,
                        114.0 + (88.0 - 114.0) * t,
                    )
                };
                pixels[idx] = r as u8;
                pixels[idx + 1] = g as u8;
                pixels[idx + 2] = b as u8;
                pixels[idx + 3] = 255;
            }
        }
        frames.push((
            ColorImage::from_rgba_unmultiplied([w, h], &pixels),
            Duration::from_millis(120),
        ));
    }
    frames
}

/// Loads transparent Tommy Vercetti on Faggio sprite for the shader preload bar.
pub fn load_tommy() -> ColorImage {
    #[cfg(has_embedded_tommy)]
    {
        if let Ok(img) = image::load_from_memory(TOMMY_BYTES) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
        }
    }

    // Minimal procedural scooter silhouette fallback.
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

/// Loads faded tropical palm silhouettes overlay for subtle screen framing.
pub fn load_palms() -> ColorImage {
    #[cfg(has_embedded_palms)]
    {
        if let Ok(img) = image::load_from_memory(PALMS_BYTES) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            return ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
        }
    }

    // Transparent 4x4 fallback when built without private media assets.
    ColorImage::from_rgba_unmultiplied([4, 4], &[0u8; 4 * 4 * 4])
}
