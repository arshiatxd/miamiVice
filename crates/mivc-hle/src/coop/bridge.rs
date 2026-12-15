// --- Shared Memory IPC Bridge (Runtime <-> mivc_coop.asi) ---

use std::sync::LazyLock;
use std::sync::atomic::{AtomicU32, Ordering, fence};

pub const BRIDGE_ADDRESS: usize = 0x5A52_4D56_0000;
pub const BRIDGE_MAGIC: u32 = 0x4D56_4350;
pub const BRIDGE_VERSION: u32 = 1;
pub const MAX_REMOTE_PEERS: usize = 3;

pub const CMD_NONE: u32 = 0;
pub const CMD_STREAMED_TELEPORT: u32 = 1;
pub const CMD_DESPAWN_ALL: u32 = 2;
pub const CMD_NOTIFY: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalSnapshot {
    pub valid: u32,
    pub flags: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
    pub health: u32,
    pub weapon_hash: u32,
    pub seat: i32,
    pub ped_model: u64,
    pub veh_model: u64,
    pub veh_pos: [f32; 3],
    pub veh_rot: [f32; 3],
    pub veh_vel: [f32; 3],
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RemotePeerSlot {
    pub active: u32,
    pub slot: u32,
    pub seat: i32,
    pub flags: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
    pub health: u32,
    pub rtt_ms: u32,
    pub weapon_hash: u32,
    pub ped_model: u64,
    pub veh_model: u64,
    pub veh_pos: [f32; 3],
    pub veh_rot: [f32; 3],
    pub veh_vel: [f32; 3],
    pub name: [u8; 24],
    pub _pad: u32,
}

impl Default for RemotePeerSlot {
    fn default() -> Self {
        Self {
            active: 0,
            slot: 0,
            seat: -1,
            flags: 0,
            pos: [0.0; 3],
            vel: [0.0; 3],
            heading: 0.0,
            health: 0,
            rtt_ms: 0,
            weapon_hash: 0,
            ped_model: 0,
            veh_model: 0,
            veh_pos: [0.0; 3],
            veh_rot: [0.0; 3],
            veh_vel: [0.0; 3],
            name: [0; 24],
            _pad: 0,
        }
    }
}

#[repr(C)]
pub struct CoopBridgePage {
    pub magic: AtomicU32,
    pub version: AtomicU32,
    pub runtime_active: AtomicU32,
    pub friendly_fire: AtomicU32,
    pub plugin_heartbeat: AtomicU32,
    pub plugin_ready: AtomicU32,
    pub plugin_spawned_mask: AtomicU32,
    pub plugin_ped_count: AtomicU32,
    pub plugin_veh_count: AtomicU32,
    pub plugin_last_err: AtomicU32,
    pub local_seq: AtomicU32,
    pub remote_seq: AtomicU32,
    pub local: LocalSnapshot,
    pub peers: [RemotePeerSlot; MAX_REMOTE_PEERS],
    pub cmd_seq: AtomicU32,
    pub cmd_ack: AtomicU32,
    pub cmd_kind: u32,
    pub _cmd_pad: u32,
    pub cmd_pos: [f32; 3],
    pub cmd_heading: f32,
    pub cmd_text: [u8; 64],
}

const _: () = {
    assert!(size_of::<LocalSnapshot>() == 104);
    assert!(size_of::<RemotePeerSlot>() == 136);
    assert!(size_of::<CoopBridgePage>() == 656);
    assert!(std::mem::offset_of!(CoopBridgePage, local) == 48);
    assert!(std::mem::offset_of!(CoopBridgePage, peers) == 152);
    assert!(std::mem::offset_of!(CoopBridgePage, cmd_seq) == 560);
};

struct BridgeHandle(*mut CoopBridgePage);
// SAFETY: Shared page uses atomic headers + seqlocks for cross-thread access.
unsafe impl Send for BridgeHandle {}
// SAFETY: Shared page uses atomic headers + seqlocks for cross-thread access.
unsafe impl Sync for BridgeHandle {}

static PAGE: LazyLock<Option<BridgeHandle>> = LazyLock::new(map_page);

#[cfg(windows)]
fn map_page() -> Option<BridgeHandle> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    // SAFETY: Fixed process-lifetime 4 KiB page shared with mivc_coop.asi.
    let raw = unsafe { VirtualAlloc(BRIDGE_ADDRESS as *const _, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    if raw as usize != BRIDGE_ADDRESS {
        tracing::warn!("coop bridge: could not reserve fixed IPC page at {BRIDGE_ADDRESS:#x}");
        return None;
    }
    let ptr = raw.cast::<CoopBridgePage>();
    // SAFETY: Newly zeroed 4 KiB committed memory initialized before publishing magic.
    unsafe {
        (*ptr).version.store(BRIDGE_VERSION, Ordering::Relaxed);
        (*ptr).magic.store(BRIDGE_MAGIC, Ordering::Release);
    }
    tracing::info!("coop bridge: shared page mapped at {BRIDGE_ADDRESS:#x}");
    Some(BridgeHandle(ptr))
}

#[cfg(not(windows))]
fn map_page() -> Option<BridgeHandle> {
    None
}

pub fn init() {
    let _ = &*PAGE;
}

pub fn set_runtime_flags(active: bool, friendly_fire: bool) {
    let Some(h) = &*PAGE else { return };
    // SAFETY: Mapped for process lifetime.
    let p = unsafe { &*h.0 };
    p.runtime_active.store(u32::from(active), Ordering::Release);
    p.friendly_fire.store(u32::from(friendly_fire), Ordering::Release);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PluginDiag {
    pub ready: bool,
    pub heartbeat: u32,
    pub spawned_mask: u32,
    pub ped_count: u32,
    pub veh_count: u32,
    pub last_err: u32,
}

pub fn read_plugin_diag() -> PluginDiag {
    let Some(h) = &*PAGE else {
        return PluginDiag::default();
    };
    // SAFETY: Atomic header reads on process-lifetime page.
    let p = unsafe { &*h.0 };
    PluginDiag {
        ready: p.plugin_ready.load(Ordering::Acquire) != 0,
        heartbeat: p.plugin_heartbeat.load(Ordering::Acquire),
        spawned_mask: p.plugin_spawned_mask.load(Ordering::Acquire),
        ped_count: p.plugin_ped_count.load(Ordering::Acquire),
        veh_count: p.plugin_veh_count.load(Ordering::Acquire),
        last_err: p.plugin_last_err.load(Ordering::Acquire),
    }
}

pub fn read_local_snapshot() -> Option<LocalSnapshot> {
    let h = (&*PAGE).as_ref()?;
    // SAFETY: Seqlock read on aligned LocalSnapshot inside process-lifetime page.
    unsafe {
        let p = &*h.0;
        for _ in 0..4 {
            let s1 = p.local_seq.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let snap = std::ptr::read_volatile(&raw const (*h.0).local);
            fence(Ordering::Acquire);
            let s2 = p.local_seq.load(Ordering::Acquire);
            if s1 == s2 {
                return Some(snap);
            }
        }
    }
    None
}

pub fn write_remote_peers(peers: &[RemotePeerSlot; MAX_REMOTE_PEERS]) {
    let Some(h) = &*PAGE else { return };
    // SAFETY: Single network-thread writer using remote_seq seqlock.
    unsafe {
        let p = &*h.0;
        let seq = p.remote_seq.load(Ordering::Relaxed);
        p.remote_seq.store(seq.wrapping_add(1) | 1, Ordering::Release);
        fence(Ordering::Release);
        std::ptr::write_volatile(&raw mut (*h.0).peers, *peers);
        fence(Ordering::Release);
        p.remote_seq.store(seq.wrapping_add(2) & !1, Ordering::Release);
    }
}

pub fn send_command(kind: u32, pos: [f32; 3], heading: f32, text: &str) {
    let Some(h) = &*PAGE else { return };
    let mut msg = [0u8; 64];
    let b = text.as_bytes();
    let n = b.len().min(63);
    msg[..n].copy_from_slice(&b[..n]);
    // SAFETY: Command mailbox written with cmd_seq increment last.
    unsafe {
        let p = &*h.0;
        std::ptr::write_volatile(&raw mut (*h.0).cmd_kind, kind);
        std::ptr::write_volatile(&raw mut (*h.0).cmd_pos, pos);
        std::ptr::write_volatile(&raw mut (*h.0).cmd_heading, heading);
        std::ptr::write_volatile(&raw mut (*h.0).cmd_text, msg);
        fence(Ordering::Release);
        p.cmd_seq.fetch_add(1, Ordering::Release);
    }
}
