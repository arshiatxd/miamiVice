// --- ScriptHook VI C ABI Bindings & GTA VI Native Wrappers ---

#![allow(non_camel_case_types, dead_code)]

use std::ffi::{CString, c_char, c_void};
use std::mem::offset_of;

pub const SHVI_ABI_MAJOR: u16 = 1;
pub const SHVI_OK: i32 = 0;
pub const SHVI_E_NOT_READY: i32 = -2;
pub const SHVI_E_UNSUPPORTED: i32 = -4;
pub const SHVI_E_ABI_MISMATCH: i32 = -5;

pub const SHVI_ENGINE_HASH_TAG: u64 = 0x5649_0000_0000_0000;
pub const K_NATIVE_PROGRAM: u32 = 0x4839_1B87;
pub const K_CREATE_VEHICLE_WRAPPER: u32 = 0xFFFF_FF01;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntityRef {
    pub lo: u64,
    pub hi: u64,
}

impl EntityRef {
    pub fn is_valid(self) -> bool {
        self.lo != 0 || self.hi != 0
    }
}

pub type ScriptFn = Option<unsafe extern "C" fn(*mut c_void)>;
pub type KeyboardFn = Option<unsafe extern "C" fn(u32, i32, *mut c_void)>;
pub type TickFn = Option<unsafe extern "C" fn(*mut c_void)>;
pub type PresentFn = Option<unsafe extern "C" fn(*const c_void, *mut c_void)>;
pub type ScriptPointFn = Option<unsafe extern "C" fn(*mut c_void)>;

#[repr(C)]
pub struct ShviApi {
    pub size: u32,
    pub abi_major: u16,
    pub abi_minor: u16,
    // ABI 1.0
    pub log: Option<unsafe extern "C" fn(*const c_char)>,
    pub game_name: Option<unsafe extern "C" fn() -> *const c_char>,
    pub game_build: Option<unsafe extern "C" fn() -> u32>,
    pub is_blocked: Option<unsafe extern "C" fn() -> i32>,
    pub script_register: Option<unsafe extern "C" fn(*mut c_void, ScriptFn, *mut c_void) -> i32>,
    pub module_unregister: Option<unsafe extern "C" fn(*mut c_void)>,
    pub script_wait: Option<unsafe extern "C" fn(u32)>,
    pub native_init: Option<unsafe extern "C" fn(u64)>,
    pub native_push64: Option<unsafe extern "C" fn(u64)>,
    pub native_call: Option<unsafe extern "C" fn() -> *mut u64>,
    pub global_ptr: Option<unsafe extern "C" fn(i32) -> *mut u64>,
    pub keyboard_register: Option<unsafe extern "C" fn(KeyboardFn, *mut c_void) -> i32>,
    // ABI 1.1
    pub tick_register: Option<unsafe extern "C" fn(*mut c_void, TickFn, *mut c_void) -> i32>,
    // ABI 1.2
    pub world_get_all: Option<unsafe extern "C" fn(u32, *mut EntityRef, i32) -> i32>,
    pub entity_ptr: Option<unsafe extern "C" fn(*const EntityRef) -> *mut c_void>,
    // ABI 1.3
    pub static_ptr: Option<unsafe extern "C" fn(u32, u32, u32) -> *mut c_void>,
    // ABI 1.4
    pub present_register: Option<unsafe extern "C" fn(PresentFn, *mut c_void) -> i32>,
    pub present_unregister: Option<unsafe extern "C" fn(PresentFn, *mut c_void) -> i32>,
    // ABI 1.5
    pub native_exists: Option<unsafe extern "C" fn(u64) -> i32>,
    // ABI 1.6
    pub script_function_call: Option<unsafe extern "C" fn(u32, u32, *const u64, u32, *mut u64, u32) -> i32>,
    // ABI 1.7
    pub script_object_pin: Option<unsafe extern "C" fn(u64, *mut u64) -> i32>,
    pub script_object_unpin: Option<unsafe extern "C" fn(u64) -> i32>,
    // ABI 1.8
    pub hud_subtitle_show: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub hud_subtitle_clear: Option<unsafe extern "C" fn() -> i32>,
    pub hud_help_show: Option<unsafe extern "C" fn(*const c_char, i32, *mut u64) -> i32>,
    pub hud_help_clear: Option<unsafe extern "C" fn(u64) -> i32>,
    // ABI 1.9
    pub script_context_enter: Option<unsafe extern "C" fn(u32) -> i32>,
    pub script_context_leave: Option<unsafe extern "C" fn() -> i32>,
    pub script_native_task: Option<unsafe extern "C" fn(u64, u64, *const u64, u32, *mut u64) -> i32>,
    pub script_task_is_completed: Option<unsafe extern "C" fn(u64, *mut i32) -> i32>,
    // ABI 1.10
    pub script_owner_tick: Option<unsafe extern "C" fn() -> i32>,
    // ABI 1.11
    pub input_block: Option<unsafe extern "C" fn(u32) -> i32>,
    pub notify: Option<unsafe extern "C" fn(*const c_char, i32) -> i32>,
    pub texture_load: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut u32) -> i32>,
    pub draw_image: Option<unsafe extern "C" fn(u32, f32, f32, f32, f32, u32) -> i32>,
    // ABI 1.12
    pub ped_create: Option<unsafe extern "C" fn(u64, f32, f32, f32, f32, u32, *mut EntityRef) -> i32>,
}

pub fn has_ped_create(api: &ShviApi) -> bool {
    api.abi_major == SHVI_ABI_MAJOR
        && (api.size as usize) >= offset_of!(ShviApi, ped_create) + size_of::<usize>()
        && api.ped_create.is_some()
}

pub fn has_script_object_pin(api: &ShviApi) -> bool {
    (api.size as usize) >= offset_of!(ShviApi, script_object_unpin) + size_of::<usize>()
        && api.script_object_pin.is_some()
        && api.script_object_unpin.is_some()
}

pub fn has_script_function_call(api: &ShviApi) -> bool {
    (api.size as usize) >= offset_of!(ShviApi, script_function_call) + size_of::<usize>()
        && api.script_function_call.is_some()
}

pub fn has_task_completed(api: &ShviApi) -> bool {
    (api.size as usize) >= offset_of!(ShviApi, script_task_is_completed) + size_of::<usize>()
        && api.script_task_is_completed.is_some()
}

pub fn has_owner_tick(api: &ShviApi) -> bool {
    (api.size as usize) >= offset_of!(ShviApi, script_owner_tick) + size_of::<usize>()
        && api.script_owner_tick.is_some()
}

pub const fn engine_hash(name: &str) -> u64 {
    let bytes = name.as_bytes();
    let mut i = 0usize;
    let quoted = !bytes.is_empty() && bytes[0] == b'"';
    if quoted {
        i = 1;
    }
    let mut h = 0u32;
    while i < bytes.len() {
        let b = bytes[i];
        if quoted && b == b'"' {
            break;
        }
        let c = if b >= b'A' && b <= b'Z' {
            b - b'A' + b'a'
        } else if b == b'\\' {
            b'/'
        } else {
            b
        };
        h = h.wrapping_add(c as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    SHVI_ENGINE_HASH_TAG | (h as u64)
}

pub fn f2u(v: f32) -> u64 {
    u64::from(v.to_bits())
}

pub fn pack_xy(v: [f32; 3]) -> u64 {
    f2u(v[0]) | (f2u(v[1]) << 32)
}

pub fn unpack_vec3(slots: *const u64) -> [f32; 3] {
    if slots.is_null() {
        return [0.0; 3];
    }
    // SAFETY: ScriptHook VI returns Vec3 across two 64-bit cells (lo=x|y, hi=z|_).
    unsafe {
        let s0 = *slots;
        let s1 = *slots.add(1);
        [
            f32::from_bits(s0 as u32),
            f32::from_bits((s0 >> 32) as u32),
            f32::from_bits(s1 as u32),
        ]
    }
}

pub unsafe fn log_msg(api: &ShviApi, msg: &str) {
    if let Some(f) = api.log
        && let Ok(c) = CString::new(msg)
    {
        // SAFETY: Valid C API log pointer and NUL-terminated ASCII/UTF-8 buffer.
        unsafe { f(c.as_ptr()) };
    }
}

pub unsafe fn notify_msg(api: &ShviApi, msg: &str, ms: i32) {
    if (api.size as usize) >= offset_of!(ShviApi, notify) + size_of::<usize>()
        && let Some(f) = api.notify
        && let Ok(c) = CString::new(msg)
    {
        // SAFETY: Valid C API notify pointer.
        unsafe {
            let _ = f(c.as_ptr(), ms);
        }
    }
}

pub unsafe fn call_native(api: &ShviApi, hash: u64, args: &[u64]) -> *mut u64 {
    let (Some(init), Some(push), Some(call)) = (api.native_init, api.native_push64, api.native_call) else {
        return std::ptr::null_mut();
    };
    // SAFETY: Called only from registered script fiber on the game's script thread.
    unsafe {
        init(hash);
        for &a in args {
            push(a);
        }
        call()
    }
}

pub fn native_exists(api: &ShviApi, hash: u64) -> bool {
    if (api.size as usize) >= offset_of!(ShviApi, native_exists) + size_of::<usize>()
        && let Some(f) = api.native_exists
    {
        // SAFETY: Valid C API function.
        return unsafe { f(hash) != 0 };
    }
    false
}

pub unsafe fn player_ped_id(api: &ShviApi) -> EntityRef {
    // SAFETY: Script fiber context.
    let ret = unsafe { call_native(api, engine_hash("PLAYER_PED_ID"), &[]) };
    if ret.is_null() {
        EntityRef::default()
    } else {
        // SAFETY: PLAYER_PED_ID returns 2-cell EntityRef.
        unsafe { EntityRef { lo: *ret, hi: *ret.add(1) } }
    }
}

pub unsafe fn player_index(api: &ShviApi) -> i32 {
    // SAFETY: Script fiber context.
    let ret = unsafe { call_native(api, engine_hash("GET_PLAYER_INDEX"), &[]) };
    if ret.is_null() { 0 } else { unsafe { *ret as i32 } }
}

pub unsafe fn does_entity_exist(api: &ShviApi, e: EntityRef) -> bool {
    if !e.is_valid() {
        return false;
    }
    // SAFETY: Script fiber context.
    let ret = unsafe { call_native(api, engine_hash("DOES_ENTITY_EXIST"), &[e.lo, e.hi]) };
    !ret.is_null() && unsafe { (*ret & 0xFF) != 0 }
}

pub unsafe fn get_entity_coords(api: &ShviApi, e: EntityRef, alive: bool) -> [f32; 3] {
    let ret = unsafe { call_native(api, engine_hash("GET_ENTITY_COORDS"), &[e.lo, e.hi, u64::from(alive)]) };
    unpack_vec3(ret)
}

pub unsafe fn get_entity_heading(api: &ShviApi, e: EntityRef) -> f32 {
    let ret = unsafe { call_native(api, engine_hash("GET_ENTITY_HEADING"), &[e.lo, e.hi]) };
    if ret.is_null() { 0.0 } else { f32::from_bits(unsafe { *ret as u32 }) }
}

pub unsafe fn get_entity_model(api: &ShviApi, e: EntityRef) -> u64 {
    let ret = unsafe { call_native(api, engine_hash("GET_ENTITY_MODEL"), &[e.lo, e.hi]) };
    if ret.is_null() { 0 } else { unsafe { *ret } }
}

pub unsafe fn get_entity_health(api: &ShviApi, e: EntityRef) -> u32 {
    let ret = unsafe { call_native(api, engine_hash("GET_ENTITY_HEALTH"), &[e.lo, e.hi]) };
    if ret.is_null() { 0 } else { unsafe { (*ret as i32).max(0) as u32 } }
}

pub unsafe fn get_entity_rotation(api: &ShviApi, e: EntityRef) -> [f32; 3] {
    let ret = unsafe { call_native(api, engine_hash("GET_ENTITY_ROTATION"), &[e.lo, e.hi, 2]) };
    unpack_vec3(ret)
}

pub unsafe fn get_vehicle_ped_is_using(api: &ShviApi, ped: EntityRef) -> EntityRef {
    let ret = unsafe { call_native(api, engine_hash("GET_VEHICLE_PED_IS_USING"), &[ped.lo, ped.hi, 0]) };
    if ret.is_null() {
        EntityRef::default()
    } else {
        unsafe { EntityRef { lo: *ret, hi: *ret.add(1) } }
    }
}

pub unsafe fn get_ped_in_vehicle_seat(api: &ShviApi, veh: EntityRef, seat: i32) -> EntityRef {
    let ret = unsafe {
        call_native(api, engine_hash("GET_PED_IN_VEHICLE_SEAT"), &[veh.lo, veh.hi, seat as i64 as u64])
    };
    if ret.is_null() {
        EntityRef::default()
    } else {
        unsafe { EntityRef { lo: *ret, hi: *ret.add(1) } }
    }
}

pub unsafe fn get_current_ped_weapon(api: &ShviApi, ped: EntityRef) -> u32 {
    let mut hash = 0u32;
    let ret = unsafe {
        call_native(
            api,
            engine_hash("GET_CURRENT_PED_WEAPON"),
            &[ped.lo, ped.hi, (&raw mut hash) as usize as u64, 0, 1],
        )
    };
    if !ret.is_null() && unsafe { (*ret & 0xFF) != 0 } {
        hash
    } else {
        0
    }
}

pub unsafe fn is_ped_shooting(api: &ShviApi, ped: EntityRef) -> bool {
    let ret = unsafe { call_native(api, engine_hash("IS_PED_SHOOTING"), &[ped.lo, ped.hi]) };
    !ret.is_null() && unsafe { (*ret & 0xFF) != 0 }
}

pub unsafe fn is_entity_dead(api: &ShviApi, e: EntityRef) -> bool {
    let ret = unsafe { call_native(api, engine_hash("IS_ENTITY_DEAD"), &[e.lo, e.hi]) };
    !ret.is_null() && unsafe { (*ret & 0xFF) != 0 }
}

/// First bool MUST stay `true` on GTA VI 1.0.2.1 so task teardown does not fault.
pub unsafe fn set_entity_coords_keep_tasks(api: &ShviApi, e: EntityRef, pos: [f32; 3]) {
    unsafe {
        let _ = call_native(
            api,
            engine_hash("SET_ENTITY_COORDS"),
            &[e.lo, e.hi, pack_xy(pos), f2u(pos[2]), 1, 0, 0, 0, f2u(-1.0)],
        );
    }
}

pub unsafe fn set_entity_heading(api: &ShviApi, e: EntityRef, heading_rad: f32) {
    unsafe {
        let _ = call_native(api, engine_hash("SET_ENTITY_HEADING"), &[e.lo, e.hi, f2u(heading_rad)]);
    }
}

pub unsafe fn set_entity_velocity(api: &ShviApi, e: EntityRef, vel: [f32; 3]) {
    unsafe {
        let _ = call_native(api, engine_hash("SET_ENTITY_VELOCITY"), &[e.lo, e.hi, pack_xy(vel), f2u(vel[2])]);
    }
}

pub unsafe fn set_entity_rotation(api: &ShviApi, e: EntityRef, rot: [f32; 3]) {
    unsafe {
        let _ = call_native(
            api,
            engine_hash("SET_ENTITY_ROTATION"),
            &[e.lo, e.hi, pack_xy(rot), f2u(rot[2]), 2, 1],
        );
    }
}

pub unsafe fn set_entity_invincible(api: &ShviApi, e: EntityRef, toggle: bool) {
    unsafe {
        let _ = call_native(api, engine_hash("SET_ENTITY_INVINCIBLE"), &[e.lo, e.hi, u64::from(toggle)]);
    }
}

pub unsafe fn set_entity_as_mission_entity(api: &ShviApi, e: EntityRef) {
    unsafe {
        let _ = call_native(api, engine_hash("SET_ENTITY_AS_MISSION_ENTITY"), &[e.lo, e.hi, 1, 1]);
    }
}

pub unsafe fn set_blocking_non_temp_events(api: &ShviApi, ped: EntityRef, toggle: bool) {
    unsafe {
        let _ = call_native(
            api,
            engine_hash("SET_BLOCKING_OF_NON_TEMPORARY_EVENTS"),
            &[ped.lo, ped.hi, u64::from(toggle)],
        );
    }
}

pub unsafe fn set_ped_can_ragdoll(api: &ShviApi, ped: EntityRef, toggle: bool) {
    unsafe {
        let _ = call_native(api, engine_hash("SET_PED_CAN_RAGDOLL"), &[ped.lo, ped.hi, u64::from(toggle)]);
    }
}

pub unsafe fn set_ped_into_vehicle(api: &ShviApi, ped: EntityRef, veh: EntityRef, seat: i32) {
    unsafe {
        let _ = call_native(
            api,
            engine_hash("SET_PED_INTO_VEHICLE"),
            &[ped.lo, ped.hi, veh.lo, veh.hi, seat as i64 as u64],
        );
    }
}

pub unsafe fn set_current_ped_weapon(api: &ShviApi, ped: EntityRef, hash: u32) {
    unsafe {
        let _ = call_native(
            api,
            engine_hash("SET_CURRENT_PED_WEAPON"),
            &[ped.lo, ped.hi, u64::from(hash), 1, 0, 0, 0, 4],
        );
    }
}

pub unsafe fn blip_add_for_entity(api: &ShviApi, e: EntityRef) -> i32 {
    if !native_exists(api, engine_hash("BLIP_ADD_FOR_ENTITY")) {
        return 0;
    }
    let ret = unsafe {
        call_native(
            api,
            engine_hash("BLIP_ADD_FOR_ENTITY"),
            &[1, e.lo, e.hi, 0, 0, pack_xy([0.0; 3]), 0, 0],
        )
    };
    if ret.is_null() { 0 } else { unsafe { *ret as i32 } }
}

pub unsafe fn remove_blip(api: &ShviApi, mut blip: i32) {
    if blip != 0 && native_exists(api, engine_hash("REMOVE_BLIP")) {
        unsafe {
            let _ = call_native(api, engine_hash("REMOVE_BLIP"), &[(&raw mut blip) as usize as u64]);
        }
    }
}

pub unsafe fn delete_ped(api: &ShviApi, mut e: EntityRef) {
    if !e.is_valid() {
        return;
    }
    unsafe {
        set_entity_as_mission_entity(api, e);
        let _ = call_native(api, engine_hash("DELETE_PED"), &[(&raw mut e) as usize as u64]);
    }
}

pub unsafe fn delete_vehicle(api: &ShviApi, mut e: EntityRef) {
    if !e.is_valid() {
        return;
    }
    unsafe {
        set_entity_as_mission_entity(api, e);
        let _ = call_native(api, engine_hash("DELETE_VEHICLE"), &[(&raw mut e) as usize as u64]);
    }
}

pub unsafe fn start_player_teleport(api: &ShviApi, pos: [f32; 3], heading_rad: f32) {
    if !native_exists(api, engine_hash("START_PLAYER_TELEPORT")) {
        return;
    }
    let idx = unsafe { player_index(api) };
    unsafe {
        let _ = call_native(
            api,
            engine_hash("START_PLAYER_TELEPORT"),
            &[idx as i64 as u64, pack_xy(pos), f2u(pos[2]), f2u(heading_rad), 1, 1, 1, 0, 0, 1],
        );
    }
}
