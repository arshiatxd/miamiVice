// --- Native 2-PC UDP Co-op Launcher Card ---

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui};

use crate::config::LauncherConfig;
use crate::theme::{Palette, rounded_card, soft_btn};

pub const DEFAULT_PORT: u16 = 27777;
pub const LAN_BEACON_PORT: u16 = 27778;
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Clone, Debug)]
struct NetIps {
    lan_ip: Option<Ipv4Addr>,
    tailscale_ip: Option<Ipv4Addr>,
}

#[derive(Clone, Debug)]
pub struct DiscoveredLanHost {
    pub addr: SocketAddrV4,
    pub host_name: String,
    pub players: u8,
    pub max_players: u8,
    pub has_pin: bool,
}

static NET_IPS: LazyLock<Mutex<(NetIps, Instant)>> = LazyLock::new(|| {
    Mutex::new((detect_network_ips(), Instant::now()))
});
static LAN_FOUND: LazyLock<Mutex<Vec<DiscoveredLanHost>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn udp_probe_local(remote: &str) -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect(remote).ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..=127).contains(&o[1])
}

#[cfg(windows)]
fn scan_tailscale_ipconfig() -> Option<Ipv4Addr> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("ipconfig")
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let txt = String::from_utf8_lossy(&out.stdout);
    for line in txt.lines() {
        if let Some((_, rhs)) = line.split_once(':') {
            let candidate = rhs.trim().trim_end_matches("(Preferred)").trim();
            if let Ok(ip) = candidate.parse::<Ipv4Addr>()
                && is_tailscale_ipv4(ip)
            {
                return Some(ip);
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn scan_tailscale_ipconfig() -> Option<Ipv4Addr> {
    None
}

fn detect_network_ips() -> NetIps {
    let tailscale_ip = udp_probe_local("100.100.100.100:53")
        .filter(|ip| is_tailscale_ipv4(*ip))
        .or_else(scan_tailscale_ipconfig);
    let lan_ip = udp_probe_local("1.1.1.1:80")
        .or_else(|| udp_probe_local("192.168.1.1:80"))
        .or_else(|| udp_probe_local("10.0.0.1:80"));
    NetIps { lan_ip, tailscale_ip }
}

fn cached_ips() -> NetIps {
    let mut g = NET_IPS.lock().unwrap_or_else(|e| e.into_inner());
    if g.1.elapsed() > Duration::from_secs(15) {
        g.0 = detect_network_ips();
        g.1 = Instant::now();
    }
    g.0.clone()
}

fn invite_checksum(bytes: &[u8; 8]) -> u8 {
    let mut crc = 0x5Au8;
    for &b in bytes {
        crc = crc.rotate_left(3) ^ b ^ 0xA5;
    }
    crc
}

pub fn encode_invite(ip: Ipv4Addr, port: u16, pin: u16) -> String {
    let mut payload = [0u8; 8];
    payload[0..4].copy_from_slice(&ip.octets());
    payload[4..6].copy_from_slice(&port.to_le_bytes());
    payload[6..8].copy_from_slice(&pin.to_le_bytes());
    let mut raw = [0u8; 9];
    raw[0..8].copy_from_slice(&payload);
    raw[8] = invite_checksum(&payload);

    let mut chars = [0u8; 15];
    let mut bit_buf = 0u32;
    let mut bits = 0u32;
    let mut idx = 0usize;
    for b in raw {
        bit_buf = (bit_buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 && idx < 15 {
            bits -= 5;
            chars[idx] = CROCKFORD[((bit_buf >> bits) & 0x1F) as usize];
            idx += 1;
        }
    }
    if bits > 0 && idx < 15 {
        chars[idx] = CROCKFORD[((bit_buf << (5 - bits)) & 0x1F) as usize];
    }
    let s = std::str::from_utf8(&chars).unwrap_or("");
    format!("MV-{}-{}-{}", &s[0..5], &s[5..10], &s[10..15])
}

fn crockford_val(ch: u8) -> Option<u8> {
    let c = match ch.to_ascii_uppercase() {
        b'O' => b'0',
        b'I' | b'L' => b'1',
        other => other,
    };
    CROCKFORD.iter().position(|&x| x == c).map(|i| i as u8)
}

pub fn decode_invite(code: &str) -> Result<(SocketAddrV4, u16), String> {
    let stripped: String = code
        .trim()
        .strip_prefix("MV-")
        .or_else(|| code.trim().strip_prefix("mv-"))
        .unwrap_or(code.trim())
        .chars()
        .filter(|&c| c != '-' && !c.is_whitespace())
        .collect();
    if stripped.len() != 15 {
        return Err("Invite code must be MV-XXXXX-XXXXX-XXXXX".into());
    }
    let mut raw = [0u8; 9];
    let mut bit_buf = 0u32;
    let mut bits = 0u32;
    let mut out_idx = 0usize;
    for b in stripped.bytes() {
        let v = crockford_val(b).ok_or_else(|| "Invalid invite code character".to_owned())?;
        bit_buf = (bit_buf << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 && out_idx < 9 {
            bits -= 8;
            raw[out_idx] = ((bit_buf >> bits) & 0xFF) as u8;
            out_idx += 1;
        }
    }
    if out_idx != 9 {
        return Err("Truncated invite code".into());
    }
    let payload: [u8; 8] = raw[0..8].try_into().unwrap();
    if invite_checksum(&payload) != raw[8] {
        return Err("Invite code checksum failed".into());
    }
    let ip = Ipv4Addr::new(payload[0], payload[1], payload[2], payload[3]);
    let port = u16::from_le_bytes([payload[4], payload[5]]);
    let pin = u16::from_le_bytes([payload[6], payload[7]]);
    if port == 0 {
        return Err("Invalid port 0".into());
    }
    Ok((SocketAddrV4::new(ip, port), pin))
}

fn scan_lan_once() -> Vec<DiscoveredLanHost> {
    let Ok(sock) = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, LAN_BEACON_PORT)) else {
        return Vec::new();
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(220)));
    let mut out = Vec::new();
    let mut buf = [0u8; 128];
    let until = Instant::now() + Duration::from_millis(650);
    while Instant::now() < until {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { break };
        if n >= 35 && &buf[0..4] == b"MVCP" && buf[4] == 1 && buf[5] == 10
            && let std::net::SocketAddr::V4(v4) = from
        {
            let name_end = buf[6..30].iter().position(|&b| b == 0).unwrap_or(24);
            let host_name = String::from_utf8_lossy(&buf[6..6 + name_end]).trim().to_owned();
            let game_port = u16::from_le_bytes([buf[30], buf[31]]);
            let players = buf[32];
            let max_players = buf[33];
            let has_pin = buf[34] != 0;
            let addr = SocketAddrV4::new(*v4.ip(), game_port);
            if !out.iter().any(|h: &DiscoveredLanHost| h.addr == addr) {
                out.push(DiscoveredLanHost { addr, host_name, players, max_players, has_pin });
            }
        }
    }
    out
}

pub fn draw_coop_card(
    ui: &mut Ui,
    pal: &Palette,
    cfg: &mut LauncherConfig,
    toast_out: &mut Option<String>,
) {
    let rt = Path::new(&cfg.runtime_dir);
    let shvi_ok = crate::modcatalog::is_on(&cfg.runtime_dir, "scripthook");
    let asi_ok = rt.join("scripthook").join("shvi").join("plugins").join("mivc_coop.asi").is_file();
    let ips = cached_ips();
    let pin_num = cfg.coop_pin.trim().parse::<u16>().unwrap_or(0);
    let port = if cfg.coop_port == 0 { DEFAULT_PORT } else { cfg.coop_port };

    let invite_ts = ips.tailscale_ip.map(|ip| encode_invite(ip, port, pin_num));
    let invite_lan = ips.lan_ip.map(|ip| encode_invite(ip, port, pin_num));
    let preferred_invite = invite_ts.clone().or_else(|| invite_lan.clone());

    rounded_card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Online Co-op (2-PC Direct UDP Sync)")).size(14.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (badge, col) = match (shvi_ok, asi_ok) {
                    (true, true) => ("SHVI + mivc_coop.asi Ready", pal.cyan),
                    (true, false) => ("mivc_coop.asi missing", pal.peach),
                    (false, _) => ("Requires ScriptHookVI.dll in scripthook\\shvi\\", pal.peach),
                };
                ui.label(RichText::new(crate::i18n::translate_ui(badge)).size(11.5).strong().color(col));
            });
        });
        ui.label(
            RichText::new(crate::i18n::translate_ui("Each player runs GTA VI locally (~20 KB/s UDP, zero video streaming). Connect in Launcher or anytime in-game via the F1 menu -> Co-op tab."))
                .size(11.5)
                .color(pal.text_muted),
        );
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Co-op Mode:")).size(12.0).color(pal.text));
            for (val, label) in [("off", "Off (Toggle In-Game)"), ("host", "Host Session"), ("join", "Join Friend")] {
                let selected = cfg.coop_mode.eq_ignore_ascii_case(val);
                let btn = egui::Button::new(
                    RichText::new(crate::i18n::translate_ui(label))
                        .size(11.5)
                        .color(if selected { egui::Color32::WHITE } else { pal.text_muted }),
                )
                .fill(if selected { pal.pink } else { pal.card_alt });
                if ui.add(btn).clicked() {
                    cfg.coop_mode = val.to_owned();
                }
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(crate::i18n::translate_ui("Player Name:")).size(11.5).color(pal.text_muted));
            ui.add_sized([140.0, 22.0], egui::TextEdit::singleline(&mut cfg.coop_player_name));

            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::translate_ui("UDP Port:")).size(11.5).color(pal.text_muted));
            let mut port_str = port.to_string();
            if ui.add_sized([68.0, 22.0], egui::TextEdit::singleline(&mut port_str)).changed()
                && let Ok(p) = port_str.trim().parse::<u16>()
                && p > 0
            {
                cfg.coop_port = p;
            }

            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::translate_ui("PIN (optional):")).size(11.5).color(pal.text_muted));
            ui.add_sized([68.0, 22.0], egui::TextEdit::singleline(&mut cfg.coop_pin).hint_text("0 = open"));
        });

        ui.add_space(6.0);
        if cfg.coop_mode.eq_ignore_ascii_case("join") {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(crate::i18n::translate_ui("Friend Invite / IP:")).size(11.5).color(pal.text_muted));
                ui.add_sized(
                    [260.0, 22.0],
                    egui::TextEdit::singleline(&mut cfg.coop_join_target).hint_text("MV-XXXXX-XXXXX-XXXXX or 100.x.y.z:27777"),
                );
                if cfg.coop_join_target.trim().to_ascii_uppercase().starts_with("MV-") {
                    match decode_invite(&cfg.coop_join_target) {
                        Ok((addr, p)) => {
                            let pin_note = if p == 0 { String::new() } else { format!(" · PIN {p}") };
                            ui.label(RichText::new(format!("-> {addr}{pin_note}")).size(11.0).color(pal.cyan));
                        }
                        Err(e) => {
                            ui.label(RichText::new(e).size(11.0).color(pal.peach));
                        }
                    }
                }
                if ui.add(soft_btn("Scan LAN", pal)).clicked() {
                    let found = scan_lan_once();
                    if let Some(first) = found.first() {
                        cfg.coop_join_target = first.addr.to_string();
                        *toast_out = Some(format!("Found LAN host {} ({})", first.host_name, first.addr));
                    } else {
                        *toast_out = Some("No LAN hosts broadcasting on UDP 27778 yet.".into());
                    }
                    *LAN_FOUND.lock().unwrap_or_else(|e| e.into_inner()) = found;
                }
            });
            let lan_list = LAN_FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !lan_list.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for h in &lan_list {
                        let lock = if h.has_pin { " [PIN]" } else { "" };
                        let txt = format!("Join {} ({}, {}/{}{})", h.host_name, h.addr, h.players, h.max_players, lock);
                        if ui.add(soft_btn(&txt, pal)).clicked() {
                            cfg.coop_join_target = h.addr.to_string();
                        }
                    }
                });
            }
        } else {
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.55))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let ip_info = match (ips.tailscale_ip, ips.lan_ip) {
                            (Some(ts), Some(lan)) => format!("Tailscale IP: {ts} · LAN IP: {lan}"),
                            (Some(ts), None) => format!("Tailscale IP: {ts}"),
                            (None, Some(lan)) => format!("LAN IP: {lan} (install Tailscale for easy internet play)"),
                            (None, None) => "No active LAN/Tailscale IPv4 detected".into(),
                        };
                        ui.label(RichText::new(ip_info).size(11.5).color(pal.text_muted));
                    });
                    if let Some(code) = &preferred_invite {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("Your Invite Code: {code}")).size(12.0).strong().color(pal.cyan));
                            if ui.add(soft_btn("Copy Invite Code", pal)).clicked() {
                                ui.ctx().copy_text(code.clone());
                                *toast_out = Some(format!("Copied Invite Code: {code}"));
                            }
                            if let Some(lan_code) = invite_lan.as_ref().filter(|l| Some(*l) != invite_ts.as_ref())
                                && ui.add(soft_btn("Copy LAN Code", pal)).clicked()
                            {
                                ui.ctx().copy_text(lan_code.clone());
                                *toast_out = Some(format!("Copied LAN Invite Code: {lan_code}"));
                            }
                        });
                    }
                });
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut cfg.coop_sync_world, crate::i18n::translate_ui("Sync Time & Weather from Host"));
            ui.checkbox(&mut cfg.coop_friendly_fire, crate::i18n::translate_ui("Friendly Fire"));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_invite_code_matches_runtime_format() {
        let code = encode_invite(Ipv4Addr::new(100, 84, 19, 203), 27777, 1337);
        assert!(code.starts_with("MV-") && code.len() == 20);
        let (addr, pin) = decode_invite(&code).expect("decode works");
        assert_eq!(addr, SocketAddrV4::new(Ipv4Addr::new(100, 84, 19, 203), 27777));
        assert_eq!(pin, 1337);
    }
}
