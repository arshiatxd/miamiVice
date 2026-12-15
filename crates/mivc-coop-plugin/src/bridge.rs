// --- In-Process Shared Page Layout (Mirrored in mivc-hle::coop::bridge) ---

use std::sync::atomic::{AtomicU32, Ordering, fence};

pub const BRIDGE_ADDRESS: usize = 0x5A52_4D56_0000;
pub const BRIDGE_MAGIC: u32 = 0x4D56_4350;
pub const BRIDGE_VERSION: u32 = 1;
pub const MAX_REMOTE_PEERS: usize = 3;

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
#[derive(Clone, Copy, Debug, Default)]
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

#[cfg(windows)]
unsafe extern "system" {
    fn VirtualQuery(
        lpAddress: *const std::ffi::c_void,
        lpBuffer: *mut MemoryBasicInformation,
        dwLength: usize,
    ) -> usize;
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct MemoryBasicInformation {
    base_address: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition_id: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    type_field: u32,
}

pub fn attach() -> Option<*mut CoopBridgePage> {
    #[cfg(windows)]
    {
        const MEM_COMMIT: u32 = 0x1000;
        let mut info = MemoryBasicInformation::default();
        // SAFETY: Safe OS page query before dereferencing fixed bridge address.
        let got = unsafe { VirtualQuery(BRIDGE_ADDRESS as *const _, &raw mut info, size_of::<MemoryBasicInformation>()) };
        if got == 0 || info.state != MEM_COMMIT || info.region_size < size_of::<CoopBridgePage>() {
            return None;
        }
        let ptr = BRIDGE_ADDRESS as *mut CoopBridgePage;
        // SAFETY: Verified committed RW memory with magic/version check.
        unsafe {
            if (*ptr).magic.load(Ordering::Acquire) == BRIDGE_MAGIC
                && (*ptr).version.load(Ordering::Acquire) == BRIDGE_VERSION
            {
                return Some(ptr);
            }
        }
    }
    None
}

pub unsafe fn write_local(ptr: *mut CoopBridgePage, snap: &LocalSnapshot) {
    // SAFETY: Caller verified committed bridge page pointer.
    unsafe {
        let p = &*ptr;
        let seq = p.local_seq.load(Ordering::Relaxed);
        p.local_seq.store(seq.wrapping_add(1) | 1, Ordering::Release);
        fence(Ordering::Release);
        std::ptr::write_volatile(&raw mut (*ptr).local, *snap);
        fence(Ordering::Release);
        p.local_seq.store(seq.wrapping_add(2) & !1, Ordering::Release);
    }
}

pub unsafe fn read_remote(ptr: *mut CoopBridgePage) -> Option<[RemotePeerSlot; MAX_REMOTE_PEERS]> {
    // SAFETY: Caller verified committed bridge page pointer.
    unsafe {
        let p = &*ptr;
        for _ in 0..4 {
            let s1 = p.remote_seq.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let peers = std::ptr::read_volatile(&raw const (*ptr).peers);
            fence(Ordering::Acquire);
            let s2 = p.remote_seq.load(Ordering::Acquire);
            if s1 == s2 {
                return Some(peers);
            }
        }
    }
    None
}
