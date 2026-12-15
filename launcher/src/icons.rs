// --- Vector Icons & UI Primitives ---
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, Vec2};

/// Identifies vector navigation icons for launcher sidebar tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabIcon {
    Home,
    Graphics,
    Performance,
    Game,
    Controls,
    Saves,
    Mods,
    Others,
}

/// Draws the monochrome vector icon for a sidebar or collapsed header tab.
pub fn paint_tab_icon(painter: &Painter, c: Pos2, s: f32, kind: TabIcon, col: Color32) {
    let st = Stroke::new(1.6_f32, col);
    match kind {
        TabIcon::Home => {
            let roof = vec![
                Pos2::new(c.x - s * 0.62, c.y - s * 0.04),
                Pos2::new(c.x, c.y - s * 0.62),
                Pos2::new(c.x + s * 0.62, c.y - s * 0.04),
            ];
            painter.add(Shape::line(roof, st));
            let base = Rect::from_min_max(
                Pos2::new(c.x - s * 0.42, c.y - s * 0.10),
                Pos2::new(c.x + s * 0.42, c.y + s * 0.56),
            );
            painter.rect_stroke(base, CornerRadius::same(2), st, egui::StrokeKind::Middle);
        }
        TabIcon::Graphics => {
            let mon = Rect::from_center_size(
                Pos2::new(c.x, c.y - s * 0.12),
                Vec2::new(s * 1.18, s * 0.80),
            );
            painter.rect_stroke(mon, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.line_segment(
                [Pos2::new(c.x, c.y + s * 0.30), Pos2::new(c.x, c.y + s * 0.52)],
                st,
            );
            painter.line_segment(
                [Pos2::new(c.x - s * 0.34, c.y + s * 0.54), Pos2::new(c.x + s * 0.34, c.y + s * 0.54)],
                st,
            );
        }
        TabIcon::Performance => {
            let mut arc = Vec::with_capacity(14);
            for i in 0..=12 {
                let t = i as f32 / 12.0;
                let a = std::f32::consts::PI * (0.88 - t * 0.76 * 1.45);
                arc.push(Pos2::new(c.x + a.cos() * (s * 0.58), c.y + s * 0.10 - a.sin() * (s * 0.58)));
            }
            painter.add(Shape::line(arc, st));
            painter.circle_filled(Pos2::new(c.x, c.y + s * 0.24), 1.8, col);
            painter.line_segment(
                [Pos2::new(c.x, c.y + s * 0.24), Pos2::new(c.x + s * 0.32, c.y - s * 0.22)],
                st,
            );
        }
        TabIcon::Game => {
            let body = Rect::from_min_max(
                Pos2::new(c.x - s * 0.58, c.y - s * 0.26),
                Pos2::new(c.x + s * 0.58, c.y + s * 0.48),
            );
            let tab = Rect::from_min_max(
                Pos2::new(c.x - s * 0.58, c.y - s * 0.48),
                Pos2::new(c.x - s * 0.04, c.y - s * 0.22),
            );
            painter.rect_stroke(tab, CornerRadius::same(1), st, egui::StrokeKind::Middle);
            painter.rect_stroke(body, CornerRadius::same(2), st, egui::StrokeKind::Middle);
        }
        TabIcon::Controls => {
            let pad = Rect::from_center_size(c, Vec2::new(s * 1.24, s * 0.78));
            painter.rect_stroke(pad, CornerRadius::same(5), st, egui::StrokeKind::Middle);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.38, c.y), Pos2::new(c.x - s * 0.16, c.y)],
                Stroke::new(1.4_f32, col),
            );
            painter.line_segment(
                [Pos2::new(c.x - s * 0.27, c.y - s * 0.11), Pos2::new(c.x - s * 0.27, c.y + s * 0.11)],
                Stroke::new(1.4_f32, col),
            );
            painter.circle_filled(Pos2::new(c.x + s * 0.28, c.y - s * 0.08), 1.4, col);
            painter.circle_filled(Pos2::new(c.x + s * 0.18, c.y + s * 0.08), 1.4, col);
        }
        TabIcon::Saves => {
            let box_r = Rect::from_center_size(c, Vec2::new(s * 1.06, s * 1.06));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            let top = Rect::from_min_max(
                Pos2::new(c.x - s * 0.30, c.y - s * 0.52),
                Pos2::new(c.x + s * 0.22, c.y - s * 0.10),
            );
            painter.rect_stroke(top, CornerRadius::same(1), Stroke::new(1.2_f32, col), egui::StrokeKind::Middle);
            let label = Rect::from_min_max(
                Pos2::new(c.x - s * 0.32, c.y + s * 0.10),
                Pos2::new(c.x + s * 0.32, c.y + s * 0.52),
            );
            painter.rect_stroke(label, CornerRadius::same(1), Stroke::new(1.2_f32, col), egui::StrokeKind::Middle);
        }
        TabIcon::Mods => {
            let outer = Rect::from_center_size(c, Vec2::new(s * 1.02, s * 1.02));
            painter.rect_stroke(outer, CornerRadius::same(3), st, egui::StrokeKind::Middle);
            painter.line_segment(
                [Pos2::new(c.x - s * 0.26, c.y), Pos2::new(c.x + s * 0.26, c.y)],
                st,
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y - s * 0.26), Pos2::new(c.x, c.y + s * 0.26)],
                st,
            );
        }
        TabIcon::Others => {
            for (dy, knob_x) in [(-0.34, -0.18), (0.0, 0.22), (0.34, -0.04)] {
                let y = c.y + s * dy;
                painter.line_segment(
                    [Pos2::new(c.x - s * 0.54, y), Pos2::new(c.x + s * 0.54, y)],
                    Stroke::new(1.3_f32, col),
                );
                painter.circle_filled(Pos2::new(c.x + s * knob_x, y), 2.3, col);
            }
        }
    }
}

/// Crisp floppy-disk save icon for the auto-hiding sidebar Save All action.
pub fn paint_floppy_icon(painter: &Painter, c: Pos2, r: f32, col: Color32) {
    let pts = vec![
        Pos2::new(c.x - r, c.y - r),
        Pos2::new(c.x + r * 0.58, c.y - r),
        Pos2::new(c.x + r, c.y - r * 0.58),
        Pos2::new(c.x + r, c.y + r),
        Pos2::new(c.x - r, c.y + r),
        Pos2::new(c.x - r, c.y - r),
    ];
    painter.add(Shape::line(pts, Stroke::new(1.7_f32, col)));
    let shutter = Rect::from_min_max(
        Pos2::new(c.x - r * 0.52, c.y - r),
        Pos2::new(c.x + r * 0.28, c.y - r * 0.30),
    );
    painter.rect_filled(shutter, CornerRadius::same(1), col.gamma_multiply(0.85));
    let label = Rect::from_min_max(
        Pos2::new(c.x - r * 0.58, c.y + r * 0.14),
        Pos2::new(c.x + r * 0.58, c.y + r),
    );
    painter.rect_stroke(label, CornerRadius::same(1), Stroke::new(1.3_f32, col), egui::StrokeKind::Middle);
}

/// Borderless circular outline Pause (`||`) or Play triangle button icon matching attachment.
pub fn paint_pause_circle_icon(
    painter: &Painter,
    c: Pos2,
    r: f32,
    col: Color32,
    paused: bool,
) {
    painter.circle_stroke(c, r, Stroke::new((r * 0.18).max(1.8), col));
    if paused {
        let tr = r * 0.46;
        let pts = vec![
            Pos2::new(c.x - tr * 0.42, c.y - tr * 0.86),
            Pos2::new(c.x + tr * 0.92, c.y),
            Pos2::new(c.x - tr * 0.42, c.y + tr * 0.86),
        ];
        painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
    } else {
        let bar_w = (r * 0.22).max(2.2);
        let bar_h = r * 0.88;
        let gap = (r * 0.22).max(2.0);
        let left = Rect::from_center_size(
            Pos2::new(c.x - gap * 0.5 - bar_w * 0.5, c.y),
            Vec2::new(bar_w, bar_h),
        );
        let right = Rect::from_center_size(
            Pos2::new(c.x + gap * 0.5 + bar_w * 0.5, c.y),
            Vec2::new(bar_w, bar_h),
        );
        painter.rect_filled(left, CornerRadius::same(1), col);
        painter.rect_filled(right, CornerRadius::same(1), col);
    }
}

/// Solid coral-red circular Cancel (`X`) button icon with thick rounded white cross matching attachment.
pub fn paint_cancel_circle_icon(painter: &Painter, c: Pos2, r: f32, hovered: bool) {
    let fill = if hovered {
        Color32::from_rgb(245, 92, 110)
    } else {
        Color32::from_rgb(225, 72, 92)
    };
    painter.circle_filled(c, r, fill);
    let xr = r * 0.40;
    let thick = (r * 0.22).max(2.2);
    let st = Stroke::new(thick, Color32::WHITE);
    let p1 = Pos2::new(c.x - xr, c.y - xr);
    let p2 = Pos2::new(c.x + xr, c.y + xr);
    let p3 = Pos2::new(c.x + xr, c.y - xr);
    let p4 = Pos2::new(c.x - xr, c.y + xr);
    painter.line_segment([p1, p2], st);
    painter.line_segment([p3, p4], st);
    let cap = thick * 0.5;
    for pt in [p1, p2, p3, p4] {
        painter.circle_filled(pt, cap, Color32::WHITE);
    }
}

/// Draws a counter-clockwise circular revert (`↺`) icon centered at `c`.
pub fn paint_revert_icon(painter: &Painter, c: Pos2, r: f32, col: Color32) {
    let st = Stroke::new((r * 0.24).max(1.5), col);
    let steps = 16;
    let start_a = -0.35 * std::f32::consts::PI;
    let end_a = 1.38 * std::f32::consts::PI;
    let mut arc = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_a + (end_a - start_a) * t;
        arc.push(Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r));
    }
    painter.add(Shape::line(arc, st));
    let tip = Pos2::new(c.x + end_a.cos() * r, c.y + end_a.sin() * r);
    let head = r * 0.52;
    let arrow = vec![
        Pos2::new(tip.x - head * 0.55, tip.y - head * 0.85),
        tip,
        Pos2::new(tip.x + head * 0.90, tip.y - head * 0.15),
    ];
    painter.add(Shape::line(arrow, st));
}

/// Draws a PlayStation DualSense / DualShock controller icon with touchpad, grips, and lightbar accent.
pub fn paint_ps_controller_icon(painter: &Painter, c: Pos2, s: f32, col: Color32, accent: Color32) {
    let st = Stroke::new(1.45_f32, col);
    // Outer DualSense silhouette.
    let body = vec![
        Pos2::new(c.x - s * 0.42, c.y - s * 0.34),
        Pos2::new(c.x + s * 0.42, c.y - s * 0.34),
        Pos2::new(c.x + s * 0.62, c.y - s * 0.10),
        Pos2::new(c.x + s * 0.68, c.y + s * 0.36),
        Pos2::new(c.x + s * 0.46, c.y + s * 0.46),
        Pos2::new(c.x + s * 0.28, c.y + s * 0.16),
        Pos2::new(c.x - s * 0.28, c.y + s * 0.16),
        Pos2::new(c.x - s * 0.46, c.y + s * 0.46),
        Pos2::new(c.x - s * 0.68, c.y + s * 0.36),
        Pos2::new(c.x - s * 0.62, c.y - s * 0.10),
        Pos2::new(c.x - s * 0.42, c.y - s * 0.34),
    ];
    painter.add(Shape::line(body, st));
    // Central DualSense touchpad & glowing lightbar edges.
    let pad = Rect::from_min_max(
        Pos2::new(c.x - s * 0.22, c.y - s * 0.30),
        Pos2::new(c.x + s * 0.22, c.y - s * 0.04),
    );
    painter.rect_stroke(pad, CornerRadius::same(1), Stroke::new(1.1_f32, col), egui::StrokeKind::Middle);
    painter.line_segment([pad.left_top(), pad.left_bottom()], Stroke::new(1.6_f32, accent));
    painter.line_segment([pad.right_top(), pad.right_bottom()], Stroke::new(1.6_f32, accent));
    // Symmetric PS sticks near center bottom + D-pad/face hints.
    painter.circle_stroke(Pos2::new(c.x - s * 0.17, c.y + s * 0.10), s * 0.085, Stroke::new(1.1_f32, col));
    painter.circle_stroke(Pos2::new(c.x + s * 0.17, c.y + s * 0.10), s * 0.085, Stroke::new(1.1_f32, col));
    painter.circle_filled(Pos2::new(c.x + s * 0.40, c.y - s * 0.14), 1.15, col);
    painter.circle_filled(Pos2::new(c.x + s * 0.40, c.y - s * 0.02), 1.15, col);
    painter.line_segment(
        [Pos2::new(c.x - s * 0.47, c.y - s * 0.08), Pos2::new(c.x - s * 0.33, c.y - s * 0.08)],
        Stroke::new(1.15_f32, col),
    );
    painter.line_segment(
        [Pos2::new(c.x - s * 0.40, c.y - s * 0.15), Pos2::new(c.x - s * 0.40, c.y - s * 0.01)],
        Stroke::new(1.15_f32, col),
    );
}
