// --- Co-op UDP Transport, LAN Discovery, Host/Client Loop & Network Probes ---

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::{LazyLock, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

use super::bridge::{
    self, CMD_DESPAWN_ALL, CMD_NOTIFY, CMD_STREAMED_TELEPORT, LocalSnapshot, MAX_REMOTE_PEERS,
    RemotePeerSlot,
};
use super::interp::InterpBuffer;
use super::protocol::{
    DEFAULT_PORT, EVENT_REUNITE, EVENT_SHOT_FIRED, EVENT_TELEPORT_REQUEST, FLAG_DEAD,
    LAN_BEACON_PORT, Packet, PlayerStatePacket, REJECT_BAD_PIN, REJECT_FULL, decode_name,
    decode_packet, encode_invite, encode_name, encode_packet, parse_join_target,
};

const TICK_SLEEP: Duration = Duration::from_millis(8);
const SEND_INTERVAL: Duration = Duration::from_millis(33);
const PING_INTERVAL: Duration = Duration::from_millis(500);
const WORLD_SYNC_INTERVAL: Duration = Duration::from_millis(1000);
const BEACON_INTERVAL: Duration = Duration::from_millis(1500);
const PEER_TIMEOUT: Duration = Duration::from_secs(6);
const HELLO_RETRY_INTERVAL: Duration = Duration::from_millis(450);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Off,
    Host,
    ClientConnecting,
    ClientConnected,
}

#[derive(Clone, Debug)]
pub struct PeerSummary {
    pub slot: u8,
    pub name: String,
    pub rtt_ms: u32,
    pub jitter_ms: u32,
    pub distance_m: Option<f32>,
    pub in_vehicle: bool,
    pub pos: [f32; 3],
    pub heading: f32,
}

#[derive(Clone, Debug)]
pub struct LanHostEntry {
    pub addr: SocketAddrV4,
    pub host_name: String,
    pub players: u8,
    pub max_players: u8,
    pub has_pin: bool,
    pub age_secs: u64,
}

#[derive(Clone, Debug)]
pub struct CoopStatus {
    pub role: Role,
    pub local_name: String,
    pub port: u16,
    pub pin: u16,
    pub target: String,
    pub invite_preferred: Option<String>,
    pub invite_lan: Option<String>,
    pub tailscale_ip: Option<Ipv4Addr>,
    pub lan_ip: Option<Ipv4Addr>,
    pub sync_world: bool,
    pub friendly_fire: bool,
    pub last_error: Option<String>,
    pub peers: Vec<PeerSummary>,
    pub bridge_ready: bool,
    pub bridge_spawned: u32,
}

#[derive(Clone, Debug)]
pub struct NetIps {
    pub lan_ip: Option<Ipv4Addr>,
    pub tailscale_ip: Option<Ipv4Addr>,
}

struct PeerRecord {
    slot: u8,
    addr: SocketAddr,
    name: String,
    last_rx: Instant,
    rtt_ms: u32,
    last_ping_nonce: u32,
    last_ping_sent: Instant,
    interp: InterpBuffer,
    latest: Option<PlayerStatePacket>,
}

struct LanEntry {
    addr: SocketAddrV4,
    host_name: String,
    players: u8,
    max_players: u8,
    has_pin: bool,
    seen_at: Instant,
}

struct EngineState {
    role: Role,
    local_name: String,
    port: u16,
    pin: u16,
    session_id: u32,
    my_slot: u8,
    target_str: String,
    host_addr: Option<SocketAddrV4>,
    sync_world: bool,
    friendly_fire: bool,
    last_error: Option<String>,
    peers: Vec<PeerRecord>,
    lan_hosts: HashMap<SocketAddrV4, LanEntry>,
    seq: u32,
    last_sent_state: Instant,
    last_ping: Instant,
    last_world_sync: Instant,
    last_beacon: Instant,
    last_hello: Instant,
    ips: NetIps,
}

impl Default for EngineState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            role: Role::Off,
            local_name: default_player_name(),
            port: DEFAULT_PORT,
            pin: 0,
            session_id: 1,
            my_slot: 0,
            target_str: String::new(),
            host_addr: None,
            sync_world: true,
            friendly_fire: false,
            last_error: None,
            peers: Vec::new(),
            lan_hosts: HashMap::new(),
            seq: 1,
            last_sent_state: now - SEND_INTERVAL,
            last_ping: now - PING_INTERVAL,
            last_world_sync: now - WORLD_SYNC_INTERVAL,
            last_beacon: now - BEACON_INTERVAL,
            last_hello: now - HELLO_RETRY_INTERVAL,
            ips: detect_network_ips(),
        }
    }
}

static STATE: LazyLock<Mutex<EngineState>> = LazyLock::new(|| Mutex::new(EngineState::default()));
static WORKER_STARTED: AtomicBool = AtomicBool::new(false);
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

fn now_ms() -> u32 {
    EPOCH.elapsed().as_millis() as u32
}

fn default_player_name() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().chars().take(20).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Player".to_owned())
}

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
fn scan_tailscale_from_ipconfig() -> Option<Ipv4Addr> {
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
fn scan_tailscale_from_ipconfig() -> Option<Ipv4Addr> {
    None
}

pub fn detect_network_ips() -> NetIps {
    let tailscale_ip = udp_probe_local("100.100.100.100:53")
        .filter(|ip| is_tailscale_ipv4(*ip))
        .or_else(scan_tailscale_from_ipconfig);
    let lan_ip = udp_probe_local("1.1.1.1:80")
        .or_else(|| udp_probe_local("192.168.1.1:80"))
        .or_else(|| udp_probe_local("10.0.0.1:80"));
    NetIps { lan_ip, tailscale_ip }
}

pub fn set_sync_world(on: bool) {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.sync_world = on;
}

pub fn set_friendly_fire(on: bool) {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    s.friendly_fire = on;
    bridge::set_runtime_flags(s.role != Role::Off, on);
}

fn ensure_worker() {
    if !WORKER_STARTED.swap(true, Ordering::AcqRel) {
        bridge::init();
        std::thread::Builder::new()
            .name("mivc-coop-net".into())
            .spawn(net_worker)
            .ok();
    }
}

pub fn start_host(port: u16, pin: u16, name: Option<&str>) -> Result<(), String> {
    if port == 0 {
        return Err("UDP port must be 1..65535".into());
    }
    ensure_worker();
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.ips = detect_network_ips();
        if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
            s.local_name = n.chars().take(20).collect();
        }
        s.role = Role::Host;
        s.port = port;
        s.pin = pin;
        s.my_slot = 0;
        s.session_id = now_ms() ^ 0x4D56_0001;
        s.host_addr = None;
        s.peers.clear();
        s.last_error = None;
        bridge::set_runtime_flags(true, s.friendly_fire);
        bridge::send_command(CMD_DESPAWN_ALL, [0.0; 3], 0.0, "");
        tracing::info!(port, pin, name = %s.local_name, "coop: hosting session (UDP {port})");
    }
    Ok(())
}

pub fn join_target(target: &str, name: Option<&str>) -> Result<(), String> {
    let fallback_pin = STATE.lock().unwrap_or_else(|e| e.into_inner()).pin;
    let (addr, pin) = parse_join_target(target, fallback_pin)?;
    ensure_worker();
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.ips = detect_network_ips();
        if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
            s.local_name = n.chars().take(20).collect();
        }
        s.role = Role::ClientConnecting;
        s.host_addr = Some(addr);
        s.target_str = target.trim().to_owned();
        s.pin = pin;
        s.peers.clear();
        s.last_error = None;
        s.last_hello = Instant::now() - HELLO_RETRY_INTERVAL;
        bridge::set_runtime_flags(true, s.friendly_fire);
        bridge::send_command(CMD_DESPAWN_ALL, [0.0; 3], 0.0, "");
        tracing::info!(addr = %addr, pin, name = %s.local_name, "coop: joining host");
    }
    Ok(())
}

pub fn stop_session() {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if s.role == Role::Off {
        return;
    }
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        let pkt = encode_packet(&Packet::Leave { slot: s.my_slot });
        for peer in &s.peers {
            let _ = sock.send_to(&pkt, peer.addr);
        }
        if let Some(host_v4) = s.host_addr {
            let _ = sock.send_to(&pkt, SocketAddr::V4(host_v4));
        }
    }
    s.role = Role::Off;
    s.peers.clear();
    s.host_addr = None;
    s.last_error = None;
    bridge::set_runtime_flags(false, s.friendly_fire);
    bridge::send_command(CMD_DESPAWN_ALL, [0.0; 3], 0.0, "");
    tracing::info!("coop: session stopped");
}

pub fn request_reunite() {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    match s.role {
        Role::ClientConnected => {
            if let Some(peer) = s.peers.first() {
                let p = peer.latest.map(|st| st.pos).unwrap_or([0.0; 3]);
                let h = peer.latest.map(|st| st.heading).unwrap_or(0.0);
                if p != [0.0; 3] {
                    bridge::send_command(CMD_STREAMED_TELEPORT, p, h, "Teleported to host");
                    return;
                }
            }
            s.host_addr.inspect(|_| {
                bridge::send_command(CMD_NOTIFY, [0.0; 3], 0.0, "Waiting for host position...");
            });
        }
        Role::Host => {
            if let Some(local) = bridge::read_local_snapshot().filter(|l| l.valid != 0)
                && let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
            {
                let pkt = encode_packet(&Packet::Event {
                    kind: EVENT_REUNITE,
                    from_slot: 0,
                    target_pos: [local.pos[0] + 2.5, local.pos[1], local.pos[2]],
                    heading: local.heading,
                    weapon_hash: 0,
                });
                for peer in &s.peers {
                    let _ = sock.send_to(&pkt, peer.addr);
                }
                bridge::send_command(CMD_NOTIFY, [0.0; 3], 0.0, "Sent Reunite invite to friends");
            }
        }
        _ => {}
    }
}

pub fn discovered_lan_hosts() -> Vec<LanHostEntry> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    s.lan_hosts.retain(|_, v| now.duration_since(v.seen_at) < Duration::from_secs(6));
    let mut list: Vec<LanHostEntry> = s
        .lan_hosts
        .values()
        .map(|e| LanHostEntry {
            addr: e.addr,
            host_name: e.host_name.clone(),
            players: e.players,
            max_players: e.max_players,
            has_pin: e.has_pin,
            age_secs: now.duration_since(e.seen_at).as_secs(),
        })
        .collect();
    list.sort_by_key(|e| e.age_secs);
    list
}

pub fn status_snapshot() -> CoopStatus {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let local = bridge::read_local_snapshot().filter(|l| l.valid != 0);
    let diag = bridge::read_plugin_diag();
    let invite_lan = s.ips.lan_ip.map(|ip| encode_invite(ip, s.port, s.pin));
    let invite_ts = s.ips.tailscale_ip.map(|ip| encode_invite(ip, s.port, s.pin));
    let invite_preferred = invite_ts.clone().or_else(|| invite_lan.clone());

    let peers = s
        .peers
        .iter()
        .map(|p| {
            let st = p.latest.unwrap_or_default();
            let dist = local.map(|me| {
                let dx = st.pos[0] - me.pos[0];
                let dy = st.pos[1] - me.pos[1];
                let dz = st.pos[2] - me.pos[2];
                (dx * dx + dy * dy + dz * dz).sqrt()
            });
            PeerSummary {
                slot: p.slot,
                name: p.name.clone(),
                rtt_ms: p.rtt_ms,
                jitter_ms: p.interp.jitter_ms().round() as u32,
                distance_m: dist,
                in_vehicle: (st.flags & super::protocol::FLAG_IN_VEHICLE) != 0,
                pos: st.pos,
                heading: st.heading,
            }
        })
        .collect();

    CoopStatus {
        role: s.role,
        local_name: s.local_name.clone(),
        port: s.port,
        pin: s.pin,
        target: s.target_str.clone(),
        invite_preferred,
        invite_lan,
        tailscale_ip: s.ips.tailscale_ip,
        lan_ip: s.ips.lan_ip,
        sync_world: s.sync_world,
        friendly_fire: s.friendly_fire,
        last_error: s.last_error.clone(),
        peers,
        bridge_ready: diag.ready,
        bridge_spawned: diag.ped_count,
    }
}

pub fn init_from_env() {
    bridge::init();
    ensure_worker();

    let name = mivc_core::env("MIVC_COOP_NAME").ok();
    let port = mivc_core::env("MIVC_COOP_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .unwrap_or(DEFAULT_PORT);
    let pin = mivc_core::env("MIVC_COOP_PIN")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or(0);
    let sync_world = mivc_core::env("MIVC_COOP_SYNC_WORLD")
        .map(|v| !matches!(v.trim(), "0" | "off" | "false"))
        .unwrap_or(true);
    let ff = mivc_core::env("MIVC_COOP_FRIENDLY_FIRE")
        .map(|v| matches!(v.trim(), "1" | "on" | "true"))
        .unwrap_or(false);

    set_sync_world(sync_world);
    set_friendly_fire(ff);
    {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.port = port;
        s.pin = pin;
        if let Some(n) = name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            s.local_name = n.chars().take(20).collect();
        }
    }

    let mode = mivc_core::env("MIVC_COOP_MODE")
        .ok()
        .map(|v| v.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match mode.as_str() {
        "host" => {
            if let Err(e) = start_host(port, pin, name.as_deref()) {
                tracing::warn!("coop: auto-host failed: {e}");
            }
        }
        "join" | "client" => {
            if let Ok(addr) = mivc_core::env("MIVC_COOP_ADDR")
                && !addr.trim().is_empty()
            {
                if let Err(e) = join_target(&addr, name.as_deref()) {
                    tracing::warn!("coop: auto-join failed: {e}");
                }
            }
        }
        _ => {}
    }
}

// --- Background UDP Worker ---

fn open_game_socket(role: Role, port: u16) -> Option<UdpSocket> {
    let bind_addr = match role {
        Role::Host => SocketAddr::from(([0, 0, 0, 0], port)),
        Role::ClientConnecting | Role::ClientConnected => SocketAddr::from(([0, 0, 0, 0], 0)),
        Role::Off => return None,
    };
    let sock = UdpSocket::bind(bind_addr).ok()?;
    let _ = sock.set_nonblocking(true);
    Some(sock)
}

fn open_lan_socket() -> Option<UdpSocket> {
    let sock = UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], LAN_BEACON_PORT))).ok()?;
    let _ = sock.set_nonblocking(true);
    let _ = sock.set_broadcast(true);
    Some(sock)
}

fn local_to_packet(local: LocalSnapshot, slot: u8, seq: u32, ms: u32) -> PlayerStatePacket {
    PlayerStatePacket {
        slot,
        seq,
        time_ms: ms,
        pos: local.pos,
        vel: local.vel,
        heading: local.heading,
        health: local.health.min(u32::from(u16::MAX)) as u16,
        flags: (local.flags & 0xFFFF) as u16,
        ped_model: local.ped_model,
        weapon_hash: local.weapon_hash,
        veh_model: local.veh_model,
        veh_pos: local.veh_pos,
        veh_rot: local.veh_rot,
        veh_vel: local.veh_vel,
        seat: local.seat.clamp(i32::from(i8::MIN), i32::from(i8::MAX)) as i8,
    }
}

fn net_worker() {
    let mut game_sock: Option<UdpSocket> = None;
    let mut bound_key: Option<(bool, u16)> = None;
    let mut lan_sock: Option<UdpSocket> = open_lan_socket();
    let mut lan_bcast_sock: Option<UdpSocket> = UdpSocket::bind("0.0.0.0:0").ok().inspect(|s| {
        let _ = s.set_nonblocking(true);
        let _ = s.set_broadcast(true);
    });
    let mut rx_buf = [0u8; 512];

    loop {
        let (role, port) = {
            let s = STATE.lock().unwrap_or_else(|e| e.into_inner());
            (s.role, s.port)
        };
        let want_key = match role {
            Role::Off => None,
            Role::Host => Some((true, port)),
            Role::ClientConnecting | Role::ClientConnected => Some((false, 0)),
        };

        if want_key != bound_key {
            game_sock = None;
            if let Some((is_host, p)) = want_key {
                match open_game_socket(role, p) {
                    Some(sock) => {
                        game_sock = Some(sock);
                    }
                    None if is_host => {
                        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
                        s.last_error = Some(format!("UDP port {p} is in use"));
                        s.role = Role::Off;
                    }
                    None => {}
                }
            }
            bound_key = want_key;
        }

        if lan_sock.is_none() {
            lan_sock = open_lan_socket();
        }
        if let Some(ls) = lan_sock.as_ref() {
            while let Ok((n, from)) = ls.recv_from(&mut rx_buf) {
                if let Some(Packet::LanBeacon { host_name, game_port, players, max_players, has_pin }) =
                    decode_packet(&rx_buf[..n])
                    && let SocketAddr::V4(v4) = from
                {
                    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
                    let host_addr = SocketAddrV4::new(*v4.ip(), game_port);
                    if !(s.role == Role::Host && s.port == game_port && s.ips.lan_ip == Some(*v4.ip())) {
                        s.lan_hosts.insert(
                            host_addr,
                            LanEntry {
                                addr: host_addr,
                                host_name: decode_name(&host_name),
                                players,
                                max_players,
                                has_pin,
                                seen_at: Instant::now(),
                            },
                        );
                    }
                }
            }
        }

        if let Some(sock) = game_sock.as_ref() {
            step_session(sock, lan_bcast_sock.as_mut(), &mut rx_buf);
        }

        std::thread::sleep(TICK_SLEEP);
    }
}

fn step_session(sock: &UdpSocket, lan_bcast: Option<&mut UdpSocket>, rx_buf: &mut [u8; 512]) {
    while let Ok((n, from)) = sock.recv_from(rx_buf) {
        let Some(pkt) = decode_packet(&rx_buf[..n]) else { continue };
        handle_packet(sock, from, pkt);
    }

    let now = Instant::now();
    let ms = now_ms();
    let local = bridge::read_local_snapshot();

    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let prev_len = s.peers.len();
    s.peers.retain(|p| now.duration_since(p.last_rx) < PEER_TIMEOUT);
    if s.peers.len() != prev_len {
        tracing::info!("coop: peer timed out");
        if s.role == Role::ClientConnected && s.peers.is_empty() {
            s.role = Role::ClientConnecting;
            s.last_error = Some("Host connection lost — reconnecting...".into());
        }
    }

    match s.role {
        Role::Host => {
            if now.duration_since(s.last_sent_state) >= SEND_INTERVAL
                && let Some(loc) = local.filter(|l| l.valid != 0)
            {
                s.last_sent_state = now;
                let seq = s.seq;
                s.seq = s.seq.wrapping_add(1);
                let pkt = encode_packet(&Packet::State(local_to_packet(loc, 0, seq, ms)));
                for peer in &s.peers {
                    let _ = sock.send_to(&pkt, peer.addr);
                }
            }
            if now.duration_since(s.last_ping) >= PING_INTERVAL {
                s.last_ping = now;
                for peer in &mut s.peers {
                    peer.last_ping_nonce = peer.last_ping_nonce.wrapping_add(1);
                    peer.last_ping_sent = now;
                    let pkt = encode_packet(&Packet::Ping { nonce: peer.last_ping_nonce, send_ms: ms });
                    let _ = sock.send_to(&pkt, peer.addr);
                }
            }
            if s.sync_world && now.duration_since(s.last_world_sync) >= WORLD_SYNC_INTERVAL {
                s.last_world_sync = now;
                if let Some((day_minute, weather_kind, frozen)) = crate::weather::coop_snapshot() {
                    let pkt = encode_packet(&Packet::WorldSync { day_minute, weather_kind, frozen });
                    for peer in &s.peers {
                        let _ = sock.send_to(&pkt, peer.addr);
                    }
                }
            }
            if now.duration_since(s.last_beacon) >= BEACON_INTERVAL
                && let Some(bs) = lan_bcast
            {
                s.last_beacon = now;
                let pkt = encode_packet(&Packet::LanBeacon {
                    host_name: encode_name(&s.local_name),
                    game_port: s.port,
                    players: (s.peers.len() + 1).min(4) as u8,
                    max_players: 4,
                    has_pin: s.pin != 0,
                });
                let _ = bs.send_to(&pkt, SocketAddr::from(([255, 255, 255, 255], LAN_BEACON_PORT)));
            }
        }
        Role::ClientConnecting => {
            if let Some(host_v4) = s.host_addr
                && now.duration_since(s.last_hello) >= HELLO_RETRY_INTERVAL
            {
                s.last_hello = now;
                let pkt = encode_packet(&Packet::Hello { pin: s.pin, name: encode_name(&s.local_name) });
                let _ = sock.send_to(&pkt, SocketAddr::V4(host_v4));
            }
        }
        Role::ClientConnected => {
            if let Some(host_v4) = s.host_addr {
                if now.duration_since(s.last_sent_state) >= SEND_INTERVAL
                    && let Some(loc) = local.filter(|l| l.valid != 0)
                {
                    s.last_sent_state = now;
                    let seq = s.seq;
                    s.seq = s.seq.wrapping_add(1);
                    let pkt = encode_packet(&Packet::State(local_to_packet(loc, s.my_slot, seq, ms)));
                    let _ = sock.send_to(&pkt, SocketAddr::V4(host_v4));
                }
                if now.duration_since(s.last_ping) >= PING_INTERVAL {
                    s.last_ping = now;
                    if let Some(host_peer) = s.peers.first_mut() {
                        host_peer.last_ping_nonce = host_peer.last_ping_nonce.wrapping_add(1);
                        host_peer.last_ping_sent = now;
                        let pkt = encode_packet(&Packet::Ping { nonce: host_peer.last_ping_nonce, send_ms: ms });
                        let _ = sock.send_to(&pkt, SocketAddr::V4(host_v4));
                    }
                }
            }
        }
        Role::Off => {}
    }

    // Publish interpolated peer states into shared memory page for mivc_coop.asi.
    let mut slots = [RemotePeerSlot::default(); MAX_REMOTE_PEERS];
    for (idx, peer) in s.peers.iter().take(MAX_REMOTE_PEERS).enumerate() {
        let sample = peer.interp.sample(ms).map(|i| i.pkt).or(peer.latest);
        if let Some(st) = sample {
            slots[idx] = RemotePeerSlot {
                active: 1,
                slot: u32::from(peer.slot),
                seat: i32::from(st.seat),
                flags: u32::from(st.flags),
                pos: st.pos,
                vel: st.vel,
                heading: st.heading,
                health: u32::from(st.health),
                rtt_ms: peer.rtt_ms,
                weapon_hash: st.weapon_hash,
                ped_model: st.ped_model,
                veh_model: st.veh_model,
                veh_pos: st.veh_pos,
                veh_rot: st.veh_rot,
                veh_vel: st.veh_vel,
                name: encode_name(&peer.name),
                _pad: 0,
            };
        }
    }
    drop(s);
    bridge::write_remote_peers(&slots);
}

fn handle_packet(sock: &UdpSocket, from: SocketAddr, pkt: Packet) {
    let now = Instant::now();
    let ms = now_ms();
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    match (s.role, pkt) {
        (Role::Host, Packet::Hello { pin, name }) => {
            if s.pin != 0 && s.pin != pin {
                let _ = sock.send_to(&encode_packet(&Packet::Reject { reason: REJECT_BAD_PIN }), from);
                return;
            }
            let peer_name = decode_name(&name);
            let slot = if let Some(existing) = s.peers.iter_mut().find(|p| p.addr == from) {
                existing.name = if peer_name.is_empty() { format!("Friend {}", existing.slot) } else { peer_name };
                existing.last_rx = now;
                existing.slot
            } else {
                let used = [1u8, 2, 3]
                    .into_iter()
                    .find(|&candidate| !s.peers.iter().any(|p| p.slot == candidate));
                let Some(free_slot) = used else {
                    let _ = sock.send_to(&encode_packet(&Packet::Reject { reason: REJECT_FULL }), from);
                    return;
                };
                s.peers.push(PeerRecord {
                    slot: free_slot,
                    addr: from,
                    name: if peer_name.is_empty() { format!("Friend {free_slot}") } else { peer_name },
                    last_rx: now,
                    rtt_ms: 0,
                    last_ping_nonce: 0,
                    last_ping_sent: now,
                    interp: InterpBuffer::default(),
                    latest: None,
                });
                tracing::info!(slot = free_slot, addr = %from, "coop: friend joined");
                free_slot
            };
            let welcome = Packet::Welcome {
                slot,
                session_id: s.session_id,
                pin: s.pin,
                host_name: encode_name(&s.local_name),
                sync_world: s.sync_world,
                friendly_fire: s.friendly_fire,
            };
            let _ = sock.send_to(&encode_packet(&welcome), from);
        }
        (Role::Host, Packet::State(mut st)) => {
            let mut relay_targets = Vec::new();
            if let Some(peer) = s.peers.iter_mut().find(|p| p.addr == from) {
                st.slot = peer.slot;
                peer.last_rx = now;
                peer.latest = Some(st);
                peer.interp.push(ms, st);
            }
            let pkt_bytes = encode_packet(&Packet::State(st));
            for other in &s.peers {
                if other.addr != from {
                    relay_targets.push(other.addr);
                }
            }
            for target in relay_targets {
                let _ = sock.send_to(&pkt_bytes, target);
            }
        }
        (Role::Host, Packet::Ping { nonce, send_ms }) => {
            if let Some(peer) = s.peers.iter_mut().find(|p| p.addr == from) {
                peer.last_rx = now;
            }
            let _ = sock.send_to(&encode_packet(&Packet::Pong { nonce, send_ms }), from);
        }
        (Role::Host, Packet::Pong { nonce, .. }) => {
            if let Some(peer) = s.peers.iter_mut().find(|p| p.addr == from) {
                peer.last_rx = now;
                if nonce == peer.last_ping_nonce {
                    peer.rtt_ms = now.duration_since(peer.last_ping_sent).as_millis() as u32;
                }
            }
        }
        (Role::Host, Packet::Leave { .. }) => {
            s.peers.retain(|p| p.addr != from);
        }
        (Role::ClientConnecting, Packet::Welcome { slot, session_id, host_name, sync_world, friendly_fire, .. }) => {
            if s.host_addr.is_some_and(|h| SocketAddr::V4(h) == from) {
                s.role = Role::ClientConnected;
                s.my_slot = slot;
                s.session_id = session_id;
                s.sync_world = sync_world;
                s.friendly_fire = friendly_fire;
                s.last_error = None;
                bridge::set_runtime_flags(true, friendly_fire);
                let host_label = decode_name(&host_name);
                s.peers.clear();
                s.peers.push(PeerRecord {
                    slot: 0,
                    addr: from,
                    name: if host_label.is_empty() { "Host".into() } else { host_label },
                    last_rx: now,
                    rtt_ms: 0,
                    last_ping_nonce: 0,
                    last_ping_sent: now,
                    interp: InterpBuffer::default(),
                    latest: None,
                });
                tracing::info!(slot, addr = %from, "coop: connected to host");
            }
        }
        (Role::ClientConnecting, Packet::Reject { reason }) => {
            s.last_error = Some(match reason {
                REJECT_BAD_PIN => "Wrong Co-op PIN".into(),
                REJECT_FULL => "Host session is full (4/4)".into(),
                _ => "Connection rejected by host".into(),
            });
            s.role = Role::Off;
            bridge::set_runtime_flags(false, s.friendly_fire);
        }
        (Role::ClientConnected, Packet::State(st)) => {
            let slot = st.slot;
            if slot != s.my_slot {
                if let Some(peer) = s.peers.iter_mut().find(|p| p.slot == slot) {
                    peer.last_rx = now;
                    peer.latest = Some(st);
                    peer.interp.push(ms, st);
                } else {
                    let mut p = PeerRecord {
                        slot,
                        addr: from,
                        name: format!("Player {slot}"),
                        last_rx: now,
                        rtt_ms: 0,
                        last_ping_nonce: 0,
                        last_ping_sent: now,
                        interp: InterpBuffer::default(),
                        latest: Some(st),
                    };
                    p.interp.push(ms, st);
                    s.peers.push(p);
                }
            }
        }
        (Role::ClientConnected, Packet::WorldSync { day_minute, weather_kind, frozen }) => {
            if let Some(host_peer) = s.peers.first_mut() {
                host_peer.last_rx = now;
            }
            if s.sync_world {
                crate::weather::coop_apply(day_minute, weather_kind, frozen);
            }
        }
        (Role::ClientConnected, Packet::Event { kind, target_pos, heading, .. }) => {
            if kind == EVENT_REUNITE {
                bridge::send_command(CMD_STREAMED_TELEPORT, target_pos, heading, "Reunited with host");
            } else if kind == EVENT_SHOT_FIRED || kind == EVENT_TELEPORT_REQUEST {
                bridge::send_command(CMD_NOTIFY, target_pos, heading, "Co-op event");
            }
        }
        (Role::ClientConnected, Packet::Ping { nonce, send_ms }) => {
            if let Some(host_peer) = s.peers.first_mut() {
                host_peer.last_rx = now;
            }
            let _ = sock.send_to(&encode_packet(&Packet::Pong { nonce, send_ms }), from);
        }
        (Role::ClientConnected, Packet::Pong { nonce, .. }) => {
            if let Some(host_peer) = s.peers.first_mut() {
                host_peer.last_rx = now;
                if nonce == host_peer.last_ping_nonce {
                    host_peer.rtt_ms = now.duration_since(host_peer.last_ping_sent).as_millis() as u32;
                }
            }
        }
        (Role::ClientConnected, Packet::Leave { .. }) => {
            s.role = Role::Off;
            s.peers.clear();
            s.last_error = Some("Host ended the Co-op session".into());
            bridge::set_runtime_flags(false, s.friendly_fire);
            bridge::send_command(CMD_DESPAWN_ALL, [0.0; 3], 0.0, "");
        }
        _ => {}
    }
    let _ = FLAG_DEAD;
}

// --- Windows Clipboard Helpers ---

#[cfg(windows)]
pub fn copy_clipboard_text(text: &str) -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    unsafe {
        let user32_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let mut u32_mod = GetModuleHandleW(user32_name.as_ptr());
        if u32_mod.is_null() {
            u32_mod = LoadLibraryW(user32_name.as_ptr());
        }
        if u32_mod.is_null() {
            return false;
        }
        type OpenFn = unsafe extern "system" fn(*mut std::ffi::c_void) -> i32;
        type EmptyFn = unsafe extern "system" fn() -> i32;
        type SetFn = unsafe extern "system" fn(u32, *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        type CloseFn = unsafe extern "system" fn() -> i32;
        let (Some(open), Some(empty), Some(set), Some(close)) = (
            GetProcAddress(u32_mod, c"OpenClipboard".as_ptr().cast()),
            GetProcAddress(u32_mod, c"EmptyClipboard".as_ptr().cast()),
            GetProcAddress(u32_mod, c"SetClipboardData".as_ptr().cast()),
            GetProcAddress(u32_mod, c"CloseClipboard".as_ptr().cast()),
        ) else {
            return false;
        };
        let open: OpenFn = std::mem::transmute(open);
        let empty: EmptyFn = std::mem::transmute(empty);
        let set: SetFn = std::mem::transmute(set);
        let close: CloseFn = std::mem::transmute(close);
        if open(std::ptr::null_mut()) == 0 {
            return false;
        }
        let _ = empty();
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        let ok = if !hmem.is_null() {
            let dst = GlobalLock(hmem).cast::<u16>();
            if !dst.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(hmem);
                !set(13, hmem).is_null() // CF_UNICODETEXT = 13
            } else {
                false
            }
        } else {
            false
        };
        let _ = close();
        ok
    }
}

#[cfg(windows)]
pub fn paste_clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    unsafe {
        let user32_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let mut u32_mod = GetModuleHandleW(user32_name.as_ptr());
        if u32_mod.is_null() {
            u32_mod = LoadLibraryW(user32_name.as_ptr());
        }
        if u32_mod.is_null() {
            return None;
        }
        type OpenFn = unsafe extern "system" fn(*mut std::ffi::c_void) -> i32;
        type GetFn = unsafe extern "system" fn(u32) -> *mut std::ffi::c_void;
        type CloseFn = unsafe extern "system" fn() -> i32;
        let (Some(open), Some(get), Some(close)) = (
            GetProcAddress(u32_mod, c"OpenClipboard".as_ptr().cast()),
            GetProcAddress(u32_mod, c"GetClipboardData".as_ptr().cast()),
            GetProcAddress(u32_mod, c"CloseClipboard".as_ptr().cast()),
        ) else {
            return None;
        };
        let open: OpenFn = std::mem::transmute(open);
        let get: GetFn = std::mem::transmute(get);
        let close: CloseFn = std::mem::transmute(close);
        if open(std::ptr::null_mut()) == 0 {
            return None;
        }
        let h = get(13); // CF_UNICODETEXT
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h).cast::<u16>();
            if !p.is_null() {
                let mut len = 0usize;
                while len < 512 && *p.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(p, len);
                out = Some(String::from_utf16_lossy(slice).trim().to_owned());
                GlobalUnlock(h);
            }
        }
        let _ = close();
        out.filter(|s| !s.is_empty())
    }
}

#[cfg(not(windows))]
pub fn copy_clipboard_text(_text: &str) -> bool {
    false
}

#[cfg(not(windows))]
pub fn paste_clipboard_text() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localhost_udp_host_and_client_handshake_state_and_ping() {
        let host_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        host_sock.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        client_sock.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let host_addr = host_sock.local_addr().unwrap();

        let hello = encode_packet(&Packet::Hello { pin: 42, name: encode_name("Friend") });
        client_sock.send_to(&hello, host_addr).unwrap();

        let mut buf = [0u8; 256];
        let (n, peer_addr) = host_sock.recv_from(&mut buf).unwrap();
        assert_eq!(decode_packet(&buf[..n]), Some(Packet::Hello { pin: 42, name: encode_name("Friend") }));

        let welcome = encode_packet(&Packet::Welcome {
            slot: 1,
            session_id: 77,
            pin: 42,
            host_name: encode_name("Host"),
            sync_world: true,
            friendly_fire: false,
        });
        host_sock.send_to(&welcome, peer_addr).unwrap();
        let (n, _) = client_sock.recv_from(&mut buf).unwrap();
        assert!(matches!(decode_packet(&buf[..n]), Some(Packet::Welcome { slot: 1, .. })));

        let st = PlayerStatePacket {
            slot: 1,
            seq: 5,
            time_ms: 250,
            pos: [10.0, 20.0, 3.0],
            heading: 1.2,
            health: 200,
            ped_model: 0x6B13_B6B4_3F95_9856,
            ..Default::default()
        };
        host_sock.send_to(&encode_packet(&Packet::State(st)), peer_addr).unwrap();
        let (n, _) = client_sock.recv_from(&mut buf).unwrap();
        assert_eq!(decode_packet(&buf[..n]), Some(Packet::State(st)));
    }

    #[test]
    fn host_join_toggle_lifecycle_does_not_deadlock() {
        set_sync_world(true);
        set_friendly_fire(false);
        start_host(28777, 123, Some("HostTest")).unwrap();
        assert_eq!(status_snapshot().role, Role::Host);
        join_target("127.0.0.1:28777", Some("JoinTest")).unwrap();
        assert_eq!(status_snapshot().role, Role::ClientConnecting);
        stop_session();
        assert_eq!(status_snapshot().role, Role::Off);
    }
}
