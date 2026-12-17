//! Shared alpha-safe GDI + SDF rasterizer for in-game overlays.

use std::collections::HashMap;
use std::ffi::c_void;

pub type Rgb = (u8, u8, u8);
pub type Font = (&'static str, u32, i32);

pub const TITLE_FACE: &str = "Bahnschrift SemiBold";
pub const HEAD_FACE: &str = "Bahnschrift SemiBold Condensed";
pub const BODY_FACE: &str = "Segoe UI";
pub const CHINESE_FACE: &str = "Microsoft YaHei UI";
pub const CHINESE_TC_FACE: &str = "Microsoft JhengHei UI";

/// Exact dark Vice Violet palette tokens matching `launcher/src/theme.rs` (`Palette::dark()`).
pub mod palette {
    use super::Rgb;

    pub const BG_BASE: Rgb = (29, 14, 52);
    pub const BG_SIDEBAR: Rgb = (23, 10, 42);
    pub const BG_TOPBAR: Rgb = (33, 15, 58);
    pub const CARD: Rgb = (46, 21, 77);
    pub const CARD_ALT: Rgb = (63, 27, 98);
    pub const BORDER: Rgb = (123, 46, 145);
    pub const TEXT: Rgb = (246, 234, 248);
    pub const TEXT_MUTED: Rgb = (209, 177, 219);
    pub const PINK: Rgb = (255, 92, 168);
    pub const PINK_DEEP: Rgb = (201, 52, 155);
    pub const CORAL: Rgb = (243, 90, 120);
    pub const PEACH: Rgb = (255, 184, 107);
    pub const CYAN: Rgb = (0, 240, 255);
    pub const PURPLE: Rgb = (189, 108, 255);
    pub const TOGGLE_PINK: Rgb = (247, 142, 180);
    pub const TOGGLE_OFF: Rgb = (91, 68, 115);
    pub const SELECTED_BG: Rgb = (230, 221, 240);
    pub const SELECTED_INK: Rgb = (29, 14, 52);
    pub const VRAM_GOLD: Rgb = (242, 201, 76);

    pub const HUD_BG: Rgb = (22, 14, 34);
    pub const MANGO_GREEN: Rgb = (46, 204, 113);
    pub const MANGO_BLUE: Rgb = (52, 152, 219);
}

#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels_per_meter: i32,
    y_pels_per_meter: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[repr(C)]
struct GdiSize {
    cx: i32,
    cy: i32,
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateDIBSection(
        hdc: *mut c_void,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, object: *mut c_void) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> *mut c_void;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn TextOutW(hdc: *mut c_void, x: i32, y: i32, text: *const u16, count: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: *mut c_void, text: *const u16, count: i32, size: *mut GdiSize) -> i32;
    fn GdiFlush() -> i32;
}

const TRANSPARENT: i32 = 1;
const ANTIALIASED_QUALITY: u32 = 4;
const DEFAULT_CHARSET: u32 = 1;

pub fn mix(a: u8, b: u8, t: f32) -> u8 {
    (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round().clamp(0.0, 255.0) as u8
}

pub fn mix_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    (mix(a.0, b.0, t), mix(a.1, b.1, t), mix(a.2, b.2, t))
}

/// A 32-bit top-down BGRA DIB canvas with straight-alpha compositing and GDI text.
pub struct Canvas {
    dc: *mut c_void,
    bitmap: *mut c_void,
    old: *mut c_void,
    bits: *mut u8,
    w: i32,
    h: i32,
    fonts: HashMap<Font, *mut c_void>,
    chinese: bool,
}

impl Canvas {
    pub fn new(w: u32, h: u32, chinese: bool) -> Option<Self> {
        if w == 0 || h == 0 {
            return None;
        }
        let info = BitmapInfo {
            header: BitmapInfoHeader {
                size: size_of::<BitmapInfoHeader>() as u32,
                width: w as i32,
                height: -(h as i32),
                planes: 1,
                bit_count: 32,
                compression: 0,
                size_image: 0,
                x_pels_per_meter: 0,
                y_pels_per_meter: 0,
                clr_used: 0,
                clr_important: 0,
            },
            colors: [0],
        };
        // SAFETY: allocates a private memory DC and 32-bit DIB section freed in Drop.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, std::ptr::null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            SetBkMode(dc, TRANSPARENT);
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                w: w as i32,
                h: h as i32,
                fonts: HashMap::new(),
                chinese,
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }

    fn px(&mut self) -> &mut [u8] {
        // SAFETY: `bits` points to `w * h * 4` bytes owned by this DIB section.
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize) }
    }

    pub fn fill_rgba(&mut self, (r, g, b): Rgb, alpha: u8) {
        let px = self.px();
        for p in px.chunks_exact_mut(4) {
            p[0] = b;
            p[1] = g;
            p[2] = r;
            p[3] = alpha;
        }
    }

    /// Porter-Duff straight-alpha `src OVER dst`.
    #[inline]
    fn put(px: &mut [u8], w: i32, h: i32, x: i32, y: i32, (r, g, b): Rgb, a: f32) {
        if x < 0 || y < 0 || x >= w || y >= h || a <= 0.0 {
            return;
        }
        let sa = a.clamp(0.0, 1.0);
        let i = (y * w + x) as usize * 4;
        let p = &mut px[i..i + 4];
        let da = f32::from(p[3]) / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 0.0 {
            p.copy_from_slice(&[0, 0, 0, 0]);
            return;
        }
        let inv = da * (1.0 - sa);
        let blend = |dst: u8, src: u8| -> u8 {
            ((f32::from(src) * sa + f32::from(dst) * inv) / out_a)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        p[0] = blend(p[0], b);
        p[1] = blend(p[1], g);
        p[2] = blend(p[2], r);
        p[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    fn font(&mut self, (face, px, weight): Font) -> *mut c_void {
        // Bahnschrift has no CJK or Arabic glyphs; Segoe UI covers Persian/Arabic.
        let face = match mivc_core::i18n::language() {
            "zh-TW" if self.chinese => CHINESE_TC_FACE,
            _ if self.chinese => CHINESE_FACE,
            "fa" | "ar" => BODY_FACE,
            _ => face,
        };
        *self.fonts.entry((face, px, weight)).or_insert_with(|| {
            let name: Vec<u16> = face.encode_utf16().chain([0]).collect();
            // SAFETY: creates a private GDI font deleted in Drop.
            unsafe {
                CreateFontW(
                    -(px as i32),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    0,
                    0,
                    ANTIALIASED_QUALITY,
                    0,
                    name.as_ptr(),
                )
            }
        })
    }

    pub fn width(&mut self, text: &str, font: Font) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let f = self.font(font);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut size = GdiSize { cx: 0, cy: 0 };
        // SAFETY: private DC, font, and output size struct.
        unsafe {
            SelectObject(self.dc, f);
            GetTextExtentPoint32W(self.dc, wide.as_ptr(), wide.len() as i32, &mut size);
        }
        size.cx as f32
    }

    fn text_top_offset(font: Font) -> f32 {
        if font.0 == BODY_FACE {
            0.54
        } else {
            0.52
        }
    }

    /// Draws anti-aliased text horizontally from `x` vertically centered at `mid`.
    pub fn text(&mut self, x: f32, mid: f32, text: &str, font: Font, rgb: Rgb) {
        let top = mid - font.1 as f32 * Self::text_top_offset(font);
        self.text_top(x, top, text, font, rgb);
    }

    /// Draws anti-aliased text with its top edge near `top`.
    pub fn text_top(&mut self, x: f32, top: f32, text: &str, font: Font, rgb: Rgb) {
        if text.is_empty() {
            return;
        }
        let f = self.font(font);
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut ext = GdiSize { cx: 0, cy: 0 };
        // SAFETY: private DC and font.
        unsafe {
            SelectObject(self.dc, f);
            GetTextExtentPoint32W(self.dc, wide.as_ptr(), wide.len() as i32, &mut ext);
        }
        if ext.cx <= 0 || ext.cy <= 0 {
            return;
        }
        let ix = x.round() as i32;
        let iy = top.round() as i32;
        let x0 = (ix - 2).clamp(0, self.w);
        let y0 = (iy - 2).clamp(0, self.h);
        let x1 = (ix + ext.cx + 4).clamp(0, self.w);
        let y1 = (iy + ext.cy + 4).clamp(0, self.h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let bw = (x1 - x0) as usize;
        let bh = (y1 - y0) as usize;
        let mut saved = vec![[0u8; 4]; bw * bh];
        let w = self.w;
        {
            let px = self.px();
            for row in 0..bh {
                let py = y0 + row as i32;
                let src_start = (py * w + x0) as usize * 4;
                for col in 0..bw {
                    let s = &px[src_start + col * 4..src_start + col * 4 + 4];
                    saved[row * bw + col] = [s[0], s[1], s[2], s[3]];
                }
            }
        }

        // SAFETY: `TextOutW` paints grayscale anti-aliased glyph RGBs into our DIB;
        // `GdiFlush` ensures pixel visibility before we recover exact coverage.
        unsafe {
            SetTextColor(
                self.dc,
                u32::from(rgb.0) | u32::from(rgb.1) << 8 | u32::from(rgb.2) << 16,
            );
            TextOutW(self.dc, ix, iy, wide.as_ptr(), wide.len() as i32);
            GdiFlush();
        }

        // Recover per-pixel coverage from GDI's RGB blend, restore saved background,
        // and composite cleanly with Porter-Duff straight alpha so translucent cards
        // keep their exact background opacity and rounded edges stay crisp.
        let (tr, tg, tb) = (f32::from(rgb.0), f32::from(rgb.1), f32::from(rgb.2));
        let h = self.h;
        let px = self.px();
        for row in 0..bh {
            let py = y0 + row as i32;
            let dst_start = (py * w + x0) as usize * 4;
            for col in 0..bw {
                let s = saved[row * bw + col];
                let d = &mut px[dst_start + col * 4..dst_start + col * 4 + 4];
                if s[0] == d[0] && s[1] == d[1] && s[2] == d[2] {
                    d[3] = s[3];
                    continue;
                }
                let db = (f32::from(d[0]) - f32::from(s[0])).abs();
                let dg = (f32::from(d[1]) - f32::from(s[1])).abs();
                let dr = (f32::from(d[2]) - f32::from(s[2])).abs();
                let sb_d = (tb - f32::from(s[0])).abs();
                let sg_d = (tg - f32::from(s[1])).abs();
                let sr_d = (tr - f32::from(s[2])).abs();

                let cov = if sr_d >= sg_d && sr_d >= sb_d && sr_d >= 1.0 {
                    dr / sr_d
                } else if sg_d >= sb_d && sg_d >= 1.0 {
                    dg / sg_d
                } else if sb_d >= 1.0 {
                    db / sb_d
                } else {
                    0.0
                }
                .clamp(0.0, 1.0);

                d.copy_from_slice(&s);
                if cov > 0.0 {
                    Self::put(px, w, h, x0 + col as i32, py, rgb, cov);
                }
            }
        }
    }

    pub fn text_right(&mut self, right: f32, mid: f32, text: &str, font: Font, rgb: Rgb) {
        let w = self.width(text, font);
        self.text(right - w, mid, text, font, rgb);
    }

    pub fn text_center(&mut self, cx: f32, mid: f32, text: &str, font: Font, rgb: Rgb) {
        let w = self.width(text, font);
        self.text(cx - w / 2.0, mid, text, font, rgb);
    }

    pub fn fitted(&mut self, text: &str, font: Font, room: f32) -> String {
        if room <= 0.0 {
            return String::new();
        }
        if self.width(text, font) <= room {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        for n in (0..chars.len()).rev() {
            let cut = chars[..n].iter().collect::<String>().trim_end().to_owned() + "…";
            if self.width(&cut, font) <= room {
                return cut;
            }
        }
        String::new()
    }

    pub fn wrap(&mut self, text: &str, font: Font, room: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        let cjk = text.chars().any(|c| mivc_core::i18n::char_width(c) > 1);
        let pieces: Vec<String> = if cjk {
            text.chars().map(String::from).collect()
        } else {
            text.split_whitespace().map(|w| format!("{w} ")).collect()
        };
        for p in pieces {
            let next = format!("{line}{p}");
            if !line.is_empty() && self.width(next.trim_end(), font) > room {
                lines.push(line.trim_end().to_owned());
                line = p;
            } else {
                line = next;
            }
        }
        if !line.trim().is_empty() {
            lines.push(line.trim_end().to_owned());
        }
        lines
    }

    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, rgb: Rgb, a: f32) {
        let (w, h) = (self.w, self.h);
        let px = self.px();
        for y in (y0.floor() as i32).max(0)..(y1.ceil() as i32).min(h) {
            let cy = (y1.min(y as f32 + 1.0) - y0.max(y as f32)).clamp(0.0, 1.0);
            for x in (x0.floor() as i32).max(0)..(x1.ceil() as i32).min(w) {
                let cx = (x1.min(x as f32 + 1.0) - x0.max(x as f32)).clamp(0.0, 1.0);
                Self::put(px, w, h, x, y, rgb, a * cx * cy);
            }
        }
    }

    pub fn shape(&mut self, (x0, y0, x1, y1): (f32, f32, f32, f32), rgb: Rgb, a: f32, d: impl Fn(f32, f32) -> f32) {
        let (w, h) = (self.w, self.h);
        let px = self.px();
        for y in (y0.floor() as i32 - 1).max(0)..(y1.ceil() as i32 + 1).min(h) {
            for x in (x0.floor() as i32 - 1).max(0)..(x1.ceil() as i32 + 1).min(w) {
                let cover = (0.5 - d(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
                if cover > 0.0 {
                    Self::put(px, w, h, x, y, rgb, a * cover);
                }
            }
        }
    }

    #[inline]
    fn rounded_box_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
        let r = r.min(hw).min(hh).max(0.0);
        let qx = (px - cx).abs() - (hw - r);
        let qy = (py - cy).abs() - (hh - r);
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
    }

    pub fn rounded_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, rgb: Rgb, a: f32) {
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        self.shape((x0, y0, x1, y1), rgb, a, |px, py| {
            Self::rounded_box_sdf(px, py, cx, cy, hw, hh, radius)
        });
    }

    pub fn rounded_outline(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        thickness: f32,
        rgb: Rgb,
        a: f32,
    ) {
        if x1 <= x0 || y1 <= y0 || thickness <= 0.0 {
            return;
        }
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let half_t = thickness * 0.5;
        self.shape((x0 - half_t, y0 - half_t, x1 + half_t, y1 + half_t), rgb, a, |px, py| {
            Self::rounded_box_sdf(px, py, cx, cy, hw - half_t, hh - half_t, (radius - half_t).max(0.0)).abs() - half_t
        });
    }

    pub fn capsule(&mut self, x: f32, y: f32, w: f32, h: f32, rgb: Rgb, a: f32) {
        let r = h * 0.5;
        let (ax, bx, cy) = (x + r, x + w - r, y + r);
        self.shape((x, y, x + w, y + h), rgb, a, |px, py| {
            let qx = px.clamp(ax, bx);
            ((px - qx).powi(2) + (py - cy).powi(2)).sqrt() - r
        });
    }

    pub fn capsule_outline(&mut self, x: f32, y: f32, w: f32, h: f32, thickness: f32, rgb: Rgb, a: f32) {
        self.rounded_outline(x, y, x + w, y + h, h * 0.5, thickness, rgb, a);
    }

    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, rgb: Rgb, a: f32) {
        self.shape((cx - r, cy - r, cx + r, cy + r), rgb, a, |px, py| {
            ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
        });
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, t: f32, rgb: Rgb, a: f32) {
        self.shape((cx - r - t, cy - r - t, cx + r + t, cy + r + t), rgb, a, |px, py| {
            (((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r).abs() - t * 0.5
        });
    }

    pub fn line(&mut self, (ax, ay): (f32, f32), (bx, by): (f32, f32), t: f32, rgb: Rgb, a: f32) {
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        let r = t * 0.5;
        let b = (ax.min(bx) - r, ay.min(by) - r, ax.max(bx) + r, ay.max(by) + r);
        self.shape(b, rgb, a, |px, py| {
            let s = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
            ((px - ax - s * dx).powi(2) + (py - ay - s * dy).powi(2)).sqrt() - r
        });
    }

    /// Anti-aliased connected polyline sampled once per pixel across segments to avoid double-blended joints.
    pub fn polyline(&mut self, points: &[(f32, f32)], t: f32, rgb: Rgb, a: f32) {
        if points.len() < 2 {
            return;
        }
        let r = t * 0.5;
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for &(x, y) in points {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let (w, h) = (self.w, self.h);
        let px_buf = self.px();
        let x0 = ((min_x - r - 1.0).floor() as i32).max(0);
        let y0 = ((min_y - r - 1.0).floor() as i32).max(0);
        let x1 = ((max_x + r + 1.0).ceil() as i32).min(w);
        let y1 = ((max_y + r + 1.0).ceil() as i32).min(h);
        for py_i in y0..y1 {
            let py = py_i as f32 + 0.5;
            for px_i in x0..x1 {
                let px = px_i as f32 + 0.5;
                let mut min_d = f32::INFINITY;
                for seg in points.windows(2) {
                    let (ax, ay) = seg[0];
                    let (bx, by) = seg[1];
                    if px < ax.min(bx) - r - 1.5
                        || px > ax.max(bx) + r + 1.5
                        || py < ay.min(by) - r - 1.5
                        || py > ay.max(by) + r + 1.5
                    {
                        continue;
                    }
                    let (dx, dy) = (bx - ax, by - ay);
                    let len2 = (dx * dx + dy * dy).max(1e-6);
                    let s = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
                    let d = ((px - ax - s * dx).powi(2) + (py - ay - s * dy).powi(2)).sqrt() - r;
                    if d < min_d {
                        min_d = d;
                    }
                }
                let cover = (0.5 - min_d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    Self::put(px_buf, w, h, px_i, py_i, rgb, a * cover);
                }
            }
        }
    }

    pub fn chevron(&mut self, x: f32, y: f32, h: f32, right: bool, rgb: Rgb, a: f32) {
        let w = h * 0.45 * if right { 1.0 } else { -1.0 };
        let t = (h * 0.14).max(1.4);
        self.line((x - w * 0.5, y - h * 0.5), (x + w * 0.5, y), t, rgb, a);
        self.line((x + w * 0.5, y), (x - w * 0.5, y + h * 0.5), t, rgb, a);
    }

    /// Returns straight-alpha `[R, G, B, A]` pixels top-to-bottom.
    pub fn finish(mut self) -> Vec<[u8; 4]> {
        // SAFETY: no pending GDI calls remain once Canvas finishes.
        unsafe { GdiFlush() };
        self.px()
            .chunks_exact(4)
            .map(|p| [p[2], p[1], p[0], p[3]])
            .collect()
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: deselects and frees all private GDI handles owned by this canvas.
        unsafe {
            SelectObject(self.dc, self.old);
            for &f in self.fonts.values() {
                DeleteObject(f);
            }
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_card_keeps_corners_transparent_and_text_preserves_alpha() {
        let mut c = Canvas::new(160, 80, false).expect("DIB canvas");
        c.rounded_rect(0.0, 0.0, 160.0, 80.0, 12.0, palette::HUD_BG, 0.82);
        c.text(16.0, 40.0, "GPU 54%", (TITLE_FACE, 20, 600), palette::MANGO_GREEN);
        let px = c.finish();
        assert_eq!(px.len(), 160 * 80);
        // Corner pixel (0, 0) outside radius 12 must stay completely transparent.
        assert_eq!(px[0][3], 0);
        // Center background pixel stays near 0.82 * 255 = 209, not 255.
        let sample = px[10 * 160 + 80];
        assert!((204..=214).contains(&sample[3]), "alpha={}", sample[3]);
        // Text region has higher alpha / green channel ink without turning surrounding cells opaque.
        assert!(px.iter().any(|p| p[1] > 140 && p[3] > 215));
    }
}
