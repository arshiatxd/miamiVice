// --- Co-op UDP Wire Protocol & Invite Codes ---

use std::net::{Ipv4Addr, SocketAddrV4};

pub const MAGIC: [u8; 4] = *b"MVCP";
pub const PROTOCOL_VERSION: u8 = 1;
pub const DEFAULT_PORT: u16 = 27777;
pub const LAN_BEACON_PORT: u16 = 27778;
pub const MAX_NAME_LEN: usize = 24;

pub const FLAG_IN_VEHICLE: u16 = 1 << 0;
pub const FLAG_DRIVER: u16 = 1 << 1;
pub const FLAG_SHOOTING: u16 = 1 << 2;
pub const FLAG_AIMING: u16 = 1 << 3;
pub const FLAG_DEAD: u16 = 1 << 4;
pub const FLAG_SPRINTING: u16 = 1 << 5;

pub const REJECT_BAD_PIN: u8 = 1;
pub const REJECT_FULL: u8 = 2;
pub const REJECT_VERSION: u8 = 3;

pub const EVENT_REUNITE: u8 = 1;
pub const EVENT_SHOT_FIRED: u8 = 2;
pub const EVENT_TELEPORT_REQUEST: u8 = 3;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Clone, Debug, PartialEq)]
pub enum Packet {
    Hello {
        pin: u16,
        name: [u8; MAX_NAME_LEN],
    },
    Welcome {
        slot: u8,
        session_id: u32,
        pin: u16,
        host_name: [u8; MAX_NAME_LEN],
        sync_world: bool,
        friendly_fire: bool,
    },
    Reject {
        reason: u8,
    },
    State(PlayerStatePacket),
    WorldSync {
        day_minute: u16,
        weather_kind: u8,
        frozen: bool,
    },
    Event {
        kind: u8,
        from_slot: u8,
        target_pos: [f32; 3],
        heading: f32,
        weapon_hash: u32,
    },
    Ping {
        nonce: u32,
        send_ms: u32,
    },
    Pong {
        nonce: u32,
        send_ms: u32,
    },
    Leave {
        slot: u8,
    },
    LanBeacon {
        host_name: [u8; MAX_NAME_LEN],
        game_port: u16,
        players: u8,
        max_players: u8,
        has_pin: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PlayerStatePacket {
    pub slot: u8,
    pub seq: u32,
    pub time_ms: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
    pub health: u16,
    pub flags: u16,
    pub ped_model: u64,
    pub weapon_hash: u32,
    pub veh_model: u64,
    pub veh_pos: [f32; 3],
    pub veh_rot: [f32; 3],
    pub veh_vel: [f32; 3],
    pub seat: i8,
}

pub fn encode_name(s: &str) -> [u8; MAX_NAME_LEN] {
    let mut out = [0u8; MAX_NAME_LEN];
    let bytes = s.trim().as_bytes();
    let n = bytes.len().min(MAX_NAME_LEN);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

pub fn decode_name(buf: &[u8; MAX_NAME_LEN]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_owned()
}

// --- Binary Serialization ---

fn push_f32_3(out: &mut Vec<u8>, v: [f32; 3]) {
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

fn read_u16(b: &[u8], off: &mut usize) -> Option<u16> {
    let s = b.get(*off..*off + 2)?;
    *off += 2;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32(b: &[u8], off: &mut usize) -> Option<u32> {
    let s = b.get(*off..*off + 4)?;
    *off += 4;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64(b: &[u8], off: &mut usize) -> Option<u64> {
    let s = b.get(*off..*off + 8)?;
    *off += 8;
    Some(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn read_f32(b: &[u8], off: &mut usize) -> Option<f32> {
    Some(f32::from_bits(read_u32(b, off)?))
}

fn read_f32_3(b: &[u8], off: &mut usize) -> Option<[f32; 3]> {
    let v = [read_f32(b, off)?, read_f32(b, off)?, read_f32(b, off)?];
    v.iter().all(|x| x.is_finite()).then_some(v)
}

fn read_name(b: &[u8], off: &mut usize) -> Option<[u8; MAX_NAME_LEN]> {
    let s = b.get(*off..*off + MAX_NAME_LEN)?;
    *off += MAX_NAME_LEN;
    let mut out = [0u8; MAX_NAME_LEN];
    out.copy_from_slice(s);
    Some(out)
}

pub fn encode_packet(pkt: &Packet) -> Vec<u8> {
    let mut out = Vec::with_capacity(112);
    out.extend_from_slice(&MAGIC);
    out.push(PROTOCOL_VERSION);
    match pkt {
        Packet::Hello { pin, name } => {
            out.push(1);
            out.extend_from_slice(&pin.to_le_bytes());
            out.extend_from_slice(name);
        }
        Packet::Welcome { slot, session_id, pin, host_name, sync_world, friendly_fire } => {
            out.push(2);
            out.push(*slot);
            out.extend_from_slice(&session_id.to_le_bytes());
            out.extend_from_slice(&pin.to_le_bytes());
            out.extend_from_slice(host_name);
            out.push(u8::from(*sync_world));
            out.push(u8::from(*friendly_fire));
        }
        Packet::Reject { reason } => {
            out.push(3);
            out.push(*reason);
        }
        Packet::State(s) => {
            out.push(4);
            out.push(s.slot);
            out.extend_from_slice(&s.seq.to_le_bytes());
            out.extend_from_slice(&s.time_ms.to_le_bytes());
            push_f32_3(&mut out, s.pos);
            push_f32_3(&mut out, s.vel);
            out.extend_from_slice(&s.heading.to_le_bytes());
            out.extend_from_slice(&s.health.to_le_bytes());
            out.extend_from_slice(&s.flags.to_le_bytes());
            out.extend_from_slice(&s.ped_model.to_le_bytes());
            out.extend_from_slice(&s.weapon_hash.to_le_bytes());
            out.extend_from_slice(&s.veh_model.to_le_bytes());
            push_f32_3(&mut out, s.veh_pos);
            push_f32_3(&mut out, s.veh_rot);
            push_f32_3(&mut out, s.veh_vel);
            out.push(s.seat as u8);
        }
        Packet::WorldSync { day_minute, weather_kind, frozen } => {
            out.push(5);
            out.extend_from_slice(&day_minute.to_le_bytes());
            out.push(*weather_kind);
            out.push(u8::from(*frozen));
        }
        Packet::Event { kind, from_slot, target_pos, heading, weapon_hash } => {
            out.push(6);
            out.push(*kind);
            out.push(*from_slot);
            push_f32_3(&mut out, *target_pos);
            out.extend_from_slice(&heading.to_le_bytes());
            out.extend_from_slice(&weapon_hash.to_le_bytes());
        }
        Packet::Ping { nonce, send_ms } => {
            out.push(7);
            out.extend_from_slice(&nonce.to_le_bytes());
            out.extend_from_slice(&send_ms.to_le_bytes());
        }
        Packet::Pong { nonce, send_ms } => {
            out.push(8);
            out.extend_from_slice(&nonce.to_le_bytes());
            out.extend_from_slice(&send_ms.to_le_bytes());
        }
        Packet::Leave { slot } => {
            out.push(9);
            out.push(*slot);
        }
        Packet::LanBeacon { host_name, game_port, players, max_players, has_pin } => {
            out.push(10);
            out.extend_from_slice(host_name);
            out.extend_from_slice(&game_port.to_le_bytes());
            out.push(*players);
            out.push(*max_players);
            out.push(u8::from(*has_pin));
        }
    }
    out
}

pub fn decode_packet(buf: &[u8]) -> Option<Packet> {
    if buf.len() < 6 || buf[0..4] != MAGIC {
        return None;
    }
    if buf[4] != PROTOCOL_VERSION {
        return None;
    }
    let kind = buf[5];
    let mut off = 6usize;
    match kind {
        1 => Some(Packet::Hello {
            pin: read_u16(buf, &mut off)?,
            name: read_name(buf, &mut off)?,
        }),
        2 => {
            let slot = *buf.get(off)?;
            off += 1;
            let session_id = read_u32(buf, &mut off)?;
            let pin = read_u16(buf, &mut off)?;
            let host_name = read_name(buf, &mut off)?;
            let sync_world = *buf.get(off)? != 0;
            let friendly_fire = *buf.get(off + 1)? != 0;
            Some(Packet::Welcome { slot, session_id, pin, host_name, sync_world, friendly_fire })
        }
        3 => Some(Packet::Reject { reason: *buf.get(off)? }),
        4 => {
            let slot = *buf.get(off)?;
            off += 1;
            let seq = read_u32(buf, &mut off)?;
            let time_ms = read_u32(buf, &mut off)?;
            let pos = read_f32_3(buf, &mut off)?;
            let vel = read_f32_3(buf, &mut off)?;
            let heading = read_f32(buf, &mut off)?;
            if !heading.is_finite() {
                return None;
            }
            let health = read_u16(buf, &mut off)?;
            let flags = read_u16(buf, &mut off)?;
            let ped_model = read_u64(buf, &mut off)?;
            let weapon_hash = read_u32(buf, &mut off)?;
            let veh_model = read_u64(buf, &mut off)?;
            let veh_pos = read_f32_3(buf, &mut off)?;
            let veh_rot = read_f32_3(buf, &mut off)?;
            let veh_vel = read_f32_3(buf, &mut off)?;
            let seat = *buf.get(off)? as i8;
            Some(Packet::State(PlayerStatePacket {
                slot,
                seq,
                time_ms,
                pos,
                vel,
                heading,
                health,
                flags,
                ped_model,
                weapon_hash,
                veh_model,
                veh_pos,
                veh_rot,
                veh_vel,
                seat,
            }))
        }
        5 => {
            let day_minute = read_u16(buf, &mut off)?;
            let weather_kind = *buf.get(off)?;
            let frozen = *buf.get(off + 1)? != 0;
            Some(Packet::WorldSync { day_minute, weather_kind, frozen })
        }
        6 => {
            let kind = *buf.get(off)?;
            let from_slot = *buf.get(off + 1)?;
            off += 2;
            let target_pos = read_f32_3(buf, &mut off)?;
            let heading = read_f32(buf, &mut off)?;
            if !heading.is_finite() {
                return None;
            }
            let weapon_hash = read_u32(buf, &mut off)?;
            Some(Packet::Event { kind, from_slot, target_pos, heading, weapon_hash })
        }
        7 => Some(Packet::Ping {
            nonce: read_u32(buf, &mut off)?,
            send_ms: read_u32(buf, &mut off)?,
        }),
        8 => Some(Packet::Pong {
            nonce: read_u32(buf, &mut off)?,
            send_ms: read_u32(buf, &mut off)?,
        }),
        9 => Some(Packet::Leave { slot: *buf.get(off)? }),
        10 => {
            let host_name = read_name(buf, &mut off)?;
            let game_port = read_u16(buf, &mut off)?;
            let players = *buf.get(off)?;
            let max_players = *buf.get(off + 1)?;
            let has_pin = *buf.get(off + 2)? != 0;
            Some(Packet::LanBeacon { host_name, game_port, players, max_players, has_pin })
        }
        _ => None,
    }
}

// --- Shareable Invite Code (MV-XXXXX-XXXXX-XXXXX) ---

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
        return Err("Invite code must be 15 Base32 characters (MV-XXXXX-XXXXX-XXXXX)".into());
    }
    let mut raw = [0u8; 9];
    let mut bit_buf = 0u32;
    let mut bits = 0u32;
    let mut out_idx = 0usize;
    for b in stripped.bytes() {
        let v = crockford_val(b).ok_or_else(|| "Invalid character in invite code".to_owned())?;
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
        return Err("Invite code checksum mismatch (check for typo)".into());
    }
    let ip = Ipv4Addr::new(payload[0], payload[1], payload[2], payload[3]);
    let port = u16::from_le_bytes([payload[4], payload[5]]);
    let pin = u16::from_le_bytes([payload[6], payload[7]]);
    if port == 0 {
        return Err("Invite code specifies invalid port 0".into());
    }
    Ok((SocketAddrV4::new(ip, port), pin))
}

/// Accepts `MV-XXXXX-XXXXX-XXXXX`, `ip:port`, or bare `ip`.
pub fn parse_join_target(raw: &str, fallback_pin: u16) -> Result<(SocketAddrV4, u16), String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Enter an invite code or Host IP address".into());
    }
    if s.to_ascii_uppercase().starts_with("MV-") {
        return decode_invite(s);
    }
    if let Ok(addr) = s.parse::<SocketAddrV4>() {
        return Ok((addr, fallback_pin));
    }
    if let Ok(ip) = s.parse::<Ipv4Addr>() {
        return Ok((SocketAddrV4::new(ip, DEFAULT_PORT), fallback_pin));
    }
    // Try decoding unprefixed 15-char invite code before failing.
    if s.chars().filter(|&c| c != '-').count() == 15
        && let Ok(res) = decode_invite(s)
    {
        return Ok(res);
    }
    Err(format!("Unrecognized host target '{s}' (use MV-XXXXX-XXXXX-XXXXX or ip:port)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_roundtrips() {
        let state = PlayerStatePacket {
            slot: 2,
            seq: 42,
            time_ms: 9123,
            pos: [-500.25, 1120.5, 4.75],
            vel: [1.5, -0.5, 0.0],
            heading: 2.34,
            health: 195,
            flags: FLAG_IN_VEHICLE | FLAG_DRIVER | FLAG_AIMING,
            ped_model: 0x6B13_B6B4_3F95_9856,
            weapon_hash: 0x1B06_D571,
            veh_model: 0x1122_3344_5566_7788,
            veh_pos: [-501.0, 1121.0, 5.0],
            veh_rot: [0.0, 0.0, 130.0],
            veh_vel: [10.0, 2.0, -0.1],
            seat: -1,
        };
        let packets = [
            Packet::Hello { pin: 4321, name: encode_name("Lucia") },
            Packet::Welcome {
                slot: 1,
                session_id: 9999,
                pin: 4321,
                host_name: encode_name("Jason"),
                sync_world: true,
                friendly_fire: false,
            },
            Packet::Reject { reason: REJECT_BAD_PIN },
            Packet::State(state),
            Packet::WorldSync { day_minute: 845, weather_kind: 2, frozen: true },
            Packet::Event {
                kind: EVENT_REUNITE,
                from_slot: 0,
                target_pos: [10.0, 20.0, 30.0],
                heading: 1.57,
                weapon_hash: 0,
            },
            Packet::Ping { nonce: 7, send_ms: 120 },
            Packet::Pong { nonce: 7, send_ms: 120 },
            Packet::Leave { slot: 3 },
            Packet::LanBeacon {
                host_name: encode_name("Arshia"),
                game_port: 27777,
                players: 2,
                max_players: 4,
                has_pin: true,
            },
        ];
        for pkt in &packets {
            let bytes = encode_packet(pkt);
            assert!(bytes.len() <= 112);
            let decoded = decode_packet(&bytes).expect("valid decode");
            assert_eq!(&decoded, pkt);
        }
    }

    #[test]
    fn invite_code_roundtrip_and_checksum() {
        let ip = Ipv4Addr::new(100, 84, 19, 203);
        let code = encode_invite(ip, 27777, 1337);
        assert!(code.starts_with("MV-"));
        assert_eq!(code.len(), 20);
        let (addr, pin) = parse_join_target(&code, 0).expect("invite parses");
        assert_eq!(addr, SocketAddrV4::new(ip, 27777));
        assert_eq!(pin, 1337);

        let mut bad = code.as_bytes().to_vec();
        bad[19] = if bad[19] == b'A' { b'B' } else { b'A' };
        let bad_str = std::str::from_utf8(&bad).unwrap();
        assert!(decode_invite(bad_str).is_err());

        let (direct, p2) = parse_join_target("192.168.1.45", 55).unwrap();
        assert_eq!(direct, SocketAddrV4::new(Ipv4Addr::new(192, 168, 1, 45), DEFAULT_PORT));
        assert_eq!(p2, 55);
    }
}
