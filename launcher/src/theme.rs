use std::ops::RangeInclusive;

use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui,
    Vec2,
};

use crate::config::{HardwarePreset, LauncherConfig};
use crate::descriptions::SettingDoc;
use crate::gpu::HardwareInfo;
use crate::icons::{paint_cancel_circle_icon, paint_pause_circle_icon};

// --- Color Palette ---
/// Defines Dark and Light Vice City color tokens for panels and console controls.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg_base: Color32,
    pub bg_sidebar: Color32,
    pub bg_topbar: Color32,
    pub card: Color32,
    pub card_alt: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub pink: Color32,
    pub pink_deep: Color32,
    pub magenta: Color32,
    pub coral: Color32,
    pub peach: Color32,
    pub cyan: Color32,
    pub purple: Color32,
    pub toggle_pink: Color32,
}

impl Palette {
    /// Returns the Dark Mode Vice Violet & Sunset Pink palette.
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg_base: Color32::from_rgb(29, 14, 52),
            bg_sidebar: Color32::from_rgb(23, 10, 42),
            bg_topbar: Color32::from_rgb(33, 15, 58),
            card: Color32::from_rgb(46, 21, 77),
            card_alt: Color32::from_rgb(63, 27, 98),
            border: Color32::from_rgb(123, 46, 145),
            text: Color32::from_rgb(246, 234, 248),
            text_muted: Color32::from_rgb(209, 177, 219),
            pink: Color32::from_rgb(255, 92, 168),
            pink_deep: Color32::from_rgb(201, 52, 155),
            magenta: Color32::from_rgb(201, 52, 155),
            coral: Color32::from_rgb(243, 90, 120),
            peach: Color32::from_rgb(255, 184, 107),
            cyan: Color32::from_rgb(0, 240, 255),
            purple: Color32::from_rgb(189, 108, 255),
            toggle_pink: Color32::from_rgb(247, 142, 180),
        }
    }

    /// Returns the Light Mode Sunrise Coral & Soft Rose palette.
    pub fn light() -> Self {
        Self {
            dark: false,
            bg_base: Color32::from_rgb(255, 242, 234),
            bg_sidebar: Color32::from_rgb(253, 226, 218),
            bg_topbar: Color32::from_rgb(255, 232, 223),
            card: Color32::from_rgb(255, 251, 248),
            card_alt: Color32::from_rgb(255, 234, 224),
            border: Color32::from_rgb(232, 162, 192),
            text: Color32::from_rgb(52, 21, 84),
            text_muted: Color32::from_rgb(115, 70, 138),
            pink: Color32::from_rgb(225, 52, 126),
            pink_deep: Color32::from_rgb(190, 38, 136),
            magenta: Color32::from_rgb(186, 44, 140),
            coral: Color32::from_rgb(232, 78, 104),
            peach: Color32::from_rgb(245, 134, 72),
            cyan: Color32::from_rgb(0, 146, 170),
            purple: Color32::from_rgb(132, 62, 212),
            toggle_pink: Color32::from_rgb(236, 92, 152),
        }
    }
}

/// Applies the palette visuals across global egui style tokens.
pub fn apply_vice_theme(ctx: &egui::Context, pal: &Palette) {
    let mut style = (*ctx.style()).clone();
    style.visuals = if pal.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    style.spacing.item_spacing = Vec2::new(10.0, 7.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.visuals.window_fill = pal.bg_base;
    style.visuals.panel_fill = pal.bg_base;
    style.visuals.extreme_bg_color = pal.bg_sidebar;
    style.visuals.faint_bg_color = pal.card_alt;
    style.visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(15, 6, 30, if pal.dark { 160 } else { 55 }),
    };

    let round = CornerRadius::same(6);
    style.visuals.widgets.noninteractive.bg_fill = pal.card;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border.gamma_multiply(0.5));
    style.visuals.widgets.noninteractive.corner_radius = round;

    style.visuals.widgets.inactive.bg_fill = pal.card_alt;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border.gamma_multiply(0.75));
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.inactive.corner_radius = round;

    style.visuals.widgets.hovered.bg_fill = pal.card_alt;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, pal.pink);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.hovered.corner_radius = round;

    style.visuals.widgets.active.bg_fill = pal.magenta;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, pal.peach);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.active.corner_radius = round;

    style.visuals.selection.bg_fill = pal.pink_deep.gamma_multiply(if pal.dark { 0.85 } else { 0.28 });
    style.visuals.selection.stroke = Stroke::new(1.2_f32, pal.pink);
    ctx.set_style(style);
}

// --- Standard Cards & Buttons ---
/// Renders a themed rounded panel container fitting the available width.
pub fn rounded_card(ui: &mut Ui, pal: &Palette, body: impl FnOnce(&mut Ui)) {
    let w = (ui.available_width() - 4.0).max(200.0);
    Frame::new()
        .fill(pal.card.gamma_multiply(if pal.dark { 0.90 } else { 0.96 }))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.65)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width((w - 32.0).max(160.0));
            ui.set_max_width((w - 32.0).max(160.0));
            body(ui);
        });
}

/// Draws a bold pink section title inside a panel.
pub fn section_header(ui: &mut Ui, pal: &Palette, title: &str) {
    ui.label(RichText::new(title).size(14.5).strong().color(pal.pink));
    ui.add_space(6.0);
}

/// Draws muted helper copy underneath a header or control.
pub fn helper_text(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(pal.text_muted));
    ui.add_space(4.0);
}

/// Returns a secondary themed action button.
pub fn soft_btn<'a>(label: &'a str, pal: &Palette) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).size(12.5).color(pal.text))
        .fill(pal.card_alt)
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.75)))
        .min_size(Vec2::new(88.0, 28.0))
        .corner_radius(CornerRadius::same(6))
}

/// Returns a primary magenta-cyan action button.
pub fn primary_btn<'a>(label: &'a str, pal: &Palette) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).size(12.5).strong().color(Color32::WHITE))
        .fill(pal.magenta)
        .stroke(Stroke::new(1.0_f32, pal.cyan))
        .min_size(Vec2::new(112.0, 28.0))
        .corner_radius(CornerRadius::same(6))
}

/// Returns a warm coral Save & Apply action button.
pub fn save_apply_btn(pal: &Palette) -> egui::Button<'static> {
    egui::Button::new(RichText::new("Save & Apply").size(12.5).strong().color(Color32::WHITE))
        .fill(pal.coral)
        .stroke(Stroke::new(1.0_f32, pal.peach))
        .min_size(Vec2::new(114.0, 28.0))
        .corner_radius(CornerRadius::same(6))
}

/// Renders a compact telemetry stat tile used in compiler dashboards.
pub fn stat_tile(
    ui: &mut Ui,
    pal: &Palette,
    label: &str,
    value: &str,
    sub: &str,
    accent: Color32,
) {
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.75))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(label).size(11.0).color(pal.text_muted));
            ui.label(RichText::new(value).size(15.0).strong().color(accent));
            ui.label(RichText::new(sub).size(10.5).color(pal.text_muted.gamma_multiply(0.85)));
        });
}

/// Renders a status dot badge row for hardware preflight checks.
pub fn preflight_pill(ui: &mut Ui, pal: &Palette, label: &str, detail: &str, ok: bool) {
    let dot_col = if ok { pal.cyan } else { pal.peach };
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.65))
        .stroke(Stroke::new(1.0_f32, dot_col.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(dot_r.center(), 3.6, dot_col);
                ui.label(RichText::new(label).size(11.5).strong().color(pal.text));
            });
            ui.label(RichText::new(detail).size(11.0).color(pal.text_muted));
        });
}

// --- Progress & Task Icons ---
/// Renders theme-matched borderless circular Pause/Resume and Cancel buttons next to progress bars.
pub fn draw_task_action_icons(
    ui: &mut Ui,
    pal: &Palette,
    pause_center: Pos2,
    cancel_center: Pos2,
    radius: f32,
    paused: bool,
    interactive: bool,
) -> (bool, bool) {
    let size = Vec2::splat(radius * 2.4);
    let pause_rect = Rect::from_center_size(pause_center, size);
    let cancel_rect = Rect::from_center_size(cancel_center, size);

    let pause_resp = ui.allocate_rect(pause_rect, if interactive { Sense::click() } else { Sense::hover() });
    let cancel_resp = ui.allocate_rect(cancel_rect, if interactive { Sense::click() } else { Sense::hover() });

    let p_col = if pause_resp.hovered() {
        pal.pink
    } else if pal.dark {
        pal.cyan
    } else {
        pal.magenta
    };
    if pause_resp.hovered() {
        ui.painter().circle_filled(pause_center, radius + 2.5, p_col.gamma_multiply(0.18));
    }
    paint_pause_circle_icon(ui.painter(), pause_center, radius, p_col, paused);

    if cancel_resp.hovered() {
        ui.painter().circle_filled(cancel_center, radius + 2.5, pal.coral.gamma_multiply(0.22));
    }
    paint_cancel_circle_icon(ui.painter(), cancel_center, radius, cancel_resp.hovered());

    let p_click = interactive
        && pause_resp
            .on_hover_text(if paused {
                "Resume process"
            } else {
                "Pause (progress saved)"
            })
            .clicked();
    let c_click = interactive && cancel_resp.on_hover_text("Cancel current task").clicked();
    (p_click, c_click)
}

// --- Console Settings UI Widgets ---
/// Renders the console-style horizontal pill strip with an inverted white active tab.
pub fn console_subtabs(ui: &mut Ui, pal: &Palette, tabs: &[&str], active: &mut usize) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (idx, title) in tabs.iter().enumerate() {
            let sel = *active == idx;
            let fill = if sel {
                if pal.dark {
                    Color32::from_rgb(245, 240, 252)
                } else {
                    pal.magenta
                }
            } else if pal.dark {
                Color32::from_rgba_unmultiplied(255, 255, 255, 18)
            } else {
                pal.card_alt
            };
            let fg = if sel {
                if pal.dark {
                    Color32::from_rgb(36, 16, 62)
                } else {
                    Color32::WHITE
                }
            } else {
                pal.text
            };
            let rim = if sel {
                Stroke::NONE
            } else {
                Stroke::new(1.0_f32, pal.border.gamma_multiply(0.42))
            };
            let btn = egui::Button::new(RichText::new(*title).size(11.5).strong().color(fg))
                .fill(fill)
                .stroke(rim)
                .corner_radius(CornerRadius::same(3))
                .min_size(Vec2::new(82.0, 26.0));
            if ui.add(btn).clicked() {
                *active = idx;
            }
        }
    });
}

/// Draws an uppercase console section heading inside a settings column.
pub fn console_section_label(ui: &mut Ui, pal: &Palette, title: &str) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(title.to_ascii_uppercase())
            .size(12.0)
            .strong()
            .color(if pal.dark { pal.peach } else { pal.magenta }),
    );
    ui.add_space(4.0);
}

/// Paints a full-width console row frame with luminous active bar and returns label/text colors.
fn paint_console_row_bg(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    selected: bool,
    hovered: bool,
) -> (Color32, Color32) {
    if selected || hovered {
        let mut mesh = egui::Mesh::default();
        let (left_c, right_c) = if pal.dark {
            if selected {
                (Color32::from_rgb(248, 244, 252), Color32::from_rgb(186, 162, 206))
            } else {
                (
                    Color32::from_rgba_unmultiplied(245, 232, 255, 34),
                    Color32::from_rgba_unmultiplied(186, 152, 214, 16),
                )
            }
        } else if selected {
            (Color32::from_rgb(255, 224, 236), Color32::from_rgb(248, 174, 204))
        } else {
            (
                Color32::from_rgba_unmultiplied(255, 198, 222, 95),
                Color32::from_rgba_unmultiplied(255, 218, 230, 55),
            )
        };
        mesh.colored_vertex(rect.left_top(), left_c);
        mesh.colored_vertex(rect.right_top(), right_c);
        mesh.colored_vertex(rect.right_bottom(), right_c);
        mesh.colored_vertex(rect.left_bottom(), left_c);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(Shape::mesh(mesh));
        if selected {
            let text_col = if pal.dark { Color32::from_rgb(34, 16, 56) } else { pal.text };
            return (text_col, text_col);
        }
    }
    let line_col = if pal.dark {
        Color32::from_rgba_unmultiplied(255, 255, 255, 26)
    } else {
        pal.border.gamma_multiply(0.35)
    };
    ui.painter().line_segment(
        [Pos2::new(rect.left(), rect.bottom()), Pos2::new(rect.right(), rect.bottom())],
        Stroke::new(1.0_f32, line_col),
    );
    (pal.text, pal.text_muted)
}

/// Renders a `< Value  N / M >` stepper setting row; returns `-1`, `0`, or `+1`.
pub fn console_stepper_row(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    label: &str,
    value_label: &str,
    idx: usize,
    total: usize,
) -> (i32, bool) {
    let w = ui.available_width();
    let (rect, row_resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let (lbl_col, val_col) = paint_console_row_bg(ui, pal, rect, selected, row_resp.hovered());
    let draw_lbl = if locked { lbl_col.gamma_multiply(0.55) } else { lbl_col };
    let draw_val = if locked { val_col.gamma_multiply(0.55) } else { val_col };

    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        draw_lbl,
    );

    let r_arrow = Rect::from_center_size(Pos2::new(rect.right() - 16.0, rect.center().y), Vec2::splat(20.0));
    let l_arrow = Rect::from_center_size(Pos2::new(r_arrow.left() - 18.0, rect.center().y), Vec2::splat(20.0));
    let l_resp = ui.interact(l_arrow, ui.id().with((label, "l")), Sense::click());
    let r_resp = ui.interact(r_arrow, ui.id().with((label, "r")), Sense::click());

    let mut delta = 0i32;
    if !locked && l_resp.clicked() {
        delta = -1;
    } else if !locked && (r_resp.clicked() || (row_resp.clicked() && !selected)) {
        if row_resp.clicked() && selected {
            delta = 1;
        } else if r_resp.clicked() {
            delta = 1;
        }
    } else if !locked && r_resp.clicked() {
        delta = 1;
    }

    ui.painter().text(
        l_arrow.center(),
        egui::Align2::CENTER_CENTER,
        "<",
        FontId::proportional(13.0),
        if l_resp.hovered() && !locked { pal.pink } else { draw_lbl },
    );
    ui.painter().text(
        r_arrow.center(),
        egui::Align2::CENTER_CENTER,
        ">",
        FontId::proportional(13.0),
        if r_resp.hovered() && !locked { pal.pink } else { draw_lbl },
    );

    let count_str = format!("{} / {}", idx + 1, total.max(1));
    let count_pos = Pos2::new(l_arrow.left() - 10.0, rect.center().y);
    ui.painter().text(
        count_pos,
        egui::Align2::RIGHT_CENTER,
        &count_str,
        FontId::proportional(12.0),
        draw_val,
    );
    ui.painter().text(
        Pos2::new(count_pos.x - 42.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        value_label,
        FontId::proportional(13.0),
        draw_lbl,
    );

    let focus = row_resp.hovered() || row_resp.clicked() || l_resp.hovered() || r_resp.hovered();
    (delta, focus)
}

/// Renders an `Off / On` pink pill toggle setting row; returns `(changed, focused)`.
pub fn console_toggle_row(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    label: &str,
    value: &mut bool,
) -> (bool, bool) {
    let w = ui.available_width();
    let (rect, row_resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let (lbl_col, val_col) = paint_console_row_bg(ui, pal, rect, selected, row_resp.hovered());
    let draw_lbl = if locked { lbl_col.gamma_multiply(0.55) } else { lbl_col };

    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        draw_lbl,
    );

    let pill_rect = Rect::from_center_size(Pos2::new(rect.right() - 28.0, rect.center().y), Vec2::new(38.0, 19.0));
    let pill_resp = ui.interact(pill_rect, ui.id().with((label, "tgl")), Sense::click());

    let mut changed = false;
    if !locked && (pill_resp.clicked() || (row_resp.clicked() && selected)) {
        *value = !*value;
        changed = true;
    }

    let state_txt = if *value { "On" } else { "Off" };
    ui.painter().text(
        Pos2::new(pill_rect.left() - 10.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        state_txt,
        FontId::proportional(12.5),
        if locked { val_col.gamma_multiply(0.55) } else { draw_lbl },
    );

    let track_col = if *value {
        pal.toggle_pink
    } else if pal.dark {
        Color32::from_rgba_unmultiplied(156, 138, 174, 150)
    } else {
        Color32::from_rgb(198, 178, 188)
    };
    ui.painter().rect_filled(pill_rect, CornerRadius::same(10), track_col);
    ui.painter().rect_stroke(
        pill_rect,
        CornerRadius::same(10),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 95)),
        egui::StrokeKind::Inside,
    );
    let knob_x = if *value { pill_rect.right() - 9.5 } else { pill_rect.left() + 9.5 };
    ui.painter().circle_filled(Pos2::new(knob_x, pill_rect.center().y), 6.2, Color32::WHITE);

    let focus = row_resp.hovered() || row_resp.clicked() || pill_resp.hovered();
    (changed, focus)
}

/// Renders a flat pink bar slider row matching the console reference UI.
pub fn console_slider_row(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    display: &str,
) -> (bool, bool) {
    let w = ui.available_width();
    let (rect, row_resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let (lbl_col, val_col) = paint_console_row_bg(ui, pal, rect, selected, row_resp.hovered());
    let draw_lbl = if locked { lbl_col.gamma_multiply(0.55) } else { lbl_col };

    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        draw_lbl,
    );

    ui.painter().text(
        Pos2::new(rect.right() - 10.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        display,
        FontId::proportional(12.5),
        if locked { val_col.gamma_multiply(0.55) } else { draw_lbl },
    );

    let bar_w = 134.0;
    let bar_rect = Rect::from_center_size(Pos2::new(rect.right() - 78.0 - bar_w * 0.5, rect.center().y), Vec2::new(bar_w, 10.0));
    let bar_resp = ui.interact(bar_rect.expand(4.0), ui.id().with((label, "sld")), Sense::click_and_drag());

    let min_v = *range.start();
    let max_v = *range.end();
    let span = (max_v - min_v).max(0.0001);
    let mut changed = false;
    if !locked
        && (bar_resp.dragged() || bar_resp.clicked())
        && let Some(ptr) = bar_resp.interact_pointer_pos()
    {
        let t = ((ptr.x - bar_rect.left()) / bar_rect.width()).clamp(0.0, 1.0);
        *value = min_v + t * span;
        changed = true;
    }

    let frac = ((*value - min_v) / span).clamp(0.0, 1.0);
    let track_bg = if pal.dark {
        Color32::from_rgba_unmultiplied(120, 102, 138, 125)
    } else {
        Color32::from_rgb(225, 200, 210)
    };
    ui.painter().rect_filled(bar_rect, CornerRadius::same(1), track_bg);
    let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(bar_rect.width() * frac, bar_rect.height()));
    if fill_rect.width() > 1.0 {
        ui.painter().rect_filled(fill_rect, CornerRadius::same(1), pal.toggle_pink);
    }
    ui.painter().rect_stroke(
        bar_rect,
        CornerRadius::same(1),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(40, 16, 62, 180)),
        egui::StrokeKind::Inside,
    );
    let thumb_x = bar_rect.left() + bar_rect.width() * frac;
    let thumb_r = Rect::from_center_size(Pos2::new(thumb_x, bar_rect.center().y), Vec2::new(4.0, 14.0));
    ui.painter().rect_filled(thumb_r, CornerRadius::same(1), pal.toggle_pink);
    ui.painter().rect_stroke(
        thumb_r,
        CornerRadius::same(1),
        Stroke::new(1.0_f32, Color32::from_rgb(40, 16, 62)),
        egui::StrokeKind::Inside,
    );

    let focus = row_resp.hovered() || row_resp.clicked() || bar_resp.hovered() || bar_resp.dragged();
    (changed, focus)
}

/// Renders the sticky right-hand contextual preview and dynamic value-specific description panel.
pub fn console_detail_pane(
    ui: &mut Ui,
    pal: &Palette,
    doc: &SettingDoc,
    cfg: &LauncherConfig,
    _hw: &HardwareInfo,
) {
    let pane_w = ui.available_width().max(180.0);
    Frame::new()
        .fill(pal.card.gamma_multiply(if pal.dark { 0.72 } else { 0.92 }))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            let inner_w = (pane_w - 28.0).max(140.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.add(
                egui::Label::new(
                    RichText::new(doc.title.to_ascii_uppercase())
                        .size(14.5)
                        .strong()
                        .color(pal.text),
                )
                .wrap(),
            );
            ui.add_space(8.0);

            if doc.preview_kind != "none" {
                let prev_w = inner_w;
                let (prev_r, _) = ui.allocate_exact_size(Vec2::new(prev_w, 118.0), Sense::hover());
                let box_bg = if pal.dark {
                    Color32::from_rgba_unmultiplied(20, 10, 38, 200)
                } else {
                    Color32::from_rgb(245, 224, 220)
                };
                ui.painter().rect(
                    prev_r,
                    CornerRadius::same(4),
                    box_bg,
                    Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)),
                    egui::StrokeKind::Inside,
                );
                paint_setting_preview(ui.painter(), pal, prev_r, doc, cfg);
                ui.add_space(10.0);
            }
            ui.add(egui::Label::new(RichText::new(&doc.summary).size(12.0).color(pal.text_muted)).wrap());
            ui.add_space(8.0);

            let detail_col = if pal.dark { Color32::WHITE } else { pal.text };
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{}: {}", doc.value_name, doc.value_detail))
                        .size(12.0)
                        .strong()
                        .color(detail_col),
                )
                .wrap(),
            );

            if let Some(ref warn) = doc.warning {
                ui.add_space(8.0);
                let yellow = Color32::from_rgb(255, 212, 72);
                Frame::new()
                    .fill(yellow.gamma_multiply(0.14))
                    .stroke(Stroke::new(1.0_f32, yellow.gamma_multiply(0.65)))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(warn).size(11.5).strong().color(yellow)).wrap());
                    });
            }
        });
}

/// Paints a minimal schematic illustration inside the right contextual preview card.
fn paint_setting_preview(
    painter: &egui::Painter,
    pal: &Palette,
    r: Rect,
    doc: &SettingDoc,
    cfg: &LauncherConfig,
) {
    let accent = pal.pink;
    let line_c = pal.text_muted.gamma_multiply(0.55);
    let inner = r.shrink(14.0);
    match doc.preview_kind {
        "display" => {
            let mon = Rect::from_center_size(inner.center(), Vec2::new(inner.width() * 0.72, inner.height() * 0.82));
            painter.rect_stroke(mon, CornerRadius::same(3), Stroke::new(1.4_f32, line_c), egui::StrokeKind::Middle);
            let corner_highlight = Rect::from_min_size(mon.min + Vec2::splat(6.0), Vec2::new(42.0, 20.0));
            painter.rect_filled(corner_highlight, CornerRadius::same(2), accent.gamma_multiply(0.75));
            painter.text(
                mon.center(),
                egui::Align2::CENTER_CENTER,
                cfg.resolution.env_str(),
                FontId::proportional(15.0),
                pal.cyan,
            );
        }
        "fg" => {
            for k in 0..3 {
                let x = inner.left() + 18.0 + (k as f32) * ((inner.width() - 64.0) * 0.5);
                let card_r = Rect::from_min_size(Pos2::new(x, inner.top() + 12.0), Vec2::new(36.0, 62.0));
                let is_gen = k == 1;
                painter.rect_filled(
                    card_r,
                    CornerRadius::same(4),
                    if is_gen { accent.gamma_multiply(0.45) } else { line_c.gamma_multiply(0.25) },
                );
                painter.rect_stroke(
                    card_r,
                    CornerRadius::same(4),
                    Stroke::new(1.2_f32, if is_gen { pal.cyan } else { line_c }),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    card_r.center(),
                    egui::Align2::CENTER_CENTER,
                    if is_gen { format!("{}x", cfg.frame_gen_multiplier) } else { "R".into() },
                    FontId::proportional(13.0),
                    Color32::WHITE,
                );
            }
        }
        "lighting" => {
            let sun = Pos2::new(inner.left() + 34.0, inner.top() + 26.0);
            painter.circle_filled(sun, 11.0, pal.peach);
            let blk = Rect::from_center_size(Pos2::new(inner.center().x, inner.center().y + 12.0), Vec2::new(40.0, 44.0));
            painter.rect_filled(blk, CornerRadius::same(3), accent.gamma_multiply(0.45));
            let shadow = Rect::from_min_size(Pos2::new(blk.right(), blk.bottom() - 10.0), Vec2::new(56.0, 10.0));
            painter.rect_filled(shadow, CornerRadius::same(2), Color32::from_rgba_unmultiplied(10, 4, 22, 160));
        }
        "preset" => {
            let (sku, scale_frac, rt_txt) = match cfg.preset {
                HardwarePreset::XboxSeriesX => ("XSX PROFILE", 1.0_f32, if cfg.ray_tracing { "RT ON" } else { "HIGH" }),
                HardwarePreset::XboxSeriesS => ("XSS PROFILE", 0.68_f32, "MED"),
                HardwarePreset::LowMaxFps => ("LOW FPS BOOST", 0.42_f32, "FAST"),
                HardwarePreset::Custom => (
                    if cfg.custom_console_series_x { "CUSTOM · XSX" } else { "CUSTOM · XSS" },
                    cfg.lod_scale.clamp(0.35, 1.0),
                    if cfg.ray_tracing { "RT ON" } else { "TUNED" },
                ),
            };
            let badge_r = Rect::from_min_size(Pos2::new(inner.left() + 8.0, inner.top() + 8.0), Vec2::new(112.0, 22.0));
            painter.rect_filled(badge_r, CornerRadius::same(4), accent.gamma_multiply(0.35));
            painter.rect_stroke(badge_r, CornerRadius::same(4), Stroke::new(1.0_f32, pal.cyan), egui::StrokeKind::Inside);
            painter.text(badge_r.center(), egui::Align2::CENTER_CENTER, sku, FontId::proportional(10.5), pal.text);
            painter.text(Pos2::new(inner.right() - 8.0, badge_r.center().y), egui::Align2::RIGHT_CENTER, rt_txt, FontId::proportional(10.5), pal.cyan);

            let track_y = inner.center().y + 10.0;
            let track_r = Rect::from_min_max(Pos2::new(inner.left() + 8.0, track_y), Pos2::new(inner.right() - 8.0, track_y + 10.0));
            painter.rect_filled(track_r, CornerRadius::same(4), Color32::from_rgba_unmultiplied(255, 255, 255, 22));
            let fill_r = Rect::from_min_max(track_r.min, Pos2::new(track_r.left() + track_r.width() * scale_frac, track_r.bottom()));
            painter.rect_filled(fill_r, CornerRadius::same(4), accent);
            painter.text(
                Pos2::new(inner.left() + 8.0, inner.bottom() - 10.0),
                egui::Align2::LEFT_CENTER,
                &format!("{}  |  LOD {:.0}%  |  Shadow Q{}", cfg.resolution.label(), cfg.lod_scale * 100.0, cfg.shadow_quality),
                FontId::proportional(10.0),
                pal.text_muted,
            );
        }
        _ => {
            let cpu_load = ((cfg.population_density + cfg.vehicle_density) * 0.5)
                * if cfg.cpu_draw_boost { 0.72 } else { 1.0 };
            let gpu_load = match cfg.texture_max_dim {
                0 => 0.92,
                4096 => 0.78,
                2048 => 0.58,
                _ => 0.36,
            };
            let io_load = if cfg.dstorage_hdd_io { 0.48 } else { 0.85 };
            for (idx, (lbl, val, col)) in [
                ("CPU LOAD", cpu_load.clamp(0.15, 1.0), pal.pink),
                ("GPU / VRAM", gpu_load, pal.cyan),
                ("I/O STREAM", io_load, pal.peach),
            ]
            .iter()
            .enumerate()
            {
                let y = inner.top() + 14.0 + idx as f32 * 26.0;
                painter.text(Pos2::new(inner.left() + 6.0, y), egui::Align2::LEFT_CENTER, lbl, FontId::proportional(9.5), pal.text_muted);
                let tr = Rect::from_min_max(Pos2::new(inner.left() + 84.0, y - 4.0), Pos2::new(inner.right() - 8.0, y + 4.0));
                painter.rect_filled(tr, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 20));
                let fr = Rect::from_min_max(tr.min, Pos2::new(tr.left() + tr.width() * *val, tr.bottom()));
                painter.rect_filled(fr, CornerRadius::same(3), *col);
            }
        }
    }
}
