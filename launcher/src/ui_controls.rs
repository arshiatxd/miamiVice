use egui::{
    Align, Color32, CornerRadius, Key, Layout, Margin, PointerButton, RichText, Stroke, Ui, Vec2,
};

use crate::config::{
    ActionBind, BindContext, BindTrigger, ControlsMode, KeybindConfig, LauncherConfig,
};
use crate::controller::{ControllerLayout, draw_controller_stage};
use crate::theme::{
    Palette, console_subtabs, helper_text, rounded_card, save_apply_btn, soft_btn,
};

// --- Controls & Keybinds Panel ---
/// Renders interactive Controller diagram mapping, Keyboard/Mouse multi-context binds, and sensitivity.
pub fn draw_controls_panel(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    ctx_tab: &mut BindContext,
    ctrl_subtab: &mut usize,
    controller_layout: &mut ControllerLayout,
    detected_controller: ControllerLayout,
    controller_auto_follow: &mut bool,
    ctrl_tex: &[egui::TextureHandle],
    selected_pad_btn: &mut Option<String>,
    capturing_bind: &mut Option<String>,
    on_save_apply: &mut bool,
    toast_out: &mut Option<String>,
) {
    if let Some(target_id) = capturing_bind.clone()
        && let Some(captured) = poll_captured_input(ui.ctx())
    {
        if captured == "__CANCEL__" {
            *capturing_bind = None;
        } else {
            apply_captured_token(&mut cfg.keybinds, &target_id, &captured);
            *capturing_bind = None;
            *toast_out = Some(format!("Bound {captured} cleanly (click Save & Apply to write controls.ini)."));
        }
    }

    rounded_card(ui, pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            console_subtabs(ui, pal, &["CONTROLLER", "KEYBOARD & MOUSE", "SENSITIVITY & HOTKEYS"], ctrl_subtab);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(save_apply_btn(pal)).clicked() {
                    *on_save_apply = true;
                }
            });
        });

        ui.add_space(10.0);
        match *ctrl_subtab {
            0 => draw_controller_stage(
                ui,
                pal,
                cfg,
                controller_layout,
                detected_controller,
                controller_auto_follow,
                ctrl_tex,
                ctx_tab,
                selected_pad_btn,
                toast_out,
            ),
            1 => draw_kbm_table(ui, pal, cfg, ctx_tab, capturing_bind, toast_out),
            _ => draw_sensitivity_and_hotkeys(ui, pal, cfg),
        }
    });
}

/// Renders categorized Keyboard & Mouse bindings with Press / Tap / Hold double-action triggers.
fn draw_kbm_table(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    ctx_tab: &mut BindContext,
    capturing_bind: &mut Option<String>,
    toast_out: &mut Option<String>,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Multi-Context Keyboard & Mouse Keybinds (Press / Tap / Hold)")
                .size(14.0)
                .strong()
                .color(pal.pink),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(soft_btn("Reset Defaults", pal)).clicked() {
                cfg.keybinds = KeybindConfig::defaults();
                *capturing_bind = None;
                *toast_out = Some("Reset all keybinds to defaults.".into());
            }
        });
    });
    helper_text(
        ui,
        pal,
        "Click any key slot to capture a key or mouse button (Esc cancels), and choose Press, Tap, or Hold for dual-purpose actions.",
    );

    ui.horizontal_wrapped(|ui| {
        for &bctx in &BindContext::ALL {
            let sel = *ctx_tab == bctx;
            let btn = egui::Button::new(
                RichText::new(bctx.label())
                    .size(12.0)
                    .strong()
                    .color(if sel { Color32::WHITE } else { pal.text }),
            )
            .fill(if sel { pal.magenta } else { pal.card_alt })
            .stroke(Stroke::new(1.0_f32, if sel { pal.cyan } else { pal.border.gamma_multiply(0.6) }))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(104.0, 26.0));
            if ui.add(btn).clicked() {
                *ctx_tab = bctx;
                *capturing_bind = None;
            }
        }
    });
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.add_sized([172.0, 16.0], egui::Label::new(RichText::new("ACTION").size(10.5).strong().color(pal.text_muted)));
        ui.add_sized([232.0, 16.0], egui::Label::new(RichText::new("PRIMARY INPUT · MODE").size(10.5).strong().color(pal.cyan)));
        ui.add_space(10.0);
        ui.label(RichText::new("SECONDARY INPUT · MODE").size(10.5).strong().color(pal.pink));
    });
    ui.add_space(2.0);

    let kb = &mut cfg.keybinds;
    match *ctx_tab {
        BindContext::OnFoot => {
            bind_row(ui, pal, "of_fwd", "Move Forward", &mut kb.move_forward, capturing_bind);
            bind_row(ui, pal, "of_bck", "Move Backward", &mut kb.move_back, capturing_bind);
            bind_row(ui, pal, "of_lft", "Strafe Left", &mut kb.move_left, capturing_bind);
            bind_row(ui, pal, "of_rgt", "Strafe Right", &mut kb.move_right, capturing_bind);
            bind_row(ui, pal, "of_spr", "Sprint / Dodge", &mut kb.sprint, capturing_bind);
            bind_row(ui, pal, "of_jmp", "Jump / Climb", &mut kb.jump, capturing_bind);
            bind_row(ui, pal, "of_crh", "Crouch / Stealth", &mut kb.crouch_stealth, capturing_bind);
            bind_row(ui, pal, "of_rst", "Rest / Sit Action", &mut kb.rest, capturing_bind);
            bind_row(ui, pal, "of_ent", "Enter / Exit Vehicle", &mut kb.enter_vehicle, capturing_bind);
            bind_row(ui, pal, "of_int", "Interact (NPCs / World)", &mut kb.interact, capturing_bind);
            bind_row(ui, pal, "of_cov", "Take Cover", &mut kb.cover, capturing_bind);
            bind_row(ui, pal, "of_hol", "Holster / Draw Weapon", &mut kb.holster, capturing_bind);
            bind_row(ui, pal, "of_wnk", "Waink App", &mut kb.waink_app, capturing_bind);
            bind_row(ui, pal, "of_rad", "Radio Menu", &mut kb.radio_menu, capturing_bind);
            bind_row(ui, pal, "of_qnv", "Quick Navigation", &mut kb.quick_nav, capturing_bind);
            bind_row(ui, pal, "of_prt", "Partner Menu", &mut kb.partner_menu, capturing_bind);
            bind_row(ui, pal, "of_det", "Detonate Explosives", &mut kb.detonate_explosives, capturing_bind);
            bind_row(ui, pal, "of_phn", "Cellphone", &mut kb.cellphone, capturing_bind);
        }
        BindContext::Aiming => {
            bind_row(ui, pal, "am_aim", "Aim / Focus", &mut kb.aim, capturing_bind);
            bind_row(ui, pal, "am_fir", "Fire / Attack", &mut kb.fire, capturing_bind);
            bind_row(ui, pal, "am_whl", "Weapon Wheel", &mut kb.weapon_wheel, capturing_bind);
            bind_row(ui, pal, "am_spc", "Special Ability", &mut kb.special_ability, capturing_bind);
            bind_row(ui, pal, "am_cov", "Snap to Cover", &mut kb.cover, capturing_bind);
            bind_row(ui, pal, "am_rel", "Reload Weapon", &mut kb.reload, capturing_bind);
        }
        BindContext::Melee => {
            bind_row(ui, pal, "ml_str", "Strike / Combo", &mut kb.melee_strike, capturing_bind);
            bind_row(ui, pal, "ml_blk", "Block / Counter", &mut kb.melee_block, capturing_bind);
            bind_row(ui, pal, "ml_ddg", "Dodge Roll", &mut kb.melee_dodge, capturing_bind);
            bind_row(ui, pal, "ml_grp", "Grapple / Shove", &mut kb.melee_grapple, capturing_bind);
            bind_row(ui, pal, "of_mel", "Quick Finisher", &mut kb.melee, capturing_bind);
        }
        BindContext::LandWaterVehicles => {
            bind_row(ui, pal, "vh_acc", "Throttle / Accelerate", &mut kb.drive_accel, capturing_bind);
            bind_row(ui, pal, "vh_brk", "Brake / Reverse", &mut kb.drive_brake, capturing_bind);
            bind_row(ui, pal, "vh_stl", "Steer Left", &mut kb.steer_left, capturing_bind);
            bind_row(ui, pal, "vh_str", "Steer Right", &mut kb.steer_right, capturing_bind);
            bind_row(ui, pal, "vh_hnd", "Handbrake", &mut kb.handbrake, capturing_bind);
            bind_row(ui, pal, "vh_ent", "Exit / Enter Vehicle", &mut kb.enter_vehicle, capturing_bind);
            bind_row(ui, pal, "vh_npc", "Aim / Interact NPCs in Car", &mut kb.veh_aim_npc, capturing_bind);
            bind_row(ui, pal, "vh_drv", "Fire Drive-By Weapon", &mut kb.veh_fire_driveby, capturing_bind);
            bind_row(ui, pal, "vh_dck", "Duck Inside Vehicle", &mut kb.veh_duck, capturing_bind);
            bind_row(ui, pal, "vh_hrn", "Horn / Siren", &mut kb.horn, capturing_bind);
            bind_row(ui, pal, "vh_hdl", "Toggle Headlights", &mut kb.veh_headlights, capturing_bind);
            bind_row(ui, pal, "vh_rad", "Radio Wheel", &mut kb.radio_wheel, capturing_bind);
            bind_row(ui, pal, "vh_lbk", "Look Behind (Vehicle)", &mut kb.look_behind_veh, capturing_bind);
        }
        BindContext::Aircraft => {
            bind_row(ui, pal, "ar_tup", "Aircraft Throttle Up", &mut kb.air_throttle_up, capturing_bind);
            bind_row(ui, pal, "ar_tdn", "Aircraft Throttle Down", &mut kb.air_throttle_down, capturing_bind);
            bind_row(ui, pal, "ar_ywl", "Yaw / Rudder Left", &mut kb.air_yaw_left, capturing_bind);
            bind_row(ui, pal, "ar_ywr", "Yaw / Rudder Right", &mut kb.air_yaw_right, capturing_bind);
            bind_row(ui, pal, "ar_lgr", "Toggle Landing Gear", &mut kb.air_landing_gear, capturing_bind);
            bind_row(ui, pal, "ar_cnt", "Countermeasures / Flares", &mut kb.air_countermeasures, capturing_bind);
        }
        BindContext::CameraMenu => {
            bind_row(ui, pal, "cm_cam", "Cycle Camera Angle", &mut kb.camera_mode, capturing_bind);
            bind_row(ui, pal, "cm_lbk", "Look Behind", &mut kb.look_behind, capturing_bind);
            bind_row(ui, pal, "cm_pau", "Pause Menu", &mut kb.pause_menu, capturing_bind);
            bind_row(ui, pal, "cm_map", "Open World Map", &mut kb.map_shortcut, capturing_bind);
            bind_row(ui, pal, "cm_phn", "Open Phone / Waink", &mut kb.phone, capturing_bind);
            bind_row(ui, pal, "cm_acc", "Menu Confirm", &mut kb.accept, capturing_bind);
            bind_row(ui, pal, "cm_bck", "Menu Back / Cancel", &mut kb.back_cancel, capturing_bind);
        }
    }
}

/// Renders input device priority, sensitivity sliders, and in-game overlay hotkeys.
fn draw_sensitivity_and_hotkeys(ui: &mut Ui, pal: &Palette, cfg: &mut LauncherConfig) {
    ui.label(RichText::new("Input Device & Sensitivity").size(14.0).strong().color(pal.pink));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Input Priority").color(pal.text_muted));
        egui::ComboBox::from_id_salt("ctrl_mode_v5")
            .width(240.0)
            .selected_text(cfg.controls_mode.label())
            .show_ui(ui, |ui| {
                for m in [ControlsMode::Auto, ControlsMode::KeyboardMouse, ControlsMode::GamepadOnly] {
                    ui.selectable_value(&mut cfg.controls_mode, m, m.label());
                }
            });
    });
    if cfg.controls_mode == ControlsMode::KeyboardMouse {
        ui.checkbox(&mut cfg.use_both_inputs, "Keep Controller active alongside Keyboard & Mouse");
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Mouse Sensitivity").color(pal.text_muted));
        ui.add(egui::Slider::new(&mut cfg.mouse_sensitivity, 0.25..=3.0).step_by(0.05));
        ui.add_space(16.0);
        ui.label(RichText::new("Stick Deadzone").color(pal.text_muted));
        ui.add(egui::Slider::new(&mut cfg.gamepad_deadzone, 0.02..=0.25).step_by(0.01));
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut cfg.invert_y, "Invert Mouse Y-Axis");
        ui.checkbox(&mut cfg.gamepad_vibration, "Gamepad Vibration");
        ui.checkbox(&mut cfg.keybinds.scroll_weapons, "Scroll Wheel Cycles Weapons");
        ui.checkbox(&mut cfg.keybinds.drive_ws_triggers, "W/S Drive Triggers");
        ui.checkbox(&mut cfg.keybinds.vehicle_auto_center, "Vehicle Camera Auto-Center");
    });

    ui.add_space(14.0);
    ui.label(RichText::new("In-Game Overlays & Hotkeys").size(14.0).strong().color(pal.pink));
    ui.add_space(6.0);
    for (key, desc) in [
        ("F1", "Open / Close MiamiVice In-Game Settings Overlay"),
        ("F2", "Toggle In-Game Mod Menu Overlay (enable in Others tab)"),
        ("F3", "Toggle Performance & Frame Generation HUD"),
        ("F7", "Toggle First-Person Camera Mode"),
        ("F8", "Cycle Vehicle Camera Auto-Center (Off / Auto / On)"),
        ("Alt + Enter", "Safe Borderless Fullscreen Toggle"),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized([100.0, 20.0], egui::Label::new(RichText::new(key).strong().color(pal.cyan)));
            ui.label(RichText::new(desc).color(pal.text));
        });
    }
}

/// Renders one keybind row with independent Press/Tap/Hold pills next to Primary and Secondary inputs.
fn bind_row(
    ui: &mut Ui,
    pal: &Palette,
    id_prefix: &str,
    label: &str,
    bind: &mut ActionBind,
    capturing_bind: &mut Option<String>,
) {
    let row_w = ui.available_width();
    egui::Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.42))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.32)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.set_min_width((row_w - 22.0).max(200.0));
            ui.horizontal(|ui| {
                ui.add_sized([172.0, 22.0], egui::Label::new(RichText::new(label).size(12.5).color(pal.text)));
                draw_key_slot_with_mode(
                    ui,
                    pal,
                    &format!("{id_prefix}:p"),
                    &mut bind.primary,
                    &mut bind.trigger,
                    "(Unbound)",
                    true,
                    capturing_bind,
                );
                ui.add_space(10.0);
                let has_sec = !bind.secondary.is_empty();
                draw_key_slot_with_mode(
                    ui,
                    pal,
                    &format!("{id_prefix}:s"),
                    &mut bind.secondary,
                    &mut bind.secondary_trigger,
                    "+ Alt Key",
                    has_sec,
                    capturing_bind,
                );
            });
        });
    ui.add_space(3.0);
}

/// Renders one key capture button paired directly with its Press, Tap, and Hold mode pills.
fn draw_key_slot_with_mode(
    ui: &mut Ui,
    pal: &Palette,
    slot_id: &str,
    key_val: &mut String,
    trigger: &mut BindTrigger,
    empty_label: &str,
    active_slot: bool,
    capturing_bind: &mut Option<String>,
) {
    let capturing = capturing_bind.as_deref() == Some(slot_id);
    let txt = if capturing {
        "Press Key...".to_owned()
    } else if key_val.is_empty() {
        empty_label.to_owned()
    } else {
        key_val.clone()
    };
    let txt_col = if capturing {
        pal.cyan
    } else if key_val.is_empty() {
        pal.text_muted
    } else {
        pal.text
    };
    let btn = egui::Button::new(RichText::new(txt).size(11.5).color(txt_col))
        .fill(if capturing { pal.magenta.gamma_multiply(0.45) } else { pal.card })
        .stroke(Stroke::new(1.0_f32, if capturing { pal.cyan } else { pal.border.gamma_multiply(0.75) }))
        .min_size(Vec2::new(98.0, 23.0))
        .corner_radius(CornerRadius::same(5));
    let resp = ui.add(btn).on_hover_text("Click to capture input · Right-click to clear");
    if resp.clicked() {
        *capturing_bind = Some(slot_id.to_owned());
    }
    if resp.secondary_clicked() {
        key_val.clear();
        if capturing {
            *capturing_bind = None;
        }
    }
    ui.spacing_mut().item_spacing.x = 3.0;
    for trig in BindTrigger::ALL {
        let on = *trigger == trig;
        let dim = if active_slot || capturing { 1.0 } else { 0.55 };
        let pill = egui::Button::new(
            RichText::new(trig.label())
                .size(10.5)
                .strong()
                .color(if on { Color32::WHITE } else { pal.text_muted }.gamma_multiply(dim)),
        )
        .fill(if on { pal.pink.gamma_multiply(dim) } else { pal.bg_sidebar })
        .stroke(Stroke::new(1.0_f32, if on { pal.cyan.gamma_multiply(dim) } else { pal.border.gamma_multiply(0.45) }))
        .min_size(Vec2::new(40.0, 22.0))
        .corner_radius(CornerRadius::same(4));
        if ui.add(pill).clicked() {
            *trigger = trig;
        }
    }
}

/// Applies a newly captured key or mouse token to its matching ActionBind field.
fn apply_captured_token(kb: &mut KeybindConfig, target_id: &str, token: &str) {
    let Some((key, slot)) = target_id.split_once(':') else {
        return;
    };
    let field: Option<&mut ActionBind> = match key {
        "of_fwd" => Some(&mut kb.move_forward),
        "of_bck" => Some(&mut kb.move_back),
        "of_lft" => Some(&mut kb.move_left),
        "of_rgt" => Some(&mut kb.move_right),
        "of_spr" => Some(&mut kb.sprint),
        "of_jmp" => Some(&mut kb.jump),
        "of_crh" => Some(&mut kb.crouch_stealth),
        "of_rst" => Some(&mut kb.rest),
        "of_ent" | "vh_ent" => Some(&mut kb.enter_vehicle),
        "of_int" => Some(&mut kb.interact),
        "of_cov" | "am_cov" => Some(&mut kb.cover),
        "of_hol" => Some(&mut kb.holster),
        "of_wnk" => Some(&mut kb.waink_app),
        "of_rad" => Some(&mut kb.radio_menu),
        "of_qnv" => Some(&mut kb.quick_nav),
        "of_prt" => Some(&mut kb.partner_menu),
        "of_det" => Some(&mut kb.detonate_explosives),
        "of_phn" => Some(&mut kb.cellphone),
        "of_mel" => Some(&mut kb.melee),
        "vh_acc" => Some(&mut kb.drive_accel),
        "vh_brk" => Some(&mut kb.drive_brake),
        "vh_stl" => Some(&mut kb.steer_left),
        "vh_str" => Some(&mut kb.steer_right),
        "vh_hnd" => Some(&mut kb.handbrake),
        "vh_npc" => Some(&mut kb.veh_aim_npc),
        "vh_drv" => Some(&mut kb.veh_fire_driveby),
        "vh_dck" => Some(&mut kb.veh_duck),
        "vh_hrn" => Some(&mut kb.horn),
        "vh_hdl" => Some(&mut kb.veh_headlights),
        "vh_rad" => Some(&mut kb.radio_wheel),
        "vh_lbk" => Some(&mut kb.look_behind_veh),
        "am_aim" => Some(&mut kb.aim),
        "am_fir" => Some(&mut kb.fire),
        "am_whl" => Some(&mut kb.weapon_wheel),
        "am_spc" => Some(&mut kb.special_ability),
        "am_rel" => Some(&mut kb.reload),
        "ml_str" => Some(&mut kb.melee_strike),
        "ml_blk" => Some(&mut kb.melee_block),
        "ml_ddg" => Some(&mut kb.melee_dodge),
        "ml_grp" => Some(&mut kb.melee_grapple),
        "ar_tup" => Some(&mut kb.air_throttle_up),
        "ar_tdn" => Some(&mut kb.air_throttle_down),
        "ar_ywl" => Some(&mut kb.air_yaw_left),
        "ar_ywr" => Some(&mut kb.air_yaw_right),
        "ar_lgr" => Some(&mut kb.air_landing_gear),
        "ar_cnt" => Some(&mut kb.air_countermeasures),
        "cm_cam" => Some(&mut kb.camera_mode),
        "cm_lbk" => Some(&mut kb.look_behind),
        "cm_pau" => Some(&mut kb.pause_menu),
        "cm_map" => Some(&mut kb.map_shortcut),
        "cm_phn" => Some(&mut kb.phone),
        "cm_acc" => Some(&mut kb.accept),
        "cm_bck" => Some(&mut kb.back_cancel),
        _ => None,
    };
    if let Some(b) = field {
        if slot == "s" {
            b.secondary = token.to_owned();
        } else {
            b.primary = token.to_owned();
        }
    }
}

/// Polls active egui input events for the next pressed key or mouse button.
fn poll_captured_input(ctx: &egui::Context) -> Option<String> {
    ctx.input(|i| {
        if i.key_pressed(Key::Escape) {
            return Some("__CANCEL__".to_owned());
        }
        if i.pointer.button_pressed(PointerButton::Secondary) {
            return Some("MouseRight".to_owned());
        }
        if i.pointer.button_pressed(PointerButton::Middle) {
            return Some("MouseMiddle".to_owned());
        }
        if i.pointer.button_pressed(PointerButton::Extra1) {
            return Some("MouseX1".to_owned());
        }
        if i.pointer.button_pressed(PointerButton::Extra2) {
            return Some("MouseX2".to_owned());
        }
        for ev in &i.events {
            if let egui::Event::Key { key, pressed: true, repeat: false, .. } = ev {
                if *key == Key::Escape {
                    return Some("__CANCEL__".to_owned());
                }
                if let Some(tok) = key_to_token(*key) {
                    return Some(tok.to_owned());
                }
            }
        }
        if i.modifiers.shift {
            return Some("LShift".to_owned());
        }
        if i.modifiers.ctrl {
            return Some("LControl".to_owned());
        }
        if i.modifiers.alt {
            return Some("LAlt".to_owned());
        }
        None
    })
}

/// Converts an egui Key variant into the controls.ini token string.
fn key_to_token(k: Key) -> Option<&'static str> {
    Some(match k {
        Key::A => "A", Key::B => "B", Key::C => "C", Key::D => "D", Key::E => "E",
        Key::F => "F", Key::G => "G", Key::H => "H", Key::I => "I", Key::J => "J",
        Key::K => "K", Key::L => "L", Key::M => "M", Key::N => "N", Key::O => "O",
        Key::P => "P", Key::Q => "Q", Key::R => "R", Key::S => "S", Key::T => "T",
        Key::U => "U", Key::V => "V", Key::W => "W", Key::X => "X", Key::Y => "Y",
        Key::Z => "Z",
        Key::Num0 => "0", Key::Num1 => "1", Key::Num2 => "2", Key::Num3 => "3", Key::Num4 => "4",
        Key::Num5 => "5", Key::Num6 => "6", Key::Num7 => "7", Key::Num8 => "8", Key::Num9 => "9",
        Key::Space => "Space", Key::Tab => "Tab", Key::Enter => "Enter", Key::Backspace => "Backspace",
        Key::ArrowUp => "Up", Key::ArrowDown => "Down", Key::ArrowLeft => "Left", Key::ArrowRight => "Right",
        Key::Insert => "Insert", Key::Delete => "Delete", Key::Home => "Home", Key::End => "End",
        Key::PageUp => "PageUp", Key::PageDown => "PageDown",
        Key::F1 => "F1", Key::F2 => "F2", Key::F3 => "F3", Key::F4 => "F4",
        Key::F5 => "F5", Key::F6 => "F6", Key::F7 => "F7", Key::F8 => "F8",
        Key::F9 => "F9", Key::F10 => "F10", Key::F11 => "F11", Key::F12 => "F12",
        _ => return None,
    })
}
