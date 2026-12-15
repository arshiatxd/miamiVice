// --- ScriptHook VI Co-op Plugin Entry & GTA VI Entity Sync ---

mod bridge;
mod shvi;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

use bridge::{
    CMD_DESPAWN_ALL, CMD_NOTIFY, CMD_STREAMED_TELEPORT, CoopBridgePage, LocalSnapshot,
    MAX_REMOTE_PEERS, RemotePeerSlot,
};
use shvi::{
    EntityRef, K_CREATE_VEHICLE_WRAPPER, K_NATIVE_PROGRAM, SHVI_E_ABI_MISMATCH, SHVI_E_UNSUPPORTED,
    SHVI_OK, ShviApi, delete_ped, delete_vehicle, does_entity_exist, f2u,
    get_current_ped_weapon, get_entity_coords, get_entity_heading, get_entity_health,
    get_entity_model, get_entity_rotation, get_ped_in_vehicle_seat, get_vehicle_ped_is_using,
    has_owner_tick, has_script_function_call, has_script_object_pin, has_task_completed,
    is_entity_dead, is_ped_shooting, log_msg, notify_msg, pack_xy, player_ped_id, remove_blip,
    set_blocking_non_temp_events, set_current_ped_weapon, set_entity_coords_keep_tasks,
    set_entity_heading, set_entity_invincible, set_entity_rotation, set_entity_velocity,
    set_ped_can_ragdoll, set_ped_into_vehicle, start_player_teleport,
};

const FLAG_IN_VEHICLE: u32 = 1 << 0;
const FLAG_DRIVER: u32 = 1 << 1;
const FLAG_SHOOTING: u32 = 1 << 2;
const FLAG_DEAD: u32 = 1 << 4;

// Center-to-base adjustment between GET_ENTITY_COORDS and SET_ENTITY_COORDS on peds.
const PED_BASE_Z_OFFSET: f32 = 1.0;

#[repr(C)]
#[derive(Default)]
struct SyncAnchor(u8);
static MODULE_ANCHOR: SyncAnchor = SyncAnchor(0);
static API_PTR: OnceLock<usize> = OnceLock::new();
static UNLOADING: AtomicBool = AtomicBool::new(false);
static PENDING_CLEANUP: RwLock<Vec<(bool, EntityRef, i32)>> = RwLock::new(Vec::new());

fn api() -> Option<&'static ShviApi> {
    let p = *API_PTR.get()?;
    // SAFETY: ScriptHook VI guarantees shvi_api stays valid until unload.
    unsafe { (p as *const ShviApi).as_ref() }
}

fn this_module() -> *mut c_void {
    (&raw const MODULE_ANCHOR) as *mut c_void
}

#[derive(Default)]
struct RemoteEntityState {
    ped: EntityRef,
    ped_model: u64,
    ped_blip: i32,
    veh: EntityRef,
    veh_model: u64,
    veh_blip: i32,
    veh_task: u64,
    veh_pin: u64,
    veh_task_started: Option<Instant>,
    veh_fail_cooldown: Option<Instant>,
    ped_fail_cooldown: Option<Instant>,
    last_weapon: u32,
}

impl RemoteEntityState {
    fn queue_cleanup(&mut self, api: &ShviApi) {
        if self.veh_pin != 0
            && let Some(unpin) = api.script_object_unpin
        {
            // SAFETY: Pinned task from vehicle creation wrapper.
            unsafe {
                let _ = unpin(self.veh_pin);
            }
            self.veh_pin = 0;
            self.veh_task = 0;
        }
        if let Ok(mut list) = PENDING_CLEANUP.write() {
            if self.ped.is_valid() {
                list.push((true, self.ped, self.ped_blip));
            } else if self.ped_blip != 0 {
                unsafe { remove_blip(api, self.ped_blip) };
            }
            if self.veh.is_valid() {
                list.push((false, self.veh, self.veh_blip));
            } else if self.veh_blip != 0 {
                unsafe { remove_blip(api, self.veh_blip) };
            }
        }
        self.ped = EntityRef::default();
        self.ped_model = 0;
        self.ped_blip = 0;
        self.veh = EntityRef::default();
        self.veh_model = 0;
        self.veh_blip = 0;
        self.last_weapon = 0;
    }
}

unsafe fn drain_pending_cleanups(api: &ShviApi) {
    if !has_owner_tick(api) {
        return;
    }
    let has_any = PENDING_CLEANUP.read().map(|l| !l.is_empty()).unwrap_or(false);
    if !has_any {
        return;
    }
    if let Some(owner_tick) = api.script_owner_tick
        && unsafe { owner_tick() } != SHVI_OK
    {
        return;
    }
    let items = if let Ok(mut list) = PENDING_CLEANUP.write() {
        std::mem::take(&mut *list)
    } else {
        return;
    };
    for (is_ped, entity, blip) in items {
        unsafe {
            if blip != 0 {
                remove_blip(api, blip);
            }
            if is_ped {
                delete_ped(api, entity);
            } else {
                delete_vehicle(api, entity);
            }
        }
    }
}

/// Starts async GTA VI vehicle creation via the verified 13-cell native script wrapper.
unsafe fn try_start_vehicle_spawn(api: &ShviApi, state: &mut RemoteEntityState, model: u64, pos: [f32; 3], heading: f32) {
    if model == 0
        || state.veh_task != 0
        || state.veh_fail_cooldown.is_some_and(|t| t.elapsed() < Duration::from_secs(4))
    {
        return;
    }
    if !has_script_function_call(api) || !has_script_object_pin(api) || !has_task_completed(api) {
        return;
    }
    let mut args = [0u64; 13];
    args[0] = model;
    args[3] = 0xFFFF_FFFFu64 << 32;
    args[4] = pack_xy(pos);
    args[5] = f2u(pos[2]);
    args[6] = f2u(heading);
    args[7] = 1u64 << 16;
    args[8] = 1u64 << 40;
    args[10] = f2u(-1.0) << 32;

    let mut task = 0u64;
    let Some(call_fn) = api.script_function_call else { return };
    // SAFETY: Verified build 1.0.2.1 vehicle wrapper arguments & sentinel offset.
    let rc = unsafe { call_fn(K_NATIVE_PROGRAM, K_CREATE_VEHICLE_WRAPPER, args.as_ptr(), 13, &raw mut task, 1) };
    if rc != SHVI_OK || task == 0 {
        state.veh_fail_cooldown = Some(Instant::now());
        return;
    }
    let Some(pin_fn) = api.script_object_pin else { return };
    let mut pin = 0u64;
    if unsafe { pin_fn(task, &raw mut pin) } != SHVI_OK || pin == 0 {
        state.veh_fail_cooldown = Some(Instant::now());
        return;
    }
    state.veh_task = task;
    state.veh_pin = pin;
    state.veh_model = model;
    state.veh_task_started = Some(Instant::now());
}

unsafe fn poll_vehicle_spawn(api: &ShviApi, state: &mut RemoteEntityState) {
    if state.veh_task == 0 {
        return;
    }
    if state.veh_task_started.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
        // Leave timed-out task pinned to avoid freeing a live GC task handle.
        state.veh_task = 0;
        state.veh_pin = 0;
        state.veh_fail_cooldown = Some(Instant::now());
        return;
    }
    let mut done = 0i32;
    if let Some(check) = api.script_task_is_completed {
        // SAFETY: Pinned task handle checked inside script fiber.
        if unsafe { check(state.veh_task, &raw mut done) } != SHVI_OK || done == 0 {
            return;
        }
    } else {
        return;
    }
    // SAFETY: Completed wrapper Task holds EntityRef result at task + 0x28.
    let veh = unsafe { *((state.veh_task + 0x28) as *const EntityRef) };
    if let Some(unpin) = api.script_object_unpin
        && state.veh_pin != 0
    {
        // SAFETY: Task is completed.
        unsafe {
            let _ = unpin(state.veh_pin);
        }
    }
    state.veh_task = 0;
    state.veh_pin = 0;
    state.veh_task_started = None;

    if veh.is_valid() && unsafe { does_entity_exist(api, veh) } {
        state.veh = veh;
        unsafe {
            set_entity_invincible(api, veh, true);
        }
    } else {
        state.veh_fail_cooldown = Some(Instant::now());
    }
}

unsafe fn ensure_remote_ped(
    api: &ShviApi,
    state: &mut RemoteEntityState,
    peer: &RemotePeerSlot,
    fallback_model: u64,
) {
    if state.ped.is_valid() && !unsafe { does_entity_exist(api, state.ped) } {
        if state.ped_blip != 0 {
            unsafe { remove_blip(api, state.ped_blip) };
            state.ped_blip = 0;
        }
        state.ped = EntityRef::default();
    }
    if state.ped.is_valid() {
        return;
    }
    if state.ped_fail_cooldown.is_some_and(|t| t.elapsed() < Duration::from_secs(4)) {
        return;
    }
    let model = if peer.ped_model != 0 { peer.ped_model } else { fallback_model };
    if model == 0 {
        return;
    }
    let Some(ped_create) = api.ped_create else { return };
    let mut created = EntityRef::default();
    let spawn_z = (peer.pos[2] - PED_BASE_Z_OFFSET).max(-200.0);
    // SAFETY: Called from script fiber; waits internally until ped is created or fails.
    let rc = unsafe { ped_create(model, peer.pos[0], peer.pos[1], spawn_z, peer.heading, 4000, &raw mut created) };
    if rc == SHVI_OK && created.is_valid() {
        state.ped = created;
        state.ped_model = model;
        state.last_weapon = 0;
        unsafe {
            set_blocking_non_temp_events(api, created, true);
            set_ped_can_ragdoll(api, created, false);
            log_msg(api, "mivc_coop: spawned remote friend ped");
        }
    } else {
        state.ped_fail_cooldown = Some(Instant::now());
        unsafe { log_msg(api, &format!("mivc_coop: ped_create failed ({rc}) for model {model:#x}")) };
    }
}

unsafe fn apply_remote_peer(
    api: &ShviApi,
    state: &mut RemoteEntityState,
    peer: &RemotePeerSlot,
    fallback_model: u64,
    friendly_fire: bool,
) {
    unsafe {
        ensure_remote_ped(api, state, peer, fallback_model);
        poll_vehicle_spawn(api, state);
    }
    if !state.ped.is_valid() {
        return;
    }

    let in_veh = (peer.flags & FLAG_IN_VEHICLE) != 0 && peer.veh_model != 0;
    if in_veh {
        if state.veh.is_valid() && state.veh_model != peer.veh_model {
            if state.veh_blip != 0 {
                unsafe { remove_blip(api, state.veh_blip) };
            }
            if let Ok(mut list) = PENDING_CLEANUP.write() {
                list.push((false, state.veh, 0));
            }
            state.veh = EntityRef::default();
            state.veh_blip = 0;
        }
        if !state.veh.is_valid() {
            unsafe { try_start_vehicle_spawn(api, state, peer.veh_model, peer.veh_pos, peer.heading) };
        } else if unsafe { does_entity_exist(api, state.veh) } {
            unsafe {
                set_entity_coords_keep_tasks(api, state.veh, peer.veh_pos);
                set_entity_rotation(api, state.veh, peer.veh_rot);
                set_entity_velocity(api, state.veh, peer.veh_vel);
                let current_driver = get_ped_in_vehicle_seat(api, state.veh, peer.seat);
                if current_driver != state.ped {
                    set_ped_into_vehicle(api, state.ped, state.veh, peer.seat);
                }
            }
            return;
        }
    } else if state.veh.is_valid() {
        if let Ok(mut list) = PENDING_CLEANUP.write() {
            list.push((false, state.veh, state.veh_blip));
        }
        state.veh = EntityRef::default();
        state.veh_blip = 0;
    }

    // On-foot remote sync (never freeze ped position to avoid build 1.0.2.1 hang).
    let ped = state.ped;
    let target = [peer.pos[0], peer.pos[1], peer.pos[2] - PED_BASE_Z_OFFSET];
    unsafe {
        set_entity_invincible(api, ped, !friendly_fire);
        set_entity_coords_keep_tasks(api, ped, target);
        set_entity_heading(api, ped, peer.heading);
        set_entity_velocity(api, ped, peer.vel);
        if peer.weapon_hash != 0 && peer.weapon_hash != state.last_weapon {
            state.last_weapon = peer.weapon_hash;
            set_current_ped_weapon(api, ped, peer.weapon_hash);
        }
    }
}

unsafe fn sample_local_player(api: &ShviApi, prev_pos: &mut Option<([f32; 3], Instant)>) -> LocalSnapshot {
    unsafe {
        let ped = player_ped_id(api);
        if !ped.is_valid() || !does_entity_exist(api, ped) {
            return LocalSnapshot::default();
        }
        let pos = get_entity_coords(api, ped, true);
        let now = Instant::now();
        let vel = if let Some((p0, t0)) = *prev_pos {
            let dt = now.duration_since(t0).as_secs_f32();
            if dt > 0.002 && dt < 0.5 {
                [(pos[0] - p0[0]) / dt, (pos[1] - p0[1]) / dt, (pos[2] - p0[2]) / dt]
            } else {
                [0.0; 3]
            }
        } else {
            [0.0; 3]
        };
        *prev_pos = Some((pos, now));

        let heading = get_entity_heading(api, ped);
        let health = get_entity_health(api, ped);
        let ped_model = get_entity_model(api, ped);
        let weapon_hash = get_current_ped_weapon(api, ped);
        let mut flags = 0u32;
        if is_ped_shooting(api, ped) {
            flags |= FLAG_SHOOTING;
        }
        if is_entity_dead(api, ped) {
            flags |= FLAG_DEAD;
        }

        let veh = get_vehicle_ped_is_using(api, ped);
        let mut veh_model = 0u64;
        let mut veh_pos = [0.0; 3];
        let mut veh_rot = [0.0; 3];
        let mut seat = -1i32;
        if veh.is_valid() && does_entity_exist(api, veh) {
            flags |= FLAG_IN_VEHICLE;
            veh_model = get_entity_model(api, veh);
            veh_pos = get_entity_coords(api, veh, true);
            veh_rot = get_entity_rotation(api, veh);
            let driver = get_ped_in_vehicle_seat(api, veh, -1);
            if driver == ped {
                flags |= FLAG_DRIVER;
                seat = -1;
            } else {
                seat = 0;
            }
        }

        LocalSnapshot {
            valid: 1,
            flags,
            pos,
            vel,
            heading,
            health,
            weapon_hash,
            seat,
            ped_model,
            veh_model,
            veh_pos,
            veh_rot,
            veh_vel: vel,
            _pad: 0,
        }
    }
}

unsafe fn process_commands(
    api: &ShviApi,
    page: *mut CoopBridgePage,
    remotes: &mut [RemoteEntityState; MAX_REMOTE_PEERS],
    last_cmd: &mut u32,
) {
    // SAFETY: Valid bridge page pointer; reads command mailbox on seq change.
    unsafe {
        let p = &*page;
        let seq = p.cmd_seq.load(Ordering::Acquire);
        if seq == *last_cmd {
            return;
        }
        *last_cmd = seq;
        let kind = std::ptr::read_volatile(&raw const (*page).cmd_kind);
        let pos = std::ptr::read_volatile(&raw const (*page).cmd_pos);
        let heading = std::ptr::read_volatile(&raw const (*page).cmd_heading);
        let txt_buf = std::ptr::read_volatile(&raw const (*page).cmd_text);
        let len = txt_buf.iter().position(|&b| b == 0).unwrap_or(txt_buf.len());
        let txt = String::from_utf8_lossy(&txt_buf[..len]).into_owned();
        p.cmd_ack.store(seq, Ordering::Release);

        match kind {
            CMD_STREAMED_TELEPORT => {
                start_player_teleport(api, pos, heading);
                if !txt.is_empty() {
                    notify_msg(api, &txt, 3500);
                }
            }
            CMD_DESPAWN_ALL => {
                for r in remotes.iter_mut() {
                    r.queue_cleanup(api);
                }
            }
            CMD_NOTIFY => {
                if !txt.is_empty() {
                    notify_msg(api, &txt, 3500);
                }
            }
            _ => {}
        }
    }
}

unsafe extern "C" fn coop_fiber(_user: *mut c_void) {
    let Some(api) = api() else { return };
    unsafe { log_msg(api, "mivc_coop: fiber started (awaiting runtime IPC bridge)") };

    let mut page: Option<*mut CoopBridgePage> = None;
    let mut remotes: [RemoteEntityState; MAX_REMOTE_PEERS] = Default::default();
    let mut prev_pos: Option<([f32; 3], Instant)> = None;
    let mut last_cmd = 0u32;

    while !UNLOADING.load(Ordering::Acquire) {
        if page.is_none() {
            page = bridge::attach();
            if page.is_some() {
                unsafe { log_msg(api, "mivc_coop: attached to MVCP runtime bridge") };
            }
        }
        if let Some(wait) = api.script_wait {
            unsafe { wait(0) };
        }
        if let Some(p) = page {
            // SAFETY: Valid attached bridge page; executing inside script fiber.
            unsafe {
                let b = &*p;
                b.plugin_ready.store(1, Ordering::Release);
                b.plugin_heartbeat.fetch_add(1, Ordering::Relaxed);

                drain_pending_cleanups(api);
                process_commands(api, p, &mut remotes, &mut last_cmd);

                let local = sample_local_player(api, &mut prev_pos);
                bridge::write_local(p, &local);

                let active = b.runtime_active.load(Ordering::Acquire) != 0;
                let ff = b.friendly_fire.load(Ordering::Acquire) != 0;

                if active && local.valid != 0 {
                    if let Some(peers) = bridge::read_remote(p) {
                        for (idx, peer) in peers.iter().enumerate() {
                            if peer.active != 0 {
                                apply_remote_peer(api, &mut remotes[idx], peer, local.ped_model, ff);
                            } else if remotes[idx].ped.is_valid() || remotes[idx].veh.is_valid() {
                                remotes[idx].queue_cleanup(api);
                            }
                        }
                    }
                } else {
                    for r in &mut remotes {
                        if r.ped.is_valid() || r.veh.is_valid() {
                            r.queue_cleanup(api);
                        }
                    }
                }

                let mut mask = 0u32;
                let mut peds = 0u32;
                let mut vehs = 0u32;
                for (i, r) in remotes.iter().enumerate() {
                    if r.ped.is_valid() {
                        mask |= 1 << i;
                        peds += 1;
                    }
                    if r.veh.is_valid() {
                        vehs += 1;
                    }
                }
                b.plugin_spawned_mask.store(mask, Ordering::Release);
                b.plugin_ped_count.store(peds, Ordering::Release);
                b.plugin_veh_count.store(vehs, Ordering::Release);
            }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shvi_plugin_load(api_ptr: *const ShviApi) -> i32 {
    let Some(api_ref) = (unsafe { api_ptr.as_ref() }) else {
        return SHVI_E_ABI_MISMATCH;
    };
    if !shvi::has_ped_create(api_ref) {
        unsafe { log_msg(api_ref, "mivc_coop: ScriptHook VI v0.8.1+ (ABI 1.12 ped_create) required") };
        return SHVI_E_UNSUPPORTED;
    }
    let _ = API_PTR.set(api_ptr as usize);
    UNLOADING.store(false, Ordering::Release);
    let Some(reg) = api_ref.script_register else {
        return SHVI_E_UNSUPPORTED;
    };
    let rc = unsafe { reg(this_module(), Some(coop_fiber), std::ptr::null_mut()) };
    if rc == SHVI_OK {
        unsafe { log_msg(api_ref, "mivc_coop: loaded (MiamiVice native 2-PC UDP co-op)") };
    }
    rc
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn shvi_plugin_unload() {
    UNLOADING.store(true, Ordering::Release);
    if let Some(api_ref) = api()
        && let Some(unreg) = api_ref.module_unregister
    {
        unsafe { unreg(this_module()) };
    }
}

#[cfg(test)]
mod tests {
    use super::shvi;

    #[test]
    fn engine_hash_matches_scripthook_spec() {
        assert_eq!(shvi::engine_hash("PLAYER_PED_ID"), 0x5649_0000_FA92_E226);
        assert_eq!(shvi::engine_hash("SET_ENTITY_COORDS"), shvi::engine_hash("set_entity_coords"));
    }
}
