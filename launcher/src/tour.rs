use std::fmt::Display;

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Shape, Stroke,
    Vec2,
};

use crate::i18n::{plain, rtl_active, shape, t, wrapped};

// --- Spotlight Anchor Tracking ---
/// Stores screen rectangles of real interactive controls targeted by the walkthrough tour.
#[derive(Default, Clone)]
pub struct TourAnchors {
    pub game_folder_btn: Option<Rect>,
    pub graphics_auto_opt: Option<Rect>,
    pub perf_compile_btn: Option<Rect>,
    pub home_play_btn: Option<Rect>,
}

/// Action returned by the interactive walkthrough overlay each frame.
pub enum TourAction {
    None,
    SyncTab(usize),
    Close { persist_dont_show: bool },
}

// --- Tour Step Descriptor ---
/// Locale keys of one step; `args` are the keys of the button labels named in its body.
struct TourStepSpec {
    tab_idx: usize,
    title: &'static str,
    body: &'static str,
    args: &'static [&'static str],
}

const TOUR_STEPS: [TourStepSpec; 4] = [
    TourStepSpec { tab_idx: 3, title: "tour.folder.title", body: "tour.folder.body", args: &["game.pick_folder"] },
    TourStepSpec { tab_idx: 1, title: "tour.optimize.title", body: "tour.optimize.body", args: &["btn.auto_optimize"] },
    TourStepSpec {
        tab_idx: 2,
        title: "tour.compile.title",
        body: "tour.compile.body",
        args: &["perf.compile_only", "perf.compile_all"],
    },
    TourStepSpec { tab_idx: 0, title: "tour.play.title", body: "tour.play.body", args: &["btn.play"] },
];

// --- Interactive Spotlight Overlay ---
/// Renders the dim spotlight mask around the active control and an anchored purple speech bubble.
pub fn draw_interactive_tour(
    ctx: &egui::Context,
    anchors: &TourAnchors,
    current_tab_idx: usize,
    step: &mut usize,
    dont_show: &mut bool,
) -> TourAction {
    let idx = (*step).min(TOUR_STEPS.len() - 1);
    let spec = &TOUR_STEPS[idx];
    if current_tab_idx != spec.tab_idx {
        return TourAction::SyncTab(spec.tab_idx);
    }

    let sr = ctx.screen_rect();
    let target = match idx {
        0 => anchors.game_folder_btn,
        1 => anchors.graphics_auto_opt,
        2 => anchors.perf_compile_btn,
        _ => anchors.home_play_btn,
    }
    .unwrap_or_else(|| Rect::from_center_size(sr.center(), Vec2::new(180.0, 40.0)))
    .expand(6.0)
    .intersect(sr);

    egui::Area::new(egui::Id::new("tour_spotlight_mask"))
        .order(egui::Order::Foreground)
        .fixed_pos(sr.min)
        .interactable(false)
        .show(ctx, |ui| {
            let scrim = Color32::from_rgba_unmultiplied(10, 4, 20, 178);
            let p = ui.painter();
            if target.top() > sr.top() {
                p.rect_filled(Rect::from_min_max(sr.min, Pos2::new(sr.right(), target.top())), 0.0, scrim);
            }
            if target.bottom() < sr.bottom() {
                p.rect_filled(Rect::from_min_max(Pos2::new(sr.left(), target.bottom()), sr.max), 0.0, scrim);
            }
            if target.left() > sr.left() {
                p.rect_filled(Rect::from_min_max(Pos2::new(sr.left(), target.top()), Pos2::new(target.left(), target.bottom())), 0.0, scrim);
            }
            if target.right() < sr.right() {
                p.rect_filled(Rect::from_min_max(Pos2::new(target.right(), target.top()), Pos2::new(sr.right(), target.bottom())), 0.0, scrim);
            }
            p.rect_stroke(target, CornerRadius::same(8), Stroke::new(2.2_f32, Color32::from_rgb(186, 112, 255)), egui::StrokeKind::Outside);
            p.rect_stroke(target.expand(3.0), CornerRadius::same(10), Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(255, 92, 168, 170)), egui::StrokeKind::Outside);
        });

    let mut action = TourAction::None;
    let tip_w = 340.0_f32;
    let tip_h = 166.0_f32;

    let (tip_pos, arrow_pts) = compute_bubble_placement(sr, target, tip_w, tip_h);
    let bubble_col = Color32::from_rgb(138, 63, 252);

    egui::Area::new(egui::Id::new("tour_bubble_tail"))
        .order(egui::Order::Tooltip)
        .fixed_pos(sr.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.painter().add(Shape::convex_polygon(arrow_pts, bubble_col, Stroke::NONE));
        });

    let rtl = rtl_active();
    let step_txt = plain("tour.step", &[&(idx + 1), &TOUR_STEPS.len()]);
    let title = shape(&format!("{step_txt} · {}", plain(spec.title, &[])));
    let labels: Vec<String> = spec.args.iter().map(|k| plain(k, &[])).collect();
    let label_args: Vec<&dyn Display> = labels.iter().map(|l| l as &dyn Display).collect();
    let body_text = plain(spec.body, &label_args);
    // RTL rows mirror: close button and actions on the left, text on the right.
    let side = if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };

    egui::Area::new(egui::Id::new("tour_bubble_card"))
        .order(egui::Order::Tooltip)
        .fixed_pos(tip_pos)
        .show(ctx, |ui| {
            Frame::new()
                .fill(bubble_col)
                .stroke(Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 95)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(16))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 22,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(8, 2, 18, 145),
                })
                .show(ui, |ui| {
                    let inner_w = tip_w - 32.0;
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    let title_lbl = RichText::new(&title).size(12.5).strong().color(Color32::from_rgb(245, 224, 255));
                    ui.horizontal(|ui| {
                        if !rtl {
                            ui.label(title_lbl.clone());
                        }
                        ui.with_layout(side, |ui| {
                            let x_btn = egui::Button::new(RichText::new("X").size(11.0).strong().color(Color32::WHITE))
                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 36))
                                .corner_radius(CornerRadius::same(4))
                                .min_size(Vec2::splat(20.0));
                            if ui.add(x_btn).on_hover_text(t("tour.close")).clicked() {
                                action = TourAction::Close { persist_dont_show: *dont_show };
                            }
                            if rtl {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(title_lbl.clone()));
                            }
                        });
                    });
                    ui.add_space(6.0);
                    let body_font = FontId::proportional(13.0);
                    let body = wrapped(&body_text, inner_w, |s| {
                        ui.fonts(|f| f.layout_no_wrap(s.to_owned(), body_font.clone(), Color32::WHITE).size().x)
                    });
                    ui.with_layout(Layout::top_down(if rtl { Align::Max } else { Align::Min }), |ui| {
                        for line in body.split('\n') {
                            ui.label(RichText::new(line).font(body_font.clone()).color(Color32::WHITE));
                        }
                    });
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        let dont_lbl = RichText::new(t("tour.dont_show")).size(11.5).color(Color32::from_rgb(242, 232, 255));
                        if !rtl {
                            ui.checkbox(dont_show, dont_lbl.clone());
                        }
                        ui.with_layout(side, |ui| {
                            let next_lbl = t(if idx + 1 < TOUR_STEPS.len() { "tour.next" } else { "tour.finish" });
                            let next_btn = egui::Button::new(
                                RichText::new(next_lbl).size(11.5).strong().color(Color32::from_rgb(56, 18, 108)),
                            )
                            .fill(Color32::WHITE)
                            .corner_radius(CornerRadius::same(5))
                            .min_size(Vec2::new(66.0, 26.0));
                            if ui.add(next_btn).clicked() {
                                if idx + 1 < TOUR_STEPS.len() {
                                    *step = idx + 1;
                                } else {
                                    action = TourAction::Close { persist_dont_show: *dont_show };
                                }
                            }
                            if idx > 0 {
                                let back_btn = egui::Button::new(
                                    RichText::new(t("tour.back")).size(11.5).strong().color(Color32::WHITE),
                                )
                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 38))
                                .corner_radius(CornerRadius::same(5))
                                .min_size(Vec2::new(58.0, 26.0));
                                if ui.add(back_btn).clicked() {
                                    *step = idx - 1;
                                }
                            }
                            if rtl {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.checkbox(dont_show, dont_lbl.clone());
                                });
                            }
                        });
                    });
                });
        });

    action
}

/// Computes bubble top-left coordinate and pointer triangle vertices aimed at target center.
fn compute_bubble_placement(sr: Rect, target: Rect, tip_w: f32, tip_h: f32) -> (Pos2, Vec<Pos2>) {
    let gap = 16.0;
    if target.left() - tip_w - gap >= sr.left() + 12.0 {
        let px = target.left() - gap - tip_w;
        let py = (target.center().y - tip_h * 0.45).clamp(sr.top() + 58.0, sr.bottom() - tip_h - 14.0);
        let ay = target.center().y.clamp(py + 22.0, py + tip_h - 22.0);
        let arrow = vec![
            Pos2::new(px + tip_w - 2.0, ay - 9.0),
            Pos2::new(px + tip_w + 11.0, ay),
            Pos2::new(px + tip_w - 2.0, ay + 9.0),
        ];
        (Pos2::new(px, py), arrow)
    } else if target.bottom() + gap + tip_h <= sr.bottom() - 12.0 {
        let px = (target.center().x - tip_w * 0.5).clamp(sr.left() + 16.0, sr.right() - tip_w - 16.0);
        let py = target.bottom() + gap;
        let ax = target.center().x.clamp(px + 24.0, px + tip_w - 24.0);
        let arrow = vec![
            Pos2::new(ax - 9.0, py + 2.0),
            Pos2::new(ax, py - 11.0),
            Pos2::new(ax + 9.0, py + 2.0),
        ];
        (Pos2::new(px, py), arrow)
    } else {
        let px = (target.center().x - tip_w * 0.5).clamp(sr.left() + 16.0, sr.right() - tip_w - 16.0);
        let py = (target.top() - gap - tip_h).max(sr.top() + 58.0);
        let ax = target.center().x.clamp(px + 24.0, px + tip_w - 24.0);
        let arrow = vec![
            Pos2::new(ax - 9.0, py + tip_h - 2.0),
            Pos2::new(ax, py + tip_h + 11.0),
            Pos2::new(ax + 9.0, py + tip_h - 2.0),
        ];
        (Pos2::new(px, py), arrow)
    }
}
