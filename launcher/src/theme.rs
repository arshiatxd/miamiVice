use std::ops::RangeInclusive;

use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui,
    Vec2,
};

use crate::config::{
    FrameGenChoice, HardwarePreset, LauncherConfig, UpscaleQuality, UpscalerChoice,
};
use crate::descriptions::SettingDoc;
use crate::gpu::{GpuTier, HardwareInfo};
use crate::icons::{paint_cancel_circle_icon, paint_pause_circle_icon, paint_revert_icon};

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
    style.visuals.widgets.noninteractive.weak_bg_fill = pal.card;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border.gamma_multiply(0.5));
    style.visuals.widgets.noninteractive.corner_radius = round;

    style.visuals.widgets.inactive.bg_fill = pal.card_alt;
    style.visuals.widgets.inactive.weak_bg_fill = pal.card_alt;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border.gamma_multiply(0.75));
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.inactive.corner_radius = round;

    let hov_fill = if pal.dark {
        pal.pink_deep.gamma_multiply(0.58)
    } else {
        pal.pink.gamma_multiply(0.20)
    };
    style.visuals.widgets.hovered.bg_fill = hov_fill;
    style.visuals.widgets.hovered.weak_bg_fill = hov_fill;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, pal.pink);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, if pal.dark { Color32::WHITE } else { pal.text });
    style.visuals.widgets.hovered.corner_radius = round;

    style.visuals.widgets.active.bg_fill = pal.magenta;
    style.visuals.widgets.active.weak_bg_fill = pal.magenta;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, pal.peach);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.active.corner_radius = round;

    style.visuals.widgets.open.bg_fill = if pal.dark { pal.magenta } else { pal.pink_deep };
    style.visuals.widgets.open.weak_bg_fill = style.visuals.widgets.open.bg_fill;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.5_f32, pal.cyan);
    style.visuals.widgets.open.fg_stroke = Stroke::new(1.2_f32, Color32::WHITE);
    style.visuals.widgets.open.corner_radius = round;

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

/// Renders subtabs on the left and right-aligned action buttons, wrapping actions to a clean second row when space is tight so they never overlap tabs.
pub fn console_subtabs_with_actions(
    ui: &mut Ui,
    pal: &Palette,
    tabs: &[&str],
    active: &mut usize,
    actions_est_w: f32,
    add_actions: impl FnOnce(&mut Ui),
) {
    let tab_font = FontId::proportional(11.5);
    let tabs_w: f32 = tabs
        .iter()
        .map(|t| {
            let tw = ui.fonts(|f| f.layout_no_wrap((*t).to_owned(), tab_font.clone(), pal.text).size().x);
            (tw + 24.0).max(82.0)
        })
        .sum::<f32>()
        + (tabs.len().saturating_sub(1) as f32) * 6.0;

    if ui.available_width() >= tabs_w + actions_est_w + 18.0 {
        ui.horizontal(|ui| {
            console_subtabs(ui, pal, tabs, active);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                add_actions(ui);
            });
        });
    } else {
        console_subtabs(ui, pal, tabs, active);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                add_actions(ui);
            });
        });
    }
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

    // Only the arrows step the value; a click elsewhere on the row only focuses it.
    let mut delta = 0i32;
    if !locked {
        if l_resp.clicked() {
            delta = -1;
        } else if r_resp.clicked() {
            delta = 1;
        }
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

/// Renders a dropdown header row (label, a note and an open/closed arrow);
/// a click opens or closes it. Returns `(toggled, focused)`.
pub fn console_dropdown_row(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    label: &str,
    note: &str,
    open: &mut bool,
) -> (bool, bool) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let (lbl_col, val_col) = paint_console_row_bg(ui, pal, rect, selected, resp.hovered());
    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        lbl_col,
    );
    let c = Pos2::new(rect.right() - 16.0, rect.center().y);
    let pts = if *open {
        vec![Pos2::new(c.x - 5.0, c.y - 3.0), Pos2::new(c.x + 5.0, c.y - 3.0), Pos2::new(c.x, c.y + 3.5)]
    } else {
        vec![Pos2::new(c.x - 3.0, c.y - 5.0), Pos2::new(c.x + 3.5, c.y), Pos2::new(c.x - 3.0, c.y + 5.0)]
    };
    let arrow_col = if resp.hovered() && !selected { pal.pink } else { lbl_col };
    ui.painter().add(Shape::convex_polygon(pts, arrow_col, Stroke::NONE));
    ui.painter().text(
        Pos2::new(rect.right() - 32.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        note,
        FontId::proportional(12.0),
        val_col,
    );
    let toggled = resp.clicked();
    if toggled {
        *open = !*open;
    }
    (toggled, resp.hovered() || toggled)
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
    let (changed, focus, _) = console_toggle_row_ex(ui, pal, selected, locked, label, value, false);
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
    let (changed, focus, _) = console_slider_row_ex(ui, pal, selected, locked, label, value, range, display, false);
    (changed, focus)
}

/// Renders a subtle circular `↺` revert button beside modified settings.
pub fn revert_icon_btn(ui: &mut Ui, pal: &Palette, tooltip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    let bg = if resp.hovered() {
        pal.peach.gamma_multiply(0.24)
    } else {
        pal.peach.gamma_multiply(0.10)
    };
    let fg = if resp.hovered() { Color32::WHITE } else { pal.peach };
    ui.painter().circle_filled(rect.center(), 9.0, bg);
    paint_revert_icon(ui.painter(), rect.center(), 5.0, fg);
    resp.on_hover_text(tooltip).clicked()
}

/// Renders a horizontal segmented pill switch row (2-4 options, per-option text fitting so pills never clip or overlap).
/// Returns `(changed, focused, revert_clicked)`.
pub fn console_segmented_row(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    label: &str,
    options: &[&str],
    active_idx: &mut usize,
    dirty: bool,
) -> (bool, bool, bool) {
    let w = ui.available_width();
    let (rect, row_resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let (lbl_col, val_col) = paint_console_row_bg(ui, pal, rect, selected, row_resp.hovered());
    let draw_lbl = if locked { lbl_col.gamma_multiply(0.55) } else { lbl_col };

    let rev_space = if dirty { 26.0 } else { 0.0 };
    let mut revert_clicked = false;
    if dirty {
        let rev_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(20.0));
        let rev_resp = ui.interact(rev_rect, ui.id().with((label, "seg_rev")), Sense::click());
        let bg = if rev_resp.hovered() { pal.peach.gamma_multiply(0.26) } else { pal.peach.gamma_multiply(0.12) };
        ui.painter().circle_filled(rev_rect.center(), 9.0, bg);
        paint_revert_icon(ui.painter(), rev_rect.center(), 4.8, pal.peach);
        if rev_resp.on_hover_text("Revert to saved value").clicked() {
            revert_clicked = true;
        }
    }

    // Measure label & per-option text so pills never clip or collide even with longer labels ("On + Boost", "On-Screen Button Prompts").
    let lbl_font = FontId::proportional(13.0);
    let raw_lbl_w = if label.is_empty() {
        0.0
    } else {
        ui.fonts(|f| f.layout_no_wrap(label.to_owned(), lbl_font.clone(), draw_lbl).size().x)
    };
    let n = options.len().max(1);
    let gap = 3.0_f32;
    let min_lbl_gap = if label.is_empty() { 0.0 } else { 14.0 };
    let avail_after_lbl = (rect.width() - 20.0 - rev_space - raw_lbl_w - min_lbl_gap).max(120.0);
    let max_ctrl_w = avail_after_lbl.max(rect.width() * 0.56).min((rect.width() - 20.0 - rev_space).max(120.0));

    let candidates: [(f32, f32); 5] = [(11.5, 16.0), (11.0, 14.0), (10.5, 11.0), (9.8, 8.0), (9.2, 6.0)];
    let mut chosen_font = FontId::proportional(9.2);
    let mut widths: Vec<f32> = Vec::with_capacity(n);
    for (fsize, pad_x) in candidates {
        let font = FontId::proportional(fsize);
        let cur_w: Vec<f32> = options
            .iter()
            .map(|opt| {
                let tw = ui.fonts(|f| f.layout_no_wrap((*opt).to_owned(), font.clone(), val_col).size().x);
                (tw + pad_x).max(34.0)
            })
            .collect();
        let total = cur_w.iter().sum::<f32>() + (n.saturating_sub(1) as f32) * gap;
        chosen_font = font;
        widths = cur_w;
        if total <= max_ctrl_w {
            break;
        }
    }
    let total_sum: f32 = widths.iter().sum::<f32>() + (n.saturating_sub(1) as f32) * gap;
    if total_sum > max_ctrl_w && max_ctrl_w > 40.0 {
        let content_sum: f32 = widths.iter().sum::<f32>().max(1.0);
        let target_content = (max_ctrl_w - (n.saturating_sub(1) as f32) * gap).max(40.0);
        let scale = target_content / content_sum;
        for w_item in &mut widths {
            *w_item *= scale;
        }
    }
    let final_w = widths.iter().sum::<f32>() + (n.saturating_sub(1) as f32) * gap;
    let group_right = rect.right() - 10.0 - rev_space;
    let group_rect = Rect::from_min_max(
        Pos2::new(group_right - final_w, rect.center().y - 12.0),
        Pos2::new(group_right, rect.center().y + 12.0),
    );

    if !label.is_empty() {
        let max_lbl_space = (group_rect.left() - (rect.left() + 10.0) - 10.0).max(40.0);
        let actual_lbl_font = if raw_lbl_w > max_lbl_space {
            let shrunk = (13.0 * (max_lbl_space / raw_lbl_w.max(1.0))).clamp(10.5, 13.0);
            FontId::proportional(shrunk)
        } else {
            lbl_font
        };
        ui.painter().text(
            Pos2::new(rect.left() + 10.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            actual_lbl_font,
            draw_lbl,
        );
    }

    ui.painter().rect_filled(
        group_rect.expand2(Vec2::new(3.0, 2.0)),
        CornerRadius::same(7),
        if pal.dark {
            Color32::from_rgba_unmultiplied(18, 8, 34, 175)
        } else {
            Color32::from_rgb(236, 224, 232)
        },
    );

    let mut changed = false;
    let mut any_hovered = false;
    let mut cur_x = group_rect.left();
    for (idx, opt) in options.iter().enumerate() {
        let sw = widths[idx];
        let seg_r = Rect::from_min_max(
            Pos2::new(cur_x, group_rect.top() + 1.0),
            Pos2::new(cur_x + sw, group_rect.bottom() - 1.0),
        );
        cur_x += sw + gap;
        let seg_resp = ui.interact(seg_r, ui.id().with((label, "seg", idx)), Sense::click());
        any_hovered |= seg_resp.hovered();
        let is_on = *active_idx == idx;
        if is_on {
            let fill = if locked {
                pal.border.gamma_multiply(0.55)
            } else if pal.dark {
                pal.magenta
            } else {
                pal.pink_deep
            };
            ui.painter().rect_filled(seg_r, CornerRadius::same(5), fill);
        } else if seg_resp.hovered() && !locked {
            ui.painter().rect_filled(
                seg_r,
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(255, 255, 255, 24),
            );
        }
        let txt_col = if is_on {
            Color32::WHITE
        } else if locked {
            val_col.gamma_multiply(0.55)
        } else {
            val_col
        };
        ui.painter().text(
            seg_r.center(),
            egui::Align2::CENTER_CENTER,
            *opt,
            chosen_font.clone(),
            txt_col,
        );
        if !locked && seg_resp.clicked() && *active_idx != idx {
            *active_idx = idx;
            changed = true;
        }
    }

    let focus = row_resp.hovered() || row_resp.clicked() || any_hovered;
    (changed, focus, revert_clicked)
}

/// Renders a styled ComboBox dropdown setting row (zero `< >` arrows or `N / M`).
/// Always keeps dropdown text bright and readable even when row is highlighted or menu is open.
pub fn console_select_row(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    id_salt: &str,
    label: &str,
    options: &[&str],
    active_idx: &mut usize,
    dirty: bool,
) -> (bool, bool, bool) {
    let w = ui.available_width();
    let (rect, row_resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let (lbl_col, _val_col) = paint_console_row_bg(ui, pal, rect, selected, row_resp.hovered());
    let draw_lbl = if locked { lbl_col.gamma_multiply(0.55) } else { lbl_col };

    ui.painter().text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        draw_lbl,
    );

    let rev_space = if dirty { 26.0 } else { 0.0 };
    let mut revert_clicked = false;
    if dirty {
        let rev_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(20.0));
        let rev_resp = ui.interact(rev_rect, ui.id().with((id_salt, "sel_rev")), Sense::click());
        let bg = if rev_resp.hovered() { pal.peach.gamma_multiply(0.26) } else { pal.peach.gamma_multiply(0.12) };
        ui.painter().circle_filled(rev_rect.center(), 9.0, bg);
        paint_revert_icon(ui.painter(), rev_rect.center(), 4.8, pal.peach);
        if rev_resp.on_hover_text("Revert to saved value").clicked() {
            revert_clicked = true;
        }
    }

    let box_w = 196.0_f32.min((rect.width() * 0.48).max(120.0));
    let combo_rect = Rect::from_min_max(
        Pos2::new(rect.right() - 10.0 - rev_space - box_w, rect.center().y - 12.0),
        Pos2::new(rect.right() - 10.0 - rev_space, rect.center().y + 12.0),
    );
    let current = options.get(*active_idx).copied().unwrap_or("-");
    let mut changed = false;
    let mut focused = row_resp.hovered() || row_resp.clicked();
    let combo_txt = if locked {
        pal.text_muted.gamma_multiply(0.55)
    } else if pal.dark {
        Color32::WHITE
    } else {
        pal.text
    };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(combo_rect));
    child.add_enabled_ui(!locked, |ui| {
        let resp = egui::ComboBox::from_id_salt(("sel", id_salt))
            .width(box_w)
            .selected_text(RichText::new(current).size(12.0).color(combo_txt))
            .show_ui(ui, |ui| {
                for (i, opt) in options.iter().enumerate() {
                    let is_cur = *active_idx == i;
                    let item_col = if is_cur {
                        Color32::WHITE
                    } else if pal.dark {
                        pal.text
                    } else {
                        pal.text
                    };
                    if ui.selectable_label(is_cur, RichText::new(*opt).size(12.0).color(item_col)).clicked() && !is_cur {
                        *active_idx = i;
                        changed = true;
                    }
                }
            })
            .response;
        focused |= resp.hovered() || resp.has_focus();
    });

    (changed, focused, revert_clicked)
}

/// Toggle row supporting dirty indicator + inline revert button; returns `(changed, focused, revert_clicked)`.
pub fn console_toggle_row_ex(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    label: &str,
    value: &mut bool,
    dirty: bool,
) -> (bool, bool, bool) {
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

    let rev_space = if dirty { 26.0 } else { 0.0 };
    let mut revert_clicked = false;
    if dirty {
        let rev_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(20.0));
        let rev_resp = ui.interact(rev_rect, ui.id().with((label, "tgl_rev")), Sense::click());
        let bg = if rev_resp.hovered() { pal.peach.gamma_multiply(0.26) } else { pal.peach.gamma_multiply(0.12) };
        ui.painter().circle_filled(rev_rect.center(), 9.0, bg);
        paint_revert_icon(ui.painter(), rev_rect.center(), 4.8, pal.peach);
        if rev_resp.on_hover_text("Revert to saved value").clicked() {
            revert_clicked = true;
        }
    }

    let pill_rect = Rect::from_center_size(Pos2::new(rect.right() - 28.0 - rev_space, rect.center().y), Vec2::new(38.0, 19.0));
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
    (changed, focus, revert_clicked)
}

/// Slider row supporting dirty indicator + inline revert button; returns `(changed, focused, revert_clicked)`.
pub fn console_slider_row_ex(
    ui: &mut Ui,
    pal: &Palette,
    selected: bool,
    locked: bool,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    display: &str,
    dirty: bool,
) -> (bool, bool, bool) {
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

    let rev_space = if dirty { 26.0 } else { 0.0 };
    let mut revert_clicked = false;
    if dirty {
        let rev_rect = Rect::from_center_size(Pos2::new(rect.right() - 15.0, rect.center().y), Vec2::splat(20.0));
        let rev_resp = ui.interact(rev_rect, ui.id().with((label, "sld_rev")), Sense::click());
        let bg = if rev_resp.hovered() { pal.peach.gamma_multiply(0.26) } else { pal.peach.gamma_multiply(0.12) };
        ui.painter().circle_filled(rev_rect.center(), 9.0, bg);
        paint_revert_icon(ui.painter(), rev_rect.center(), 4.8, pal.peach);
        if rev_resp.on_hover_text("Revert to saved value").clicked() {
            revert_clicked = true;
        }
    }

    ui.painter().text(
        Pos2::new(rect.right() - 10.0 - rev_space, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        display,
        FontId::proportional(12.5),
        if locked { val_col.gamma_multiply(0.55) } else { draw_lbl },
    );

    let bar_w = 134.0;
    let bar_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 78.0 - rev_space - bar_w * 0.5, rect.center().y),
        Vec2::new(bar_w, 10.0),
    );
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
    (changed, focus, revert_clicked)
}

fn hsv_to_rgb(h_deg: f32, sat: f32, val: f32) -> [u8; 3] {
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let c = val * sat;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = val - c;
    [
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn rgb_to_hs(rgb: [u8; 3]) -> (f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let mut hue = 0.0_f32;
    if d > 1e-5 {
        hue = if (max - r).abs() < 1e-5 {
            ((g - b) / d) + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() < 1e-5 {
            ((b - r) / d) + 2.0
        } else {
            ((r - g) / d) + 4.0
        };
        hue *= 60.0;
    }
    let sat = if max <= 1e-5 { 0.0 } else { d / max };
    (hue, sat)
}

/// Interactive PlayStation LED color wheel, preset swatches, preview box, and brightness/sensitivity slider (modeled on Drift-Lift).
pub fn draw_rgb_wheel(
    ui: &mut Ui,
    pal: &Palette,
    rgb: &mut [u8; 3],
    brightness: &mut u8,
    enabled: bool,
) -> bool {
    let mut changed = false;
    let dim = 148usize;
    let tex_id = ui.make_persistent_id("ps_rgb_wheel_tex");
    let tex: egui::TextureHandle = if let Some(t) = ui.ctx().memory(|m| m.data.get_temp::<egui::TextureHandle>(tex_id)) {
        t
    } else {
        let mut pixels = vec![Color32::TRANSPARENT; dim * dim];
        let center = dim as f32 * 0.5;
        let rad = center - 2.0;
        for y in 0..dim {
            for x in 0..dim {
                let dx = x as f32 + 0.5 - center;
                let dy = y as f32 + 0.5 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist <= rad {
                    let sat = (dist / rad).clamp(0.0, 1.0);
                    let deg = dy.atan2(dx).to_degrees();
                    let c = hsv_to_rgb(deg, sat, 1.0);
                    let alpha = ((rad - dist).clamp(0.0, 1.5) / 1.5 * 255.0).round() as u8;
                    pixels[y * dim + x] = Color32::from_rgba_unmultiplied(
                        c[0],
                        c[1],
                        c[2],
                        if dist <= rad - 1.5 { 255 } else { alpha },
                    );
                }
            }
        }
        let img = egui::ColorImage { size: [dim, dim], pixels };
        let t = ui.ctx().load_texture("mivc_ps_rgb_wheel", img, egui::TextureOptions::LINEAR);
        ui.ctx().memory_mut(|m| m.data.insert_temp(tex_id, t.clone()));
        t
    };

    ui.horizontal(|ui| {
        let (wheel_rect, wheel_resp) = ui.allocate_exact_size(Vec2::splat(dim as f32), Sense::click_and_drag());
        let tint = if enabled { Color32::WHITE } else { Color32::from_rgba_unmultiplied(255, 255, 255, 90) };
        ui.painter().image(
            tex.id(),
            wheel_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            tint,
        );
        let center = wheel_rect.center();
        let max_r = dim as f32 * 0.5 - 6.0;
        ui.painter().circle_stroke(center, max_r + 3.0, Stroke::new(1.2_f32, pal.border.gamma_multiply(0.75)));

        if enabled
            && (wheel_resp.dragged() || wheel_resp.clicked())
            && let Some(ptr) = wheel_resp.interact_pointer_pos()
        {
            let mut dx = ptr.x - center.x;
            let mut dy = ptr.y - center.y;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > max_r && dist > 0.0 {
                dx = (dx / dist) * max_r;
                dy = (dy / dist) * max_r;
            }
            let sat = ((dx * dx + dy * dy).sqrt() / max_r).clamp(0.0, 1.0);
            let deg = dy.atan2(dx).to_degrees();
            *rgb = hsv_to_rgb(deg, sat, 1.0);
            changed = true;
        }

        let (hue, sat) = rgb_to_hs(*rgb);
        let rad = hue.to_radians();
        let thumb_pos = Pos2::new(center.x + rad.cos() * sat * max_r, center.y + rad.sin() * sat * max_r);
        ui.painter().circle_filled(thumb_pos, 6.5, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
        ui.painter().circle_stroke(thumb_pos, 7.0, Stroke::new(2.0_f32, Color32::WHITE));

        ui.add_space(12.0);
        ui.vertical(|ui| {
            let b_factor = *brightness as f32 / 100.0;
            let out_rgb = [
                (rgb[0] as f32 * b_factor).round() as u8,
                (rgb[1] as f32 * b_factor).round() as u8,
                (rgb[2] as f32 * b_factor).round() as u8,
            ];
            let preview_col = Color32::from_rgb(out_rgb[0], out_rgb[1], out_rgb[2]);
            ui.horizontal(|ui| {
                let (sw_r, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                ui.painter().rect_filled(sw_r, CornerRadius::same(5), preview_col);
                ui.painter().rect_stroke(sw_r, CornerRadius::same(5), Stroke::new(1.5_f32, pal.border), egui::StrokeKind::Inside);
                ui.vertical(|ui| {
                    ui.label(RichText::new("LED Output").size(11.0).color(pal.text_muted));
                    ui.label(
                        RichText::new(format!("#{:02X}{:02X}{:02X}", out_rgb[0], out_rgb[1], out_rgb[2]))
                            .size(12.5)
                            .strong()
                            .color(pal.text),
                    );
                });
            });

            ui.add_space(8.0);
            ui.label(RichText::new("PRESET SWATCHES").size(10.0).strong().color(pal.text_muted));
            ui.horizontal_wrapped(|ui| {
                const SWATCHES: [(&str, [u8; 3]); 7] = [
                    ("Red", [0xFF, 0x00, 0x00]),
                    ("Electric Blue", [0x29, 0xB6, 0xF6]),
                    ("Neon Purple", [0xE0, 0x40, 0xFB]),
                    ("Neon Green", [0x00, 0xE6, 0x76]),
                    ("Neon Yellow", [0xFF, 0xD6, 0x00]),
                    ("Bright White", [0xFF, 0xFF, 0xFF]),
                    ("Off", [0x00, 0x00, 0x00]),
                ];
                for (name, c) in SWATCHES {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                    ui.painter().rect_filled(r, CornerRadius::same(4), Color32::from_rgb(c[0], c[1], c[2]));
                    let border_col = if *rgb == c { pal.cyan } else { pal.border };
                    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.2_f32, border_col), egui::StrokeKind::Inside);
                    if resp.on_hover_text(name).clicked() {
                        *rgb = c;
                        if c != [0, 0, 0] && *brightness == 0 {
                            *brightness = 100;
                        }
                        changed = true;
                    }
                }
            });

            ui.add_space(8.0);
            let mut b_f = *brightness as f32;
            let status_txt = match *brightness {
                0 => "0% (OFF)".to_owned(),
                100 => "100% (Brightest)".to_owned(),
                v => format!("{v}%"),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new("Light Sensitivity / Brightness").size(11.5).color(pal.text_muted));
                ui.label(RichText::new(status_txt).size(11.5).strong().color(pal.cyan));
            });
            let slider = egui::Slider::new(&mut b_f, 0.0..=100.0).step_by(1.0).show_value(false);
            if ui.add_sized([220.0, 20.0], slider).changed() {
                *brightness = b_f.round().clamp(0.0, 100.0) as u8;
                changed = true;
            }
        });
    });

    changed
}

/// How far the explanation box moves down so it stays in view: the part of
/// the column scrolled above the visible area, within the column's height.
pub fn sticky_shift(scrolled_above: f32, column_h: f32, pane_h: f32) -> f32 {
    let room = (column_h - pane_h).max(0.0);
    (scrolled_above + 8.0).clamp(0.0, room)
}

/// The explanation box beside a settings column, kept in view while the page
/// scrolls past the column (`column_h` is the column's height).
pub fn sticky_detail_pane(
    ui: &mut Ui,
    pal: &Palette,
    doc: &SettingDoc,
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
    column_h: f32,
    key: &str,
) {
    let id = ui.id().with(key);
    let pane_h: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let shift = sticky_shift(ui.clip_rect().top() - ui.cursor().top(), column_h, pane_h);
    if shift > 0.0 {
        ui.add_space(shift);
    }
    let h = ui.scope(|ui| console_detail_pane(ui, pal, doc, cfg, hw)).response.rect.height();
    if (h - pane_h).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, h));
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod sticky_tests {
    use super::sticky_shift;

    #[test]
    fn the_box_follows_the_scroll_and_stops_at_the_column_end() {
        assert_eq!(sticky_shift(-200.0, 540.0, 300.0), 0.0);
        assert_eq!(sticky_shift(100.0, 540.0, 300.0), 108.0);
        assert_eq!(sticky_shift(500.0, 540.0, 300.0), 240.0);
        assert_eq!(sticky_shift(500.0, 200.0, 300.0), 0.0);
    }

    #[test]
    fn vram_budget_estimator_distinguishes_safe_6gb_auto_from_4x_spill() {
        let hw = crate::gpu::HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 4050 Laptop GPU".into(),
            vram_mb: 5_920,
            gpu_tier: crate::gpu::GpuTier::Entry,
            refresh_hz: 144,
            ..crate::gpu::HardwareInfo::default()
        };
        let mut safe_cfg = crate::config::LauncherConfig::default();
        let _ = safe_cfg.apply_auto_optimize(&hw, true, false);
        let (safe_used, total, _, _, _) = super::estimate_system_budgets(&safe_cfg, &hw);
        assert!(safe_used as f32 / total as f32 <= 0.80, "safe 6GB config should stay <=80%: {safe_used}/{total}");

        let mut spill_cfg = safe_cfg;
        spill_cfg.frame_gen_multiplier = 4;
        spill_cfg.texture_max_dim = 0;
        spill_cfg.upscale_quality = crate::config::UpscaleQuality::DlaaNative;
        spill_cfg.stream_budget_mb = 3000;
        let (spill_used, _, _, _, _) = super::estimate_system_budgets(&spill_cfg, &hw);
        assert!(spill_used as f32 / total as f32 > 0.80, "4x MFG + Native on 6GB must flag >80%: {spill_used}/{total}");
    }
}

/// Renders the right-hand preview and the description of the selected value.
pub fn console_detail_pane(
    ui: &mut Ui,
    pal: &Palette,
    doc: &SettingDoc,
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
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
                paint_setting_preview(ui.painter(), pal, prev_r, doc, cfg, hw);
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
/// Estimates live VRAM (MB), CPU load fraction, GPU load fraction, and VRAM status color from settings + hardware.
pub fn estimate_system_budgets(cfg: &LauncherConfig, hw: &HardwareInfo) -> (u64, u64, f32, f32, Color32) {
    let total_vram = hw.vram_mb.max(2048);
    let scale = match cfg.upscaler {
        UpscalerChoice::Native => 1.0_f32,
        _ => match cfg.upscale_quality {
            UpscaleQuality::Quality => 0.67,
            UpscaleQuality::Balanced => 0.58,
            UpscaleQuality::Performance => 0.50,
            UpscaleQuality::DlaaNative => 1.0,
        },
    };
    let px_ratio = ((cfg.resolution.width as f32 * cfg.resolution.height as f32) / (1920.0 * 1080.0)).clamp(0.25, 4.2);
    let base_mb = if cfg.effective_console_series_x() { 1450.0 } else { 1100.0 };
    let rt_targets = px_ratio * (720.0 * scale + 310.0);
    let fg_mb = if cfg.frame_gen == FrameGenChoice::Off {
        0.0
    } else if cfg.frame_gen_multiplier >= 4 {
        680.0
    } else if cfg.frame_gen_multiplier == 3 {
        520.0
    } else {
        360.0
    };
    let stream_scale = if cfg.stream_budget_mb > 0 {
        (cfg.stream_budget_mb as f32 / 2400.0).clamp(0.55, 1.55)
    } else {
        1.0
    };
    let kept_mb = if cfg.kept_mips_mb > 0 {
        cfg.kept_mips_mb as f32
    } else {
        crate::config::auto_kept_mips_mb(hw.vram_mb) as f32
    };
    let tex_mb = (match cfg.texture_max_dim {
        0 => 2800.0,
        4096 => 2100.0,
        2048 => 1150.0,
        _ => 650.0,
    } * stream_scale
        + kept_mb * 0.65
        - ((cfg.mip_lod_bias + 1.5).max(0.0) * 140.0))
        .max(400.0);
    let shadow_mb = match cfg.shadow_quality.min(3) {
        0 => 180.0,
        1 => 350.0,
        2 => 610.0,
        _ => 940.0,
    };
    let refl_mb = match cfg.reflection_quality.min(3) {
        0 => 90.0,
        1 => 210.0,
        2 => 400.0,
        _ => 670.0,
    };
    let water_mb = if cfg.water_quality > 0 { 185.0 } else { 40.0 };
    let dxr_mb = if cfg.ray_tracing { 1120.0 } else { 0.0 };
    let world_mb = cfg.lod_scale * 220.0
        + cfg.draw_scale * 110.0
        + cfg.population_density * 90.0
        + cfg.crowd_density * 60.0
        + cfg.vehicle_density * 90.0
        + cfg.traffic_density * 65.0
        + cfg.grass_lod * 110.0;

    let used_mb = (base_mb + rt_targets + fg_mb + tex_mb + shadow_mb + refl_mb + water_mb + dxr_mb + world_mb)
        .max(1024.0)
        .round() as u64;
    let vram_ratio = used_mb as f32 / total_vram as f32;
    let vram_col = if vram_ratio < 0.75 {
        Color32::from_rgb(56, 178, 255)
    } else if vram_ratio <= 0.80 {
        Color32::from_rgb(245, 202, 56)
    } else {
        Color32::from_rgb(245, 72, 82)
    };

    let cpu_threads = (hw.effective_frame_threads() as f32).clamp(4.0, 24.0);
    let cpu_headroom = (12.0 / cpu_threads).clamp(0.55, 1.35);
    let cull_relief = ((cfg.small_cull_threshold - 1.0) * 0.055).clamp(-0.04, 0.14);
    let raw_cpu = (0.18
        + cfg.population_density * 0.14
        + cfg.crowd_density * 0.10
        + cfg.vehicle_density * 0.14
        + cfg.traffic_density * 0.10
        + cfg.lod_scale * 0.10
        + cfg.draw_scale * 0.10
        + cfg.grass_lod * 0.08
        + (cfg.shadow_quality as f32) * 0.03
        + if cfg.ray_tracing { 0.12 } else { 0.0 }
        - cull_relief)
        * if cfg.cpu_draw_boost { 0.78 } else { 1.0 }
        * cpu_headroom
        + if vram_ratio > 0.80 { (vram_ratio - 0.80) * 0.35 } else { 0.0 };

    let gpu_power = match hw.gpu_tier {
        GpuTier::Entry => 1.32,
        GpuTier::Mid => 1.0,
        GpuTier::High => 0.72,
    };
    let internal_px = (px_ratio * scale * scale).clamp(0.18, 3.6);
    let raw_gpu = (0.16
        + internal_px * 0.26
        + (cfg.shadow_quality as f32) * 0.055
        + (cfg.reflection_quality as f32) * 0.06
        + if cfg.water_quality > 0 { 0.05 } else { 0.0 }
        + if cfg.ray_tracing { 0.24 } else { 0.0 }
        + if cfg.ambient_specular { 0.03 } else { 0.0 }
        + if cfg.anisotropic >= 8 { 0.02 } else { 0.0 })
        * gpu_power
        + if vram_ratio > 0.75 { (vram_ratio - 0.75) * 0.75 } else { 0.0 };

    (used_mb, total_vram, raw_cpu.clamp(0.08, 1.0), raw_gpu.clamp(0.08, 1.0), vram_col)
}

/// Renders the RDR2/GTA V style Video Memory, CPU Load, and GPU Load budget meter card.
pub fn console_budget_pane(ui: &mut Ui, pal: &Palette, cfg: &LauncherConfig, hw: &HardwareInfo) {
    let (vram_used, vram_total, cpu_load, gpu_load, vram_col) = estimate_system_budgets(cfg, hw);
    let vram_frac = (vram_used as f32 / vram_total.max(1) as f32).clamp(0.02, 1.0);
    let pane_w = ui.available_width().max(180.0);

    Frame::new()
        .fill(pal.card.gamma_multiply(if pal.dark { 0.72 } else { 0.92 }))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            let inner_w = (pane_w - 24.0).max(140.0);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("VIDEO MEMORY")
                        .size(10.5)
                        .strong()
                        .color(pal.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{vram_used} / {vram_total} MB ({:.0}%)", vram_frac * 100.0))
                            .size(10.5)
                            .strong()
                            .color(vram_col),
                    );
                });
            });
            ui.add_space(4.0);
            let (vr, _) = ui.allocate_exact_size(Vec2::new(inner_w, 9.0), Sense::hover());
            let track_bg = if pal.dark {
                Color32::from_rgba_unmultiplied(255, 255, 255, 24)
            } else {
                Color32::from_rgba_unmultiplied(40, 20, 60, 32)
            };
            ui.painter().rect_filled(vr, CornerRadius::same(3), track_bg);
            let vf = Rect::from_min_max(vr.min, Pos2::new(vr.left() + vr.width() * vram_frac, vr.bottom()));
            ui.painter().rect_filled(vf, CornerRadius::same(3), vram_col);
            let warn_x = vr.left() + vr.width() * 0.75;
            let crit_x = vr.left() + vr.width() * 0.80;
            ui.painter().line_segment([Pos2::new(warn_x, vr.top()), Pos2::new(warn_x, vr.bottom())], Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)));
            ui.painter().line_segment([Pos2::new(crit_x, vr.top()), Pos2::new(crit_x, vr.bottom())], Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)));

            ui.add_space(8.0);
            for (lbl, pct, col) in [
                ("CPU LOAD", cpu_load, pal.pink),
                ("GPU LOAD", gpu_load, pal.cyan),
            ] {
                ui.horizontal(|ui| {
                    ui.add_sized([74.0, 16.0], egui::Label::new(RichText::new(lbl).size(10.5).strong().color(pal.text_muted)));
                    let bar_w = (inner_w - 118.0).max(60.0);
                    let (br, _) = ui.allocate_exact_size(Vec2::new(bar_w, 7.0), Sense::hover());
                    ui.painter().rect_filled(br, CornerRadius::same(3), track_bg);
                    let bf = Rect::from_min_max(br.min, Pos2::new(br.left() + br.width() * pct, br.bottom()));
                    ui.painter().rect_filled(bf, CornerRadius::same(3), col);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", pct * 100.0)).size(10.5).strong().color(pal.text));
                    });
                });
                ui.add_space(2.0);
            }
        });
}

fn paint_setting_preview(
    painter: &egui::Painter,
    pal: &Palette,
    r: Rect,
    doc: &SettingDoc,
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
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
        "preset" => {
            let (sku, scale_frac, rt_txt) = match cfg.preset {
                HardwarePreset::XboxSeriesX => ("XSX PROFILE", 1.0_f32, if cfg.ray_tracing { "RT ON" } else { "HIGH" }),
                HardwarePreset::XboxSeriesS => ("XSS PROFILE", 0.68_f32, "MED"),
                HardwarePreset::LowMaxFps => ("LOW FPS BOOST", 0.42_f32, "FAST"),
                HardwarePreset::Medium => ("PC MEDIUM", 0.62_f32, "MED"),
                HardwarePreset::High => ("PC HIGH", 0.85_f32, "HIGH"),
                HardwarePreset::Ultra => ("PC ULTRA", 1.0_f32, if cfg.ray_tracing { "RT ON" } else { "ULTRA" }),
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
            let (vram_used, vram_total, cpu_load, gpu_load, vram_col) = estimate_system_budgets(cfg, hw);
            let vram_frac = (vram_used as f32 / vram_total.max(1) as f32).clamp(0.04, 1.0);
            for (idx, (lbl, val, col, tag)) in [
                ("CPU LOAD", cpu_load, pal.pink, format!("{:.0}%", cpu_load * 100.0)),
                ("GPU LOAD", gpu_load, pal.cyan, format!("{:.0}%", gpu_load * 100.0)),
                ("VRAM", vram_frac, vram_col, format!("{:.1}G/{:.0}G", vram_used as f32 / 1024.0, vram_total as f32 / 1024.0)),
            ]
            .iter()
            .enumerate()
            {
                let y = inner.top() + 14.0 + idx as f32 * 26.0;
                painter.text(Pos2::new(inner.left() + 4.0, y), egui::Align2::LEFT_CENTER, lbl, FontId::proportional(9.5), pal.text_muted);
                let tr = Rect::from_min_max(Pos2::new(inner.left() + 72.0, y - 4.0), Pos2::new(inner.right() - 62.0, y + 4.0));
                painter.rect_filled(tr, CornerRadius::same(3), Color32::from_rgba_unmultiplied(255, 255, 255, 20));
                let fr = Rect::from_min_max(tr.min, Pos2::new(tr.left() + tr.width() * *val, tr.bottom()));
                painter.rect_filled(fr, CornerRadius::same(3), *col);
                painter.text(Pos2::new(inner.right() - 4.0, y), egui::Align2::RIGHT_CENTER, tag, FontId::proportional(9.5), *col);
            }
        }
    }
}
