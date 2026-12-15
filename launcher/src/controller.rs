use std::collections::BTreeMap;
use std::ffi::c_void;

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense,
    Stroke, Ui, Vec2,
};

use crate::config::{BindContext, KeybindConfig, LauncherConfig};
use crate::theme::{Palette, console_section_label, soft_btn};

// --- Connected Device Detection ---
/// Active detected or manually previewed controller hardware layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerLayout {
    DualSense,
    DualShock4,
    XboxSeries,
    Xbox360,
    KeyboardMouse,
}

impl ControllerLayout {
    /// Returns display name for this input layout.
    pub fn label(self) -> &'static str {
        match self {
            Self::DualSense => "DualSense (PS5)",
            Self::DualShock4 => "DualShock 4 (PS4)",
            Self::XboxSeries => "Xbox Series / One",
            Self::Xbox360 => "Xbox 360",
            Self::KeyboardMouse => "Keyboard & Mouse",
        }
    }

    /// Returns whether this layout uses PlayStation button glyphs.
    pub fn is_playstation(self) -> bool {
        matches!(self, Self::DualSense | Self::DualShock4)
    }

    /// Maps layout to embedded controller asset index `(ps5, ps4, xb, xb360)`.
    pub fn texture_index(self) -> usize {
        match self {
            Self::DualSense | Self::KeyboardMouse => 0,
            Self::DualShock4 => 1,
            Self::XboxSeries => 2,
            Self::Xbox360 => 3,
        }
    }
}

/// RawInput device handle descriptor returned by Win32 device enumeration.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputDeviceList {
    h_device: *mut c_void,
    dw_type: u32,
}

/// HID vendor, product, and usage fields queried from RawInput.
#[repr(C)]
struct RidDeviceInfoHid {
    dw_vendor_id: u32,
    dw_product_id: u32,
    dw_version_number: u32,
    us_usage_page: u16,
    us_usage: u16,
}

/// Wrapper matching Win32 RID_DEVICE_INFO for HID gamepads.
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
                            if matches!(info.hid.dw_product_id, 0x05C4 | 0x09CC | 0x0BA0) {
                                return ControllerLayout::DualShock4;
                            }
                            return ControllerLayout::DualSense;
                        }
                        if info.hid.dw_vendor_id == 0x045E {
                            if matches!(info.hid.dw_product_id, 0x028E | 0x028F | 0x0291 | 0x02A1 | 0x0719) {
                                return ControllerLayout::Xbox360;
                            }
                            return ControllerLayout::XboxSeries;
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
                return ControllerLayout::XboxSeries;
            }
        }
    }
    ControllerLayout::KeyboardMouse
}

// --- Controller Button Metadata ---
/// Static button slot entry shown on the left or right callout rail.
struct CalloutEntry {
    btn_id: &'static str,
}

const SCHEME_NAMES: [&str; 5] = [
    "Standard",
    "Standard FPS",
    "Alternate",
    "Southpaw",
    "Custom",
];

const CUSTOM_SCHEME_IDX: u8 = 4;

const LEFT_CALLOUTS: [CalloutEntry; 9] = [
    CalloutEntry { btn_id: "VIEW" },
    CalloutEntry { btn_id: "LB" },
    CalloutEntry { btn_id: "LT" },
    CalloutEntry { btn_id: "DP_UP" },
    CalloutEntry { btn_id: "DP_L" },
    CalloutEntry { btn_id: "DP_R" },
    CalloutEntry { btn_id: "DP_D" },
    CalloutEntry { btn_id: "L3" },
    CalloutEntry { btn_id: "LS" },
];

const RIGHT_CALLOUTS: [CalloutEntry; 9] = [
    CalloutEntry { btn_id: "MENU" },
    CalloutEntry { btn_id: "RB" },
    CalloutEntry { btn_id: "RT" },
    CalloutEntry { btn_id: "Y" },
    CalloutEntry { btn_id: "X" },
    CalloutEntry { btn_id: "B" },
    CalloutEntry { btn_id: "A" },
    CalloutEntry { btn_id: "R3" },
    CalloutEntry { btn_id: "RS" },
];

const AVAILABLE_ACTIONS: &[&str] = &[
    "CAMERA VIEW",
    "WEAPON WHEEL",
    "AIM / INTERACT",
    "PHONE / WAINK",
    "RADIO / CONTEXT",
    "INTERACT",
    "CHARACTER SWITCH",
    "CROUCH / STEALTH",
    "MOVE",
    "PAUSE MENU",
    "COVER",
    "SHOOT",
    "ENTER VEHICLE",
    "EXIT VEHICLE",
    "JUMP / CLIMB",
    "RELOAD / MELEE",
    "SPRINT",
    "LOOK BEHIND",
    "LOOK",
    "ZOOM / FOCUS",
    "ACCELERATE",
    "BRAKE / REVERSE",
    "HANDBRAKE",
    "FIRE DRIVE-BY",
    "AIM / INTERACT NPC",
    "CYCLE WEAPON",
    "CINEMATIC CAM",
    "HORN / SIREN",
    "DUCK IN CAR",
    "HEADLIGHTS",
    "(UNBOUND)",
];

/// Returns the authentic game default action label for a context and button.
fn standard_action(ctx: BindContext, btn_id: &str) -> &'static str {
    match ctx {
        BindContext::OnFoot => match btn_id {
            "VIEW" => "CAMERA VIEW",
            "MENU" => "PAUSE MENU",
            "LB" => "WEAPON WHEEL",
            "RB" => "COVER",
            "LT" => "AIM / INTERACT",
            "RT" => "SHOOT",
            "DP_UP" => "PHONE / WAINK",
            "DP_L" => "RADIO / CONTEXT",
            "DP_R" => "INTERACT",
            "DP_D" => "CHARACTER SWITCH",
            "L3" => "CROUCH / STEALTH",
            "LS" => "MOVE",
            "Y" => "ENTER VEHICLE",
            "X" => "JUMP / CLIMB",
            "B" => "RELOAD / MELEE",
            "A" => "SPRINT",
            "R3" => "LOOK BEHIND",
            "RS" => "LOOK",
            _ => "(UNBOUND)",
        },
        BindContext::Aiming => match btn_id {
            "VIEW" => "CAMERA VIEW",
            "MENU" => "PAUSE MENU",
            "LB" => "WEAPON WHEEL",
            "RB" => "COVER",
            "LT" => "LOCK-ON / AIM",
            "RT" => "FIRE WEAPON",
            "DP_UP" => "PHONE / WAINK",
            "DP_L" => "RADIO / CONTEXT",
            "DP_R" => "INTERACT",
            "DP_D" => "CHARACTER SWITCH",
            "L3" => "CROUCH / STEALTH",
            "LS" => "MOVE",
            "Y" => "ENTER VEHICLE",
            "X" => "COMBAT ROLL",
            "B" => "RELOAD",
            "A" => "SPRINT",
            "R3" => "ZOOM / FOCUS",
            "RS" => "LOOK",
            _ => "(UNBOUND)",
        },
        BindContext::Melee => match btn_id {
            "VIEW" => "CAMERA VIEW",
            "MENU" => "PAUSE MENU",
            "LB" => "WEAPON WHEEL",
            "RB" => "LOCK TARGET",
            "LT" => "LOCK-ON / BLOCK",
            "RT" => "HEAVY STRIKE",
            "DP_UP" => "PHONE / WAINK",
            "DP_L" => "RADIO / CONTEXT",
            "DP_R" => "INTERACT",
            "DP_D" => "CHARACTER SWITCH",
            "L3" => "CROUCH / STEALTH",
            "LS" => "MOVE",
            "Y" => "GRAPPLE / COUNTER",
            "X" => "DODGE / PARRY",
            "B" => "HEAVY STRIKE",
            "A" => "LIGHT STRIKE",
            "R3" => "LOOK BEHIND",
            "RS" => "LOOK",
            _ => "(UNBOUND)",
        },
        BindContext::LandWaterVehicles => match btn_id {
            "VIEW" => "CAMERA VIEW",
            "MENU" => "PAUSE MENU",
            "LB" => "AIM / INTERACT NPC",
            "RB" => "FIRE DRIVE-BY",
            "LT" => "BRAKE / REVERSE",
            "RT" => "ACCELERATE",
            "DP_UP" => "PHONE / WAINK",
            "DP_L" => "RADIO WHEEL",
            "DP_R" => "HEADLIGHTS",
            "DP_D" => "CHARACTER SWITCH",
            "L3" => "HORN / SIREN",
            "LS" => "STEER",
            "Y" => "EXIT VEHICLE",
            "X" => "CYCLE WEAPON",
            "B" => "CINEMATIC CAM",
            "A" => "HANDBRAKE",
            "R3" => "LOOK BEHIND",
            "RS" => "LOOK",
            _ => "(UNBOUND)",
        },
        BindContext::Aircraft => match btn_id {
            "VIEW" => "CAMERA VIEW",
            "MENU" => "PAUSE MENU",
            "LB" => "RUDDER LEFT",
            "RB" => "RUDDER RIGHT",
            "LT" => "THROTTLE DOWN",
            "RT" => "THROTTLE UP",
            "DP_UP" => "PHONE / WAINK",
            "DP_L" => "RADIO WHEEL",
            "DP_R" => "FLARES / LIGHTS",
            "DP_D" => "CHARACTER SWITCH",
            "L3" => "LANDING GEAR",
            "LS" => "PITCH / ROLL",
            "Y" => "BAIL OUT",
            "X" => "CYCLE WEAPON",
            "B" => "CINEMATIC CAM",
            "A" => "COUNTERMEASURES",
            "R3" => "LOOK BEHIND",
            "RS" => "CAMERA",
            _ => "(UNBOUND)",
        },
        BindContext::CameraMenu => match btn_id {
            "VIEW" => "CYCLE CAMERA",
            "MENU" => "PAUSE MENU",
            "LB" => "PREV TAB",
            "RB" => "NEXT TAB",
            "LT" => "ZOOM OUT",
            "RT" => "ZOOM IN",
            "DP_UP" => "MENU UP",
            "DP_L" => "MENU LEFT",
            "DP_R" => "MENU RIGHT",
            "DP_D" => "MENU DOWN",
            "L3" => "RESET VIEW",
            "LS" => "NAVIGATE",
            "Y" => "MAP / LEGEND",
            "X" => "SUB-ACTION",
            "B" => "BACK / CANCEL",
            "A" => "CONFIRM",
            "R3" => "LOOK BEHIND",
            "RS" => "PAN CAMERA",
            _ => "(UNBOUND)",
        },
    }
}

/// Maps a physical button under a built-in scheme before looking up standard actions.
fn scheme_action(ctx: BindContext, btn_id: &str, scheme: u8) -> &'static str {
    match scheme {
        1 => match (ctx, btn_id) {
            (BindContext::OnFoot | BindContext::Aiming, "L3") => "SPRINT",
            (BindContext::OnFoot | BindContext::Aiming, "A") => "CROUCH / STEALTH",
            (BindContext::Melee, "L3") => "DODGE / PARRY",
            (BindContext::Melee, "X") => "CROUCH / STEALTH",
            (BindContext::LandWaterVehicles, "RB") => "HANDBRAKE",
            (BindContext::LandWaterVehicles, "A") => "DUCK IN CAR",
            (BindContext::LandWaterVehicles, "LB") => "AIM / FIRE DRIVE-BY",
            (BindContext::Aircraft, "A") => "LANDING GEAR",
            (BindContext::Aircraft, "L3") => "COUNTERMEASURES",
            _ => standard_action(ctx, btn_id),
        },
        2 => match (ctx, btn_id) {
            (BindContext::OnFoot | BindContext::Aiming | BindContext::Melee, "LB") => standard_action(ctx, "LT"),
            (BindContext::OnFoot | BindContext::Aiming | BindContext::Melee, "RB") => standard_action(ctx, "RT"),
            (BindContext::OnFoot | BindContext::Aiming | BindContext::Melee, "LT") => standard_action(ctx, "LB"),
            (BindContext::OnFoot | BindContext::Aiming | BindContext::Melee, "RT") => standard_action(ctx, "RB"),
            (BindContext::LandWaterVehicles, "RB") => "ACCELERATE",
            (BindContext::LandWaterVehicles, "LB") => "BRAKE / REVERSE",
            (BindContext::LandWaterVehicles, "RT") => "FIRE DRIVE-BY",
            (BindContext::LandWaterVehicles, "LT") => "AIM / INTERACT NPC",
            (BindContext::Aircraft, "RB") => "THROTTLE UP",
            (BindContext::Aircraft, "LB") => "THROTTLE DOWN",
            (BindContext::Aircraft, "LT") => "RUDDER LEFT",
            (BindContext::Aircraft, "RT") => "RUDDER RIGHT",
            (BindContext::CameraMenu, "LB") => "ZOOM OUT",
            (BindContext::CameraMenu, "RB") => "ZOOM IN",
            (BindContext::CameraMenu, "LT") => "PREV TAB",
            (BindContext::CameraMenu, "RT") => "NEXT TAB",
            _ => standard_action(ctx, btn_id),
        },
        3 => {
            let swapped = match btn_id {
                "LS" => "RS",
                "RS" => "LS",
                "L3" => "R3",
                "R3" => "L3",
                other => other,
            };
            standard_action(ctx, swapped)
        }
        _ => standard_action(ctx, btn_id),
    }
}

/// Resolves effective controller action string for a given context, scheme, and button ID.
pub fn resolve_action(
    ctx: BindContext,
    btn_id: &str,
    scheme: u8,
    overrides: &BTreeMap<String, String>,
) -> String {
    if scheme == CUSTOM_SCHEME_IDX {
        let ctx_key = format!("{}:{btn_id}", ctx.label());
        if let Some(custom) = overrides.get(&ctx_key) {
            return if custom.is_empty() {
                "(UNBOUND)".into()
            } else {
                custom.clone()
            };
        }
    }
    scheme_action(ctx, btn_id, scheme).into()
}

/// Maps an internal button identifier to the active PlayStation or Xbox display label.
fn layout_btn_label(layout: ControllerLayout, btn_id: &str) -> &str {
    if !layout.is_playstation() {
        return btn_id;
    }
    match btn_id {
        "LB" => "L1",
        "RB" => "R1",
        "LT" => "L2",
        "RT" => "R2",
        "A" => "Cross",
        "B" => "Circle",
        "X" => "Square",
        "Y" => "Triangle",
        "Back" => if matches!(layout, ControllerLayout::DualSense) { "Touchpad" } else { "Share" },
        "Start" => "Options",
        _ => btn_id,
    }
}

// --- Interactive Diagram Stage ---
/// Renders the control-scheme selector, live device detector, and real controller diagram.
pub fn draw_controller_stage(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    layout: &mut ControllerLayout,
    detected: ControllerLayout,
    auto_follow: &mut bool,
    ctrl_tex: &[egui::TextureHandle],
    ctx_tab: &mut BindContext,
    selected_btn: &mut Option<String>,
    toast_out: &mut Option<String>,
) {
    let cur_scheme = (cfg.keybinds.control_scheme as usize).min(SCHEME_NAMES.len() - 1);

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
                egui::ComboBox::from_id_salt("ctrl_scheme_combo")
                    .width((left_w - 4.0).max(120.0))
                    .selected_text(SCHEME_NAMES[cur_scheme])
                    .show_ui(ui, |ui| {
                        for (idx, lbl) in SCHEME_NAMES.iter().enumerate() {
                            if ui.selectable_label(cur_scheme == idx, *lbl).clicked() {
                                cfg.keybinds.control_scheme = idx as u8;
                            }
                        }
                    });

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
                    ui.add_space(5.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                        let auto_btn = egui::Button::new(
                            RichText::new("Auto")
                                .size(10.5)
                                .strong()
                                .color(if *auto_follow { Color32::WHITE } else { pal.text_muted }),
                        )
                        .fill(if *auto_follow { pal.pink } else { pal.card })
                        .stroke(Stroke::new(1.0_f32, if *auto_follow { pal.cyan } else { pal.border.gamma_multiply(0.5) }))
                        .corner_radius(CornerRadius::same(4))
                        .min_size(Vec2::new(42.0, 21.0));
                        if ui.add(auto_btn).clicked() {
                            *auto_follow = true;
                            if detected != ControllerLayout::KeyboardMouse {
                                *layout = detected;
                            }
                        }
                        for (l, lbl) in [
                            (ControllerLayout::DualSense, "PS5"),
                            (ControllerLayout::DualShock4, "PS4"),
                            (ControllerLayout::XboxSeries, "Xbox"),
                            (ControllerLayout::Xbox360, "360"),
                        ] {
                            let active = *layout == l;
                            let btn = egui::Button::new(
                                RichText::new(lbl)
                                    .size(10.5)
                                    .strong()
                                    .color(if active { Color32::WHITE } else { pal.text }),
                            )
                            .fill(if active { pal.magenta } else { pal.card })
                            .stroke(Stroke::new(1.0_f32, if active { pal.cyan } else { pal.border.gamma_multiply(0.5) }))
                            .corner_radius(CornerRadius::same(4))
                            .min_size(Vec2::new(40.0, 21.0));
                            if ui.add(btn).clicked() {
                                *auto_follow = false;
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

            ui.painter().line_segment(
                [Pos2::new(stage_r.left() - 6.0, stage_r.top() + 8.0), Pos2::new(stage_r.left() - 6.0, stage_r.bottom() - 8.0)],
                Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)),
            );

            let title_pos = Pos2::new(stage_r.center().x, stage_r.top() + 18.0);
            ui.painter().text(
                title_pos,
                egui::Align2::CENTER_CENTER,
                ctx_tab.label().to_ascii_uppercase(),
                FontId::proportional(14.5),
                pal.text,
            );
            let pad_rect = Rect::from_center_size(
                Pos2::new(stage_r.center().x, stage_r.top() + 188.0),
                Vec2::new((stage_r.width() * 0.40).clamp(210.0, 280.0), 175.0),
            );
            ui.painter().line_segment(
                [Pos2::new(title_pos.x, title_pos.y + 16.0), Pos2::new(pad_rect.center().x, pad_rect.top() - 8.0)],
                Stroke::new(1.2_f32, pal.pink),
            );

            let active_id = selected_btn.clone();
            if let Some(clicked_btn) = paint_controller_image(ui, pal, pad_rect, *layout, ctrl_tex, active_id.as_deref()) {
                *selected_btn = Some(clicked_btn);
            }

            let col_y0 = stage_r.top() + 56.0;
            let row_step = 28.0;
            let is_xbox = !layout.is_playstation();
            let left_text_x = (pad_rect.left() - 22.0).max(stage_r.left() + 114.0);
            for (i, entry) in LEFT_CALLOUTS.iter().enumerate() {
                let y = col_y0 + (i as f32) * row_step;
                let action_lbl = resolve_action(
                    *ctx_tab,
                    entry.btn_id,
                    cfg.keybinds.control_scheme,
                    &cfg.keybinds.controller_binds,
                );
                let is_sel = selected_btn.as_deref() == Some(entry.btn_id);
                let row_r = Rect::from_min_max(Pos2::new(stage_r.left() + 6.0, y - 12.0), Pos2::new(left_text_x + 18.0, y + 12.0));
                let resp = ui.interact(row_r, ui.id().with(("cl_l", entry.btn_id)), Sense::click());
                if is_sel || resp.hovered() {
                    ui.painter().rect_filled(row_r, CornerRadius::same(4), pal.pink.gamma_multiply(if is_sel { 0.30 } else { 0.14 }));
                }
                paint_mini_btn_badge(ui.painter(), Pos2::new(left_text_x + 6.0, y), entry.btn_id, is_xbox, is_sel || resp.hovered(), pal);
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

            let right_text_x = (pad_rect.right() + 22.0).min(stage_r.right() - 122.0);
            for (i, entry) in RIGHT_CALLOUTS.iter().enumerate() {
                let y = col_y0 + (i as f32) * row_step;
                let action_lbl = resolve_action(
                    *ctx_tab,
                    entry.btn_id,
                    cfg.keybinds.control_scheme,
                    &cfg.keybinds.controller_binds,
                );
                let is_sel = selected_btn.as_deref() == Some(entry.btn_id);
                let row_r = Rect::from_min_max(Pos2::new(right_text_x - 18.0, y - 12.0), Pos2::new(stage_r.right() - 6.0, y + 12.0));
                let resp = ui.interact(row_r, ui.id().with(("cl_r", entry.btn_id)), Sense::click());
                if is_sel || resp.hovered() {
                    ui.painter().rect_filled(row_r, CornerRadius::same(4), pal.pink.gamma_multiply(if is_sel { 0.30 } else { 0.14 }));
                }
                paint_mini_btn_badge(ui.painter(), Pos2::new(right_text_x - 6.0, y), entry.btn_id, is_xbox, is_sel || resp.hovered(), pal);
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
                            let cur_val = resolve_action(
                                *ctx_tab,
                                &btn_id,
                                cfg.keybinds.control_scheme,
                                &cfg.keybinds.controller_binds,
                            );
                            let btn_lbl = layout_btn_label(*layout, &btn_id);
                            ui.label(
                                RichText::new(format!("Selected Button [{btn_lbl}]"))
                                    .size(12.5)
                                    .strong()
                                    .color(pal.cyan),
                            );
                            egui::ComboBox::from_id_salt("ctrl_btn_remap")
                                .width(175.0)
                                .selected_text(cur_val.as_str())
                                .show_ui(ui, |ui| {
                                    for &act in AVAILABLE_ACTIONS {
                                        let store = if act == "(UNBOUND)" { "" } else { act };
                                        if ui.selectable_label(cur_val == act, act).clicked() {
                                            cfg.keybinds.controller_binds.insert(map_key.clone(), store.to_owned());
                                            cfg.keybinds.control_scheme = CUSTOM_SCHEME_IDX;
                                            *toast_out = Some(format!("Mapped [{btn_lbl}] -> {act} cleanly."));
                                        }
                                    }
                                });
                            if ui.add(soft_btn("Unbind", pal)).clicked() {
                                cfg.keybinds.controller_binds.insert(map_key, String::new());
                                cfg.keybinds.control_scheme = CUSTOM_SCHEME_IDX;
                                *toast_out = Some(format!("Unbound [{btn_lbl}]."));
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

/// Paints a hardware button icon badge (PS/Xbox glyphs, View, Menu, D-Pad, sticks, triggers).
fn paint_mini_btn_badge(
    painter: &egui::Painter,
    c: Pos2,
    btn_id: &str,
    is_xbox: bool,
    active: bool,
    pal: &Palette,
) {
    let fill = if active { pal.pink } else { Color32::from_rgb(32, 18, 52) };
    let rim = if active { pal.cyan } else { pal.border.gamma_multiply(0.85) };
    painter.circle_filled(c, 10.0, fill);
    painter.circle_stroke(c, 10.0, Stroke::new(1.0_f32, rim));
    let fg = Color32::WHITE;
    match btn_id {
        "VIEW" if is_xbox => {
            let back = Rect::from_min_size(c + Vec2::new(-5.0, -4.5), Vec2::splat(6.0));
            let front = Rect::from_min_size(c + Vec2::new(-1.0, -1.0), Vec2::splat(6.0));
            painter.rect_stroke(back, CornerRadius::same(1), Stroke::new(1.2_f32, fg), egui::StrokeKind::Inside);
            painter.rect_filled(front, CornerRadius::same(1), fill);
            painter.rect_stroke(front, CornerRadius::same(1), Stroke::new(1.2_f32, fg), egui::StrokeKind::Inside);
        }
        "VIEW" => {
            let tp = Rect::from_center_size(c, Vec2::new(12.5, 8.5));
            painter.rect_filled(tp, CornerRadius::same(2), Color32::from_rgb(48, 36, 70));
            painter.rect_stroke(tp, CornerRadius::same(2), Stroke::new(1.1_f32, fg), egui::StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(tp.left() + 2.0, tp.top() + 2.5), Pos2::new(tp.right() - 2.0, tp.top() + 2.5)],
                Stroke::new(1.2_f32, pal.cyan),
            );
        }
        "MENU" => {
            let st = Stroke::new(1.4_f32, fg);
            for dy in [-3.2_f32, 0.0, 3.2] {
                painter.line_segment([c + Vec2::new(-4.5, dy), c + Vec2::new(4.5, dy)], st);
            }
        }
        "DP_UP" | "DP_D" | "DP_L" | "DP_R" => {
            let arm_dim = Color32::from_rgba_unmultiplied(150, 140, 175, 110);
            let arm_hi = if active { Color32::WHITE } else { pal.cyan };
            let up_r = Rect::from_min_max(c + Vec2::new(-1.8, -6.2), c + Vec2::new(1.8, -1.6));
            let dn_r = Rect::from_min_max(c + Vec2::new(-1.8, 1.6), c + Vec2::new(1.8, 6.2));
            let lf_r = Rect::from_min_max(c + Vec2::new(-6.2, -1.8), c + Vec2::new(-1.6, 1.8));
            let rt_r = Rect::from_min_max(c + Vec2::new(1.6, -1.8), c + Vec2::new(6.2, 1.8));
            let mid_r = Rect::from_center_size(c, Vec2::splat(3.4));
            painter.rect_filled(mid_r, CornerRadius::ZERO, arm_dim);
            painter.rect_filled(up_r, CornerRadius::same(1), if btn_id == "DP_UP" { arm_hi } else { arm_dim });
            painter.rect_filled(dn_r, CornerRadius::same(1), if btn_id == "DP_D" { arm_hi } else { arm_dim });
            painter.rect_filled(lf_r, CornerRadius::same(1), if btn_id == "DP_L" { arm_hi } else { arm_dim });
            painter.rect_filled(rt_r, CornerRadius::same(1), if btn_id == "DP_R" { arm_hi } else { arm_dim });
        }
        "Y" if !is_xbox => {
            let col = Color32::from_rgb(76, 224, 176);
            let pts = [c + Vec2::new(0.0, -4.8), c + Vec2::new(4.4, 3.6), c + Vec2::new(-4.4, 3.6)];
            painter.line_segment([pts[0], pts[1]], Stroke::new(1.4_f32, col));
            painter.line_segment([pts[1], pts[2]], Stroke::new(1.4_f32, col));
            painter.line_segment([pts[2], pts[0]], Stroke::new(1.4_f32, col));
        }
        "B" if !is_xbox => {
            painter.circle_stroke(c, 4.4, Stroke::new(1.4_f32, Color32::from_rgb(245, 110, 110)));
        }
        "X" if !is_xbox => {
            let r = Rect::from_center_size(c, Vec2::splat(8.0));
            painter.rect_stroke(r, CornerRadius::same(1), Stroke::new(1.4_f32, Color32::from_rgb(225, 145, 230)), egui::StrokeKind::Inside);
        }
        "A" if !is_xbox => {
            let st = Stroke::new(1.4_f32, Color32::from_rgb(132, 168, 250));
            painter.line_segment([c + Vec2::new(-3.8, -3.8), c + Vec2::new(3.8, 3.8)], st);
            painter.line_segment([c + Vec2::new(3.8, -3.8), c + Vec2::new(-3.8, 3.8)], st);
        }
        "Y" => { painter.text(c, egui::Align2::CENTER_CENTER, "Y", FontId::proportional(10.0), Color32::from_rgb(248, 214, 52)); }
        "B" => { painter.text(c, egui::Align2::CENTER_CENTER, "B", FontId::proportional(10.0), Color32::from_rgb(242, 78, 78)); }
        "X" => { painter.text(c, egui::Align2::CENTER_CENTER, "X", FontId::proportional(10.0), Color32::from_rgb(76, 174, 252)); }
        "A" => { painter.text(c, egui::Align2::CENTER_CENTER, "A", FontId::proportional(10.0), Color32::from_rgb(116, 218, 82)); }
        "LS" | "RS" | "L3" | "R3" => {
            let is_click = matches!(btn_id, "L3" | "R3");
            let tag = if matches!(btn_id, "LS" | "L3") { "L" } else { "R" };
            painter.circle_filled(c, 6.8, Color32::from_rgb(20, 16, 30));
            painter.circle_stroke(c, 6.8, Stroke::new(1.0_f32, if is_click { pal.cyan } else { Color32::from_rgb(140, 136, 160) }));
            painter.circle_filled(c, 4.6, Color32::from_rgb(56, 52, 72));
            painter.text(c, egui::Align2::CENTER_CENTER, tag, FontId::proportional(7.5), Color32::WHITE);
            if is_click {
                painter.line_segment([c + Vec2::new(-2.2, 5.2), c + Vec2::new(0.0, 7.2)], Stroke::new(1.2_f32, pal.cyan));
                painter.line_segment([c + Vec2::new(2.2, 5.2), c + Vec2::new(0.0, 7.2)], Stroke::new(1.2_f32, pal.cyan));
            }
        }
        "LB" | "RB" | "LT" | "RT" => {
            let txt = match (btn_id, is_xbox) {
                ("LB", true) => "LB",
                ("RB", true) => "RB",
                ("LT", true) => "LT",
                ("RT", true) => "RT",
                ("LB", false) => "L1",
                ("RB", false) => "R1",
                ("LT", false) => "L2",
                _ => "R2",
            };
            painter.text(c, egui::Align2::CENTER_CENTER, txt, FontId::proportional(8.5), fg);
        }
        _ => {
            painter.text(c, egui::Align2::CENTER_CENTER, btn_id, FontId::proportional(8.0), fg);
        }
    }
}

/// Renders the Drift-Lift controller photograph with clickable normalized button hotspots.
fn paint_controller_image(
    ui: &mut Ui,
    pal: &Palette,
    bounds: Rect,
    layout: ControllerLayout,
    ctrl_tex: &[egui::TextureHandle],
    active: Option<&str>,
) -> Option<String> {
    let tex = ctrl_tex.get(layout.texture_index()).or_else(|| ctrl_tex.first());
    let img_rect = if let Some(t) = tex {
        let sz = t.size_vec2();
        let aspect = if sz.y > 0.0 { sz.x / sz.y } else { 1.7 };
        let w = bounds.width().min(bounds.height() * aspect);
        let h = w / aspect;
        let fitted = Rect::from_center_size(bounds.center(), Vec2::new(w, h));
        ui.painter().image(
            t.id(),
            fitted,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        fitted
    } else {
        bounds
    };

    const PS5_SPOTS: [(&str, f32, f32, f32); 16] = [
        ("LT", 0.20, 0.06, 9.0),
        ("LB", 0.22, 0.14, 9.5),
        ("RT", 0.81, 0.06, 9.0),
        ("RB", 0.78, 0.14, 9.5),
        ("VIEW", 0.50, 0.36, 13.0),
        ("MENU", 0.74, 0.34, 8.0),
        ("DP_UP", 0.175, 0.44, 7.5),
        ("DP_D", 0.175, 0.61, 7.5),
        ("DP_L", 0.125, 0.53, 7.5),
        ("DP_R", 0.225, 0.53, 7.5),
        ("LS", 0.337, 0.737, 14.0),
        ("RS", 0.664, 0.737, 14.0),
        ("Y", 0.825, 0.41, 8.5),
        ("A", 0.825, 0.63, 8.5),
        ("X", 0.745, 0.52, 8.5),
        ("B", 0.905, 0.52, 8.5),
    ];
    const PS4_SPOTS: [(&str, f32, f32, f32); 16] = [
        ("LT", 0.205, 0.05, 9.0),
        ("LB", 0.205, 0.13, 9.5),
        ("RT", 0.795, 0.05, 9.0),
        ("RB", 0.795, 0.13, 9.5),
        ("VIEW", 0.495, 0.37, 13.0),
        ("MENU", 0.70, 0.35, 8.0),
        ("DP_UP", 0.20, 0.42, 7.5),
        ("DP_D", 0.20, 0.59, 7.5),
        ("DP_L", 0.145, 0.505, 7.5),
        ("DP_R", 0.255, 0.505, 7.5),
        ("LS", 0.357, 0.704, 14.0),
        ("RS", 0.642, 0.704, 14.0),
        ("Y", 0.80, 0.39, 8.5),
        ("A", 0.80, 0.62, 8.5),
        ("X", 0.725, 0.505, 8.5),
        ("B", 0.875, 0.505, 8.5),
    ];
    const XB_SPOTS: [(&str, f32, f32, f32); 16] = [
        ("LT", 0.20, 0.06, 9.0),
        ("LB", 0.20, 0.14, 9.5),
        ("RT", 0.79, 0.06, 9.0),
        ("RB", 0.79, 0.14, 9.5),
        ("LS", 0.230, 0.438, 14.0),
        ("VIEW", 0.425, 0.44, 8.0),
        ("MENU", 0.575, 0.44, 8.0),
        ("DP_UP", 0.36, 0.61, 7.5),
        ("DP_D", 0.36, 0.75, 7.5),
        ("DP_L", 0.305, 0.68, 7.5),
        ("DP_R", 0.415, 0.68, 7.5),
        ("Y", 0.77, 0.325, 8.5),
        ("A", 0.77, 0.54, 8.5),
        ("X", 0.695, 0.43, 8.5),
        ("B", 0.84, 0.43, 8.5),
        ("RS", 0.636, 0.678, 14.0),
    ];
    const XB360_SPOTS: [(&str, f32, f32, f32); 16] = [
        ("LT", 0.22, 0.07, 9.0),
        ("LB", 0.24, 0.16, 9.5),
        ("RT", 0.80, 0.07, 9.0),
        ("RB", 0.775, 0.16, 9.5),
        ("LS", 0.205, 0.500, 14.0),
        ("VIEW", 0.39, 0.515, 8.0),
        ("MENU", 0.61, 0.515, 8.0),
        ("DP_UP", 0.345, 0.67, 7.5),
        ("DP_D", 0.345, 0.80, 7.5),
        ("DP_L", 0.295, 0.735, 7.5),
        ("DP_R", 0.395, 0.735, 7.5),
        ("Y", 0.815, 0.385, 8.5),
        ("A", 0.815, 0.61, 8.5),
        ("X", 0.73, 0.50, 8.5),
        ("B", 0.895, 0.50, 8.5),
        ("RS", 0.648, 0.735, 14.0),
    ];

    let spots = match layout {
        ControllerLayout::DualShock4 => &PS4_SPOTS,
        ControllerLayout::XboxSeries => &XB_SPOTS,
        ControllerLayout::Xbox360 => &XB360_SPOTS,
        _ => &PS5_SPOTS,
    };

    let mut hit = None;
    let p = ui.painter();
    let eff_active = match active {
        Some("L3") => Some("LS"),
        Some("R3") => Some("RS"),
        other => other,
    };

    for &(id, u, v, rad) in spots {
        let pos = Pos2::new(img_rect.left() + img_rect.width() * u, img_rect.top() + img_rect.height() * v);
        let rr = Rect::from_center_size(pos, Vec2::splat(rad * 2.2));
        let resp = ui.interact(rr, ui.id().with(("pad_spot", id)), Sense::click());
        let sel = eff_active == Some(id);
        if sel {
            p.circle_filled(pos, rad + 3.0, pal.pink.gamma_multiply(0.32));
            p.circle_stroke(pos, rad + 3.0, Stroke::new(2.0_f32, pal.cyan));
            p.circle_stroke(pos, rad + 6.0, Stroke::new(1.2_f32, pal.pink.gamma_multiply(0.75)));
        } else if resp.hovered() {
            p.circle_filled(pos, rad + 2.0, pal.cyan.gamma_multiply(0.22));
            p.circle_stroke(pos, rad + 2.0, Stroke::new(1.5_f32, pal.cyan));
        } else {
            p.circle_stroke(pos, rad, Stroke::new(0.8_f32, pal.cyan.gamma_multiply(0.18)));
        }
        if resp.clicked() {
            hit = Some(id.to_owned());
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies Standard preset matches authentic game bindings and presets differ cleanly.
    #[test]
    fn controller_presets_are_accurate_and_distinct() {
        let empty = BTreeMap::new();
        assert_eq!(resolve_action(BindContext::OnFoot, "A", 0, &empty), "SPRINT");
        assert_eq!(resolve_action(BindContext::OnFoot, "X", 0, &empty), "JUMP / CLIMB");
        assert_eq!(resolve_action(BindContext::OnFoot, "B", 0, &empty), "RELOAD / MELEE");
        assert_eq!(resolve_action(BindContext::OnFoot, "Y", 0, &empty), "ENTER VEHICLE");
        assert_eq!(resolve_action(BindContext::OnFoot, "L3", 0, &empty), "CROUCH / STEALTH");
        assert_eq!(resolve_action(BindContext::OnFoot, "LB", 0, &empty), "WEAPON WHEEL");
        assert_eq!(resolve_action(BindContext::OnFoot, "RB", 0, &empty), "COVER");

        assert_eq!(resolve_action(BindContext::OnFoot, "L3", 1, &empty), "SPRINT");
        assert_eq!(resolve_action(BindContext::OnFoot, "A", 1, &empty), "CROUCH / STEALTH");
        assert_eq!(resolve_action(BindContext::LandWaterVehicles, "RB", 1, &empty), "HANDBRAKE");

        assert_eq!(resolve_action(BindContext::OnFoot, "LB", 2, &empty), "AIM / INTERACT");
        assert_eq!(resolve_action(BindContext::OnFoot, "RB", 2, &empty), "SHOOT");
        assert_eq!(resolve_action(BindContext::LandWaterVehicles, "RB", 2, &empty), "ACCELERATE");

        assert_eq!(resolve_action(BindContext::OnFoot, "RS", 3, &empty), "MOVE");
        assert_eq!(resolve_action(BindContext::OnFoot, "LS", 3, &empty), "LOOK");
        assert_eq!(resolve_action(BindContext::OnFoot, "R3", 3, &empty), "CROUCH / STEALTH");

        let mut custom = BTreeMap::new();
        custom.insert("On Foot:A".to_owned(), "JUMP / CLIMB".to_owned());
        assert_eq!(resolve_action(BindContext::OnFoot, "A", 0, &custom), "SPRINT");
        assert_eq!(resolve_action(BindContext::OnFoot, "A", CUSTOM_SCHEME_IDX, &custom), "JUMP / CLIMB");
    }
}
