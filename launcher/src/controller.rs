use std::collections::BTreeMap;
use std::ffi::c_void;

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, Ui, Vec2,
};

use crate::config::{BindContext, KeybindConfig, LauncherConfig};
use crate::theme::{Palette, console_section_label, console_stepper_row, soft_btn};

// --- Connected Device Detection ---
/// Represents the active detected or selected input controller layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerLayout {
    DualSense,
    Xbox,
    KeyboardMouse,
}

impl ControllerLayout {
    /// Returns display name for this input layout.
    pub fn label(self) -> &'static str {
        match self {
            Self::DualSense => "DualSense (PS5)",
            Self::Xbox => "Xbox Wireless",
            Self::KeyboardMouse => "Keyboard & Mouse",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputDeviceList {
    h_device: *mut c_void,
    dw_type: u32,
}

#[repr(C)]
struct RidDeviceInfoHid {
    dw_vendor_id: u32,
    dw_product_id: u32,
    dw_version_number: u32,
    us_usage_page: u16,
    us_usage: u16,
}

#[repr(C)]
struct RidDeviceInfo {
    cb_size: u32,
    dw_type: u32,
    hid: RidDeviceInfoHid,
    _pad: [u32; 4],
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetRawInputDeviceList(
        p_raw_input_device_list: *mut RawInputDeviceList,
        pui_num_devices: *mut u32,
        cb_size: u32,
    ) -> u32;
    fn GetRawInputDeviceInfoW(
        h_device: *mut c_void,
        ui_command: u32,
        p_data: *mut c_void,
        pcb_size: *mut u32,
    ) -> u32;
    fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
}

/// Polls Windows RawInput HID vendor IDs and XInput slots to detect DualSense or Xbox controllers.
pub fn detect_connected_controller() -> ControllerLayout {
    #[cfg(windows)]
    unsafe {
        let mut count = 0u32;
        let stride = std::mem::size_of::<RawInputDeviceList>() as u32;
        if GetRawInputDeviceList(std::ptr::null_mut(), &mut count, stride) != u32::MAX && count > 0
        {
            let mut devs = vec![
                RawInputDeviceList {
                    h_device: std::ptr::null_mut(),
                    dw_type: 0,
                };
                count as usize
            ];
            let got = GetRawInputDeviceList(devs.as_mut_ptr(), &mut count, stride);
            if got != u32::MAX {
                for dev in devs.iter().take(got as usize) {
                    if dev.dw_type != 2 {
                        continue;
                    }
                    let mut info: RidDeviceInfo = std::mem::zeroed();
                    info.cb_size = std::mem::size_of::<RidDeviceInfo>() as u32;
                    let mut sz = info.cb_size;
                    if GetRawInputDeviceInfoW(
                        dev.h_device,
                        0x2000_000b,
                        (&mut info as *mut RidDeviceInfo).cast(),
                        &mut sz,
                    ) != u32::MAX
                        && info.hid.us_usage_page == 0x0001
                        && matches!(info.hid.us_usage, 0x0004 | 0x0005)
                    {
                        if info.hid.dw_vendor_id == 0x054C {
                            return ControllerLayout::DualSense;
                        }
                        if info.hid.dw_vendor_id == 0x045E {
                            return ControllerLayout::Xbox;
                        }
                    }
                }
            }
        }

        let dll = LoadLibraryA(b"xinput1_4.dll\0".as_ptr());
        if !dll.is_null() {
            let sym = GetProcAddress(dll, b"XInputGetState\0".as_ptr());
            let mut connected = false;
            if !sym.is_null() {
                type XInputGetStateFn = unsafe extern "system" fn(u32, *mut u8) -> u32;
                let func: XInputGetStateFn = std::mem::transmute(sym);
                let mut state_buf = [0u8; 32];
                for user in 0..4 {
                    if func(user, state_buf.as_mut_ptr()) == 0 {
                        connected = true;
                        break;
                    }
                }
            }
            FreeLibrary(dll);
            if connected {
                return ControllerLayout::Xbox;
            }
        }
    }
    ControllerLayout::KeyboardMouse
}

// --- Controller Button Metadata ---
struct CalloutEntry {
    btn_id: &'static str,
    badge_ps: &'static str,
    badge_xbox: &'static str,
    default_action: &'static str,
}

const LEFT_CALLOUTS_ON_FOOT: [CalloutEntry; 9] = [
    CalloutEntry { btn_id: "VIEW", badge_ps: "TP", badge_xbox: "VW", default_action: "MAP" },
    CalloutEntry { btn_id: "LB", badge_ps: "L1", badge_xbox: "LB", default_action: "HOLSTER" },
    CalloutEntry { btn_id: "LT", badge_ps: "L2", badge_xbox: "LT", default_action: "AIM / INTERACT" },
    CalloutEntry { btn_id: "DP_UP", badge_ps: "DU", badge_xbox: "DU", default_action: "WAINK APP" },
    CalloutEntry { btn_id: "DP_L", badge_ps: "DL", badge_xbox: "DL", default_action: "RADIO MENU" },
    CalloutEntry { btn_id: "DP_R", badge_ps: "DR", badge_xbox: "DR", default_action: "QUICK NAVIGATION" },
    CalloutEntry { btn_id: "DP_D", badge_ps: "DD", badge_xbox: "DD", default_action: "PARTNER MENU" },
    CalloutEntry { btn_id: "L3", badge_ps: "L3", badge_xbox: "L3", default_action: "RUN" },
    CalloutEntry { btn_id: "LS", badge_ps: "L", badge_xbox: "L", default_action: "MOVE" },
];

const RIGHT_CALLOUTS_ON_FOOT: [CalloutEntry; 9] = [
    CalloutEntry { btn_id: "MENU", badge_ps: "OP", badge_xbox: "MN", default_action: "PAUSE" },
    CalloutEntry { btn_id: "RB", badge_ps: "R1", badge_xbox: "RB", default_action: "COVER" },
    CalloutEntry { btn_id: "RT", badge_ps: "R2", badge_xbox: "RT", default_action: "SHOOT" },
    CalloutEntry { btn_id: "Y", badge_ps: "Y", badge_xbox: "Y", default_action: "INTERACT" },
    CalloutEntry { btn_id: "X", badge_ps: "SQ", badge_xbox: "X", default_action: "MELEE" },
    CalloutEntry { btn_id: "B", badge_ps: "O", badge_xbox: "B", default_action: "REST / CROUCH" },
    CalloutEntry { btn_id: "A", badge_ps: "X", badge_xbox: "A", default_action: "JUMP / CLIMB" },
    CalloutEntry { btn_id: "R3", badge_ps: "R3", badge_xbox: "R3", default_action: "LOOK BEHIND" },
    CalloutEntry { btn_id: "RS", badge_ps: "R", badge_xbox: "R", default_action: "LOOK" },
];

const AVAILABLE_ACTIONS: &[&str] = &[
    "MAP",
    "LOADOUT / HOLSTER",
    "AIM / INTERACT",
    "WAINK APP",
    "CELLPHONE",
    "RADIO MENU",
    "QUICK NAVIGATION",
    "PARTNER MENU",
    "DETONATE EXPLOSIVES",
    "RUN",
    "MOVE",
    "PAUSE",
    "COVER",
    "SHOOT / DRIVE-BY",
    "INTERACT / NPC CHAT",
    "MELEE",
    "REST / CROUCH",
    "JUMP / CLIMB",
    "LOOK BEHIND",
    "LOOK",
    "ACCELERATE",
    "BRAKE / REVERSE",
    "HANDBRAKE",
    "HORN / SIREN",
    "DUCK IN CAR",
    "(UNBOUND)",
];

/// Resolves effective controller action string for a given context and button ID.
fn resolve_action(
    ctx: BindContext,
    btn_id: &str,
    default_on_foot: &str,
    scheme: u8,
    overrides: &BTreeMap<String, String>,
) -> String {
    let ctx_key = format!("{}:{btn_id}", ctx.label());
    if let Some(custom) = overrides.get(&ctx_key) {
        return if custom.is_empty() {
            "(UNBOUND)".into()
        } else {
            custom.clone()
        };
    }
    match ctx {
        BindContext::LandWaterVehicles => match btn_id {
            "RT" => "ACCELERATE".into(),
            "LT" => "BRAKE / REVERSE".into(),
            "LB" => "AIM / INTERACT NPC".into(),
            "RB" => "FIRE DRIVE-BY".into(),
            "A" => "HANDBRAKE".into(),
            "X" => "DUCK / RADIO".into(),
            "Y" => "EXIT VEHICLE".into(),
            "L3" => "HORN / SIREN".into(),
            _ => default_on_foot.into(),
        },
        BindContext::Aiming => match btn_id {
            "LT" => "LOCK-ON / AIM".into(),
            "RT" => "FIRE WEAPON".into(),
            "LB" => "WEAPON WHEEL".into(),
            "B" => "RELOAD".into(),
            "DP_UP" => "WAINK APP".into(),
            _ => default_on_foot.into(),
        },
        BindContext::Melee => match btn_id {
            "B" => "HEAVY STRIKE".into(),
            "X" => "LIGHT COMBO".into(),
            "A" => "DODGE / PARRY".into(),
            "Y" => "GRAPPLE".into(),
            _ => default_on_foot.into(),
        },
        BindContext::Aircraft => match btn_id {
            "RT" => "THROTTLE UP".into(),
            "LT" => "THROTTLE DOWN".into(),
            "LB" => "RUDDER LEFT".into(),
            "RB" => "RUDDER RIGHT".into(),
            "L3" => "LANDING GEAR".into(),
            _ => default_on_foot.into(),
        },
        BindContext::CameraMenu => match btn_id {
            "VIEW" => "CYCLE CAMERA".into(),
            "MENU" => "PAUSE MENU".into(),
            "A" => "CONFIRM".into(),
            "B" => "BACK / CANCEL".into(),
            _ => default_on_foot.into(),
        },
        BindContext::OnFoot => {
            if scheme == 1 && btn_id == "X" {
                "JUMP / CLIMB".into()
            } else if scheme == 1 && btn_id == "A" {
                "SPRINT".into()
            } else {
                default_on_foot.into()
            }
        }
    }
}

// --- Interactive Diagram Stage ---
/// Renders the console-style left scheme/preview pane and clickable DualSense/Xbox diagram.
pub fn draw_controller_stage(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    layout: &mut ControllerLayout,
    detected: ControllerLayout,
    ctx_tab: &mut BindContext,
    selected_btn: &mut Option<String>,
    toast_out: &mut Option<String>,
) {
    let scheme_names = ["Default", "Alternate FPS", "Custom"];
    let cur_scheme = (cfg.keybinds.control_scheme as usize).min(2);

    ui.horizontal_top(|ui| {
        let total_w = ui.available_width();
        let left_w = (total_w * 0.27).clamp(210.0, 260.0);
        let right_w = (total_w - left_w - 14.0).max(400.0);

        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 420.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_width(left_w);
                ui.set_max_width(left_w);
                console_section_label(ui, pal, "Control Scheme");
            let (d_scheme, _) = console_stepper_row(
                ui,
                pal,
                true,
                false,
                "",
                scheme_names[cur_scheme],
                cur_scheme,
                scheme_names.len(),
            );
            if d_scheme != 0 {
                let next = (cur_scheme as i32 + d_scheme).rem_euclid(3) as u8;
                cfg.keybinds.control_scheme = next;
            }

            ui.add_space(10.0);
            console_section_label(ui, pal, "Device Layout");
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.45))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("Detected: {}", detected.label()))
                            .size(11.5)
                            .strong()
                            .color(if detected == ControllerLayout::KeyboardMouse {
                                pal.peach
                            } else {
                                pal.cyan
                            }),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for l in [ControllerLayout::DualSense, ControllerLayout::Xbox] {
                            let active = *layout == l;
                            let btn = egui::Button::new(
                                RichText::new(if l == ControllerLayout::DualSense { "DualSense" } else { "Xbox" })
                                    .size(11.0)
                                    .strong()
                                    .color(if active { Color32::WHITE } else { pal.text }),
                            )
                            .fill(if active { pal.magenta } else { pal.card })
                            .stroke(Stroke::new(1.0_f32, if active { pal.cyan } else { pal.border.gamma_multiply(0.5) }))
                            .corner_radius(CornerRadius::same(4))
                            .min_size(Vec2::new(78.0, 22.0));
                            if ui.add(btn).clicked() {
                                *layout = l;
                            }
                        }
                    });
                });

            console_section_label(ui, pal, "Preview");
            for (i, &bctx) in BindContext::ALL.iter().enumerate() {
                let active = *ctx_tab == bctx;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(3), pal.card_alt.gamma_multiply(0.55));
                }
                ui.painter().text(
                    Pos2::new(r.left() + 4.0, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    bctx.label(),
                    FontId::proportional(12.5),
                    if active { pal.text } else { pal.text_muted },
                );
                let dot_c = Pos2::new(r.right() - 12.0, r.center().y);
                ui.painter().circle_stroke(dot_c, 6.0, Stroke::new(1.1_f32, pal.border.gamma_multiply(0.75)));
                if active {
                    ui.painter().circle_filled(dot_c, 3.6, pal.toggle_pink);
                }
                if resp.clicked() {
                    *ctx_tab = bctx;
                    *selected_btn = None;
                }
                ui.painter().line_segment(
                    [Pos2::new(r.left(), r.bottom()), Pos2::new(r.right(), r.bottom())],
                    Stroke::new(1.0_f32, pal.border.gamma_multiply(0.25)),
                );
                let _ = i;
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("{} / {}", BindContext::ALL.iter().position(|c| *c == *ctx_tab).unwrap_or(0) + 1, BindContext::ALL.len()))
                    .size(11.5)
                    .color(pal.text_muted),
            );
        },
        );

        ui.add_space(12.0);

        ui.allocate_ui_with_layout(
            Vec2::new(right_w, 430.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_width(right_w);
                ui.set_max_width(right_w);
                let (stage_r, _) = ui.allocate_exact_size(Vec2::new(right_w, 340.0), Sense::hover());

            // Vertical divider between left column and controller stage.
            ui.painter().line_segment(
                [Pos2::new(stage_r.left() - 6.0, stage_r.top() + 8.0), Pos2::new(stage_r.left() - 6.0, stage_r.bottom() - 8.0)],
                Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)),
            );

            // Context title and pink vertical leader line.
            let title_pos = Pos2::new(stage_r.center().x, stage_r.top() + 18.0);
            ui.painter().text(
                title_pos,
                egui::Align2::CENTER_CENTER,
                ctx_tab.label().to_ascii_uppercase(),
                FontId::proportional(14.5),
                pal.text,
            );
            let pad_rect = Rect::from_center_size(
                Pos2::new(stage_r.center().x, stage_r.top() + 182.0),
                Vec2::new((stage_r.width() * 0.34).clamp(180.0, 232.0), 156.0),
            );
            ui.painter().line_segment(
                [Pos2::new(title_pos.x, title_pos.y + 16.0), Pos2::new(pad_rect.center().x, pad_rect.top() - 6.0)],
                Stroke::new(1.2_f32, pal.pink),
            );

            // Paint controller artwork (DualSense or Xbox) and clickable button pads.
            let active_id = selected_btn.clone();
            let hit_pad = match layout {
                ControllerLayout::DualSense | ControllerLayout::KeyboardMouse => {
                    paint_dualsense(ui, pal, pad_rect, active_id.as_deref())
                }
                ControllerLayout::Xbox => paint_xbox(ui, pal, pad_rect, active_id.as_deref()),
            };
            if let Some(clicked_btn) = hit_pad {
                *selected_btn = Some(clicked_btn);
            }

            // Paint left and right callout labels flanking the controller.
            let col_y0 = stage_r.top() + 56.0;
            let row_step = 28.0;
            let left_text_x = (pad_rect.left() - 30.0).max(stage_r.left() + 110.0);
            for (i, entry) in LEFT_CALLOUTS_ON_FOOT.iter().enumerate() {
                let y = col_y0 + (i as f32) * row_step;
                let action_lbl = resolve_action(
                    *ctx_tab,
                    entry.btn_id,
                    entry.default_action,
                    cfg.keybinds.control_scheme,
                    &cfg.keybinds.controller_binds,
                );
                let is_sel = selected_btn.as_deref() == Some(entry.btn_id);
                let row_r = Rect::from_min_max(Pos2::new(stage_r.left() + 6.0, y - 12.0), Pos2::new(left_text_x + 18.0, y + 12.0));
                let resp = ui.interact(row_r, ui.id().with(("cl_l", entry.btn_id)), Sense::click());
                if is_sel || resp.hovered() {
                    ui.painter().rect_filled(row_r, CornerRadius::same(4), pal.pink.gamma_multiply(if is_sel { 0.30 } else { 0.14 }));
                }
                let badge = if *layout == ControllerLayout::Xbox { entry.badge_xbox } else { entry.badge_ps };
                paint_mini_btn_badge(ui.painter(), Pos2::new(left_text_x + 6.0, y), badge, is_sel || resp.hovered(), pal);
                ui.painter().text(
                    Pos2::new(left_text_x - 8.0, y),
                    egui::Align2::RIGHT_CENTER,
                    &action_lbl,
                    FontId::proportional(11.5),
                    if is_sel { pal.cyan } else { pal.text },
                );
                if resp.clicked() {
                    *selected_btn = Some(entry.btn_id.to_owned());
                }
            }

            let right_text_x = (pad_rect.right() + 30.0).min(stage_r.right() - 124.0);
            for (i, entry) in RIGHT_CALLOUTS_ON_FOOT.iter().enumerate() {
                let y = col_y0 + (i as f32) * row_step;
                let action_lbl = resolve_action(
                    *ctx_tab,
                    entry.btn_id,
                    entry.default_action,
                    cfg.keybinds.control_scheme,
                    &cfg.keybinds.controller_binds,
                );
                let is_sel = selected_btn.as_deref() == Some(entry.btn_id);
                let row_r = Rect::from_min_max(Pos2::new(right_text_x - 18.0, y - 12.0), Pos2::new(stage_r.right() - 6.0, y + 12.0));
                let resp = ui.interact(row_r, ui.id().with(("cl_r", entry.btn_id)), Sense::click());
                if is_sel || resp.hovered() {
                    ui.painter().rect_filled(row_r, CornerRadius::same(4), pal.pink.gamma_multiply(if is_sel { 0.30 } else { 0.14 }));
                }
                let badge = if *layout == ControllerLayout::Xbox { entry.badge_xbox } else { entry.badge_ps };
                paint_mini_btn_badge(ui.painter(), Pos2::new(right_text_x - 6.0, y), badge, is_sel || resp.hovered(), pal);
                ui.painter().text(
                    Pos2::new(right_text_x + 8.0, y),
                    egui::Align2::LEFT_CENTER,
                    &action_lbl,
                    FontId::proportional(11.5),
                    if is_sel { pal.cyan } else { pal.text },
                );
                if resp.clicked() {
                    *selected_btn = Some(entry.btn_id.to_owned());
                }
            }

            // Drift-Lift style inline click-to-map control bar directly under the diagram.
            ui.add_space(6.0);
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.55))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(right_w - 24.0);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(btn_id) = selected_btn.clone() {
                            let map_key = format!("{}:{btn_id}", ctx_tab.label());
                            let cur_val = cfg
                                .keybinds
                                .controller_binds
                                .get(&map_key)
                                .cloned()
                                .unwrap_or_else(|| "Default".into());
                            ui.label(
                                RichText::new(format!("Selected Button [{btn_id}]"))
                                    .size(12.5)
                                    .strong()
                                    .color(pal.cyan),
                            );
                            egui::ComboBox::from_id_salt("ctrl_btn_remap")
                                .width(175.0)
                                .selected_text(if cur_val.is_empty() { "(UNBOUND)" } else { cur_val.as_str() })
                                .show_ui(ui, |ui| {
                                    for &act in AVAILABLE_ACTIONS {
                                        let store = if act == "(UNBOUND)" { "" } else { act };
                                        if ui.selectable_label(cur_val == act, act).clicked() {
                                            cfg.keybinds.controller_binds.insert(map_key.clone(), store.to_owned());
                                            cfg.keybinds.control_scheme = 2;
                                            *toast_out = Some(format!("Mapped [{btn_id}] -> {act} cleanly."));
                                        }
                                    }
                                });
                            if ui.add(soft_btn("Unbind", pal)).clicked() {
                                cfg.keybinds.controller_binds.insert(map_key, String::new());
                                cfg.keybinds.control_scheme = 2;
                                *toast_out = Some(format!("Unbound [{btn_id}]."));
                            }
                        } else {
                            ui.label(
                                RichText::new("Click any controller button on the diagram or action list to remap it.")
                                    .size(12.0)
                                    .color(pal.text_muted),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(soft_btn("Reset Defaults", pal)).clicked() {
                                cfg.keybinds = KeybindConfig::defaults();
                                *selected_btn = None;
                                *toast_out = Some("Reset controller & keyboard bindings to defaults.".into());
                            }
                        });
                    });
                });
        },
        );
    });
}

/// Paints a compact circular button badge next to a callout label.
fn paint_mini_btn_badge(painter: &egui::Painter, c: Pos2, txt: &str, active: bool, pal: &Palette) {
    let fill = if active { pal.pink } else { Color32::from_rgb(36, 20, 58) };
    let rim = if active { pal.cyan } else { pal.border };
    painter.circle_filled(c, 9.5, fill);
    painter.circle_stroke(c, 9.5, Stroke::new(1.0_f32, rim));
    painter.text(c, egui::Align2::CENTER_CENTER, txt, FontId::proportional(8.5), Color32::WHITE);
}

/// Renders a crisp DualSense controller diagram and returns clicked button ID if pressed.
fn paint_dualsense(ui: &mut Ui, pal: &Palette, r: Rect, active: Option<&str>) -> Option<String> {
    let p = ui.painter();
    let white = Color32::from_rgb(244, 244, 250);
    let grip_dark = Color32::from_rgb(30, 26, 40);

    // Grips and main contoured shell.
    let l_grip = Rect::from_min_max(Pos2::new(r.left() + r.width() * 0.04, r.top() + r.height() * 0.36), Pos2::new(r.left() + r.width() * 0.25, r.bottom() - 4.0));
    let r_grip = Rect::from_min_max(Pos2::new(r.right() - r.width() * 0.25, r.top() + r.height() * 0.36), Pos2::new(r.right() - r.width() * 0.04, r.bottom() - 4.0));
    p.rect_filled(l_grip, CornerRadius::same(18), white);
    p.rect_filled(r_grip, CornerRadius::same(18), white);

    let center_plate = Rect::from_min_max(Pos2::new(r.left() + r.width() * 0.10, r.top() + r.height() * 0.16), Pos2::new(r.right() - r.width() * 0.10, r.top() + r.height() * 0.68));
    p.rect_filled(center_plate, CornerRadius::same(22), white);

    let black_trim = Rect::from_center_size(Pos2::new(r.center().x, r.top() + r.height() * 0.60), Vec2::new(r.width() * 0.44, r.height() * 0.28));
    p.rect_filled(black_trim, CornerRadius::same(14), grip_dark);

    // Touchpad with iconic blue light bar accent edges.
    let tp = Rect::from_center_size(Pos2::new(r.center().x, r.top() + r.height() * 0.30), Vec2::new(r.width() * 0.34, r.height() * 0.22));
    p.rect_filled(tp, CornerRadius::same(6), Color32::from_rgb(232, 236, 246));
    p.line_segment([Pos2::new(tp.left(), tp.top() + 3.0), Pos2::new(tp.left() - 2.0, tp.bottom() - 3.0)], Stroke::new(2.0_f32, pal.cyan));
    p.line_segment([Pos2::new(tp.right(), tp.top() + 3.0), Pos2::new(tp.right() + 2.0, tp.bottom() - 3.0)], Stroke::new(2.0_f32, pal.cyan));

    let mut hit = None;
    let mut btn_dot = |id: &'static str, pos: Pos2, rad: f32, lbl: &str| {
        let rr = Rect::from_center_size(pos, Vec2::splat(rad * 2.3));
        let resp = ui.interact(rr, ui.id().with(("ds_hit", id)), Sense::click());
        let sel = active == Some(id);
        let fill = if sel { pal.pink } else if resp.hovered() { pal.magenta } else { Color32::from_rgb(56, 48, 72) };
        p.circle_filled(pos, rad, fill);
        p.circle_stroke(pos, rad, Stroke::new(1.2_f32, if sel { pal.cyan } else { Color32::from_rgb(180, 178, 194) }));
        p.text(pos, egui::Align2::CENTER_CENTER, lbl, FontId::proportional(8.0), Color32::WHITE);
        if resp.clicked() {
            hit = Some(id.to_owned());
        }
    };

    // Hitboxes on triggers/bumpers, touchpad, face buttons, sticks, and dpad.
    btn_dot("VIEW", tp.center(), 10.0, "TP");
    btn_dot("LB", Pos2::new(r.left() + r.width() * 0.20, r.top() + r.height() * 0.14), 8.5, "L1");
    btn_dot("LT", Pos2::new(r.left() + r.width() * 0.22, r.top() + r.height() * 0.06), 7.5, "L2");
    btn_dot("RB", Pos2::new(r.right() - r.width() * 0.20, r.top() + r.height() * 0.14), 8.5, "R1");
    btn_dot("RT", Pos2::new(r.right() - r.width() * 0.22, r.top() + r.height() * 0.06), 7.5, "R2");
    btn_dot("MENU", Pos2::new(tp.right() + 10.0, tp.center().y - 8.0), 6.5, "=");

    let dp_c = Pos2::new(r.left() + r.width() * 0.21, r.top() + r.height() * 0.40);
    btn_dot("DP_UP", dp_c + Vec2::new(0.0, -11.0), 6.5, "^");
    btn_dot("DP_D", dp_c + Vec2::new(0.0, 11.0), 6.5, "v");
    btn_dot("DP_L", dp_c + Vec2::new(-11.0, 0.0), 6.5, "<");
    btn_dot("DP_R", dp_c + Vec2::new(11.0, 0.0), 6.5, ">");

    let abxy_c = Pos2::new(r.right() - r.width() * 0.21, r.top() + r.height() * 0.39);
    btn_dot("Y", abxy_c + Vec2::new(0.0, -13.0), 7.5, "Y");
    btn_dot("A", abxy_c + Vec2::new(0.0, 13.0), 7.5, "X");
    btn_dot("X", abxy_c + Vec2::new(-13.0, 0.0), 7.5, "SQ");
    btn_dot("B", abxy_c + Vec2::new(13.0, 0.0), 7.5, "O");

    btn_dot("LS", Pos2::new(r.left() + r.width() * 0.36, r.top() + r.height() * 0.59), 13.0, "L");
    btn_dot("RS", Pos2::new(r.right() - r.width() * 0.36, r.top() + r.height() * 0.59), 13.0, "R");

    hit
}

/// Renders an Xbox Series wireless controller diagram and returns clicked button ID if pressed.
fn paint_xbox(ui: &mut Ui, pal: &Palette, r: Rect, active: Option<&str>) -> Option<String> {
    let p = ui.painter();
    let white = Color32::from_rgb(245, 245, 250);
    let body = Rect::from_min_max(Pos2::new(r.left() + r.width() * 0.07, r.top() + r.height() * 0.14), Pos2::new(r.right() - r.width() * 0.07, r.top() + r.height() * 0.72));
    p.rect_filled(body, CornerRadius::same(24), white);
    let l_grip = Rect::from_min_max(Pos2::new(r.left() + r.width() * 0.04, r.top() + r.height() * 0.38), Pos2::new(r.left() + r.width() * 0.27, r.bottom() - 4.0));
    let r_grip = Rect::from_min_max(Pos2::new(r.right() - r.width() * 0.27, r.top() + r.height() * 0.38), Pos2::new(r.right() - r.width() * 0.04, r.bottom() - 4.0));
    p.rect_filled(l_grip, CornerRadius::same(20), white);
    p.rect_filled(r_grip, CornerRadius::same(20), white);

    // Guide home orb.
    let home = Pos2::new(r.center().x, r.top() + r.height() * 0.24);
    p.circle_filled(home, 9.0, Color32::from_rgb(40, 36, 48));
    p.text(home, egui::Align2::CENTER_CENTER, "X", FontId::proportional(9.5), Color32::WHITE);

    let mut hit = None;
    let mut btn_dot = |id: &'static str, pos: Pos2, rad: f32, lbl: &str| {
        let rr = Rect::from_center_size(pos, Vec2::splat(rad * 2.3));
        let resp = ui.interact(rr, ui.id().with(("xb_hit", id)), Sense::click());
        let sel = active == Some(id);
        let fill = if sel { pal.pink } else if resp.hovered() { pal.magenta } else { Color32::from_rgb(38, 36, 46) };
        p.circle_filled(pos, rad, fill);
        p.circle_stroke(pos, rad, Stroke::new(1.2_f32, if sel { pal.cyan } else { Color32::from_rgb(160, 158, 174) }));
        p.text(pos, egui::Align2::CENTER_CENTER, lbl, FontId::proportional(8.0), Color32::WHITE);
        if resp.clicked() {
            hit = Some(id.to_owned());
        }
    };

    btn_dot("VIEW", Pos2::new(r.center().x - 20.0, r.top() + r.height() * 0.37), 6.5, "VW");
    btn_dot("MENU", Pos2::new(r.center().x + 20.0, r.top() + r.height() * 0.37), 6.5, "MN");
    btn_dot("LB", Pos2::new(r.left() + r.width() * 0.20, r.top() + r.height() * 0.14), 8.5, "LB");
    btn_dot("LT", Pos2::new(r.left() + r.width() * 0.22, r.top() + r.height() * 0.06), 7.5, "LT");
    btn_dot("RB", Pos2::new(r.right() - r.width() * 0.20, r.top() + r.height() * 0.14), 8.5, "RB");
    btn_dot("RT", Pos2::new(r.right() - r.width() * 0.22, r.top() + r.height() * 0.06), 7.5, "RT");

    btn_dot("LS", Pos2::new(r.left() + r.width() * 0.24, r.top() + r.height() * 0.36), 13.0, "L");
    let dp_c = Pos2::new(r.left() + r.width() * 0.36, r.top() + r.height() * 0.58);
    btn_dot("DP_UP", dp_c + Vec2::new(0.0, -10.0), 6.0, "^");
    btn_dot("DP_D", dp_c + Vec2::new(0.0, 10.0), 6.0, "v");
    btn_dot("DP_L", dp_c + Vec2::new(-10.0, 0.0), 6.0, "<");
    btn_dot("DP_R", dp_c + Vec2::new(10.0, 0.0), 6.0, ">");

    let abxy_c = Pos2::new(r.right() - r.width() * 0.22, r.top() + r.height() * 0.36);
    btn_dot("Y", abxy_c + Vec2::new(0.0, -13.0), 7.5, "Y");
    btn_dot("A", abxy_c + Vec2::new(0.0, 13.0), 7.5, "A");
    btn_dot("X", abxy_c + Vec2::new(-13.0, 0.0), 7.5, "X");
    btn_dot("B", abxy_c + Vec2::new(13.0, 0.0), 7.5, "B");
    btn_dot("RS", Pos2::new(r.right() - r.width() * 0.35, r.top() + r.height() * 0.58), 13.0, "R");

    hit
}
