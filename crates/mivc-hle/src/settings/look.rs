//! Redesigned Vice Violet in-game settings menu matching the launcher UI
//! (`launcher/src/theme.rs`): centered translucent backdrop, rounded `#2E154D`

use std::sync::Arc;

use mivc_game::settings::{Page, When};
use mivc_gpu::overlay::canvas::{BODY_FACE, Canvas, Font, Rgb, TITLE_FACE, palette};
use mivc_gpu::overlay::perf::{self, HardwareSnapshot};

use crate::modules::gameinput::{mouse, padcfg};

use super::State;
use super::menu::{self, BACK, CONFIRM, DOWN, LEFT, NEXT_PAGE, PREV_PAGE, RESET, RESET_ALL, RIGHT, UP};

/// Where the cursor is in the new look.
#[derive(Default)]
pub(super) struct Place {
    tab: usize,
    /// Per tab: the row picked (an index into the tab's rows).
    row: Vec<usize>,
    /// Asking whether to reset the tab's options to their defaults.
    ask_reset: bool,
    /// Choosing a value of the row from its list (Enter opened it): the
    /// value the cursor is on.
    pub(super) choosing: Option<usize>,
    /// The last input came from a pad: its buttons are shown at the foot.
    pub(super) pad: bool,
}

/// A row of a tab: an option (an index into the state's) or a runtime control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Opt(usize),
    Style,
    Console,
    See,
    /// The size of the settings menu's text.
    Text,
    /// NVIDIA's shader heap.
    Heap,
    /// Live corner performance HUD mode (`Off` / `Compact` / `Detailed`).
    PerfMode,
    /// Built-in runtime mod / trainer status item.
    ModStatus(&'static str),
    /// Native 2-PC UDP co-op controls.
    Coop(&'static str),
    /// One of `super::extra::STARTS`.
    Start(usize),
    /// Starts the game again (two presses).
    Restart,
    /// Keyboard driving (takes effect after a restart).
    KeyboardDriving,
    // --- Pad rows (padcfg, saved to pad.ini) ---
    /// Rumble strength in percent.
    PadVibration,
    /// Stick dead zone in percent.
    PadDeadZone,
    /// A short rumble at the strength picked.
    PadTest,
    /// Which pad button presses the title's button `padcfg::BUTTONS[i]`.
    PadBind(usize),
    /// Pad binds, vibration and dead zone back to their defaults.
    PadReset,
}

struct Section {
    title: &'static str,
    fallback: &'static str,
    items: Vec<Item>,
}

struct Tab {
    name: &'static str,
    fallback: &'static str,
    sections: Vec<Section>,
}

/// The tested options' places: tab, fallback label, then sections and keys.
const LAYOUT: &[(&str, &str, &[(&str, &str, &[&str])])] = &[
    (
        "look.tab.display",
        "Display",
        &[
            ("look.section.output", "Output & Mode", &["*console", "+display_mode", "resolution", "frame_rate", "sync_interval", "+stretch"]),
            ("look.section.image", "Image", &["gamma", "exposure"]),
            ("look.section.language", "Language", &["language"]),
            ("look.section.menu", "Overlay Menu", &["*style", "*see", "*text", "*restart"]),
        ],
    ),
    (
        "look.tab.upscaling",
        "Upscaling",
        &[
            ("look.section.upscaler", "Super Resolution", &["upscaler", "scaling_mode", "upscaler_mode", "upscaler_sharpening"]),
            ("look.section.dlss_fx", "DLSS 5 & Ray Reconstruction", &["ray_reconstruction", "neural_rendering", "neural_rendering_scale", "neural_rendering_intensity"]),
            ("look.section.detail", "Detail & Preset", &["taa", "+graphics_preset"]),
        ],
    ),
    (
        "look.tab.frames",
        "Frames",
        &[
            ("look.section.generation", "Frame Generation", &["frame_generation", "frame_generator", "+fg_backend"]),
            ("look.section.compat", "Compatibility", &["+mfg_unlocker"]),
            ("look.section.latency", "Low Latency", &["reflex", "frame_warp", "frame_warp_reach"]),
            ("look.section.blur", "Motion Blur", &["motion_blur", "motion_blur_limit", "motion_blur_scale"]),
        ],
    ),
    (
        "look.tab.controls",
        "Controls",
        &[
            ("look.section.mouse", "Mouse", &["+sensitivity", "+invert_y", "+wheel_invert"]),
            ("look.section.camera", "Camera", &["first_person", "+vehicle_auto_center"]),
            ("look.section.vehicle", "Vehicle", &["*keyboard_driving"]),
            // Gamepad: the launcher's pad options, then the pad's own rows (padcfg; binds and reset added in `tabs`).
            ("look.section.pad", "Gamepad", &["+controls", "+prompts", "+ds_triggers", "*pad_vibration", "*pad_dead_zone", "*pad_test"]),
        ],
    ),
    (
        "look.tab.hud",
        "HUD",
        &[("look.section.indicators", "Performance & Diagnostics", &["*perf_mode", "+perf_overlay", "+advisor"])],
    ),
    (
        "look.tab.memory",
        "Memory",
        &[("look.section.memory", "Memory & Driver Heap", &["texture_detail", "+stream_budget", "+card_budget", "*heap", "nvapi_cvv"])],
    ),
    (
        "look.tab.mods",
        "Mods",
        &[("look.section.mods", "Runtime QoL & Mods", &["*mod_direct_cam", "*mod_map_mouse", "*mod_bridge"])],
    ),
    (
        "look.tab.coop",
        "Co-op",
        &[(
            "look.section.coop_session",
            "Online Co-op (2-PC UDP)",
            &[
                "*coop_status",
                "*coop_host",
                "*coop_join_clip",
                "*coop_join_lan",
                "*coop_copy_invite",
                "*coop_copy_lan",
                "*coop_reunite",
                "*coop_sync_world",
                "*coop_pvp",
            ],
        )],
    ),
    (
        "look.tab.performance",
        "Performance",
        &[("look.section.world_draws", "World density & draws", &["draw_scale", "crowd_density", "traffic_density"])],
    ),
];

/// The untested options' tabs, by their keys.
const UNTESTED_TABS: [(&str, &str); 4] = [
    ("look.tab.quality", "Quality"),
    ("look.tab.shadows", "Shadows"),
    ("look.tab.textures", "Textures"),
    ("look.tab.water", "Water"),
];

fn untested_tab(key: &str) -> usize {
    if key.contains("shadow") || key.starts_with("rt_") {
        1
    } else if key.starts_with("water") || key.starts_with("volumetrics") {
        3
    } else if key.starts_with("tex_")
        || key.contains("lod")
        || key.contains("texture")
        || key.contains("mip")
        || key.contains("cull")
        || key.contains("decoration")
    {
        2
    } else {
        0
    }
}

/// The tabs with every option assigned.
fn tabs(s: &State) -> Vec<Tab> {
    let find = |key: &str| s.opts.iter().position(|o| o.def.key == key);
    let mut placed = vec![false; s.opts.len()];
    let mut tabs: Vec<Tab> = LAYOUT
        .iter()
        .map(|(name, fallback, sections)| Tab {
            name,
            fallback,
            sections: sections
                .iter()
                .map(|(title, title_fallback, keys)| Section {
                    title,
                    fallback: title_fallback,
                    items: keys
                        .iter()
                        .filter_map(|&k| match k {
                            "*style" => Some(Item::Style),
                            "*see" => Some(Item::See),
                            "*text" => Some(Item::Text),
                            "*heap" => Some(Item::Heap),
                            "*restart" => Some(Item::Restart),
                            "*keyboard_driving" => Some(Item::KeyboardDriving),
                            "*console" => Some(Item::Console),
                            "*perf_mode" => Some(Item::PerfMode),
                            "*mod_direct_cam" => Some(Item::ModStatus("direct_cam")),
                            "*mod_map_mouse" => Some(Item::ModStatus("map_mouse")),
                            "*mod_bridge" => Some(Item::ModStatus("bridge")),
                            "*coop_status" => Some(Item::Coop("status")),
                            "*coop_host" => Some(Item::Coop("host")),
                            "*coop_join_clip" => Some(Item::Coop("join_clip")),
                            "*coop_join_lan" => Some(Item::Coop("join_lan")),
                            "*coop_copy_invite" => Some(Item::Coop("copy_invite")),
                            "*coop_copy_lan" => Some(Item::Coop("copy_lan")),
                            "*coop_reunite" => Some(Item::Coop("reunite")),
                            "*coop_sync_world" => Some(Item::Coop("sync_world")),
                            "*coop_pvp" => Some(Item::Coop("pvp")),
                            "*pad_vibration" => Some(Item::PadVibration),
                            "*pad_dead_zone" => Some(Item::PadDeadZone),
                            "*pad_test" => Some(Item::PadTest),
                            _ if k.starts_with('+') => super::extra::start(&k[1..]).map(Item::Start),
                            _ => {
                                let o = find(k).filter(|&o| s.opts[o].def.page == Page::Picture)?;
                                placed[o] = true;
                                Some(Item::Opt(o))
                            }
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    // --- Pad binds ---
    // One row per pad button the title gets, then the pad reset, at the end of the Gamepad section.
    for sec in tabs.iter_mut().flat_map(|tab| tab.sections.iter_mut()).filter(|sec| sec.title == "look.section.pad") {
        sec.items.extend((0..padcfg::BUTTONS.len()).map(Item::PadBind));
        sec.items.push(Item::PadReset);
    }
    // Tested options this layout does not explicitly list go under "Other" on the first tab.
    let other: Vec<Item> = (0..s.opts.len())
        .filter(|&o| !placed[o] && s.opts[o].def.page == Page::Picture)
        .map(Item::Opt)
        .collect();
    tabs[0].sections.push(Section { title: "look.section.other", fallback: "Other", items: other });
    let mut untested: Vec<Vec<Item>> = vec![Vec::new(); UNTESTED_TABS.len()];
    for (o, opt) in s.opts.iter().enumerate() {
        if opt.def.page == Page::Untested {
            untested[untested_tab(opt.def.key)].push(Item::Opt(o));
        }
    }
    for (&(name, fallback), items) in UNTESTED_TABS.iter().zip(untested) {
        tabs.push(Tab {
            name,
            fallback,
            sections: vec![Section { title: "look.section.untested", fallback: "Untested", items }],
        });
    }
    for t in &mut tabs {
        t.sections.retain(|s| !s.items.is_empty());
    }
    tabs.retain(|t| !t.sections.is_empty());
    tabs
}

fn rows(tab: &Tab) -> Vec<Item> {
    tab.sections.iter().flat_map(|s| s.items.iter().copied()).collect()
}

fn t(key: &str) -> &str {
    mivc_core::i18n::text(key)
}

fn t_or<'a>(key: &str, fallback: &'a str) -> &'a str {
    mivc_core::i18n::lookup(key).unwrap_or(fallback)
}

const PERF_MODES: [perf::Mode; 3] = [perf::Mode::Hidden, perf::Mode::Compact, perf::Mode::Detailed];

fn perf_mode_name(mode: perf::Mode) -> &'static str {
    match mode {
        perf::Mode::Hidden => t("menu.choice.off"),
        perf::Mode::Compact => t("look.perf_mode.compact"),
        perf::Mode::Detailed => t("look.perf_mode.detailed"),
    }
}

/// How many values a row has and the index of its current value; `None` if fixed/action-only.
fn values_of(s: &State, item: &Item) -> Option<(usize, usize)> {
    match *item {
        Item::Opt(o) if s.opts[o].env.is_none() => {
            Some((s.opts[o].def.choices.len() + 1, menu::index(s.opts[o].wanted)))
        }
        Item::Style => Some((2, usize::from(menu::classic(s)))),
        Item::Text => Some((TEXTS.len(), TEXTS.iter().position(|t| t.0 == text_size(s).0).unwrap_or(0))),
        Item::Heap => {
            let now = super::extra::asked().or(super::extra::heap().flatten());
            Some((super::extra::HEAPS.len(), super::extra::HEAPS.iter().position(|&mb| Some(mb) == now).unwrap_or(0)))
        }
        Item::PerfMode => {
            let now = perf::mode();
            Some((PERF_MODES.len(), PERF_MODES.iter().position(|&m| m == now).unwrap_or(0)))
        }
        Item::Start(i) if !super::extra::fixed(i) => {
            Some((super::extra::STARTS[i].values.len(), super::extra::current(s, i)))
        }
        Item::See => Some((menu::SEES.len(), menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(0))),
        Item::Console if !menu::console_fixed() => Some((2, usize::from(menu::series_s(s)))),
        Item::KeyboardDriving => Some((2, usize::from(mouse::keyboard_driving_wanted()))),
        // --- Pad rows: their values open as a list ---
        Item::PadVibration => Some((padcfg::VIBRATIONS.len(), vibration_index())),
        Item::PadDeadZone => Some((padcfg::DEAD_ZONES.len(), dead_zone_index())),
        _ => None,
    }
}

// --- Pad rows: list positions, rows and help cards ---

/// Where the pad's vibration stands in `padcfg::VIBRATIONS`.
fn vibration_index() -> usize {
    padcfg::VIBRATIONS.iter().position(|&v| v == padcfg::vibration()).unwrap_or(4)
}

/// Where the pad's dead zone stands in `padcfg::DEAD_ZONES`.
fn dead_zone_index() -> usize {
    padcfg::DEAD_ZONES.iter().position(|&v| v == padcfg::dead_zone()).unwrap_or(0)
}

/// The value shown on a pad row that runs an action.
const PAD_ACTION: &str = "A / Enter";

/// A pad row as the list shows it.
fn pad_line(s: &State, item: Item) -> Line {
    let (label, value, values): (String, String, Vec<String>) = match item {
        Item::PadVibration => (
            t("controls.pad.vibration.label").to_owned(),
            format!("{}%", padcfg::vibration()),
            padcfg::VIBRATIONS.iter().map(|v| format!("{v}%")).collect(),
        ),
        Item::PadDeadZone => (
            t("controls.pad.dead_zone.label").to_owned(),
            menu::dead_zone_text(padcfg::dead_zone()),
            padcfg::DEAD_ZONES.iter().map(|&v| menu::dead_zone_text(v)).collect(),
        ),
        Item::PadBind(i) => {
            // While a bind waits the row says so; else the pad button that presses it.
            let value = if menu::pad_bind_target(s) == Some(i) {
                t("controls.pad.bind.waiting").to_owned()
            } else {
                padcfg::name(padcfg::bound(i)).to_owned()
            };
            (menu::pad_bind_label(i), value.clone(), vec![value])
        }
        Item::PadTest => (t("controls.pad.test.label").to_owned(), PAD_ACTION.to_owned(), vec![PAD_ACTION.to_owned()]),
        _ => (t("controls.pad.reset.label").to_owned(), PAD_ACTION.to_owned(), vec![PAD_ACTION.to_owned()]),
    };
    Line::Row { label, value, values, control: Control::Choice, dim: false, env_locked: false, pending: false }
}

/// A help card: title, text, value, state line, when tag, choices, notes.
type Help = (String, String, String, String, Option<(String, bool)>, Vec<(String, bool)>, Vec<String>);

/// The help card of a pad row.
fn pad_help(item: Item) -> Help {
    let effect = t("controls.pad.effect").to_owned();
    let now = Some((t("look.tag.now").to_owned(), true));
    let action = Some((t("look.tag.action").to_owned(), false));
    match item {
        Item::PadVibration => {
            let v = padcfg::vibration();
            let choices = padcfg::VIBRATIONS.iter().map(|&x| (format!("{x}%"), x == v)).collect();
            let (label, about) = (t("controls.pad.vibration.label"), t("controls.pad.vibration.about"));
            (label.to_owned(), about.to_owned(), format!("{v}%"), effect, now, choices, Vec::new())
        }
        Item::PadDeadZone => {
            let d = padcfg::dead_zone();
            let choices = padcfg::DEAD_ZONES.iter().map(|&x| (menu::dead_zone_text(x), x == d)).collect();
            let (label, about) = (t("controls.pad.dead_zone.label"), t("controls.pad.dead_zone.about"));
            (label.to_owned(), about.to_owned(), menu::dead_zone_text(d), effect, now, choices, Vec::new())
        }
        Item::PadBind(i) => {
            let cur = padcfg::name(padcfg::bound(i)).to_owned();
            (menu::pad_bind_label(i), t("controls.pad.bind.about").to_owned(), cur, effect, now, Vec::new(), Vec::new())
        }
        Item::PadTest => {
            let (label, about) = (t("controls.pad.test.label"), t("controls.pad.test.about"));
            (label.to_owned(), about.to_owned(), PAD_ACTION.to_owned(), effect, action, Vec::new(), Vec::new())
        }
        _ => {
            let (label, about) = (t("controls.pad.reset.label"), t("controls.pad.reset.about"));
            (label.to_owned(), about.to_owned(), PAD_ACTION.to_owned(), effect, action, Vec::new(), Vec::new())
        }
    }
}

fn set_to(s: &mut State, item: Item, to: usize) {
    match item {
        Item::Opt(o) => {
            if menu::index(s.opts[o].wanted) != to {
                menu::change(s, o, menu::pick(to));
            }
        }
        Item::Style => {
            if (to == 1) != menu::classic(s) {
                menu::switch_style(s);
            }
        }
        Item::Text => menu::set_value(s, "text", (to != 0).then_some(TEXTS[to].0)),
        Item::Heap => {
            let mb = super::extra::HEAPS[to];
            let now = super::extra::asked().or(super::extra::heap().flatten());
            if Some(mb) != now && !super::extra::set_heap(mb) {
                s.menu.note = Some(t("look.heap.refused").to_owned());
            }
        }
        Item::PerfMode => {
            let next = PERF_MODES[to.min(PERF_MODES.len() - 1)];
            perf::set_mode(next);
        }
        Item::Start(i) => {
            if super::extra::current(s, i) != to {
                super::extra::set(s, i, to);
            }
        }
        Item::See => menu::set_see(s, menu::SEES[to]),
        Item::Console => {
            if (to == 1) != menu::series_s(s) {
                menu::switch_console(s);
            }
        }
        Item::KeyboardDriving => menu::set_keyboard_driving(s, to != 0),
        // --- Pad rows ---
        Item::PadVibration => menu::set_pad_vibration(s, padcfg::VIBRATIONS[to.min(padcfg::VIBRATIONS.len() - 1)]),
        Item::PadDeadZone => menu::set_pad_dead_zone(s, padcfg::DEAD_ZONES[to.min(padcfg::DEAD_ZONES.len() - 1)]),
        Item::Restart
        | Item::ModStatus(_)
        | Item::Coop(_)
        | Item::PadTest
        | Item::PadBind(_)
        | Item::PadReset => {}
    }
}

pub(super) fn act_on(s: &mut State, act: u32) {
    let tabs = tabs(s);
    let n = tabs.len();
    s.menu.look.row.resize(n, 0);
    s.menu.look.tab = s.menu.look.tab.min(n - 1);
    let tab = s.menu.look.tab;
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row[tab].min(list.len().saturating_sub(1));
    let armed = s.menu.note.as_deref() == Some(t("look.restart.again"));
    s.menu.note = None;

    if s.menu.look.ask_reset {
        if act & CONFIRM != 0 {
            for item in &list {
                if let Item::Opt(o) = *item
                    && s.opts[o].env.is_none()
                {
                    menu::change(s, o, None);
                }
            }
            s.menu.look.ask_reset = false;
        } else if act & BACK != 0 {
            s.menu.look.ask_reset = false;
        }
        return;
    }

    if let Some(k) = s.menu.look.choosing {
        let Some((n, _)) = list.get(at).and_then(|i| values_of(s, i)) else {
            s.menu.look.choosing = None;
            return;
        };
        if act & UP != 0 {
            s.menu.look.choosing = Some((k + n - 1) % n);
        } else if act & DOWN != 0 {
            s.menu.look.choosing = Some((k + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.look.choosing = None;
            set_to(s, list[at], k);
        } else if act & BACK != 0 {
            s.menu.look.choosing = None;
        }
        return;
    }

    if act & UP != 0 {
        s.menu.look.row[tab] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.look.row[tab] = (at + 1) % list.len();
    } else if act & PREV_PAGE != 0 {
        s.menu.look.tab = (tab + n - 1) % n;
    } else if act & NEXT_PAGE != 0 {
        s.menu.look.tab = (tab + 1) % n;
    } else if act & RESET_ALL != 0 {
        s.menu.look.ask_reset = true;
    } else if act & CONFIRM != 0
        && let Some((n, now)) = list.get(at).and_then(|i| values_of(s, i))
        && n > 2
    {
        s.menu.look.choosing = Some(now);
    } else if act & (LEFT | RIGHT | CONFIRM | RESET) != 0 {
        let back = act & LEFT != 0;
        match list.get(at) {
            Some(Item::Restart) => {
                if act & CONFIRM != 0 {
                    if !armed {
                        s.menu.note = Some(t("look.restart.again").to_owned());
                    } else if !super::extra::restart() {
                        s.menu.note = Some(t("look.restart.failed").to_owned());
                    }
                }
            }
            Some(Item::Style) => {
                if act & RESET == 0 || menu::classic(s) {
                    menu::switch_style(s);
                }
            }
            Some(Item::Text) => {
                let now = TEXTS.iter().position(|t| t.0 == text_size(s).0).unwrap_or(0);
                let n = TEXTS.len();
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                menu::set_value(s, "text", (to != 0).then_some(TEXTS[to].0));
            }
            Some(Item::Heap) => {
                if act & RESET == 0 {
                    let now = super::extra::asked().or(super::extra::heap().flatten());
                    let to = match now {
                        Some(1024) if !back => 2048,
                        Some(2048) if back => 1024,
                        Some(mb @ (1024 | 2048)) => mb,
                        _ => if back { 2048 } else { 1024 },
                    };
                    if Some(to) != now && !super::extra::set_heap(to) {
                        s.menu.note = Some(t("look.heap.refused").to_owned());
                    }
                }
            }
            Some(Item::PerfMode) => {
                let now = PERF_MODES.iter().position(|&m| m == perf::mode()).unwrap_or(0);
                let to = if act & RESET != 0 {
                    0
                } else if back {
                    (now + PERF_MODES.len() - 1) % PERF_MODES.len()
                } else {
                    (now + 1) % PERF_MODES.len()
                };
                perf::set_mode(PERF_MODES[to]);
            }
            Some(Item::ModStatus(_)) => {
                s.menu.note = Some("Configured in launcher / environment before launch.".to_owned());
            }
            Some(&Item::Coop(kind)) => {
                act_on_coop(s, kind, act);
            }
            Some(&Item::Start(i)) if super::extra::STARTS[i].key == "graphics_preset" => {
                if act & CONFIRM != 0 {
                    super::extra::toggle_performance_preset(s);
                } else if act & RIGHT != 0 {
                    super::extra::apply_performance_preset(s);
                } else if act & (RESET | LEFT) != 0 {
                    super::extra::restore_performance_preset(s);
                }
            }
            Some(&Item::Start(i)) if super::extra::fixed(i) => {
                s.menu.note = Some(t("look.start.fixed").to_owned());
            }
            Some(&Item::Start(i)) => {
                let n = super::extra::STARTS[i].values.len();
                let now = super::extra::current(s, i);
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                super::extra::set(s, i, to);
            }
            Some(Item::See) => {
                let now = menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(2);
                let count = menu::SEES.len();
                let to = if act & RESET != 0 {
                    menu::SEE_DEFAULT
                } else {
                    menu::SEES[if back { (now + count - 1) % count } else { (now + 1) % count }]
                };
                menu::set_see(s, to);
            }
            Some(Item::Console) if menu::console_fixed() => {
                s.menu.note = Some(t("look.console.cli").to_owned());
            }
            Some(Item::Console) => {
                if act & RESET == 0 || menu::series_s(s) {
                    menu::switch_console(s);
                }
            }
            Some(Item::KeyboardDriving) => {
                let now = usize::from(mouse::keyboard_driving_wanted());
                let to = if act & RESET != 0 { 0 } else { 1 - now };
                if to != now {
                    menu::set_keyboard_driving(s, to != 0);
                }
            }
            // --- Pad rows ---
            // Left/Right step vibration and dead zone, X/Space puts them back to default.
            Some(Item::PadVibration) => {
                let n = padcfg::VIBRATIONS.len();
                let now = vibration_index();
                let default = padcfg::VIBRATIONS.iter().position(|&v| v == 100).unwrap_or(0);
                let to = if act & RESET != 0 { default } else if back { (now + n - 1) % n } else { (now + 1) % n };
                menu::set_pad_vibration(s, padcfg::VIBRATIONS[to]);
            }
            Some(Item::PadDeadZone) => {
                let n = padcfg::DEAD_ZONES.len();
                let now = dead_zone_index();
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                menu::set_pad_dead_zone(s, padcfg::DEAD_ZONES[to]);
            }
            Some(Item::PadTest) => {
                if act & CONFIRM != 0 {
                    menu::test_pad_rumble(s);
                }
            }
            Some(&Item::PadBind(i)) => {
                if act & RESET != 0 {
                    // X / Space: this button back to its own (a swap, so nothing is lost).
                    padcfg::bind(i, i);
                    s.menu.note = Some(menu::pad_note(&menu::pad_bind_label(i), padcfg::name(i)));
                } else if act & CONFIRM != 0 {
                    menu::start_pad_bind(s, i);
                }
            }
            Some(Item::PadReset) => {
                if act & CONFIRM != 0 {
                    menu::reset_pad(s);
                }
            }
            Some(&Item::Opt(o)) => match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
                Some(var) => s.menu.note = Some(mivc_core::i18n::format("menu.note.fixed_by_env", &[&var])),
                None if act & RESET != 0 => menu::change(s, o, None),
                None => {
                    let count = s.opts[o].def.choices.len() + 1;
                    let now = menu::index(s.opts[o].wanted);
                    let next = if back { (now + count - 1) % count } else { (now + 1) % count };
                    menu::change(s, o, menu::pick(next));
                }
            },
            None => {}
        }
    } else if act & BACK != 0 {
        menu::close(s);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Control {
    Switch(bool),
    Choice,
}

#[derive(Clone)]
enum Line {
    Heading(String),
    Row {
        label: String,
        value: String,
        values: Vec<String>,
        control: Control,
        dim: bool,
        env_locked: bool,
        pending: bool,
    },
}

#[derive(Clone)]
struct View {
    chinese: bool,
    title: String,
    subtitle: String,
    tabs: Vec<String>,
    tab: usize,
    lines: Vec<Line>,
    picked: usize,
    help_title: String,
    help_text: String,
    active_badge: String,
    running_summary: String,
    when_tag: Option<(String, bool)>,
    options: Vec<(String, bool)>,
    pub(super) choosing: Option<usize>,
    notes: Vec<String>,
    foot_note: Option<String>,
    pad: bool,
    ask_reset: bool,
    see: u8,
    text: f32,
    hw: HardwareSnapshot,
    pipeline: perf::PipelineSummary,
    words: Words,
}

fn impact_hint(key: &str) -> Option<&'static str> {
    match key {
        "resolution" | "scaling_mode" | "upscaler_mode" => Some("Impact: High GPU · Medium VRAM"),
        "texture_detail" | "tex_lod_scale_global" | "tex_lod_scale_hd" | "ped_max_texture_quality" | "vehicle_max_texture_quality" => {
            Some("Impact: High VRAM · Low CPU")
        }
        "draw_scale" | "lod_scale" | "grass_lod" | "small_cull_threshold" => Some("Impact: High CPU · Medium GPU"),
        "crowd_density" | "traffic_density" => Some("Impact: High CPU · Medium RAM"),
        "frame_generation" | "frame_generator" => Some("Impact: Medium VRAM · Adds generated FPS"),
        "ray_reconstruction" => Some("Impact: Medium GPU · Medium VRAM"),
        "neural_rendering" | "neural_rendering_scale" => Some("Impact: High GPU · High VRAM"),
        "neural_rendering_intensity" => Some("Impact: No extra VRAM (strength only)"),
        "directional_shadow_quality" | "local_shadow_quality" | "rt_directional_shadows" | "rt_local_shadows" | "global_illumination_quality" => {
            Some("Impact: High GPU · Medium VRAM")
        }
        "reflection_quality" | "mirror_quality" | "water_quality" | "volumetrics_quality" => Some("Impact: Medium-High GPU"),
        "frame_warp" | "frame_warp_reach" => Some("Impact: Low GPU · Cuts camera latency"),
        "reflex" => Some("Impact: Low CPU overhead · Cuts latency"),
        "nvapi_cvv" => Some("Impact: RAM/VRAM upload path (restart)"),
        _ => None,
    }
}

#[derive(Clone)]
struct Words {
    options: String,
    reset_tab_btn: String,
    apply_close_btn: String,
    reset_title: String,
    reset_text: String,
    yes: String,
    no: String,
}

fn upper(text: &str, chinese: bool) -> String {
    if chinese { text.to_owned() } else { text.to_uppercase() }
}

const TEXTS: [(&str, &str, f32); 4] = [
    ("small", "look.text.small", 1.0),
    ("medium", "look.text.medium", 1.12),
    ("large", "look.text.large", 1.25),
    ("xlarge", "look.text.xlarge", 1.4),
];

fn text_size(s: &State) -> (&'static str, &'static str, f32) {
    let kept = menu::value(s, "text");
    TEXTS.iter().copied().find(|t| Some(t.0) == kept.as_deref()).unwrap_or(TEXTS[0])
}

fn heap_name(mb: Option<u32>) -> String {
    match mb {
        Some(mb) => format!("{mb} MiB"),
        None => format!("512 MiB ({})", t("look.heap.driver_default")),
    }
}

fn console_name(series_s: bool) -> &'static str {
    if series_s { "Xbox Series S" } else { "Xbox Series X" }
}

fn view(s: &State) -> View {
    let chinese = mivc_core::i18n::language().starts_with("zh");
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    let style_words = [t("look.menu_style.new").to_owned(), t("look.menu_style.classic").to_owned()];
    let console_words = [console_name(false).to_owned(), console_name(true).to_owned()];
    let perf_words: Vec<String> = PERF_MODES.iter().map(|&m| perf_mode_name(m).to_owned()).collect();
    let mut lines = Vec::new();
    let mut picked = 0;
    let mut n = 0;
    let mut pending_any = false;

    for section in &tabs[tab].sections {
        lines.push(Line::Heading(upper(t_or(section.title, section.fallback), chinese)));
        for item in &section.items {
            if n == at {
                picked = lines.len();
            }
            n += 1;
            lines.push(match *item {
                Item::Style => Line::Row {
                    label: t("look.menu_style.label").to_owned(),
                    value: style_words[usize::from(menu::classic(s))].clone(),
                    values: style_words.to_vec(),
                    control: Control::Choice,
                    dim: false,
                    env_locked: false,
                    pending: false,
                },
                Item::Restart => Line::Row {
                    label: t("look.restart.label").to_owned(),
                    value: t("look.restart.value").to_owned(),
                    values: vec![t("look.restart.value").to_owned()],
                    control: Control::Choice,
                    dim: false,
                    env_locked: false,
                    pending: false,
                },
                Item::KeyboardDriving => {
                    let on = mouse::keyboard_driving_wanted();
                    let pending = on != crate::vehicle::keyboard_driving();
                    pending_any |= pending;
                    Line::Row {
                        label: t("controls.keyboard_driving.label").to_owned(),
                        value: t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        control: Control::Switch(on),
                        dim: false,
                        env_locked: false,
                        pending,
                    }
                }
                // --- Pad rows ---
                it @ (Item::PadVibration | Item::PadDeadZone | Item::PadTest | Item::PadBind(_) | Item::PadReset) => pad_line(s, it),
                Item::Text => Line::Row {
                    label: t("look.text.label").to_owned(),
                    value: t(text_size(s).1).to_owned(),
                    values: TEXTS.iter().map(|x| t(x.1).to_owned()).collect(),
                    control: Control::Choice,
                    dim: false,
                    env_locked: false,
                    pending: false,
                },
                Item::Heap => {
                    let read = super::extra::heap();
                    let pending = super::extra::asked().is_some_and(|a| Some(Some(a)) != read);
                    pending_any |= pending;
                    let shown = super::extra::asked().map(Some).or(read);
                    Line::Row {
                        label: t("look.heap.label").to_owned(),
                        value: shown.map_or_else(|| t("look.heap.unknown").to_owned(), heap_name),
                        values: super::extra::HEAPS.iter().map(|&mb| heap_name(Some(mb))).collect(),
                        control: Control::Choice,
                        dim: read.is_none(),
                        env_locked: false,
                        pending,
                    }
                }
                Item::PerfMode => {
                    let now = perf::mode();
                    Line::Row {
                        label: t("look.perf_mode.label").to_owned(),
                        value: perf_mode_name(now).to_owned(),
                        values: perf_words.clone(),
                        control: Control::Choice,
                        dim: false,
                        env_locked: false,
                        pending: false,
                    }
                }
                Item::ModStatus(kind) => {
                    let (label, value, on) = match kind {
                        "direct_cam" => {
                            let active = mivc_core::env("MIVC_MOUSE_CAMERA").is_ok_and(|v| v.trim().eq_ignore_ascii_case("direct"));
                            ("Direct 1:1 Mouse Camera".to_owned(), if active { t("menu.choice.on") } else { t("menu.choice.off") }.to_owned(), Some(active))
                        }
                        "map_mouse" => {
                            let off = mivc_core::env("MIVC_MAP_MOUSE").is_ok_and(|v| v.trim() == "0");
                            ("World Map Mouse Navigation".to_owned(), if off { t("menu.choice.off") } else { t("menu.choice.on") }.to_owned(), Some(!off))
                        }
                        _ => {
                            let loaded = super::loaded_mods();
                            let text = if loaded.is_empty() {
                                "None".to_owned()
                            } else {
                                format!("{} loaded ({})", loaded.len(), loaded.join(", "))
                            };
                            ("Loaded mods".to_owned(), text, None)
                        }
                    };
                    Line::Row {
                        label,
                        value: value.clone(),
                        values: vec![value],
                        control: match on {
                            Some(b) => Control::Switch(b),
                            None => Control::Choice,
                        },
                        dim: true,
                        env_locked: true,
                        pending: false,
                    }
                }
                Item::Coop(kind) => coop_line(kind),
                Item::Start(i) => {
                    let o = &super::extra::STARTS[i];
                    let at = super::extra::current(s, i);
                    let fixed = super::extra::fixed(i);
                    let values: Vec<String> = o.values.iter().map(|v| super::extra::name(v.1).to_owned()).collect();
                    let off_on = o.values.len() == 2 && o.values.iter().all(|v| v.1.starts_with("menu.choice.o"));
                    Line::Row {
                        label: t(&format!("look.start.{}.label", o.key)).to_owned(),
                        value: values[at].clone(),
                        control: if off_on { Control::Switch(o.values[at].0 == "1") } else { Control::Choice },
                        values,
                        dim: fixed,
                        env_locked: fixed,
                        pending: false,
                    }
                }
                Item::See => Line::Row {
                    label: t("look.see.label").to_owned(),
                    value: format!("{} %", menu::see(s)),
                    values: menu::SEES.iter().map(|v| format!("{v} %")).collect(),
                    control: Control::Choice,
                    dim: false,
                    env_locked: false,
                    pending: false,
                },
                Item::Console => {
                    let chosen = menu::series_s(s);
                    let running = crate::console::current() == crate::console::Console::SeriesS;
                    let pending = !menu::console_fixed() && chosen != running;
                    pending_any |= pending;
                    Line::Row {
                        label: t("look.console.label").to_owned(),
                        value: console_words[usize::from(chosen)].clone(),
                        values: console_words.to_vec(),
                        control: Control::Choice,
                        dim: menu::console_fixed(),
                        env_locked: menu::console_fixed(),
                        pending,
                    }
                }
                Item::Opt(o) => {
                    let opt = &s.opts[o];
                    let label = menu::setting_label(opt.def).to_owned();
                    match &opt.env {
                        Some((text, _)) => Line::Row {
                            label,
                            value: text.clone(),
                            values: vec![text.clone()],
                            control: Control::Choice,
                            dim: true,
                            env_locked: true,
                            pending: false,
                        },
                        None => {
                            let values: Vec<String> = std::iter::once(opt.display_text(None))
                                .chain((0..opt.def.choices.len()).map(|i| opt.display_text(Some(i))))
                                .collect();
                            let texts: Vec<&str> = opt.def.choices.iter().map(|c| c.text).collect();
                            let control = match opt.wanted {
                                Some(i) if texts == ["off", "on"] => Control::Switch(i == 1),
                                _ => Control::Choice,
                            };
                            let pending = opt.wanted != opt.running;
                            pending_any |= pending;
                            let values: Vec<String> = values
                                .into_iter()
                                .enumerate()
                                .map(|(j, v)| with_size(s, opt, j.checked_sub(1), v))
                                .collect();
                            let value = with_size(s, opt, opt.wanted, opt.display_text(opt.wanted));
                            Line::Row {
                                label,
                                value,
                                values,
                                control,
                                dim: unused(s, opt),
                                env_locked: false,
                                pending,
                            }
                        }
                    }
                }
            });
        }
    }

    let (help_title, help_text, active_badge, running_summary, when_tag, options, mut notes) = match list.get(at) {
        Some(Item::Style) => {
            let cur = style_words[usize::from(menu::classic(s))].clone();
            (
                t("look.menu_style.label").to_owned(),
                t("look.menu_style.about").to_owned(),
                cur.clone(),
                format!("Active: {cur}"),
                Some((t("look.tag.now").to_owned(), true)),
                vec![(style_words[0].clone(), !menu::classic(s)), (style_words[1].clone(), menu::classic(s))],
                Vec::new(),
            )
        }
        Some(Item::Restart) => (
            t("look.restart.label").to_owned(),
            t("look.restart.about").to_owned(),
            t("look.restart.value").to_owned(),
            "Press Enter twice to restart the runtime cleanly.".to_owned(),
            Some((t("look.tag.action").to_owned(), false)),
            Vec::new(),
            Vec::new(),
        ),
        Some(Item::KeyboardDriving) => {
            let on = mouse::keyboard_driving_wanted();
            let cur = t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned();
            (
                t("controls.keyboard_driving.label").to_owned(),
                t("controls.about.keyboard_driving").to_owned(),
                cur,
                format!("Applies after restarting the game ({})", if crate::vehicle::keyboard_driving() { "currently on" } else { "currently off" }),
                Some((t("look.tag.restart").to_owned(), false)),
                vec![(t("menu.choice.off").to_owned(), !on), (t("menu.choice.on").to_owned(), on)],
                Vec::new(),
            )
        }
        // --- Pad rows ---
        Some(&it @ (Item::PadVibration | Item::PadDeadZone | Item::PadTest | Item::PadBind(_) | Item::PadReset)) => pad_help(it),
        Some(Item::Text) => {
            let cur = t(text_size(s).1).to_owned();
            (
                t("look.text.label").to_owned(),
                t("look.text.about").to_owned(),
                cur.clone(),
                format!("Scale multiplier: {:.2}x", text_size(s).2),
                Some((t("look.tag.now").to_owned(), true)),
                TEXTS.iter().map(|x| (t(x.1).to_owned(), x.0 == text_size(s).0)).collect(),
                Vec::new(),
            )
        }
        Some(Item::Heap) => {
            let read = super::extra::heap();
            let mut notes = vec![t("look.heap.admin").to_owned()];
            if read.is_none() {
                notes.push(t("look.heap.unknown").to_owned());
            }
            if let Some(a) = super::extra::asked() {
                notes.push(mivc_core::i18n::format("look.heap.asked", &[&heap_name(Some(a))]));
            }
            let cur = super::extra::asked().map(Some).or(read).map_or_else(|| t("look.heap.unknown").to_owned(), heap_name);
            (
                t("look.heap.label").to_owned(),
                t("look.heap.about").to_owned(),
                cur.clone(),
                format!("Current driver heap: {cur}"),
                Some((t("look.tag.restart").to_owned(), false)),
                super::extra::HEAPS.iter().map(|&mb| (heap_name(Some(mb)), read == Some(Some(mb)))).collect(),
                notes,
            )
        }
        Some(Item::PerfMode) => {
            let m = perf::mode();
            let cur = perf_mode_name(m).to_owned();
            (
                t("look.perf_mode.label").to_owned(),
                t("look.perf_mode.about").to_owned(),
                cur,
                t("look.perf_mode.summary").to_owned(),
                Some((t("look.tag.now").to_owned(), true)),
                PERF_MODES.iter().map(|&pm| (perf_mode_name(pm).to_owned(), pm == m)).collect(),
                Vec::new(),
            )
        }
        Some(Item::ModStatus(kind)) => {
            let (title, about, val) = match *kind {
                "direct_cam" => (
                    "Direct 1:1 Mouse Camera",
                    "Streams desktop mouse deltas directly into camera look without stick deadzone or acceleration.",
                    if mivc_core::env("MIVC_MOUSE_CAMERA").is_ok_and(|v| v.trim().eq_ignore_ascii_case("direct")) { "On" } else { "Off" }.to_owned(),
                ),
                "map_mouse" => (
                    "World Map Mouse Navigation",
                    "Enables mouse wheel zoom and pointer pan inside the pause menu world map.",
                    if mivc_core::env("MIVC_MAP_MOUSE").is_ok_and(|v| v.trim() == "0") { "Off" } else { "On" }.to_owned(),
                ),
                _ => (
                    "Loaded mods",
                    "The .dll and .asi mods the runtime loaded from mods\\ at start.",
                    format!("{} loaded", super::loaded_mods().len()),
                ),
            };
            (
                title.to_owned(),
                about.to_owned(),
                val,
                "Install, switch on or off and remove mods in the launcher's Mod Manager.".to_owned(),
                Some((t("look.tag.env").to_owned(), false)),
                Vec::new(),
                Vec::new(),
            )
        }
        Some(Item::Coop(kind)) => coop_help(kind),
        Some(&Item::Start(i)) => {
            let o = &super::extra::STARTS[i];
            let at = super::extra::current(s, i);
            let cur = super::extra::name(o.values[at].1).to_owned();
            let immediate = matches!(o.key, "display_mode" | "graphics_preset");
            let fixed = super::extra::fixed(i);
            let mut notes = Vec::new();
            if fixed {
                notes.push(mivc_core::i18n::format("look.start.fixed_by", &[&o.first.unwrap_or("")]));
            }
            let tag = if fixed {
                (t("look.tag.env").to_owned(), false)
            } else if immediate {
                (t("look.tag.now").to_owned(), true)
            } else {
                (t("look.tag.restart").to_owned(), false)
            };
            (
                t(&format!("look.start.{}.label", o.key)).to_owned(),
                t(&format!("look.start.{}.about", o.key)).to_owned(),
                cur.clone(),
                format!("Saved setting: {cur}"),
                Some(tag),
                o.values.iter().enumerate().map(|(j, v)| (super::extra::name(v.1).to_owned(), j == at)).collect(),
                notes,
            )
        }
        Some(Item::See) => {
            let cur = format!("{} %", menu::see(s));
            (
                t("look.see.label").to_owned(),
                t("look.see.about").to_owned(),
                cur.clone(),
                format!("Backdrop transparency: {cur}"),
                Some((t("look.tag.now").to_owned(), true)),
                menu::SEES.iter().map(|&v| (format!("{v} %"), v == menu::see(s))).collect(),
                Vec::new(),
            )
        }
        Some(Item::Console) => {
            let chosen = menu::series_s(s);
            let running = crate::console::current() == crate::console::Console::SeriesS;
            let fixed = menu::console_fixed();
            let mut notes = Vec::new();
            if fixed {
                notes.push(t("look.console.cli").to_owned());
            }
            let cur = console_name(chosen).to_owned();
            (
                t("look.console.label").to_owned(),
                t("look.console.about").to_owned(),
                cur,
                mivc_core::i18n::format("menu.status.this_run", &[&console_name(running)]),
                Some((t(if fixed { "look.tag.env" } else { "look.tag.restart" }).to_owned(), false)),
                vec![(console_words[0].clone(), !chosen), (console_words[1].clone(), chosen)],
                notes,
            )
        }
        Some(&Item::Opt(o)) => {
            let opt = &s.opts[o];
            let layer = opt.def.target.layer_default().is_some();
            let short = mivc_core::i18n::text(if layer { "menu.value.default" } else { "menu.value.title" });
            let shown = opt.display_text(None);
            let whose = t(if layer { "look.default.layer_name" } else { "look.default.title_name" });
            let detail = shown
                .strip_prefix(short)
                .map(str::trim)
                .and_then(|d| d.strip_prefix('('))
                .and_then(|d| d.strip_suffix(')'));
            let default_text = match detail {
                Some(d) if !d.is_empty() => format!("{whose}: {d}"),
                _ => whose.to_owned(),
            };
            let mut options = vec![(with_size(s, opt, None, default_text), opt.wanted.is_none())];
            options.extend((0..opt.def.choices.len()).map(|i| {
                (with_size(s, opt, Some(i), opt.display_text(Some(i))), opt.wanted == Some(i))
            }));
            let mut notes = Vec::new();
            if matches!(opt.def.key, "scaling_mode" | "upscaler_mode") {
                let (w, h) = output_size(s);
                notes.push(mivc_core::i18n::format("look.res.output", &[&format!("{w} × {h}")]));
                if unused(s, opt) {
                    notes.push(
                        t(if opt.def.key == "scaling_mode" {
                            "look.res.unused_upscaler"
                        } else {
                            "look.res.needs_upscaler"
                        })
                        .to_owned(),
                    );
                }
            }
            let (active_badge, running_summary, when_tag) = match (&opt.env, opt.def.env) {
                (Some((text, _)), Some(var)) => {
                    notes.push(mivc_core::i18n::format("menu.effect.env", &[&var, text]));
                    (text.clone(), format!("Locked by {var}={text}"), Some((t("look.tag.env").to_owned(), false)))
                }
                _ => {
                    let when = opt.when(s.live);
                    let soon = matches!(when, When::Now | When::Reset);
                    let running = if opt.wanted != opt.running && !soon {
                        mivc_core::i18n::format("menu.status.this_run", &[&opt.display_text(opt.running)])
                    } else {
                        super::ours_status(opt.def.target)
                    };
                    let summary = if running.trim().is_empty() {
                        super::file::when_localized(when)
                    } else {
                        running
                    };
                    let badge = with_size(s, opt, opt.wanted, opt.display_text(opt.wanted));
                    let tag = (t(if soon { "look.tag.now" } else { "look.tag.restart" }).to_owned(), soon);
                    (badge, summary, Some(tag))
                }
            };
            if s.manager.is_none() && opt.def.target.in_block() {
                notes.push(t("menu.status.no_hooks").to_owned());
            }
            if let Some(impact) = impact_hint(opt.def.key) {
                notes.insert(0, impact.to_owned());
            }
            (
                menu::setting_label(opt.def).to_owned(),
                menu::setting_about(opt.def).to_owned(),
                active_badge,
                running_summary,
                when_tag,
                options,
                notes,
            )
        }
        None => (String::new(), String::new(), String::new(), String::new(), None, Vec::new(), Vec::new()),
    };

    if tabs[tab].sections.iter().any(|s| s.title == "look.section.untested") {
        notes.push(t("menu.page_about.untested").to_owned());
    }
    let foot_note = match &s.menu.note {
        Some(note) => Some(note.clone()),
        None if pending_any => Some(t("look.pending_restart").to_owned()),
        None => None,
    };

    View {
        chinese,
        title: t_or("look.title", "MIAMIVICE SETTINGS").to_owned(),
        subtitle: t_or("look.subtitle", "Display modes, upscaling, DLSS 5, frame generation, controls, HUD, and memory settings.").to_owned(),
        tabs: tabs.iter().map(|t_| upper(t_or(t_.name, t_.fallback), chinese)).collect(),
        tab,
        lines,
        picked,
        help_title: upper(&help_title, chinese),
        help_text,
        active_badge,
        running_summary,
        when_tag,
        options,
        choosing: s.menu.look.choosing,
        notes,
        foot_note,
        pad: s.menu.look.pad,
        ask_reset: s.menu.look.ask_reset,
        see: menu::see(s),
        text: text_size(s).2,
        hw: perf::hardware_snapshot(),
        pipeline: perf::pipeline_summary(),
        words: Words {
            options: t("look.options").to_owned(),
            reset_tab_btn: if s.menu.look.pad {
                t_or("look.btn.reset_tab_pad", "Reset Tab [Y]").to_owned()
            } else {
                t_or("look.btn.reset_tab", "Reset Tab [F]").to_owned()
            },
            apply_close_btn: if s.menu.look.pad {
                t_or("look.btn.apply_close_pad", "Apply / Close [B]").to_owned()
            } else {
                t_or("look.btn.apply_close", "Apply / Close [Esc]").to_owned()
            },
            reset_title: upper(t("look.reset.title"), chinese),
            reset_text: t("look.reset.text").to_owned(),
            yes: upper(t("look.reset.yes"), chinese),
            no: upper(t("look.reset.no"), chinese),
        },
    }
}

fn opt_of<'a>(s: &'a State, key: &str) -> Option<&'a super::Opt> {
    s.opts.iter().find(|o| o.def.key == key)
}

fn value_of(opt: &super::Opt) -> Option<f64> {
    match &opt.env {
        Some((_, v)) => Some(*v),
        None => opt.wanted.map(|i| opt.def.choices[i].value),
    }
}

fn output_size(s: &State) -> (u32, u32) {
    match opt_of(s, "resolution").and_then(value_of) {
        Some(v) => mivc_game::settings::size_of(v),
        None if crate::console::current() == crate::console::Console::SeriesS => (1920, 1080),
        None => (3840, 2160),
    }
}

fn upscaler_on(s: &State) -> bool {
    opt_of(s, "upscaler").and_then(value_of).is_none_or(|v| v != 0.0)
}

fn unused(s: &State, opt: &super::Opt) -> bool {
    match opt.def.key {
        "scaling_mode" => upscaler_on(s),
        "upscaler_mode" => !upscaler_on(s),
        _ => false,
    }
}

fn with_size(s: &State, opt: &super::Opt, pick: Option<usize>, text: String) -> String {
    let (w, h) = output_size(s);
    let size = match opt.def.key {
        "scaling_mode" => {
            let i = match pick {
                Some(i) => Some(i),
                None => opt.title.map(|v| v as usize),
            };
            i.and_then(|i| opt.def.choices.get(i)).and_then(|c| {
                let (a, b) = c.text.split_once('/')?;
                let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
                Some(((w as f64 * a / b).round() as u32, (h as f64 * a / b).round() as u32))
            })
        }
        "upscaler_mode" => {
            let r = match &opt.env {
                Some((_, v)) => *v,
                None => pick.map_or(0.5, |i| opt.def.choices[i].value),
            };
            let side = |x: u32| (((x as f64 * r) / 16.0).round() as u32 * 16).max(16);
            Some((side(w), side(h)))
        }
        _ => None,
    };
    match size {
        Some((a, b)) => format!("{text} · {a} × {b}"),
        None => text,
    }
}

/// Shows the menu as it stands in the new look. False if GDI cannot paint it.
pub(super) fn show(s: &State) -> bool {
    if s.opts.is_empty() {
        return false;
    }
    let v = view(s);
    if paint(&v, 320, 180).is_none() {
        return false;
    }
    mivc_gpu::overlay::show_painted(Arc::new(move |w, h| paint(&v, w, h)));
    true
}

fn coop_line(kind: &str) -> Line {
    let st = crate::coop::status_snapshot();
    let lan = crate::coop::discovered_lan_hosts();
    let (label, value, control, dim) = match kind {
        "status" => {
            let txt = match st.role {
                crate::coop::Role::Off => "Off".to_owned(),
                crate::coop::Role::Host => format!("Hosting ({}/4)", st.peers.len() + 1),
                crate::coop::Role::ClientConnecting => format!("Connecting ({})", st.target),
                crate::coop::Role::ClientConnected => format!("Connected ({}/4)", st.peers.len() + 1),
            };
            ("Session Status".to_owned(), txt, Control::Choice, false)
        }
        "host" => (
            "Host 2-PC Session (UDP 27777)".to_owned(),
            if st.role == crate::coop::Role::Host { "Stop Hosting".to_owned() } else { "Start Host".to_owned() },
            Control::Choice,
            false,
        ),
        "join_clip" => (
            "Join from Clipboard Invite / IP".to_owned(),
            if matches!(st.role, crate::coop::Role::ClientConnected | crate::coop::Role::ClientConnecting) {
                "Disconnect".to_owned()
            } else {
                "Paste & Join".to_owned()
            },
            Control::Choice,
            false,
        ),
        "join_lan" => {
            let txt = lan
                .first()
                .map(|h| format!("{} ({})", h.host_name, h.addr))
                .unwrap_or_else(|| "No LAN host found".to_owned());
            ("Join LAN Discovery".to_owned(), txt, Control::Choice, lan.is_empty())
        }
        "copy_invite" => (
            "Copy Invite Code (Tailscale / WAN)".to_owned(),
            st.invite_preferred.clone().unwrap_or_else(|| "Start Host first".to_owned()),
            Control::Choice,
            st.invite_preferred.is_none(),
        ),
        "copy_lan" => (
            "Copy LAN Invite Code".to_owned(),
            st.invite_lan.clone().unwrap_or_else(|| "Unavailable".to_owned()),
            Control::Choice,
            st.invite_lan.is_none(),
        ),
        "reunite" => (
            "Teleport to Friend / Reunite".to_owned(),
            if st.peers.is_empty() { "Need 1+ peer".to_owned() } else { "A / Enter".to_owned() },
            Control::Choice,
            st.peers.is_empty(),
        ),
        "sync_world" => (
            "Sync Time & Weather".to_owned(),
            if st.sync_world { "On" } else { "Off" }.to_owned(),
            Control::Switch(st.sync_world),
            false,
        ),
        _ => (
            "Friendly Fire".to_owned(),
            if st.friendly_fire { "On" } else { "Off" }.to_owned(),
            Control::Switch(st.friendly_fire),
            false,
        ),
    };
    Line::Row {
        label,
        value: value.clone(),
        values: vec![value],
        control,
        dim,
        env_locked: false,
        pending: false,
    }
}

fn coop_help(kind: &str) -> Help {
    let st = crate::coop::status_snapshot();
    let lan = crate::coop::discovered_lan_hosts();
    let mut notes = Vec::new();
    if let Some(err) = &st.last_error {
        notes.push(format!("Last error: {err}"));
    }
    if !st.bridge_ready {
        notes.push("Co-op entity bridge waiting (requires ScriptHook VI v0.8.1 + mivc_coop.asi in scripthook\\shvi\\plugins).".to_owned());
    } else {
        notes.push(format!("Entity bridge active · {} remote peds spawned.", st.bridge_spawned));
    }
    for p in &st.peers {
        let d = p.distance_m.map(|m| format!("{m:.0} m")).unwrap_or_else(|| "--".into());
        notes.push(format!("Slot {}: {} · {} · {} ms (±{} ms)", p.slot, p.name, d, p.rtt_ms, p.jitter_ms));
    }
    if let Some(ts) = st.tailscale_ip {
        notes.push(format!("Tailscale IP: {ts}"));
    }
    if let Some(lip) = st.lan_ip {
        notes.push(format!("LAN IP: {lip}"));
    }
    let summary = st
        .invite_preferred
        .clone()
        .unwrap_or_else(|| format!("Player: {} · Port: {}", st.local_name, st.port));
    let (title, about, val) = match kind {
        "status" => (
            "Co-op Session Status",
            "Live 2-PC direct UDP free-roam sync status. Both PCs run the game locally with independent screens; manage anytime in the F1 Settings menu.",
            if st.role == crate::coop::Role::Off { "Off" } else { "Active" }.to_owned(),
        ),
        "host" => (
            "Host Session",
            "Starts or stops a local UDP Co-op server (up to 4 players) and advertises on LAN. Share the Invite Code or Tailscale IP with your friend.",
            if st.role == crate::coop::Role::Host { "Hosting" } else { "Off" }.to_owned(),
        ),
        "join_clip" => (
            "Join from Clipboard",
            "Reads an MV-XXXXX-XXXXX-XXXXX invite code or Host IP:Port from your Windows clipboard and connects directly in-game.",
            if st.target.is_empty() { "Paste & Join".to_owned() } else { st.target },
        ),
        "join_lan" => (
            "Join LAN Discovery",
            "Connects immediately to an active MiamiVice Co-op host discovered on your local Wi-Fi / LAN.",
            lan.first().map(|h| h.addr.to_string()).unwrap_or_else(|| "Scanning UDP 27778".to_owned()),
        ),
        "copy_invite" => (
            "Copy Invite Code",
            "Copies your Tailscale (or LAN) Invite Code to the clipboard so you can paste it to your friend.",
            st.invite_preferred.unwrap_or_else(|| "None".to_owned()),
        ),
        "copy_lan" => (
            "Copy LAN Invite Code",
            "Copies a LAN-only Invite Code for players on the same router or hotspot.",
            st.invite_lan.unwrap_or_else(|| "None".to_owned()),
        ),
        "reunite" => (
            "Teleport to Friend / Reunite",
            "Host pulls connected friends nearby (or client teleports straight to the Host using streamed ground loading).",
            format!("{} peer(s)", st.peers.len()),
        ),
        "sync_world" => (
            "Sync Time & Weather",
            "Synchronizes the Host's time of day and weather conditions to all connected peers.",
            if st.sync_world { "On" } else { "Off" }.to_owned(),
        ),
        _ => (
            "Friendly Fire",
            "When Off, remote player peds remain invincible to accidental hits; when On, players can take weapon damage.",
            if st.friendly_fire { "On" } else { "Off" }.to_owned(),
        ),
    };
    (
        title.to_owned(),
        about.to_owned(),
        val,
        summary,
        Some((t("look.tag.now").to_owned(), true)),
        Vec::new(),
        notes,
    )
}

fn act_on_coop(s: &mut State, kind: &str, act: u32) {
    let st = crate::coop::status_snapshot();
    match kind {
        "host" if act & CONFIRM != 0 => {
            if st.role == crate::coop::Role::Host {
                crate::coop::stop_session();
                s.menu.note = Some("Co-op session stopped.".to_owned());
            } else {
                match crate::coop::start_host(st.port, st.pin, None) {
                    Ok(()) => {
                        let code = crate::coop::status_snapshot().invite_preferred.unwrap_or_default();
                        let _ = crate::coop::copy_clipboard_text(&code);
                        s.menu.note = Some(format!("Hosting Co-op! Invite copied: {code}"));
                    }
                    Err(e) => s.menu.note = Some(format!("Host failed: {e}")),
                }
            }
        }
        "join_clip" if act & CONFIRM != 0 => {
            if matches!(st.role, crate::coop::Role::ClientConnected | crate::coop::Role::ClientConnecting) {
                crate::coop::stop_session();
                s.menu.note = Some("Disconnected from Co-op host.".to_owned());
            } else if let Some(clip) = crate::coop::paste_clipboard_text() {
                match crate::coop::join_target(&clip, None) {
                    Ok(()) => s.menu.note = Some(format!("Joining {clip}...")),
                    Err(e) => s.menu.note = Some(format!("Invalid clipboard target: {e}")),
                }
            } else {
                s.menu.note = Some("Clipboard is empty — copy friend's Invite Code or IP first.".to_owned());
            }
        }
        "join_lan" if act & CONFIRM != 0 => {
            let lan = crate::coop::discovered_lan_hosts();
            if let Some(host) = lan.first() {
                let target = host.addr.to_string();
                match crate::coop::join_target(&target, None) {
                    Ok(()) => s.menu.note = Some(format!("Joining {} ({target})...", host.host_name)),
                    Err(e) => s.menu.note = Some(format!("Join failed: {e}")),
                }
            } else {
                s.menu.note = Some("No LAN Co-op hosts discovered yet.".to_owned());
            }
        }
        "copy_invite" if act & CONFIRM != 0 => {
            if let Some(code) = st.invite_preferred {
                let ok = crate::coop::copy_clipboard_text(&code);
                s.menu.note = Some(if ok {
                    format!("Copied Invite Code: {code}")
                } else {
                    format!("Invite Code: {code}")
                });
            }
        }
        "copy_lan" if act & CONFIRM != 0 => {
            if let Some(code) = st.invite_lan {
                let ok = crate::coop::copy_clipboard_text(&code);
                s.menu.note = Some(if ok {
                    format!("Copied LAN Invite: {code}")
                } else {
                    format!("LAN Invite: {code}")
                });
            }
        }
        "reunite" if act & CONFIRM != 0 => {
            crate::coop::request_reunite();
            s.menu.note = Some("Sent Reunite / Teleport request.".to_owned());
        }
        "sync_world" => {
            let next = if act & RESET != 0 { true } else { !st.sync_world };
            crate::coop::set_sync_world(next);
        }
        "pvp" => {
            let next = if act & RESET != 0 { false } else { !st.friendly_fire };
            crate::coop::set_friendly_fire(next);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- Layout & Painting

#[derive(Clone, Copy)]
struct Geo {
    k: f32,
    ox: f32,
    oy: f32,
    text: f32,
}

impl Geo {
    fn x(&self, v: f32) -> f32 {
        self.ox + v * self.k
    }
    fn y(&self, v: f32) -> f32 {
        self.oy + v * self.k
    }
    fn s(&self, v: f32) -> f32 {
        v * self.k
    }
    fn px(&self, v: f32) -> u32 {
        (v * self.k * self.text).round().clamp(8.0, 96.0) as u32
    }
}

/// Computes the 1920x1080-reference container rectangle `(x0, y0, x1, y1)`, shifting
/// horizontally when needed so the card never overlaps the top-left performance HUD.
pub(crate) fn compute_card_rect(w: u32, h: u32, hud_rect: Option<(u32, u32, u32, u32)>) -> (f32, f32, f32, f32) {
    let k = (w as f32 / 1920.0).min(h as f32 / 1080.0).max(0.01);
    let ox = (w as f32 - 1920.0 * k) * 0.5;
    // Account for horizontal stretch squeeze if aspect ratio is wider than 16:9.
    let fx = if w * 9 > h * 16 && w > 0 {
        ((h as f32 * 16.0 / 9.0) / w as f32).clamp(0.25, 1.0)
    } else {
        1.0
    };

    let def_w = 1160.0f32;
    let def_h = 690.0f32;
    let y0 = (1080.0 - def_h) * 0.5;
    let y1 = y0 + def_h;
    let mut min_x = 20.0f32;
    if let Some((hx, _hy, hw, _hh)) = hud_rect {
        let hud_right_unsqueezed = (hx + hw) as f32 / fx;
        let hud_right_ref = (hud_right_unsqueezed - ox) / k;
        min_x = min_x.max(hud_right_ref + 16.0);
    }
    let max_x1 = 1920.0 - 20.0;
    let avail_w = (max_x1 - min_x).max(640.0);
    let card_w = def_w.min(avail_w);
    let x0 = if hud_rect.is_some() {
        min_x + ((avail_w - card_w) * 0.5).max(0.0)
    } else {
        (1920.0 - card_w) * 0.5
    };
    (x0, y0, x0 + card_w, y1)
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_button(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    fill: Rgb,
    stroke: Rgb,
    stroke_w: f32,
    label: &str,
    font: Font,
    ink: Rgb,
) {
    c.rounded_rect(x, y, x + w, y + h, r, fill, 1.0);
    c.rounded_outline(x, y, x + w, y + h, r, stroke_w, stroke, 0.95);
    c.text_center(x + w * 0.5, y + h * 0.5, label, font, ink);
}

#[allow(clippy::too_many_arguments)]
fn draw_row_control(
    c: &mut Canvas,
    geo: Geo,
    control: Control,
    value: &str,
    values: &[String],
    mid: f32,
    right_edge: f32,
    picked: bool,
    dim: bool,
    env_locked: bool,
    font: Font,
    label_end: f32,
    yes_no: (&str, &str),
) {
    let ink = if picked {
        palette::SELECTED_INK
    } else if dim {
        palette::TEXT_MUTED
    } else {
        palette::TEXT
    };
    let sub_ink = if picked { (92, 58, 120) } else { palette::TEXT_MUTED };

    match control {
        Control::Switch(on) => {
            let wd = geo.s(40.0);
            let ht = geo.s(19.0);
            let sx = right_edge - wd;
            let track = if on { palette::TOGGLE_PINK } else { palette::TOGGLE_OFF };
            c.capsule(sx, mid - ht * 0.5, wd, ht, track, 1.0);
            if !on {
                c.capsule_outline(sx, mid - ht * 0.5, wd, ht, geo.s(1.0).max(1.0), palette::BORDER, 0.65);
            }
            let r = ht * 0.5 - geo.s(3.2);
            let cx = if on { sx + wd - ht * 0.5 } else { sx + ht * 0.5 };
            c.disc(cx, mid, r, (255, 255, 255), 1.0);

            let word = if on { yes_no.0 } else { yes_no.1 };
            let mut end = sx - geo.s(12.0);
            if env_locked {
                let ef = (BODY_FACE, geo.px(13.0), 600);
                let ew = c.width(t("look.env_badge"), ef) + geo.s(14.0);
                let eh = geo.s(19.0);
                c.rounded_rect(end - ew, mid - eh * 0.5, end, mid + eh * 0.5, geo.s(4.0), palette::BG_SIDEBAR, 0.9);
                c.rounded_outline(end - ew, mid - eh * 0.5, end, mid + eh * 0.5, geo.s(4.0), geo.s(1.0).max(1.0), palette::PEACH, 0.6);
                c.text_center(end - ew * 0.5, mid, t("look.env_badge"), ef, palette::PEACH);
                end -= ew + geo.s(10.0);
            }
            c.text_right(end, mid, word, font, ink);
        }
        Control::Choice => {
            let mut end = right_edge;
            if values.len() > 1 {
                let ch_h = geo.s(13.0);
                let r_x = end - geo.s(8.0);
                let l_x = r_x - geo.s(28.0);
                c.chevron(l_x, mid, ch_h, false, ink, 0.95);
                c.chevron(r_x, mid, ch_h, true, ink, 0.95);
                end = l_x - geo.s(16.0);

                if let Some(i) = values.iter().position(|v| v == value) {
                    let count = format!("{} / {}", i + 1, values.len());
                    let cf = (BODY_FACE, geo.px(15.0), 600);
                    c.text_right(end, mid, &count, cf, sub_ink);
                    end -= c.width(&count, cf) + geo.s(14.0);
                }
            } else if env_locked {
                let ef = (BODY_FACE, geo.px(13.0), 600);
                let ew = c.width(t("look.env_badge"), ef) + geo.s(14.0);
                let eh = geo.s(19.0);
                c.rounded_rect(end - ew, mid - eh * 0.5, end, mid + eh * 0.5, geo.s(4.0), palette::BG_SIDEBAR, 0.9);
                c.rounded_outline(end - ew, mid - eh * 0.5, end, mid + eh * 0.5, geo.s(4.0), geo.s(1.0).max(1.0), palette::PEACH, 0.6);
                c.text_center(end - ew * 0.5, mid, t("look.env_badge"), ef, palette::PEACH);
                end -= ew + geo.s(10.0);
            }

            let room = (end - label_end - geo.s(20.0)).max(geo.s(80.0));
            let shown = c.fitted(value, font, room);
            c.text_right(end, mid, &shown, font, ink);
        }
    }
}

fn draw_progress_bar(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, frac: f32, fill: Rgb, radius: f32) {
    c.rounded_rect(x, y, x + w, y + h, radius, palette::BG_SIDEBAR, 0.38);
    c.rounded_outline(x, y, x + w, y + h, radius, 1.0, palette::BORDER, 0.45);
    let fw = (w * frac.clamp(0.0, 1.0)).max(if frac > 0.01 { h } else { 0.0 });
    if fw >= 2.0 {
        c.rounded_rect(x, y, x + fw, y + h, radius, fill, 0.96);
    }
}

/// Paints the launcher-matched settings overlay picture for output size `w` x `h`.
fn paint(v: &View, w: u32, h: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    if w < 64 || h < 36 {
        return None;
    }
    let mut c = Canvas::new(w, h, v.chinese)?;
    let k = (w as f32 / 1920.0).min(h as f32 / 1080.0);
    let geo = Geo {
        k,
        ox: (w as f32 - 1920.0 * k) * 0.5,
        oy: (h as f32 - 1080.0 * k) * 0.5,
        text: v.text,
    };

    // 1. Translucent outer backdrop + panel opacity driven by `v.see` (default 80 => 20% opacity).
    let panel_alpha = (1.0 - f32::from(v.see) / 100.0).clamp(0.12, 0.96);
    let alpha = (panel_alpha * 0.65 * 255.0).round().clamp(0.0, 255.0) as u8;
    c.fill_rgba(palette::BG_BASE, alpha);

    // 2. Main container bounds shifted clear of the top-left HUD when visible.
    let hud_rect = mivc_gpu::overlay::corner_rect().or_else(|| perf::estimated_corner_rect(w, h));
    let (rx0, ry0, rx1, ry1) = compute_card_rect(w, h, hud_rect);
    let (cx0, cy0, cx1, cy1) = (geo.x(rx0), geo.y(ry0), geo.x(rx1), geo.y(ry1));
    let card_r = geo.s(9.0);
    let stroke_1 = geo.s(1.1).max(1.0);

    c.rounded_rect(cx0, cy0, cx1, cy1, card_r, palette::CARD, panel_alpha);
    c.rounded_outline(cx0, cy0, cx1, cy1, card_r, stroke_1, palette::BORDER, 0.65);

    // 3. Top header strip + action buttons.
    let topbar_h = 60.0;
    let topbar_alpha = (panel_alpha + 0.05).min(0.96);
    c.rounded_rect(cx0 + 1.0, cy0 + 1.0, cx1 - 1.0, geo.y(ry0 + topbar_h), card_r, palette::BG_TOPBAR, topbar_alpha);
    c.rect(cx0 + 1.0, geo.y(ry0 + topbar_h - card_r), cx1 - 1.0, geo.y(ry0 + topbar_h), palette::BG_TOPBAR, topbar_alpha);
    c.line((cx0 + 1.0, geo.y(ry0 + topbar_h)), (cx1 - 1.0, geo.y(ry0 + topbar_h)), stroke_1, palette::BORDER, 0.45);

    let pad_x = 18.0;
    let title_font = (TITLE_FACE, geo.px(21.0), 700);
    let sub_font = (BODY_FACE, geo.px(12.5), 400);
    c.text(geo.x(rx0 + pad_x), geo.y(ry0 + 21.0), &v.title, title_font, palette::TEXT);
    let sub_fit = c.fitted(&v.subtitle, sub_font, geo.s((rx1 - rx0) - 340.0));
    c.text(geo.x(rx0 + pad_x), geo.y(ry0 + 42.0), &sub_fit, sub_font, palette::TEXT_MUTED);

    let btn_font = (TITLE_FACE, geo.px(12.5), 700);
    let btn_h = geo.s(28.0);
    let btn_y = geo.y(ry0 + 16.0);
    let apply_w = (c.width(&v.words.apply_close_btn, btn_font) + geo.s(22.0)).max(geo.s(118.0));
    let reset_w = (c.width(&v.words.reset_tab_btn, btn_font) + geo.s(22.0)).max(geo.s(104.0));
    let apply_x = cx1 - geo.s(pad_x) - apply_w;
    let reset_x = apply_x - geo.s(10.0) - reset_w;

    draw_pill_button(
        &mut c,
        reset_x,
        btn_y,
        reset_w,
        btn_h,
        geo.s(6.0),
        palette::PINK_DEEP,
        palette::CYAN,
        stroke_1,
        &v.words.reset_tab_btn,
        btn_font,
        (255, 255, 255),
    );
    draw_pill_button(
        &mut c,
        apply_x,
        btn_y,
        apply_w,
        btn_h,
        geo.s(6.0),
        palette::CORAL,
        palette::PEACH,
        stroke_1,
        &v.words.apply_close_btn,
        btn_font,
        (255, 255, 255),
    );

    // 4. Tab pills row inside the container.
    let tab_y0 = ry0 + topbar_h + 10.0;
    let tab_h = 27.0;
    let tab_mid = geo.y(tab_y0 + tab_h * 0.5);
    let tab_font = (TITLE_FACE, geo.px(12.5), 700);
    let hint_font = (TITLE_FACE, geo.px(11.0), 700);
    let (key_l, key_r) = if v.pad { ("LB", "RB") } else { ("Q", "E") };
    let key_w = geo.s(28.0);
    let key_h = geo.s(22.0);

    let tabs_x0 = rx0 + pad_x + 34.0;
    let tabs_x1 = rx1 - pad_x - 34.0;
    draw_pill_button(
        &mut c,
        geo.x(rx0 + pad_x),
        tab_mid - key_h * 0.5,
        key_w,
        key_h,
        geo.s(5.0),
        palette::CARD_ALT,
        palette::BORDER,
        stroke_1,
        key_l,
        hint_font,
        palette::TEXT_MUTED,
    );
    draw_pill_button(
        &mut c,
        geo.x(rx1 - pad_x) - key_w,
        tab_mid - key_h * 0.5,
        key_w,
        key_h,
        geo.s(5.0),
        palette::CARD_ALT,
        palette::BORDER,
        stroke_1,
        key_r,
        hint_font,
        palette::TEXT_MUTED,
    );

    let pill_pad = geo.s(10.0);
    let pill_gap = geo.s(6.0);
    let pill_widths: Vec<f32> = v.tabs.iter().map(|n| c.width(n, tab_font) + pill_pad * 2.0).collect();
    let mut starts = Vec::with_capacity(pill_widths.len());
    let mut cur_x = 0.0f32;
    for wd in &pill_widths {
        starts.push(cur_x);
        cur_x += wd + pill_gap;
    }
    let total_tabs_w = (cur_x - pill_gap).max(0.0);
    let avail_tabs_w = geo.s(tabs_x1 - tabs_x0);
    let active_end = starts[v.tab] + pill_widths[v.tab];
    let shift = (active_end - avail_tabs_w * 0.85).max(0.0).min((total_tabs_w - avail_tabs_w).max(0.0));

    for (i, name) in v.tabs.iter().enumerate() {
        let px0 = geo.x(tabs_x0) + starts[i] - shift;
        let px1 = px0 + pill_widths[i];
        if px0 < geo.x(tabs_x0) - 2.0 || px1 > geo.x(tabs_x1) + 2.0 {
            continue;
        }
        let active = i == v.tab;
        let py0 = geo.y(tab_y0);
        let py1 = py0 + geo.s(tab_h);
        if active {
            c.rounded_rect(px0, py0, px1, py1, geo.s(5.0), palette::TEXT, 0.95);
            c.text_center((px0 + px1) * 0.5, tab_mid, name, tab_font, palette::SELECTED_INK);
        } else {
            c.rounded_rect(px0, py0, px1, py1, geo.s(5.0), palette::CARD_ALT, (panel_alpha + 0.10).min(0.90));
            c.rounded_outline(px0, py0, px1, py1, geo.s(5.0), stroke_1, palette::BORDER, 0.50);
            c.text_center((px0 + px1) * 0.5, tab_mid, name, tab_font, palette::TEXT_MUTED);
        }
    }

    // 5. Two-column body region.
    let body_y0 = tab_y0 + tab_h + 12.0;
    let footer_h = 34.0;
    let body_y1 = ry1 - footer_h - 8.0;
    let inner_x0 = rx0 + pad_x;
    let inner_x1 = rx1 - pad_x;
    let inner_w = inner_x1 - inner_x0;
    let col_gap = 16.0;
    let left_w = (inner_w - col_gap) * 0.58;
    let lx0 = inner_x0;
    let lx1 = lx0 + left_w;
    let rx_col0 = lx1 + col_gap;
    let rx_col1 = inner_x1;

    // 5A. Left column list card.
    c.rounded_rect(geo.x(lx0), geo.y(body_y0), geo.x(lx1), geo.y(body_y1), geo.s(7.0), palette::BG_SIDEBAR, (panel_alpha * 0.85).clamp(0.12, 0.45));
    c.rounded_outline(geo.x(lx0), geo.y(body_y0), geo.x(lx1), geo.y(body_y1), geo.s(7.0), stroke_1, palette::BORDER, 0.38);

    let list_top = body_y0 + 10.0;
    let list_bot = body_y1 - 10.0;
    let row_h = 34.0;
    let head_h = 25.0;

    let mut ys = Vec::with_capacity(v.lines.len());
    let mut y = list_top;
    for (i, line) in v.lines.iter().enumerate() {
        let h_line = match line {
            Line::Heading(_) => {
                if i > 0 {
                    y += 14.0;
                }
                head_h
            }
            Line::Row { .. } => row_h,
        };
        ys.push((y, y + h_line));
        y += h_line;
    }
    let content_end = y;
    let mut scroll = 0.0f32;
    if let Some(&(_, end)) = ys.get(v.picked) {
        let first = if v.picked > 0 && matches!(v.lines[v.picked - 1], Line::Heading(_)) {
            v.picked - 1
        } else {
            v.picked
        };
        if end > list_bot {
            scroll = end - list_bot;
        }
        if ys[first].0 - scroll < list_top {
            scroll = ys[first].0 - list_top;
        }
    }
    scroll = scroll.clamp(0.0, (content_end - list_bot).max(0.0));

    let heading_font = (TITLE_FACE, geo.px(12.5), 700);
    let label_font = (BODY_FACE, geo.px(14.5), 600);
    let yes_no = (t("menu.choice.on"), t("menu.choice.off"));
    let row_lx0 = lx0 + 10.0;
    let row_lx1 = lx1 - 16.0;
    let mut counter = (0usize, 0usize);

    for (i, (line, &(y0, y1))) in v.lines.iter().zip(&ys).enumerate() {
        if matches!(line, Line::Row { .. }) {
            counter.1 += 1;
            if i == v.picked {
                counter.0 = counter.1;
            }
        }
        let (y0, y1) = (y0 - scroll, y1 - scroll);
        if y0 < list_top - 1.0 || y1 > list_bot + 1.0 {
            continue;
        }
        if matches!(line, Line::Heading(_)) && ys.get(i + 1).is_some_and(|&(_, next)| next - scroll > list_bot + 1.0) {
            continue;
        }
        let mid = geo.y((y0 + y1) * 0.5);
        match line {
            Line::Heading(title) => {
                c.rect(geo.x(row_lx0), mid - geo.s(6.5), geo.x(row_lx0 + 3.5), mid + geo.s(6.5), palette::PINK, 0.95);
                c.text(geo.x(row_lx0 + 10.0), mid, title, heading_font, palette::PEACH);
            }
            Line::Row {
                label,
                value,
                values,
                control,
                dim,
                env_locked,
                pending,
            } => {
                let picked = i == v.picked;
                if picked {
                    c.rounded_rect(geo.x(row_lx0), geo.y(y0 + 2.0), geo.x(row_lx1), geo.y(y1 - 2.0), geo.s(5.0), palette::SELECTED_BG, 1.0);
                } else {
                    c.line((geo.x(row_lx0 + 4.0), geo.y(y1)), (geo.x(row_lx1 - 4.0), geo.y(y1)), (1.0 * k).max(1.0), palette::BORDER, 0.45);
                }
                if *pending {
                    c.disc(geo.x(row_lx0 + 8.0), mid, geo.s(3.2), palette::PINK, 1.0);
                }
                let ink = if picked {
                    palette::SELECTED_INK
                } else if *dim {
                    palette::TEXT_MUTED
                } else {
                    palette::TEXT
                };
                let label_room = geo.s((row_lx1 - row_lx0) * 0.48);
                let label_fit = c.fitted(label, label_font, label_room);
                let label_x = geo.x(row_lx0 + 16.0);
                c.text(label_x, mid, &label_fit, label_font, ink);
                let label_end = label_x + c.width(&label_fit, label_font);
                draw_row_control(
                    &mut c,
                    geo,
                    *control,
                    value,
                    values,
                    mid,
                    geo.x(row_lx1 - 12.0),
                    picked,
                    *dim,
                    *env_locked,
                    label_font,
                    label_end,
                    yes_no,
                );
            }
        }
    }

    // Subtle scrollbar when list overflows.
    let total_list_h = content_end - list_top;
    let vis_list_h = list_bot - list_top;
    if total_list_h > vis_list_h + 1.0 {
        let bx0 = geo.x(lx1 - 10.0);
        let bx1 = geo.x(lx1 - 5.0);
        let frac = vis_list_h / total_list_h;
        let t0 = list_top + vis_list_h * (scroll / total_list_h);
        let t1 = (t0 + vis_list_h * frac).min(list_bot);
        c.rounded_rect(bx0, geo.y(t0), bx1, geo.y(t1), geo.s(2.5), palette::PINK, 0.70);
    }

    // 5B. Right column: Top Info Card + Bottom Hardware Card.
    let hw_card_h = 154.0;
    let card_gap = 10.0;
    let info_y0 = body_y0;
    let info_y1 = body_y1 - hw_card_h - card_gap;
    let hw_y0 = info_y1 + card_gap;
    let hw_y1 = body_y1;
    let r_card = geo.s(7.0);
    let card_alpha = (panel_alpha * 0.95).clamp(0.14, 0.48);

    // Top Info Card
    c.rounded_rect(geo.x(rx_col0), geo.y(info_y0), geo.x(rx_col1), geo.y(info_y1), r_card, palette::CARD_ALT, card_alpha);
    c.rounded_outline(geo.x(rx_col0), geo.y(info_y0), geo.x(rx_col1), geo.y(info_y1), r_card, stroke_1, palette::BORDER, 0.55);

    let ic_x0 = rx_col0 + 14.0;
    let ic_x1 = rx_col1 - 14.0;
    let ic_w = ic_x1 - ic_x0;
    let mut iy = info_y0 + 19.0;

    let help_head_font = (TITLE_FACE, geo.px(16.0), 700);
    let help_body_font = (BODY_FACE, geo.px(13.0), 400);
    let help_strong_font = (BODY_FACE, geo.px(13.0), 600);
    let badge_font = (TITLE_FACE, geo.px(11.0), 700);

    let title_fit = c.fitted(&v.help_title, help_head_font, geo.s(ic_w));
    c.text(geo.x(ic_x0), geo.y(iy), &title_fit, help_head_font, palette::TEXT);
    iy += 18.0;

    // Inset summary box inside top info card.
    let sum_y0 = iy;
    let sum_h = 66.0;
    c.rounded_rect(geo.x(ic_x0), geo.y(sum_y0), geo.x(ic_x1), geo.y(sum_y0 + sum_h), geo.s(5.0), palette::BG_SIDEBAR, (panel_alpha + 0.12).min(0.92));
    c.rounded_outline(geo.x(ic_x0), geo.y(sum_y0), geo.x(ic_x1), geo.y(sum_y0 + sum_h), geo.s(5.0), stroke_1, palette::BORDER, 0.45);

    let active_fit = c.fitted(&v.active_badge, badge_font, geo.s(ic_w * 0.48));
    let bw = (c.width(&active_fit, badge_font) + geo.s(16.0)).max(geo.s(54.0));
    let bh = geo.s(20.0);
    draw_pill_button(
        &mut c,
        geo.x(ic_x0 + 10.0),
        geo.y(sum_y0 + 8.0),
        bw,
        bh,
        geo.s(4.0),
        palette::CARD_ALT,
        palette::CYAN,
        stroke_1,
        &active_fit,
        badge_font,
        palette::TEXT,
    );
    if let Some((tag_txt, is_now)) = &v.when_tag {
        let tag_col = if *is_now { palette::CYAN } else { palette::PEACH };
        c.text_right(geo.x(ic_x1 - 10.0), geo.y(sum_y0 + 18.0), tag_txt, badge_font, tag_col);
    }
    let bar_frac = if v.options.len() > 1 {
        let cur_idx = v.options.iter().position(|o| o.1).unwrap_or(0);
        (cur_idx + 1) as f32 / v.options.len() as f32
    } else {
        1.0
    };
    draw_progress_bar(&mut c, geo.x(ic_x0 + 10.0), geo.y(sum_y0 + 35.0), geo.s(ic_w - 20.0), geo.s(5.5), bar_frac, palette::PINK, geo.s(2.7));
    let sum_line = c.fitted(&v.running_summary, (BODY_FACE, geo.px(11.5), 400), geo.s(ic_w - 20.0));
    c.text(geo.x(ic_x0 + 10.0), geo.y(sum_y0 + 53.0), &sum_line, (BODY_FACE, geo.px(11.5), 400), palette::TEXT_MUTED);
    iy = sum_y0 + sum_h + 14.0;

    for line in c.wrap(&v.help_text, help_body_font, geo.s(ic_w)) {
        if iy > info_y1 - 12.0 {
            break;
        }
        c.text(geo.x(ic_x0), geo.y(iy), &line, help_body_font, palette::TEXT_MUTED);
        iy += 18.0;
    }

    if v.options.len() > 1 && iy < info_y1 - 36.0 {
        iy += 6.0;
        c.text(geo.x(ic_x0), geo.y(iy), &upper(&v.words.options, v.chinese), badge_font, palette::PEACH);
        iy += 17.0;
        for (idx, (opt_label, current)) in v.options.iter().enumerate() {
            if iy > info_y1 - 14.0 {
                break;
            }
            let choosing_here = v.choosing == Some(idx);
            if choosing_here {
                c.rounded_rect(geo.x(ic_x0), geo.y(iy - 9.0), geo.x(ic_x1), geo.y(iy + 9.0), geo.s(3.5), palette::SELECTED_BG, 0.90);
            } else if *current {
                c.rect(geo.x(ic_x0), geo.y(iy - 7.0), geo.x(ic_x0 + 3.0), geo.y(iy + 7.0), palette::PINK, 0.95);
            }
            let col = if choosing_here {
                palette::SELECTED_INK
            } else if *current {
                palette::TEXT
            } else {
                palette::TEXT_MUTED
            };
            let fit_opt = c.fitted(opt_label, if *current { help_strong_font } else { help_body_font }, geo.s(ic_w - 14.0));
            c.text(geo.x(ic_x0 + 10.0), geo.y(iy), &fit_opt, if *current { help_strong_font } else { help_body_font }, col);
            iy += 19.0;
        }
    }

    for note in &v.notes {
        if iy > info_y1 - 12.0 {
            break;
        }
        for l in c.wrap(note, (BODY_FACE, geo.px(11.5), 400), geo.s(ic_w)) {
            if iy > info_y1 - 10.0 {
                break;
            }
            c.text(geo.x(ic_x0), geo.y(iy), &l, (BODY_FACE, geo.px(11.5), 400), palette::PEACH);
            iy += 15.0;
        }
    }

    // Bottom Hardware Card
    c.rounded_rect(geo.x(rx_col0), geo.y(hw_y0), geo.x(rx_col1), geo.y(hw_y1), r_card, palette::CARD_ALT, card_alpha);
    c.rounded_outline(geo.x(rx_col0), geo.y(hw_y0), geo.x(rx_col1), geo.y(hw_y1), r_card, stroke_1, palette::BORDER, 0.55);

    let hw_x0 = geo.x(ic_x0);
    let hw_x1 = geo.x(ic_x1);
    let hw_w = hw_x1 - hw_x0;
    let hw_lbl_f = (TITLE_FACE, geo.px(11.5), 700);
    let hw_val_f = (TITLE_FACE, geo.px(11.5), 700);

    let vram_pct = if v.hw.vram_budget_mb > 0 {
        (v.hw.vram_used_mb as f32 / v.hw.vram_budget_mb as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let vram_txt = if v.hw.vram_budget_mb > 0 {
        format!("{} / {} MB ({:.0}%)", v.hw.vram_used_mb, v.hw.vram_budget_mb, vram_pct * 100.0)
    } else {
        t("overlay.na").to_owned()
    };
    c.text(hw_x0, geo.y(hw_y0 + 16.0), t("overlay.hw.vram"), hw_lbl_f, palette::TEXT_MUTED);
    c.text_right(hw_x1, geo.y(hw_y0 + 16.0), &vram_txt, hw_val_f, palette::VRAM_GOLD);
    draw_progress_bar(&mut c, hw_x0, geo.y(hw_y0 + 28.0), hw_w, geo.s(7.0), vram_pct, palette::VRAM_GOLD, geo.s(3.5));

    let ram_txt = if v.hw.ram_used_mb > 0 {
        format!("{:.2} GB", v.hw.ram_used_mb as f32 / 1024.0)
    } else {
        t("overlay.na").to_owned()
    };
    c.text(hw_x0, geo.y(hw_y0 + 48.0), "RAM", hw_lbl_f, palette::TEXT_MUTED);
    c.text_right(hw_x1, geo.y(hw_y0 + 48.0), &ram_txt, hw_val_f, palette::PINK);

    let cpu_pct = (v.hw.cpu_percent / 100.0).clamp(0.0, 1.0);
    c.text(hw_x0, geo.y(hw_y0 + 70.0), t("overlay.hw.cpu"), hw_lbl_f, palette::TEXT_MUTED);
    c.text_right(hw_x1, geo.y(hw_y0 + 70.0), &load_with_temp(v.hw.cpu_percent, v.hw.cpu_temp_c), hw_val_f, palette::TEXT);
    draw_progress_bar(&mut c, hw_x0, geo.y(hw_y0 + 82.0), hw_w, geo.s(6.5), cpu_pct, palette::MANGO_BLUE, geo.s(3.2));

    let gpu_pct = (v.hw.gpu_percent / 100.0).clamp(0.0, 1.0);
    c.text(hw_x0, geo.y(hw_y0 + 102.0), t("overlay.hw.gpu"), hw_lbl_f, palette::TEXT_MUTED);
    c.text_right(hw_x1, geo.y(hw_y0 + 102.0), &load_with_temp(v.hw.gpu_percent, v.hw.gpu_temp_c), hw_val_f, palette::TEXT);
    draw_progress_bar(&mut c, hw_x0, geo.y(hw_y0 + 114.0), hw_w, geo.s(6.5), gpu_pct, palette::CYAN, geo.s(3.2));

    let fps_lbl = match (v.hw.fps, v.hw.shown_fps) {
        (Some(raw), Some(shown)) if shown > raw + 0.5 => format!("{raw:.0} (+{:.0} = {shown:.0}) FPS", shown - raw),
        (Some(raw), _) => format!("{raw:.0} FPS"),
        _ => "-- FPS".to_owned(),
    };
    let status_f = (BODY_FACE, geo.px(10.5), 600);
    let pipe_txt = format!("{} · FG {} · {}", v.pipeline.upscaler, v.pipeline.fg, v.pipeline.reflex_fw);
    let fps_f = (TITLE_FACE, geo.px(11.5), 700);
    let fps_w = c.width(&fps_lbl, fps_f);
    c.text(hw_x0, geo.y(hw_y0 + 136.0), &fps_lbl, fps_f, palette::MANGO_GREEN);
    let pipe_fit = c.fitted(&pipe_txt, status_f, (hw_w - fps_w - geo.s(10.0)).max(geo.s(60.0)));
    c.text_right(hw_x1, geo.y(hw_y0 + 136.0), &pipe_fit, status_f, palette::TEXT_MUTED);

    // 6. Footer bar.
    let foot_y = ry1 - footer_h;
    c.line((cx0 + 1.0, geo.y(foot_y)), (cx1 - 1.0, geo.y(foot_y)), stroke_1, palette::BORDER, 0.45);
    let foot_mid = geo.y(foot_y + footer_h * 0.5);
    let foot_f = (BODY_FACE, geo.px(11.5), 400);
    let hints = if v.pad {
        t("look.hints.pad")
    } else {
        t("look.hints.keys")
    };
    let hint_w = c.width(hints, foot_f);
    c.text_right(geo.x(rx1 - pad_x), foot_mid, hints, foot_f, palette::TEXT_MUTED);

    let left_room = (geo.x(rx1 - pad_x) - hint_w - geo.x(rx0 + pad_x) - geo.s(24.0)).max(geo.s(120.0));
    if let Some(note) = &v.foot_note {
        let fit_note = c.fitted(note, foot_f, left_room);
        c.text(geo.x(rx0 + pad_x), foot_mid, &fit_note, foot_f, palette::PEACH);
    } else if counter.0 > 0 {
        c.text(geo.x(rx0 + pad_x), foot_mid, &format!("{} / {}", counter.0, counter.1), foot_f, palette::TEXT_MUTED);
    }

    // 7. Reset Tab confirmation modal.
    if v.ask_reset {
        c.rounded_rect(cx0, cy0, cx1, cy1, card_r, palette::BG_BASE, 0.72);
        let mw = geo.s(540.0);
        let mh = geo.s(230.0);
        let mx0 = (cx0 + cx1 - mw) * 0.5;
        let my0 = (cy0 + cy1 - mh) * 0.5;
        c.rounded_rect(mx0, my0, mx0 + mw, my0 + mh, card_r, palette::CARD, 0.98);
        c.rounded_outline(mx0, my0, mx0 + mw, my0 + mh, card_r, stroke_1 * 1.3, palette::PINK, 0.95);
        c.text(mx0 + geo.s(28.0), my0 + geo.s(42.0), &v.words.reset_title, (TITLE_FACE, geo.px(22.0), 700), palette::TEXT);
        let mut ty = my0 + geo.s(86.0);
        for l in c.wrap(&v.words.reset_text, help_body_font, mw - geo.s(56.0)) {
            c.text(mx0 + geo.s(28.0), ty, &l, help_body_font, palette::TEXT_MUTED);
            ty += geo.s(24.0);
        }
        let bw = geo.s(120.0);
        let bh = geo.s(36.0);
        let by = my0 + mh - geo.s(58.0);
        draw_pill_button(&mut c, mx0 + mw - geo.s(28.0) - bw, by, bw, bh, geo.s(6.0), palette::CARD_ALT, palette::BORDER, stroke_1, &v.words.no, btn_font, palette::TEXT);
        draw_pill_button(&mut c, mx0 + mw - geo.s(40.0) - bw * 2.0, by, bw, bh, geo.s(6.0), palette::CORAL, palette::PEACH, stroke_1, &v.words.yes, btn_font, (255, 255, 255));
    }

    Some((w, h, c.finish()))
}

/// `34%`, or `34%  ·  62°C` when the temperature is known.
fn load_with_temp(percent: f32, temp_c: Option<u32>) -> String {
    match temp_c {
        Some(t) => format!("{percent:.0}%  ·  {t}°C"),
        None => format!("{percent:.0}%"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_shows_the_temperature_when_known() {
        assert_eq!(load_with_temp(34.4, Some(62)), "34%  ·  62°C");
        assert_eq!(load_with_temp(34.6, None), "35%");
    }

    #[test]
    fn untested_tabs() {
        assert_eq!(untested_tab("shadow_soft_shadows"), 1);
        assert_eq!(untested_tab("rt_local_shadows"), 1);
        assert_eq!(untested_tab("water_quality"), 3);
        assert_eq!(untested_tab("tex_lod_scale_hd"), 2);
        assert_eq!(untested_tab("lighting_quality"), 0);
    }

    #[test]
    fn controls_tab_includes_keyboard_driving_toggle() {
        let controls = LAYOUT
            .iter()
            .find(|(tab, _, _)| *tab == "look.tab.controls")
            .expect("controls tab");
        assert!(
            controls
                .2
                .iter()
                .any(|(_, _, items)| items.contains(&"*keyboard_driving"))
        );
    }

    #[test]
    fn performance_tab_includes_draw_and_density_sliders() {
        let perf = LAYOUT
            .iter()
            .find(|(tab, _, _)| *tab == "look.tab.performance")
            .expect("performance tab");
        assert!(perf.2.iter().any(|(_, _, items)| items.contains(&"draw_scale")));
        assert!(perf.2.iter().any(|(_, _, items)| items.contains(&"crowd_density")));
        assert!(perf.2.iter().any(|(_, _, items)| items.contains(&"traffic_density")));
    }

    #[test]
    fn settings_card_does_not_overlap_corner_hud() {
        for (w, h) in [(1920, 1080), (1280, 720), (3840, 2160)] {
            for mode in [perf::Mode::Compact, perf::Mode::Detailed] {
                let s = (h as f32 / 1080.0).clamp(0.65, 2.5);
                let inset = ((16.0 * (h as f32 / 1080.0)).round().clamp(8.0, 48.0)) as u32;
                let (hw, hh) = match mode {
                    perf::Mode::Compact => ((328.0 * s).ceil() as u32, (368.0 * s).ceil() as u32),
                    perf::Mode::Detailed => ((356.0 * s).ceil() as u32, (684.0 * s).ceil() as u32),
                    perf::Mode::Hidden => unreachable!(),
                };
                let (rx0, _ry0, rx1, _ry1) = compute_card_rect(w, h, Some((inset, inset, hw, hh)));
                let k = (w as f32 / 1920.0).min(h as f32 / 1080.0);
                let ox = (w as f32 - 1920.0 * k) * 0.5;
                let card_left_px = ox + rx0 * k;
                let card_right_px = ox + rx1 * k;
                assert!(
                    card_left_px >= (inset + hw) as f32 + 10.0,
                    "overlap at {w}x{h} {:?}: card_left={card_left_px} hud_right={}",
                    mode,
                    inset + hw
                );
                assert!(card_right_px <= w as f32, "card right {card_right_px} exceeds {w}");
            }
        }
    }

    fn sample(ask_reset: bool) -> View {
        let row = |label: &str, control| Line::Row {
            label: label.into(),
            value: "b".into(),
            values: vec!["a".into(), "b".into()],
            control,
            dim: false,
            env_locked: false,
            pending: true,
        };
        View {
            chinese: false,
            title: "MIAMIVICE SETTINGS".into(),
            subtitle: "Subtitle".into(),
            tabs: (0..7).map(|i| format!("TAB {i}")).collect(),
            tab: 5,
            lines: vec![
                Line::Heading("H".into()),
                row("one", Control::Choice),
                row("two", Control::Switch(true)),
            ],
            picked: 1,
            help_title: "T".into(),
            help_text: "some help text that wraps".into(),
            active_badge: "b".into(),
            running_summary: "Active: b".into(),
            when_tag: Some((t("look.tag.now").into(), true)),
            options: vec![("a".into(), true), ("b".into(), false)],
            choosing: None,
            notes: vec!["note".into()],
            foot_note: Some("pending".into()),
            pad: false,
            ask_reset,
            see: 80,
            text: 1.0,
            hw: HardwareSnapshot {
                vram_used_mb: 5800,
                vram_budget_mb: 9100,
                ram_used_mb: 6420,
                cpu_percent: 34.0,
                gpu_percent: 54.0,
                gpu_temp_c: Some(60),
                cpu_temp_c: Some(55),
                fps: Some(11.0),
                shown_fps: Some(44.0),
            },
            pipeline: perf::PipelineSummary {
                upscaler: "DLSS Quality (0.67)".into(),
                dlss_fx: "RR Off · NR Off".into(),
                fg: "DLSS 4x SL".into(),
                reflex_fw: "On".into(),
            },
            words: Words {
                options: "Options".into(),
                reset_tab_btn: "Reset Tab [F]".into(),
                apply_close_btn: "Apply / Close [Esc]".into(),
                reset_title: "RESET?".into(),
                reset_text: "text".into(),
                yes: "YES".into(),
                no: "NO".into(),
            },
        }
    }

    #[test]
    fn dlss_fx_and_frame_warp_live_in_proper_tabs() {
        let up = LAYOUT.iter().find(|(t, _, _)| *t == "look.tab.upscaling").unwrap();
        for k in ["ray_reconstruction", "neural_rendering", "neural_rendering_scale", "neural_rendering_intensity"] {
            assert!(up.2.iter().any(|(_, _, items)| items.contains(&k)), "{k} missing from upscaling tab");
        }
        let fr = LAYOUT.iter().find(|(t, _, _)| *t == "look.tab.frames").unwrap();
        for k in ["frame_warp", "frame_warp_reach"] {
            assert!(fr.2.iter().any(|(_, _, items)| items.contains(&k)), "{k} missing from frames tab");
        }
        let mem = LAYOUT.iter().find(|(t, _, _)| *t == "look.tab.memory").unwrap();
        assert!(mem.2.iter().any(|(_, _, items)| items.contains(&"texture_detail")));
    }

    #[test]
    fn paints() {
        for ask in [false, true] {
            let (w, h, px) = paint(&sample(ask), 1280, 720).expect("painted");
            assert_eq!(px.len(), (w * h) as usize);
            assert!(px.iter().any(|p| p[3] == 255));
        }
        // The outer backdrop is see-through (see = 20 -> 204 alpha).
        let (_, _, px) = paint(&sample(false), 1280, 720).unwrap();
        assert!(px.iter().any(|p| p[3] == 204));
    }
}
