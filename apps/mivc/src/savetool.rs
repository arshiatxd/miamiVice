//! Runtime-backed `ASAV` save decryptor / verifier / encryptor.
//!
//! Uses the user's own local `game_scarlett_master.exe` mapped through
//! `mivc-loader` so zero proprietary keys, tables, or binary secrets live in
//! this repository (`docs/asset-policy.md`).

use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use mivc_hle::{HleResolver, HostPolicy};
use mivc_loader::UnimplementedPolicy;
use windows_sys::Win32::System::Memory::{GetProcessHeap, HEAP_ZERO_MEMORY, HeapAlloc, HeapFree};
use windows_sys::Win32::System::Threading::{CRITICAL_SECTION, InitializeCriticalSection};

mod feat;
mod fogdata;

#[derive(Subcommand)]
pub(crate) enum SaveToolCmd {
    /// Verify MAC + header JOAAT checksum of an ASAV save file.
    Verify {
        #[arg(long)]
        exe: PathBuf,
        #[arg(long)]
        input: PathBuf,
    },
    /// Verify, decrypt, and decompress an ASAV save file to a raw payload.
    Decrypt {
        #[arg(long)]
        exe: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Compress, pad, encrypt, sign MAC, and rewrite ASAV header (+ optional companion blob 1).
    Encrypt {
        #[arg(long)]
        exe: PathBuf,
        /// Existing encrypted ASAV file used as header template.
        #[arg(long)]
        template: PathBuf,
        /// Raw decrypted payload to wrap.
        #[arg(long)]
        payload: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        blob1: Option<PathBuf>,
    },
    /// Decrypt in memory and print current editable JSAV save stats (key=value).
    InspectStats {
        #[arg(long)]
        exe: PathBuf,
        #[arg(long)]
        input: PathBuf,
    },
    /// Decrypt in memory, apply updated stats to JSAV chunks, re-compress, encrypt, sign, and update companion blob 1.
    ApplyStats {
        #[arg(long)]
        exe: PathBuf,
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        blob1: Option<PathBuf>,
        #[arg(long)]
        account0_cents: Option<i64>,
        #[arg(long)]
        account1_cents: Option<i64>,
        #[arg(long)]
        relationship: Option<i64>,
        #[arg(long)]
        criminal_status: Option<i64>,
        #[arg(long)]
        criminal_tier: Option<i64>,
        #[arg(long)]
        status_flags: Option<i64>,
        #[arg(long, allow_hyphen_values = true)]
        lucia_meter: Option<f64>,
        #[arg(long, allow_hyphen_values = true)]
        jason_meter: Option<f64>,
        #[arg(long)]
        lucia_attrs: Option<String>,
        #[arg(long)]
        jason_attrs: Option<String>,
        #[arg(long)]
        health: Option<f64>,
        #[arg(long)]
        clock_hour: Option<i64>,
        #[arg(long)]
        clock_min: Option<i64>,
        #[arg(long)]
        clock_day: Option<i64>,
        #[arg(long)]
        unlock_outfits: Option<bool>,
        /// Raise the ammo each character carries to a full load.
        #[arg(long)]
        refill_ammo: bool,
        /// Raise the pocket consumables each character carries to the most it holds.
        #[arg(long)]
        max_consumables: bool,
        /// Fill the armour on both characters' saved outfits.
        #[arg(long)]
        full_armour: bool,
        /// Unlock the 62 story-mode cheats.
        #[arg(long)]
        unlock_cheats: bool,
        /// Let cheats be used before the story ends (the story unlock marker).
        #[arg(long)]
        cheats_before_story_end: bool,
        /// Teleport PlayerPed and ScriptInitialSpawn X coordinate.
        #[arg(long, allow_hyphen_values = true)]
        pos_x: Option<f64>,
        /// Teleport PlayerPed and ScriptInitialSpawn Y coordinate.
        #[arg(long, allow_hyphen_values = true)]
        pos_y: Option<f64>,
        /// Teleport PlayerPed and ScriptInitialSpawn Z coordinate.
        #[arg(long, allow_hyphen_values = true)]
        pos_z: Option<f64>,
        /// Reveal all known Leonida regions and fog-of-war cells.
        #[arg(long)]
        reveal_map: bool,
        /// Unlock early Mod Shop tracker removal.
        #[arg(long)]
        unlock_tracker_removal: bool,
    },
    /// Convert an ASAV save container across MiamiVice/Xbox (version 2) and PS5 (version 1) slots.
    Convert {
        #[arg(long)]
        exe: PathBuf,
        #[arg(long)]
        input: PathBuf,
        /// Target platform: mivc, xbox, or ps5.
        #[arg(long)]
        target_platform: String,
        /// Target slot name (SARC0000..SARC0015).
        #[arg(long)]
        slot: String,
        #[arg(long)]
        output: PathBuf,
        /// Optional companion Xbox/MiamiVice "1" (Save Game Header) file to write.
        #[arg(long)]
        blob1: Option<PathBuf>,
    },
}

pub(crate) fn run(cmd: SaveToolCmd) -> Result<()> {
    match cmd {
        SaveToolCmd::Verify { exe, input } => cmd_verify(&exe, &input),
        SaveToolCmd::Decrypt { exe, input, output } => cmd_decrypt(&exe, &input, &output),
        SaveToolCmd::Encrypt {
            exe,
            template,
            payload,
            output,
            blob1,
        } => cmd_encrypt(&exe, &template, &payload, &output, blob1.as_deref()),
        SaveToolCmd::InspectStats { exe, input } => cmd_inspect_stats(&exe, &input),
        SaveToolCmd::ApplyStats {
            exe,
            input,
            output,
            blob1,
            account0_cents,
            account1_cents,
            relationship,
            criminal_status,
            criminal_tier,
            status_flags,
            lucia_meter,
            jason_meter,
            lucia_attrs,
            jason_attrs,
            health,
            clock_hour,
            clock_min,
            clock_day,
            unlock_outfits,
            refill_ammo,
            max_consumables,
            full_armour,
            unlock_cheats,
            cheats_before_story_end,
            pos_x,
            pos_y,
            pos_z,
            reveal_map,
            unlock_tracker_removal,
        } => cmd_apply_stats(
            &exe,
            &input,
            output.as_deref(),
            blob1.as_deref(),
            StatEdits {
                account0_cents,
                account1_cents,
                relationship,
                criminal_status,
                criminal_tier,
                status_flags,
                lucia_meter,
                jason_meter,
                lucia_attrs,
                jason_attrs,
                health,
                clock_hour,
                clock_min,
                clock_day,
                unlock_outfits,
                extras: feat::Extras {
                    refill_ammo,
                    max_consumables,
                    full_armour,
                    unlock_cheats,
                    cheats_early: cheats_before_story_end,
                    pos_x,
                    pos_y,
                    pos_z,
                    reveal_map,
                    unlock_tracker_removal,
                },
            },
        ),
        SaveToolCmd::Convert {
            exe,
            input,
            target_platform,
            slot,
            output,
            blob1,
        } => cmd_convert(&exe, &input, &target_platform, &slot, &output, blob1.as_deref()),
    }
}

#[repr(C)]
struct Span {
    ptr: *mut u8,
    len: u32,
    cap: u32,
}

#[repr(C)]
struct StubAllocator {
    vtable: *const [usize; 64],
}

unsafe impl Sync for StubAllocator {}

static ALLOC_TRACKED: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();

fn tracked_set() -> &'static Mutex<HashSet<usize>> {
    ALLOC_TRACKED.get_or_init(|| Mutex::new(HashSet::new()))
}

unsafe extern "system" fn stub_alloc(_this: *mut c_void, size: usize, align: usize) -> *mut u8 {
    let actual_align = align.max(16);
    let actual_size = size.max(16) + actual_align;
    // SAFETY: GetProcessHeap returns a valid handle for this process.
    let raw = unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, actual_size) } as usize;
    if raw == 0 {
        return std::ptr::null_mut();
    }
    if let Ok(mut guard) = tracked_set().lock() {
        guard.insert(raw);
    }
    raw as *mut u8
}

unsafe extern "system" fn stub_free(_this: *mut c_void, ptr: *mut c_void) {
    let addr = ptr as usize;
    if addr == 0 {
        return;
    }
    let owned = tracked_set()
        .lock()
        .map(|mut g| g.remove(&addr))
        .unwrap_or(false);
    if owned {
        // SAFETY: `addr` was allocated from `GetProcessHeap()` above and removed from the set.
        unsafe {
            HeapFree(GetProcessHeap(), 0, ptr);
        }
    }
}

unsafe extern "system" fn stub_is_valid(_this: *mut c_void, ptr: *const c_void) -> u8 {
    let addr = ptr as usize;
    if addr == 0 {
        return 0;
    }
    u8::from(
        tracked_set()
            .lock()
            .map(|g| g.contains(&addr))
            .unwrap_or(false),
    )
}

unsafe extern "system" fn stub_noop() -> usize {
    0
}

static STUB_ALLOC_PTR: OnceLock<usize> = OnceLock::new();

fn ensure_stub_allocator_ptr() -> usize {
    *STUB_ALLOC_PTR.get_or_init(|| {
        let noop = stub_noop as *const () as usize;
        let mut vt = Box::new([noop; 64]);
        vt[0] = stub_alloc as *const () as usize;
        vt[2] = stub_free as *const () as usize;
        vt[25] = stub_is_valid as *const () as usize;
        let vt_ptr = Box::into_raw(vt) as *const [usize; 64];
        let alloc = Box::new(StubAllocator { vtable: vt_ptr });
        Box::into_raw(alloc) as usize
    })
}

type FnFactory = unsafe extern "system" fn(*mut *mut *const usize);
type FnSpanOp = unsafe extern "system" fn(*mut *const usize, *mut Span) -> u32;
type FnMacSize = unsafe extern "system" fn(*mut *const usize) -> u32;

struct AsavCipher {
    _image: mivc_loader::LoadedImage,
    mgr: *mut *const usize,
    mac_size: usize,
}

impl AsavCipher {
    unsafe fn vtable(&self) -> *const usize {
        // SAFETY: `mgr` points to an initialized cipher manager instance whose first qword is its vtable.
        unsafe { *self.mgr }
    }

    unsafe fn fn_at<T>(&self, byte_offset: usize) -> T {
        // SAFETY: `byte_offset` is a validated slot in the cipher vtable.
        let addr = unsafe { *self.vtable().byte_add(byte_offset) };
        // SAFETY: caller ensures `T` matches the vtable method ABI.
        unsafe { std::mem::transmute_copy(&addr) }
    }

    fn mac_verify(&self, buf: &mut [u8]) -> bool {
        let len = buf.len().saturating_sub(self.mac_size);
        let mut span = Span {
            ptr: buf.as_mut_ptr(),
            len: len as u32,
            cap: buf.len() as u32,
        };
        let f: FnSpanOp = unsafe { self.fn_at(0x40) };
        unsafe { (f(self.mgr, &mut span) & 0xff) != 0 }
    }

    fn mac_sign(&self, buf: &mut [u8]) -> bool {
        let len = buf.len().saturating_sub(self.mac_size);
        let mut span = Span {
            ptr: buf.as_mut_ptr(),
            len: len as u32,
            cap: buf.len() as u32,
        };
        let f: FnSpanOp = unsafe { self.fn_at(0x38) };
        unsafe { (f(self.mgr, &mut span) & 0xff) != 0 }
    }

    fn decrypt_in_place(&self, body: &mut [u8]) -> bool {
        let mut span = Span {
            ptr: body.as_mut_ptr(),
            len: body.len() as u32,
            cap: body.len() as u32,
        };
        let f: FnSpanOp = unsafe { self.fn_at(0x18) };
        unsafe { (f(self.mgr, &mut span) & 0xff) != 0 }
    }

    fn encrypt_in_place(&self, body: &mut [u8]) -> bool {
        let mut span = Span {
            ptr: body.as_mut_ptr(),
            len: body.len() as u32,
            cap: body.len() as u32,
        };
        let f: FnSpanOp = unsafe { self.fn_at(0x08) };
        unsafe { (f(self.mgr, &mut span) & 0xff) != 0 }
    }

    fn unpadded_len(&self, body: &mut [u8]) -> usize {
        let mut span = Span {
            ptr: body.as_mut_ptr(),
            len: body.len() as u32,
            cap: body.len() as u32,
        };
        let f: FnSpanOp = unsafe { self.fn_at(0x10) };
        unsafe { f(self.mgr, &mut span) as usize }
    }

    fn pad_in_place(&self, body: &mut [u8], active_len: usize) -> usize {
        let mut span = Span {
            ptr: body.as_mut_ptr(),
            len: active_len as u32,
            cap: body.len() as u32,
        };
        let f: FnSpanOp = unsafe { self.fn_at(0x28) };
        unsafe { f(self.mgr, &mut span) as usize }
    }
}

fn read_i32_le(mem: &[u8], off: usize) -> Option<i32> {
    let b: [u8; 4] = mem.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(b))
}

unsafe fn rip_target(instr_next: usize, disp_ptr: *const i32) -> usize {
    // SAFETY: `disp_ptr` lies inside the mapped executable image.
    let disp = unsafe { disp_ptr.read_unaligned() } as isize;
    (instr_next as isize + disp) as usize
}

fn follow_jmps(mut addr: usize, limit: usize) -> usize {
    for _ in 0..8 {
        if addr == 0 || addr >= limit {
            break;
        }
        // SAFETY: `addr` is within the mapped image.
        let b0 = unsafe { (addr as *const u8).read() };
        if b0 == 0xe9 {
            addr = unsafe { rip_target(addr + 5, (addr + 1) as *const i32) };
            continue;
        }
        if b0 == 0xba {
            // `mov edx, imm32; jmp rel32` thunk form.
            let b5 = unsafe { ((addr + 5) as *const u8).read() };
            if b5 == 0xe9 {
                addr = unsafe { rip_target(addr + 10, (addr + 6) as *const i32) };
                continue;
            }
        }
        break;
    }
    addr
}

fn find_factory_rva(text: &[u8]) -> Option<usize> {
    // Sparse signature of the 42-byte ASAV cipher factory function.
    const CHECKS: &[(usize, u8)] = &[
        (0, 0x56),
        (1, 0x48),
        (2, 0x83),
        (3, 0xec),
        (4, 0x20),
        (5, 0x48),
        (6, 0x89),
        (7, 0xce),
        (8, 0xb9),
        (9, 0x18),
        (10, 0x00),
        (11, 0x00),
        (12, 0x00),
        (13, 0xe8),
        (18, 0x48),
        (19, 0x85),
        (20, 0xc0),
        (21, 0x74),
        (23, 0x48),
        (24, 0x8d),
        (25, 0x0d),
        (30, 0x48),
        (31, 0x89),
        (32, 0x08),
        (33, 0x48),
        (34, 0x89),
        (35, 0x06),
        (41, 0xc3),
    ];
    let len = text.len();
    for i in 0..len.saturating_sub(44) {
        if text[i] != 0x56 || text[i + 8] != 0xb9 || text[i + 9] != 0x18 {
            continue;
        }
        if CHECKS.iter().all(|&(off, byte)| text[i + off] == byte) {
            return Some(i);
        }
    }
    None
}

unsafe fn patch_runtime_prereqs(base: usize, image_end: usize, factory_va: usize, vt_va: usize) -> Result<()> {
    // 1. Follow `factory + 13` (`call alloc_thunk`) -> RAGE allocator dispatcher,
    //    locate the global allocator pointer (`mov rcx, [rip + disp32]`) and point
    //    it to `STUB_ALLOCATOR` so allocations in factory/MAC routines succeed.
    let alloc_thunk = unsafe { rip_target(factory_va + 18, (factory_va + 14) as *const i32) };
    let alloc_fn = follow_jmps(alloc_thunk, image_end);
    // SAFETY: `alloc_fn` lies inside `.text`.
    let alloc_bytes = unsafe { std::slice::from_raw_parts(alloc_fn as *const u8, 160) };
    let mut installed_alloc = false;
    for i in 0..alloc_bytes.len().saturating_sub(14) {
        if alloc_bytes[i..i + 3] == [0x48, 0x8b, 0x0d]
            && alloc_bytes[i + 7..i + 10] == [0x48, 0x8b, 0x04]
        {
            let global_alloc_slot =
                unsafe { rip_target(alloc_fn + i + 7, (alloc_fn + i + 3) as *const i32) }
                    as *mut usize;
            let stub_ptr = ensure_stub_allocator_ptr();
            // SAFETY: `.data/.bss` global slot is writable.
            unsafe { global_alloc_slot.write(stub_ptr) };
            installed_alloc = true;
            break;
        }
    }
    if !installed_alloc {
        bail!("savetool: could not locate global allocator slot from {alloc_fn:#x}");
    }

    // 2. Initialize `_tss_mutex` and pre-run the MAC key-table initializer so
    //    thread-safe static initialization never depends on full CRT startup.
    let mac_sign_va = unsafe { *((vt_va + 0x38) as *const usize) };
    let ms_bytes = unsafe { std::slice::from_raw_parts(mac_sign_va as *const u8, 80) };
    let mut key_lookup_va = 0usize;
    for i in 0..ms_bytes.len().saturating_sub(16) {
        if ms_bytes[i..i + 6] == [0x48, 0xb9, 0x00, 0x00, 0x00, 0x00]
            && ms_bytes[i + 10] == 0xe8
        {
            key_lookup_va = unsafe {
                rip_target(mac_sign_va + i + 15, (mac_sign_va + i + 11) as *const i32)
            };
            break;
        }
    }
    if key_lookup_va == 0 {
        bail!("savetool: could not locate key lookup from mac_sign {mac_sign_va:#x}");
    }
    let kl_bytes = unsafe { std::slice::from_raw_parts(key_lookup_va as *const u8, 48) };
    let mut tls_key_init_va = 0usize;
    for i in 0..kl_bytes.len().saturating_sub(6) {
        if kl_bytes[i] == 0xe8 {
            tls_key_init_va = unsafe {
                rip_target(key_lookup_va + i + 5, (key_lookup_va + i + 1) as *const i32)
            };
            break;
        }
    }
    if tls_key_init_va == 0 {
        bail!("savetool: could not locate tls key init from {key_lookup_va:#x}");
    }

    unsafe { init_static_key_map(base, tls_key_init_va)? };

    // 3. Walk `vt[+0x18]` (dec) -> `tfit_dec` -> `tfit_dec_inner` -> `sub_0613880`
    //    -> `sub_0193f90` -> `sub_0575a70` -> `sub_0575a90` -> cipher key-map init.
    let first_call = |va: usize, len: usize| -> Option<usize> {
        let bytes = unsafe { std::slice::from_raw_parts(va as *const u8, len) };
        (0..len.saturating_sub(5))
            .find(|&i| bytes[i] == 0xe8)
            .map(|i| unsafe { rip_target(va + i + 5, (va + i + 1) as *const i32) })
    };
    let dec_va = unsafe { *((vt_va + 0x18) as *const usize) };
    let tfit_dec = first_call(dec_va, 96)
        .ok_or_else(|| anyhow::anyhow!("savetool: no call in dec {dec_va:#x}"))?;
    let tfit_dec_inner = first_call(tfit_dec, 64)
        .ok_or_else(|| anyhow::anyhow!("savetool: no call in tfit_dec {tfit_dec:#x}"))?;
    let sub_setup = first_call(tfit_dec_inner, 96)
        .ok_or_else(|| anyhow::anyhow!("savetool: no call in tfit_dec_inner {tfit_dec_inner:#x}"))?;
    let setup_bytes = unsafe { std::slice::from_raw_parts(sub_setup as *const u8, 128) };
    let mut sub_key_dispatch = 0usize;
    for i in 0..setup_bytes.len().saturating_sub(8) {
        if setup_bytes[i..i + 4] == [0x89, 0x5f, 0x04, 0xe8] {
            sub_key_dispatch = unsafe {
                rip_target(sub_setup + i + 8, (sub_setup + i + 4) as *const i32)
            };
            break;
        }
    }
    if sub_key_dispatch == 0 {
        bail!("savetool: no key dispatch call in setup {sub_setup:#x}");
    }
    let first_jmp = |va: usize, len: usize| -> Option<usize> {
        let bytes = unsafe { std::slice::from_raw_parts(va as *const u8, len) };
        (0..len.saturating_sub(5))
            .find(|&i| bytes[i] == 0xe9)
            .map(|i| unsafe { rip_target(va + i + 5, (va + i + 1) as *const i32) })
    };
    let hop1 = first_jmp(sub_key_dispatch, 32)
        .ok_or_else(|| anyhow::anyhow!("savetool: no jmp1 in {sub_key_dispatch:#x}"))?;
    let hop2 = first_jmp(hop1, 24)
        .ok_or_else(|| anyhow::anyhow!("savetool: no jmp2 in {hop1:#x}"))?;
    let hop3 = first_jmp(hop2, 24)
        .ok_or_else(|| anyhow::anyhow!("savetool: no jmp3 in {hop2:#x}"))?;
    let cipher_key_init_va = first_call(hop3, 24)
        .ok_or_else(|| anyhow::anyhow!("savetool: no call in {hop3:#x}"))?;
    unsafe { init_static_key_map(base, cipher_key_init_va)? };
    Ok(())
}

unsafe fn init_static_key_map(base: usize, fn_va: usize) -> Result<()> {
    let tk_bytes = unsafe { std::slice::from_raw_parts(fn_va as *const u8, 128) };
    let mut guard_ptr = 0usize;
    let mut tss_header_va = 0usize;
    let mut fill_keys_va = 0usize;
    let mut global_map_ptr = 0usize;
    let mut insert_map_va = 0usize;

    for i in 0..tk_bytes.len().saturating_sub(14) {
        // `lea rcx, [rip + guard]; call _Init_thread_header`
        if tss_header_va == 0
            && tk_bytes[i..i + 3] == [0x48, 0x8d, 0x0d]
            && tk_bytes[i + 7] == 0xe8
        {
            guard_ptr = unsafe { rip_target(fn_va + i + 7, (fn_va + i + 3) as *const i32) };
            tss_header_va = unsafe { rip_target(fn_va + i + 12, (fn_va + i + 8) as *const i32) };
        }
        // `mov rcx, rsi; call fill_keys; lea rcx, [rip+map]; mov rdx, rsi; call insert_map`
        if tk_bytes[i..i + 3] == [0x48, 0x89, 0xf1]
            && tk_bytes[i + 3] == 0xe8
            && tk_bytes[i + 8..i + 11] == [0x48, 0x8d, 0x0d]
            && tk_bytes[i + 15..i + 18] == [0x48, 0x89, 0xf2]
            && tk_bytes[i + 18] == 0xe8
        {
            fill_keys_va = unsafe { rip_target(fn_va + i + 8, (fn_va + i + 4) as *const i32) };
            global_map_ptr = unsafe { rip_target(fn_va + i + 15, (fn_va + i + 11) as *const i32) };
            insert_map_va = unsafe { rip_target(fn_va + i + 23, (fn_va + i + 19) as *const i32) };
            break;
        }
    }

    if tss_header_va != 0 {
        let th_bytes = unsafe { std::slice::from_raw_parts(tss_header_va as *const u8, 32) };
        for i in 0..th_bytes.len().saturating_sub(10) {
            if th_bytes[i..i + 3] == [0x48, 0x8d, 0x0d] && th_bytes[i + 7..i + 9] == [0xff, 0x15]
            {
                let cs_ptr = unsafe {
                    rip_target(tss_header_va + i + 7, (tss_header_va + i + 3) as *const i32)
                } as *mut CRITICAL_SECTION;
                // SAFETY: `_tss_mutex` is a static `CRITICAL_SECTION` in `.data/.bss`.
                unsafe { InitializeCriticalSection(cs_ptr) };
                break;
            }
        }
    }

    if guard_ptr == 0 || fill_keys_va == 0 || global_map_ptr == 0 || insert_map_va == 0 {
        bail!(
            "savetool: key map init pattern mismatch at {fn_va:#x} under {base:#x} \
             (guard={guard_ptr:#x}, fill={fill_keys_va:#x}, map={global_map_ptr:#x}, ins={insert_map_va:#x})"
        );
    }

    type FnFillKeys = unsafe extern "system" fn(*mut u8);
    type FnInsertMap = unsafe extern "system" fn(usize, *mut u8);
    let fill_keys: FnFillKeys = unsafe { std::mem::transmute(fill_keys_va) };
    let insert_map: FnInsertMap = unsafe { std::mem::transmute(insert_map_va) };
    let mut temp_keys = [0u8; 64];
    unsafe {
        fill_keys(temp_keys.as_mut_ptr());
        insert_map(global_map_ptr, temp_keys.as_mut_ptr());
        // Mark guard as `i32::MIN` so `cmp eax, [tls+4]; jle` always treats the
        // static key map as already initialized and skips `_Init_thread_header`/`atexit`.
        (guard_ptr as *mut i32).write(i32::MIN);
    }
    Ok(())
}

impl AsavCipher {
    fn load(exe: &Path) -> Result<Self> {
        let cfg = mivc_core::Config::load()?;
        let images = cfg.cache_subdir("images")?;
        let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
        let prepared = mivc_loader::prepare(&original)?;
        let image = mivc_loader::load(&prepared, &images)?;
        drop(prepared);
        drop(original);

        let base = image.base();
        let image_end = base + image.info().size_of_image as usize;
        mivc_hle::runtime::set_main_image(base);
        mivc_hle::runtime::set_image_path(base, exe);

        mivc_loader::report_crashes();
    let resolver = HleResolver::new(HostPolicy::default());
        image.bind_imports(&resolver, UnimplementedPolicy::ReturnZero)?;

        // SAFETY: imports are bound; run TLS callbacks once to initialize static TLS layout.
        unsafe {
            image.run_tls_callbacks(1);
            image.run_tls_callbacks(2);
        }

        let text_sec = image
            .info()
            .sections
            .iter()
            .find(|s| (s.characteristics & 0x2000_0000) != 0)
            .ok_or_else(|| anyhow::anyhow!("savetool: executable section missing"))?;
        let text_start = base + text_sec.rva as usize;
        let text = unsafe {
            std::slice::from_raw_parts(text_start as *const u8, text_sec.virtual_size as usize)
        };
        let rel = find_factory_rva(text)
            .ok_or_else(|| anyhow::anyhow!("savetool: could not find ASAV factory in .text"))?;
        let factory_va = text_start + rel;
        let vt_va = unsafe { rip_target(factory_va + 30, (factory_va + 26) as *const i32) };

        unsafe { patch_runtime_prereqs(base, image_end, factory_va, vt_va)? };

        let factory: FnFactory = unsafe { std::mem::transmute(factory_va) };
        let mut mgr: *mut *const usize = std::ptr::null_mut();
        unsafe { factory(&mut mgr) };
        if mgr.is_null() {
            bail!("savetool: factory returned null cipher manager");
        }

        let mac_size_fn: FnMacSize = unsafe { std::mem::transmute(*(*mgr).byte_add(0x48)) };
        let mac_size = unsafe { mac_size_fn(mgr) as usize };
        if mac_size != 32 {
            bail!("savetool: unexpected MAC size {mac_size}");
        }

        Ok(Self {
            _image: image,
            mgr,
            mac_size,
        })
    }
}

fn joaat_signed(buf: &[u8], seed: u32) -> u32 {
    let mut h = seed;
    for &b in buf {
        h = h.wrapping_add((b as i8 as i32) as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

fn compute_asav_header_joaat(buf: &[u8]) -> Result<u32> {
    if buf.len() < 0x170 {
        bail!("ASAV header too short for JOAAT");
    }
    let mut hdr = [0u8; 0x170];
    hdr.copy_from_slice(&buf[..0x170]);
    hdr[0x160..0x164].fill(0);
    Ok(joaat_signed(&hdr, 0x4bf6_72ed))
}

fn lz4_decompress_block(src: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len.max(src.len()));
    let mut ip = 0usize;
    while ip < src.len() {
        let token = src[ip];
        ip += 1;

        let mut lit_len = usize::from(token >> 4);
        if lit_len == 15 {
            loop {
                let extra = *src.get(ip).context("lz4 truncated literal length")?;
                ip += 1;
                lit_len += usize::from(extra);
                if extra != 255 {
                    break;
                }
            }
        }
        let lit_end = ip.checked_add(lit_len).context("lz4 literal overflow")?;
        if lit_end > src.len() {
            bail!("lz4 literal past end of block");
        }
        out.extend_from_slice(&src[ip..lit_end]);
        ip = lit_end;
        if ip == src.len() {
            break;
        }

        let off_lo = *src.get(ip).context("lz4 truncated match offset")?;
        let off_hi = *src.get(ip + 1).context("lz4 truncated match offset")?;
        ip += 2;
        let offset = usize::from(u16::from_le_bytes([off_lo, off_hi]));
        if offset == 0 || offset > out.len() {
            bail!("lz4 invalid match offset {offset} (out_len={})", out.len());
        }

        let mut match_len = usize::from(token & 0x0f) + 4;
        if (token & 0x0f) == 15 {
            loop {
                let extra = *src.get(ip).context("lz4 truncated match length")?;
                ip += 1;
                match_len += usize::from(extra);
                if extra != 255 {
                    break;
                }
            }
        }
        for _ in 0..match_len {
            let b = out[out.len() - offset];
            out.push(b);
        }
    }
    if expected_len > 0 && out.len() != expected_len {
        bail!("lz4 decompressed {} bytes, expected {expected_len}", out.len());
    }
    Ok(out)
}

fn lz4_write_len(dst: &mut Vec<u8>, mut extra: usize) {
    while extra >= 255 {
        dst.push(255);
        extra -= 255;
    }
    dst.push(extra as u8);
}

fn lz4_compress_block(src: &[u8]) -> Vec<u8> {
    let mut dst = Vec::with_capacity(src.len() / 2 + 64);
    if src.is_empty() {
        return dst;
    }
    const HASH_BITS: usize = 16;
    const MIN_MATCH: usize = 4;
    const LAST_LITERALS: usize = 5;
    const MF_LIMIT: usize = 12;

    if src.len() < MF_LIMIT {
        let lit_len = src.len();
        let token_lit = lit_len.min(15) as u8;
        dst.push(token_lit << 4);
        if lit_len >= 15 {
            lz4_write_len(&mut dst, lit_len - 15);
        }
        dst.extend_from_slice(src);
        return dst;
    }

    let mut table = vec![u32::MAX; 1 << HASH_BITS];
    let hash4 = |pos: usize| -> usize {
        let v = u32::from_le_bytes([src[pos], src[pos + 1], src[pos + 2], src[pos + 3]]);
        (v.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize
    };

    let mflimit = src.len() - MF_LIMIT;
    let match_limit = src.len() - LAST_LITERALS;
    let mut anchor = 0usize;
    let mut ip = 1usize;

    while ip <= mflimit {
        let h = hash4(ip);
        let prev = table[h];
        table[h] = ip as u32;
        if prev != u32::MAX {
            let ref_pos = prev as usize;
            let dist = ip - ref_pos;
            if dist > 0 && dist <= 65_535 && src[ref_pos..ref_pos + 4] == src[ip..ip + 4] {
                let mut match_end = ip + MIN_MATCH;
                let mut ref_end = ref_pos + MIN_MATCH;
                while match_end < match_limit && src[match_end] == src[ref_end] {
                    match_end += 1;
                    ref_end += 1;
                }
                let lit_len = ip - anchor;
                let match_extra = (match_end - ip) - MIN_MATCH;
                let token = ((lit_len.min(15) as u8) << 4) | (match_extra.min(15) as u8);
                dst.push(token);
                if lit_len >= 15 {
                    lz4_write_len(&mut dst, lit_len - 15);
                }
                dst.extend_from_slice(&src[anchor..ip]);
                dst.extend_from_slice(&(dist as u16).to_le_bytes());
                if match_extra >= 15 {
                    lz4_write_len(&mut dst, match_extra - 15);
                }
                ip = match_end;
                anchor = ip;
                if ip >= 2 {
                    let prev_h = hash4(ip - 2);
                    table[prev_h] = (ip - 2) as u32;
                }
                continue;
            }
        }
        ip += 1;
    }

    let rem_lit = src.len() - anchor;
    dst.push((rem_lit.min(15) as u8) << 4);
    if rem_lit >= 15 {
        lz4_write_len(&mut dst, rem_lit - 15);
    }
    dst.extend_from_slice(&src[anchor..]);
    dst
}

fn inflate_stream(input: &[u8], zlib_header: bool) -> Option<Vec<u8>> {
    let mut state = zlib_rs::Inflate::new(zlib_header, 15);
    let mut out = vec![0u8; (input.len().saturating_mul(4)).max(4096)];
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    loop {
        if out_pos == out.len() {
            out.resize(out.len().saturating_mul(2), 0);
        }
        let status = state
            .decompress(
                &input[in_pos..],
                &mut out[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            )
            .ok()?;
        let next_in = state.total_in() as usize;
        let next_out = state.total_out() as usize;
        match status {
            zlib_rs::Status::StreamEnd => {
                out.truncate(next_out);
                return Some(out);
            }
            zlib_rs::Status::Ok if next_in != in_pos || next_out != out_pos => {
                in_pos = next_in;
                out_pos = next_out;
            }
            zlib_rs::Status::Ok | zlib_rs::Status::BufError => return None,
        }
    }
}

fn decompress_if_needed(flags: u32, raw_body: &[u8], expected_plain_len: usize) -> Result<Vec<u8>> {
    if (flags & 0x80) == 0 {
        return Ok(raw_body.to_vec());
    }
    if expected_plain_len > 0
        && let Ok(lz4_out) = lz4_decompress_block(raw_body, expected_plain_len)
    {
        return Ok(lz4_out);
    }
    if let Some(out) = inflate_stream(raw_body, true).or_else(|| inflate_stream(raw_body, false)) {
        return Ok(out);
    }
    Ok(raw_body.to_vec())
}

/// Trims a 2 MiB PS5 autosave buffer to its header logical container end when valid.
fn trim_asav_logical_end(buf: &mut Vec<u8>, mac_size: usize) {
    let end = read_i32_le(buf, 0x168).unwrap_or(0) as usize;
    if end >= 0x170 + mac_size && end <= buf.len() {
        buf.truncate(end);
    }
}

fn decrypt_with_cipher(cipher: &AsavCipher, input: &Path) -> Result<(Vec<u8>, Vec<u8>, bool, bool)> {
    let mut buf = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    if buf.len() < 0x170 + cipher.mac_size || &buf[..4] != b"ASAV" {
        bail!("{}: not a valid ASAV save file", input.display());
    }
    trim_asav_logical_end(&mut buf, cipher.mac_size);
    let stored_joaat = read_i32_le(&buf, 0x160).unwrap_or(0) as u32;
    let joaat_ok = compute_asav_header_joaat(&buf).is_ok_and(|c| c == stored_joaat);
    let mac_ok = cipher.mac_verify(&mut buf);
    let tpl_hdr = buf[..0x170].to_vec();

    let hdr_size = read_i32_le(&buf, 0x14).unwrap_or(0) as usize;
    let flags = read_i32_le(&buf, 0x10).unwrap_or(0) as u32;
    let u_sz = read_i32_le(&buf, 0x1c).unwrap_or(0) as usize;
    let enc_end = buf.len() - cipher.mac_size;
    if hdr_size < 0x40 || hdr_size >= enc_end {
        bail!("invalid ASAV header size {hdr_size:#x}");
    }
    let body = &mut buf[hdr_size..enc_end];
    if (flags & 0x100) != 0 && !cipher.decrypt_in_place(body) {
        bail!("ASAV body decryption failed");
    }
    let pad_bytes = cipher.unpadded_len(body);
    let unpadded_end = body.len().saturating_sub(pad_bytes);
    let expected_plain = u_sz.saturating_sub(hdr_size);
    let plain = decompress_if_needed(flags, &body[..unpadded_end], expected_plain)?;
    Ok((tpl_hdr, plain, mac_ok, joaat_ok))
}

fn compute_blob1_header_hash(b1: &[u8]) -> u32 {
    let mut h = joaat_signed(&b1[0x10..0x18], 0);
    h = joaat_signed(&b1[0x24..0x124], h);
    h = joaat_signed(&b1[0x18..0x1c], h);
    h = joaat_signed(&b1[0x1c..0x20], h);
    h = joaat_signed(&b1[0x20..0x24], h);
    joaat_signed(&b1[0x08..0x0c], h)
}

/// Builds a fresh 296-byte (`0x128`) Xbox/MiamiVice companion "Save Game Header" (`blob 1`) from a sealed ASAV `blob0`.
fn build_blob1_from_asav(blob0: &[u8]) -> Result<Vec<u8>> {
    if blob0.len() < 0x170 || &blob0[..4] != b"ASAV" {
        bail!("invalid ASAV container for Save Game Header generation");
    }
    let mut b1 = vec![0u8; 0x128];
    b1[0x00..0x04].copy_from_slice(&6u32.to_le_bytes());
    b1[0x04..0x08].copy_from_slice(&(blob0.len() as u32).to_le_bytes());
    b1[0x08..0x0c].copy_from_slice(&joaat_signed(blob0, 0).to_le_bytes());
    b1[0x10..0x18].copy_from_slice(&blob0[0x20..0x28]);
    b1[0x18..0x1c].copy_from_slice(&blob0[0x154..0x158]);
    b1[0x1c..0x24].copy_from_slice(&blob0[0x18..0x20]);
    b1[0x24..0x124].copy_from_slice(&blob0[0x28..0x128]);
    let hdr_hash = compute_blob1_header_hash(&b1);
    b1[0x0c..0x10].copy_from_slice(&hdr_hash.to_le_bytes());
    Ok(b1)
}

fn update_blob1(
    blob1_path: &Path,
    blob0_bytes: &[u8],
    total_len: u32,
    p_sz: u32,
    u_sz: u32,
) -> Result<()> {
    let mut b1 = std::fs::read(blob1_path)
        .with_context(|| format!("reading companion {}", blob1_path.display()))?;
    if b1.len() < 0x128 {
        bail!("{}: companion blob 1 too small ({})", blob1_path.display(), b1.len());
    }
    b1[0x04..0x08].copy_from_slice(&total_len.to_le_bytes());
    b1[0x1c..0x20].copy_from_slice(&p_sz.to_le_bytes());
    b1[0x20..0x24].copy_from_slice(&u_sz.to_le_bytes());
    let b0_hash = joaat_signed(blob0_bytes, 0);
    b1[0x08..0x0c].copy_from_slice(&b0_hash.to_le_bytes());
    let hdr_hash = compute_blob1_header_hash(&b1);
    b1[0x0c..0x10].copy_from_slice(&hdr_hash.to_le_bytes());
    std::fs::write(blob1_path, &b1)
        .with_context(|| format!("writing companion {}", blob1_path.display()))?;
    Ok(())
}

fn encrypt_with_cipher(
    cipher: &AsavCipher,
    tpl: &[u8],
    raw_payload: &[u8],
    output: &Path,
    blob1: Option<&Path>,
) -> Result<(u32, u32, u32)> {
    if tpl.len() < 0x170 || &tpl[..4] != b"ASAV" {
        bail!("invalid ASAV header template");
    }
    let hdr_size = read_i32_le(tpl, 0x14).unwrap_or(0) as usize;
    let flags = read_i32_le(tpl, 0x10).unwrap_or(0) as u32;
    let compressed = if (flags & 0x80) != 0 {
        let comp = lz4_compress_block(raw_payload);
        // Self-check roundtrip before writing anything.
        let check = lz4_decompress_block(&comp, raw_payload.len())
            .context("LZ4 self-verification failed")?;
        if check != raw_payload {
            bail!("LZ4 roundtrip mismatch");
        }
        comp
    } else {
        raw_payload.to_vec()
    };
    let padded_body_len = ((compressed.len() / 16) + 1) * 16;
    let total_len = hdr_size + padded_body_len + cipher.mac_size;
    let p_sz = (hdr_size + compressed.len()) as u32;
    let u_sz = (hdr_size + raw_payload.len()) as u32;

    let mut out = vec![0u8; total_len];
    out[..hdr_size].copy_from_slice(&tpl[..hdr_size]);
    out[0x18..0x1c].copy_from_slice(&p_sz.to_le_bytes());
    out[0x1c..0x20].copy_from_slice(&u_sz.to_le_bytes());
    out[0x168..0x16c].copy_from_slice(&(total_len as u32).to_le_bytes());
    let joaat = compute_asav_header_joaat(&out)?;
    out[0x160..0x164].copy_from_slice(&joaat.to_le_bytes());

    let body = &mut out[hdr_size..hdr_size + padded_body_len];
    body[..compressed.len()].copy_from_slice(&compressed);
    let pad_written = cipher.pad_in_place(body, compressed.len());
    if compressed.len() + pad_written != padded_body_len {
        bail!(
            "unexpected padding byte count {pad_written} (active={}, padded_body_len={padded_body_len})",
            compressed.len()
        );
    }
    if (flags & 0x100) != 0 && !cipher.encrypt_in_place(body) {
        bail!("ASAV body encryption failed");
    }
    if !cipher.mac_sign(&mut out) {
        bail!("ASAV MAC sign failed");
    }
    if !cipher.mac_verify(&mut out) {
        bail!("ASAV output MAC verification failed");
    }
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(output, &out)?;
    if let Some(b1) = blob1 {
        update_blob1(b1, &out, total_len as u32, p_sz, u_sz)?;
    }
    Ok((total_len as u32, p_sz, u_sz))
}

#[derive(Clone, Copy)]
struct JsavEntry {
    hash: u32,
    f1: u32,
    f2: u32,
    offset: u32,
    len: u32,
}

struct JsavDoc {
    raw: Vec<u8>,
    entries: Vec<JsavEntry>,
}

impl JsavDoc {
    fn parse(raw: Vec<u8>) -> Result<Self> {
        if raw.len() < 16 || &raw[..4] != b"JSAV" {
            bail!("decrypted payload is not JSAV");
        }
        let nc = read_i32_le(&raw, 8).unwrap_or(0) as usize;
        let ns = read_i32_le(&raw, 12).unwrap_or(0) as usize;
        let total = nc + ns;
        let table_end = 16 + total * 20;
        if raw.len() < table_end {
            bail!("JSAV chunk table truncated");
        }
        let mut entries = Vec::with_capacity(total);
        for i in 0..total {
            let off = 16 + i * 20;
            entries.push(JsavEntry {
                hash: u32::from_le_bytes(raw[off..off + 4].try_into().unwrap()),
                f1: u32::from_le_bytes(raw[off + 4..off + 8].try_into().unwrap()),
                f2: u32::from_le_bytes(raw[off + 8..off + 12].try_into().unwrap()),
                offset: u32::from_le_bytes(raw[off + 12..off + 16].try_into().unwrap()),
                len: u32::from_le_bytes(raw[off + 16..off + 20].try_into().unwrap()),
            });
        }
        Ok(Self { raw, entries })
    }

    fn find_by_hash(&self, hash: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.hash == hash)
    }

    fn chunk_str(&self, idx: usize) -> Result<String> {
        let e = self.entries.get(idx).context("chunk index out of range")?;
        let s = e.offset as usize;
        let l = e.len as usize;
        let bytes = self.raw.get(s..s + l).context("JSAV chunk out of bounds")?;
        Ok(std::str::from_utf8(bytes)?.to_string())
    }

    fn replace_chunk(&mut self, idx: usize, text: &str) -> Result<()> {
        let t = text.trim();
        if !t.starts_with('{') || !t.ends_with('}') {
            bail!("refusing invalid JSAV JSON object replacement");
        }
        let e = self.entries[idx];
        let old_off = e.offset as usize;
        let old_len = e.len as usize;
        let new_bytes = text.as_bytes();
        let new_len = new_bytes.len();
        let delta = new_len as isize - old_len as isize;
        self.raw.splice(old_off..old_off + old_len, new_bytes.iter().copied());
        self.entries[idx].len = new_len as u32;
        for entry in self.entries.iter_mut().skip(idx + 1) {
            let updated = (entry.offset as isize + delta) as usize;
            entry.offset = updated as u32;
        }
        for (i, entry) in self.entries.iter().enumerate() {
            let off = 16 + i * 20;
            self.raw[off..off + 4].copy_from_slice(&entry.hash.to_le_bytes());
            self.raw[off + 4..off + 8].copy_from_slice(&entry.f1.to_le_bytes());
            self.raw[off + 8..off + 12].copy_from_slice(&entry.f2.to_le_bytes());
            self.raw[off + 12..off + 16].copy_from_slice(&entry.offset.to_le_bytes());
            self.raw[off + 16..off + 20].copy_from_slice(&entry.len.to_le_bytes());
        }
        Ok(())
    }
}

fn find_json_value_range(s: &str, key: &str, from: usize) -> Option<(usize, usize)> {
    let pattern = format!("\"{key}\":");
    let key_at = s.get(from..)?.find(&pattern)? + from;
    let mut i = key_at + pattern.len();
    let bytes = s.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if i >= bytes.len() {
        return None;
    }
    match bytes[i] {
        b'"' => {
            i += 1;
            let mut esc = false;
            while i < bytes.len() {
                let c = bytes[i];
                if esc {
                    esc = false;
                } else if c == b'\\' {
                    esc = true;
                } else if c == b'"' {
                    return Some((start, i + 1));
                }
                i += 1;
            }
            None
        }
        b'{' | b'[' => {
            let mut depth = 0i32;
            let mut in_str = false;
            let mut esc = false;
            while i < bytes.len() {
                let c = bytes[i];
                if in_str {
                    if esc {
                        esc = false;
                    } else if c == b'\\' {
                        esc = true;
                    } else if c == b'"' {
                        in_str = false;
                    }
                } else {
                    match c {
                        b'"' => in_str = true,
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some((start, i + 1));
                            }
                        }
                        _ => {}
                    }
                }
                i += 1;
            }
            None
        }
        _ => {
            while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\r' | b'\n' | b'\t') {
                i += 1;
            }
            (i > start).then_some((start, i))
        }
    }
}

fn splice_json_key_once(s: &mut String, key: &str, from: usize, new_val: &str) -> bool {
    if let Some((start, end)) = find_json_value_range(s, key, from) {
        s.replace_range(start..end, new_val);
        true
    } else {
        false
    }
}

fn splice_json_key_in_section(s: &mut String, anchor: &str, key: &str, new_val: &str) -> bool {
    let Some(pos) = s.find(anchor) else { return false };
    splice_json_key_once(s, key, pos, new_val)
}

fn read_json_i64(s: &str, key: &str, from: usize) -> Option<i64> {
    let (a, b) = find_json_value_range(s, key, from)?;
    s[a..b].trim().parse::<i64>().ok()
}

fn read_json_f64(s: &str, key: &str, from: usize) -> Option<f64> {
    let (a, b) = find_json_value_range(s, key, from)?;
    s[a..b].trim().parse::<f64>().ok()
}

fn read_json_str_at(s: &str, anchor: &str, key: &str) -> Option<String> {
    let pos = s.find(anchor)?;
    let (a, b) = find_json_value_range(s, key, pos)?;
    Some(s[a..b].trim().to_string())
}

fn splice_all_key_values(s: &mut String, key: &str, new_val: &str) -> usize {
    let mut count = 0usize;
    let mut from = 0usize;
    while let Some((start, end)) = find_json_value_range(s, key, from) {
        s.replace_range(start..end, new_val);
        from = start + new_val.len();
        count += 1;
    }
    count
}

#[derive(Default)]
struct StatEdits {
    account0_cents: Option<i64>,
    account1_cents: Option<i64>,
    relationship: Option<i64>,
    criminal_status: Option<i64>,
    criminal_tier: Option<i64>,
    status_flags: Option<i64>,
    lucia_meter: Option<f64>,
    jason_meter: Option<f64>,
    lucia_attrs: Option<String>,
    jason_attrs: Option<String>,
    health: Option<f64>,
    clock_hour: Option<i64>,
    clock_min: Option<i64>,
    clock_day: Option<i64>,
    unlock_outfits: Option<bool>,
    extras: feat::Extras,
}

fn cmd_verify(exe: &Path, input: &Path) -> Result<()> {
    let cipher = AsavCipher::load(exe)?;
    let mut buf = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    if buf.len() < 0x170 + cipher.mac_size || &buf[..4] != b"ASAV" {
        bail!("{}: not a valid ASAV save file", input.display());
    }
    trim_asav_logical_end(&mut buf, cipher.mac_size);
    let stored_joaat = read_i32_le(&buf, 0x160).unwrap_or(0) as u32;
    let computed_joaat = compute_asav_header_joaat(&buf)?;
    let joaat_ok = stored_joaat == computed_joaat;
    let mac_ok = cipher.mac_verify(&mut buf);
    println!("MAC valid: {mac_ok}");
    println!("Header JOAAT valid: {joaat_ok} (stored={stored_joaat:#x}, computed={computed_joaat:#x})");
    if input.file_name().and_then(|n| n.to_str()) == Some("0") {
        let b1_path = input.with_file_name("1");
        if b1_path.is_file() {
            let b1 = std::fs::read(&b1_path)
                .with_context(|| format!("reading companion {}", b1_path.display()))?;
            if b1.len() < 0x128 {
                bail!("companion blob 1 too small ({})", b1.len());
            }
            let b1_len = u32::from_le_bytes(b1[0x04..0x08].try_into().unwrap());
            let b1_b0 = u32::from_le_bytes(b1[0x08..0x0c].try_into().unwrap());
            let b1_hdr = u32::from_le_bytes(b1[0x0c..0x10].try_into().unwrap());
            let calc_b0 = joaat_signed(&buf, 0);
            let calc_hdr = compute_blob1_header_hash(&b1);
            let len_ok = b1_len as usize == buf.len();
            let b0_ok = b1_b0 == calc_b0;
            let hdr_ok = b1_hdr == calc_hdr;
            println!(
                "Blob 1 valid: len={len_ok} ({b1_len} vs {}), blob0_hash={b0_ok} ({b1_b0:#x} vs {calc_b0:#x}), hdr_hash={hdr_ok} ({b1_hdr:#x} vs {calc_hdr:#x})",
                buf.len()
            );
            if !len_ok || !b0_ok || !hdr_ok {
                bail!(
                    "companion blob 1 verification failed (len_ok={len_ok}, b0_ok={b0_ok}, hdr_ok={hdr_ok})"
                );
            }
        }
    }
    if !mac_ok || !joaat_ok {
        bail!("verification failed (mac_ok={mac_ok}, joaat_ok={joaat_ok})");
    }
    Ok(())
}

fn parse_slot_index(slot: &str) -> Result<u32> {
    let suffix = slot
        .strip_prefix("SARC")
        .filter(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()))
        .with_context(|| format!("invalid target save slot '{slot}' (expected SARC0000..SARC0015)"))?;
    let idx: u32 = suffix.parse()?;
    if idx > 15 {
        bail!("slot index {idx} out of range (expected 0..15)");
    }
    Ok(idx)
}

// --- PS5 / Xbox / MiamiVice Container Conversion ---

/// Converts an encrypted ASAV save container across platforms (PS5 v1 <-> Xbox/MiamiVice v2) and slots,
/// preserving ciphertext, recomputing JOAAT + HMAC trailer, and optionally generating companion `blob 1`.
fn cmd_convert(
    exe: &Path,
    input: &Path,
    target_platform: &str,
    slot: &str,
    output: &Path,
    blob1: Option<&Path>,
) -> Result<()> {
    let version = match target_platform.trim().to_ascii_lowercase().as_str() {
        "mivc" | "miamivice" | "xbox" | "pc" | "victory" | "whiplash" => 2u32,
        "ps5" => 1u32,
        other => bail!("unsupported target platform '{other}' (expected mivc, xbox, or ps5)"),
    };
    let slot_upper = slot.trim().to_ascii_uppercase();
    let slot_idx = parse_slot_index(&slot_upper)?;

    let cipher = AsavCipher::load(exe)?;
    let mut buf = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
    if buf.len() < 0x170 + cipher.mac_size || &buf[..4] != b"ASAV" {
        bail!("{}: not a valid ASAV container", input.display());
    }
    trim_asav_logical_end(&mut buf, cipher.mac_size);
    let src_version = read_i32_le(&buf, 0x04).unwrap_or(0) as u32;
    let src_mac_ok = cipher.mac_verify(&mut buf);
    let src_joaat_ok = compute_asav_header_joaat(&buf).is_ok_and(|c| c == read_i32_le(&buf, 0x160).unwrap_or(0) as u32);
    if !src_mac_ok || !src_joaat_ok {
        eprintln!("warning: source container checksum status (version={src_version}, mac={src_mac_ok}, joaat={src_joaat_ok}); re-sealing");
    }

    let logical_len = buf.len();
    buf[0x04..0x08].copy_from_slice(&version.to_le_bytes());
    buf[0x128..0x150].fill(0);
    let slot_bytes = slot_upper.as_bytes();
    buf[0x128..0x128 + slot_bytes.len()].copy_from_slice(slot_bytes);
    let autosave_flag: u32 = if slot_idx == 15 { 0x1_0000 } else { 0 };
    buf[0x150..0x154].copy_from_slice(&autosave_flag.to_le_bytes());
    buf[0x15c..0x160].copy_from_slice(&slot_idx.to_le_bytes());
    buf[0x168..0x16c].copy_from_slice(&(logical_len as u32).to_le_bytes());
    let joaat = compute_asav_header_joaat(&buf)?;
    buf[0x160..0x164].copy_from_slice(&joaat.to_le_bytes());

    if !cipher.mac_sign(&mut buf) {
        bail!("ASAV MAC signing failed for converted version {version}");
    }
    if !cipher.mac_verify(&mut buf) {
        bail!("ASAV MAC verification failed after re-signing (version {version})");
    }

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // PS5 Autosave (SARC0015 / memory.dat) is zero-padded to a fixed 2 MiB image.
    const PS5_AUTOSAVE_SIZE: usize = 2 * 1024 * 1024;
    if version == 1 && slot_idx == 15 && buf.len() < PS5_AUTOSAVE_SIZE {
        let mut padded = buf.clone();
        padded.resize(PS5_AUTOSAVE_SIZE, 0);
        std::fs::write(output, &padded)?;
    } else {
        std::fs::write(output, &buf)?;
    }

    if let Some(b1_path) = blob1 {
        let b1 = build_blob1_from_asav(&buf)?;
        if let Some(parent) = b1_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(b1_path, &b1)?;
    }
    println!(
        "converted_ok=true src_version={src_version} dst_version={version} slot={slot_upper} bytes={logical_len}"
    );
    Ok(())
}

fn cmd_decrypt(exe: &Path, input: &Path, output: &Path) -> Result<()> {
    let cipher = AsavCipher::load(exe)?;
    let (_tpl, plain, mac_ok, joaat_ok) = decrypt_with_cipher(&cipher, input)?;
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(output, &plain)?;
    let prefix: String = plain.iter().take(24).map(|b| format!("{b:02x} ")).collect();
    println!(
        "mac_ok={mac_ok} joaat_ok={joaat_ok} out_len={} head=[{}]",
        plain.len(),
        prefix.trim_end()
    );
    Ok(())
}

fn cmd_encrypt(
    exe: &Path,
    template: &Path,
    payload: &Path,
    output: &Path,
    blob1: Option<&Path>,
) -> Result<()> {
    let cipher = AsavCipher::load(exe)?;
    let tpl = std::fs::read(template).with_context(|| format!("reading {}", template.display()))?;
    let raw_payload =
        std::fs::read(payload).with_context(|| format!("reading {}", payload.display()))?;
    let (total_len, p_sz, u_sz) =
        encrypt_with_cipher(&cipher, &tpl, &raw_payload, output, blob1)?;
    println!(
        "encrypted {total_len} bytes (p_sz={p_sz}, u_sz={u_sz}) -> {}",
        output.display()
    );
    Ok(())
}

fn cmd_inspect_stats(exe: &Path, input: &Path) -> Result<()> {
    let cipher = AsavCipher::load(exe)?;
    let (_tpl, plain, mac_ok, joaat_ok) = decrypt_with_cipher(&cipher, input)?;
    let doc = JsavDoc::parse(plain)?;
    println!("mac_valid={mac_ok}");
    println!("header_joaat_valid={joaat_ok}");

    if let Some(idx) = doc.find_by_hash(0x3a4cbf5d) {
        let s = doc.chunk_str(idx)?;
        if let Some(p0) = s.find("\"$key\":272440181")
            && let Some(v) = read_json_i64(&s, "$0x52f97399", p0)
        {
            println!("account0_cents={v}");
        }
        if let Some(p1) = s.find("\"$key\":2974269264")
            && let Some(v) = read_json_i64(&s, "$0x52f97399", p1)
        {
            println!("account1_cents={v}");
        }
    }

    if let Some(idx) = doc.find_by_hash(0x22a87829) {
        let s = doc.chunk_str(idx)?;
        if let Some(v) = read_json_i64(&s, "$0xab1347a3", 0) {
            println!("relationship={v}");
        }
        if let Some(v) = read_json_i64(&s, "$0x41319109", 0) {
            println!("criminal_status={v}");
        }
        if let Some(v) = read_json_i64(&s, "$0xe32a3fbf", 0) {
            println!("criminal_tier={v}");
        }
        if let Some(v) = read_json_i64(&s, "$0x650b110b", 0) {
            println!("status_flags={v}");
        }
        if let Some(p) = s.find("0x2fe5af54") {
            if let Some(v) = read_json_f64(&s, "$0x177caa16", p) {
                println!("lucia_meter={v:.6}");
            }
            if let Some(rel) = s[p..].find("\"$0x749dbb9e\"")
                && let Some(arr) = read_json_str_at(&s[p + rel..], "$0x749dbb9e", "$data")
            {
                println!("lucia_attrs={}", arr.trim_matches(&['[', ']'][..]));
            }
        }
        if let Some(p) = s.find("0x257e5bac") {
            if let Some(v) = read_json_f64(&s, "$0x177caa16", p) {
                println!("jason_meter={v:.6}");
            }
            if let Some(rel) = s[p..].find("\"$0x749dbb9e\"")
                && let Some(arr) = read_json_str_at(&s[p + rel..], "$0x749dbb9e", "$data")
            {
                println!("jason_attrs={}", arr.trim_matches(&['[', ']'][..]));
            }
        }
    }

    if let Some(idx) = doc.find_by_hash(0xe528fe31) {
        let s = doc.chunk_str(idx)?;
        // fHealth is the health the game uses; fMaxHealth stays 100.
        if let Some(v) = read_json_f64(&s, "$0x0834e1d0", 0) {
            println!("health={v:.6}");
        }
        if let Some(v) = read_json_f64(&s, "$0x4802abf7", 0) {
            println!("secondary_stat={v:.6}");
        }
        if let Some(p) = s.find("\"$0x0c928991\"") {
            if let Some(x) = read_json_f64(&s, "$x", p)
                && let Some(y) = read_json_f64(&s, "$y", p)
                && let Some(z) = read_json_f64(&s, "$z", p)
            {
                println!("pos_x={x:.6}");
                println!("pos_y={y:.6}");
                println!("pos_z={z:.6}");
            }
        }
    }

    if let Some(idx) = doc.find_by_hash(0x765fb4e3) {
        let s = doc.chunk_str(idx)?;
        if let Some(v) = read_json_i64(&s, "$0xc8893d05", 0) {
            println!("clock_hour={v}");
        }
        if let Some(v) = read_json_i64(&s, "$0xfb8c5018", 0) {
            println!("clock_min={v}");
        }
        if let Some(v) = read_json_i64(&s, "$0xae65d6cb", 0) {
            println!("clock_sec={v}");
        }
        if let Some(v) = read_json_i64(&s, "$0xdbcb068b", 0) {
            println!("clock_day={v}");
        }
    }

    if let Some(idx) = doc.find_by_hash(0x8f773abc) {
        let s = doc.chunk_str(idx)?;
        let mut total = 0usize;
        let mut unlocked = 0usize;
        let mut from = 0usize;
        while let Some((a, b)) = find_json_value_range(&s, "$0x232757ed", from) {
            total += 1;
            if s[a..b].trim() == "true" {
                unlocked += 1;
            }
            from = b;
        }
        println!("outfits_total={total}");
        println!("outfits_unlocked={unlocked}");
    }
    for line in feat::inspect(&doc) {
        println!("{line}");
    }
    Ok(())
}

fn normalize_int_array(spec: &str) -> Result<String> {
    let mut vals = Vec::new();
    for tok in spec.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let v: i64 = t.parse().with_context(|| format!("invalid int attribute '{t}'"))?;
        vals.push(v.to_string());
    }
    if vals.is_empty() {
        bail!("empty integer array provided");
    }
    Ok(format!("[{}]", vals.join(",")))
}

fn cmd_apply_stats(
    exe: &Path,
    input: &Path,
    output: Option<&Path>,
    blob1: Option<&Path>,
    edits: StatEdits,
) -> Result<()> {
    let cipher = AsavCipher::load(exe)?;
    let (tpl, plain, mac_ok, joaat_ok) = decrypt_with_cipher(&cipher, input)?;
    if !mac_ok || !joaat_ok {
        eprintln!("warning: source ASAV checksum mismatch (mac_ok={mac_ok}, joaat_ok={joaat_ok}); proceeding");
    }
    let mut doc = JsavDoc::parse(plain)?;

    if edits.account0_cents.is_some() || edits.account1_cents.is_some() {
        let idx = doc.find_by_hash(0x3a4cbf5d).context("bank chunk 0x3a4cbf5d not found")?;
        let mut s = doc.chunk_str(idx)?;
        if let Some(c0) = edits.account0_cents {
            let v = c0.max(0).to_string();
            // Update primary balance in $0x205b6247 and mirrored balance in $0xc97144d3.
            let mut updated = 0usize;
            let mut search_from = 0usize;
            while let Some(pos) = s.get(search_from..).and_then(|sub| sub.find("\"$key\":272440181")) {
                let abs = search_from + pos;
                if splice_json_key_once(&mut s, "$0x52f97399", abs, &v) {
                    updated += 1;
                }
                search_from = abs + 16;
            }
            if updated == 0 {
                bail!("account0 ($key:272440181) not found");
            }
        }
        if let Some(c1) = edits.account1_cents {
            let v = c1.max(0).to_string();
            let mut updated = 0usize;
            let mut search_from = 0usize;
            while let Some(pos) = s.get(search_from..).and_then(|sub| sub.find("\"$key\":2974269264")) {
                let abs = search_from + pos;
                if splice_json_key_once(&mut s, "$0x52f97399", abs, &v) {
                    updated += 1;
                }
                search_from = abs + 16;
            }
            if updated == 0 {
                bail!("account1 ($key:2974269264) not found");
            }
        }
        doc.replace_chunk(idx, &s)?;
    }

    if edits.relationship.is_some()
        || edits.criminal_status.is_some()
        || edits.criminal_tier.is_some()
        || edits.status_flags.is_some()
        || edits.lucia_meter.is_some()
        || edits.jason_meter.is_some()
        || edits.lucia_attrs.is_some()
        || edits.jason_attrs.is_some()
    {
        let idx = doc.find_by_hash(0x22a87829).context("character chunk 0x22a87829 not found")?;
        let mut s = doc.chunk_str(idx)?;
        if let Some(v) = edits.relationship {
            splice_json_key_once(&mut s, "$0xab1347a3", 0, &v.to_string());
        }
        if let Some(v) = edits.criminal_status {
            splice_json_key_once(&mut s, "$0x41319109", 0, &v.to_string());
        }
        if let Some(v) = edits.criminal_tier {
            splice_json_key_once(&mut s, "$0xe32a3fbf", 0, &v.to_string());
        }
        if let Some(v) = edits.status_flags {
            splice_json_key_once(&mut s, "$0x650b110b", 0, &v.to_string());
        }
        if let Some(m) = edits.lucia_meter {
            splice_json_key_in_section(&mut s, "0x2fe5af54", "$0x177caa16", &format!("{m:.6}"));
        }
        if let Some(m) = edits.jason_meter {
            splice_json_key_in_section(&mut s, "0x257e5bac", "$0x177caa16", &format!("{m:.6}"));
        }
        if let Some(ref arr) = edits.lucia_attrs {
            let formatted = normalize_int_array(arr)?;
            if let Some(p) = s.find("0x2fe5af54")
                && let Some(p_arr) = s.get(p..).and_then(|sub| sub.find("\"$0x749dbb9e\""))
            {
                splice_json_key_once(&mut s, "$data", p + p_arr, &formatted);
            }
        }
        if let Some(ref arr) = edits.jason_attrs {
            let formatted = normalize_int_array(arr)?;
            if let Some(p) = s.find("0x257e5bac")
                && let Some(p_arr) = s.get(p..).and_then(|sub| sub.find("\"$0x749dbb9e\""))
            {
                splice_json_key_once(&mut s, "$data", p + p_arr, &formatted);
            }
        }
        doc.replace_chunk(idx, &s)?;
    }

    if let Some(h) = edits.health
        && let Some(l) = feat::set_health(&mut doc, h)?
    {
        println!("edit: {l}");
    }

    if edits.clock_hour.is_some() || edits.clock_min.is_some() {
        // The clock, its Persistence copy and LastTimeOfDay, kept equal.
        let h = edits.clock_hour.map(|h| h.clamp(0, 23));
        let m = edits.clock_min.map(|m| m.clamp(0, 59));
        if let Some(l) = feat::set_time(&mut doc, h, m)? {
            println!("edit: {l}");
        }
    }
    if edits.clock_day.is_some() {
        let idx = doc.find_by_hash(0x765fb4e3).context("clock chunk 0x765fb4e3 not found")?;
        let mut s = doc.chunk_str(idx)?;
        if let Some(d) = edits.clock_day {
            splice_json_key_once(&mut s, "$0xdbcb068b", 0, &d.to_string());
        }
        doc.replace_chunk(idx, &s)?;
    }

    if let Some(unlock) = edits.unlock_outfits {
        let idx = doc.find_by_hash(0x8f773abc).context("unlocks chunk 0x8f773abc not found")?;
        let mut s = doc.chunk_str(idx)?;
        let val = if unlock { "true" } else { "false" };
        splice_all_key_values(&mut s, "$0x232757ed", val);
        doc.replace_chunk(idx, &s)?;
    }
    for l in feat::apply_extras(&mut doc, &edits.extras)? {
        println!("edit: {l}");
    }

    let out_path = output.unwrap_or(input);
    let sibling_b1 = out_path.with_file_name("1");
    let effective_blob1 = match blob1 {
        Some(b) => Some(b.to_path_buf()),
        None if sibling_b1.is_file() => Some(sibling_b1),
        None => None,
    };
    let (total_len, p_sz, u_sz) =
        encrypt_with_cipher(&cipher, &tpl, &doc.raw, out_path, effective_blob1.as_deref())?;
    println!(
        "applied stats ok: total={total_len} p_sz={p_sz} u_sz={u_sz} -> {}",
        out_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lz4_block_roundtrip_matches() {
        let sample = br#"{"CodeSaveBlocks":[{"$0x52f97399":146400},{"$0x52f97399":146400},{"$0xab1347a3":36}]}"#.repeat(20);
        let comp = lz4_compress_block(&sample);
        assert!(comp.len() < sample.len());
        let back = lz4_decompress_block(&comp, sample.len()).unwrap();
        assert_eq!(back, sample);
    }

    #[test]
    fn joaat_signed_matches_sarc_seed() {
        let mut z = [0u8; 0x170];
        z[0..4].copy_from_slice(b"ASAV");
        let h1 = joaat_signed(&z, 0x4bf6_72ed);
        z[4] = 0x80; // negative i8 (-128)
        let h2 = joaat_signed(&z, 0x4bf6_72ed);
        assert_ne!(h1, h2);
    }

    #[test]
    fn blob1_hashes_roundtrip() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("miamivice_b1_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let b1_path = dir.join("1");
        let mut init = vec![0u8; 0x128];
        init[0..4].copy_from_slice(&6u32.to_le_bytes());
        init[0x10..0x18].copy_from_slice(&[0x81, 0x14, 0x06, 0x00, 0x01, 0x02, 0x03, 0xff]);
        init[0x24..0x2c].copy_from_slice(b"SaveData");
        std::fs::write(&b1_path, &init).unwrap();

        let blob0 = vec![0x41, 0x53, 0x41, 0x56, 0x80, 0xff, 0x12, 0x34];
        update_blob1(&b1_path, &blob0, 8, 6, 8).unwrap();

        let updated = std::fs::read(&b1_path).unwrap();
        let stored_b0 = u32::from_le_bytes(updated[0x08..0x0c].try_into().unwrap());
        let stored_hdr = u32::from_le_bytes(updated[0x0c..0x10].try_into().unwrap());
        assert_eq!(stored_b0, joaat_signed(&blob0, 0));
        assert_eq!(stored_hdr, compute_blob1_header_hash(&updated));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_blob1_from_asav_matches_sgh_chain() {
        let mut asav = vec![0u8; 0x200];
        asav[0..4].copy_from_slice(b"ASAV");
        asav[0x04..0x08].copy_from_slice(&2u32.to_le_bytes());
        asav[0x18..0x1c].copy_from_slice(&0x190u32.to_le_bytes());
        asav[0x1c..0x20].copy_from_slice(&0x300u32.to_le_bytes());
        asav[0x20..0x28].copy_from_slice(&1_730_000_000u64.to_le_bytes());
        asav[0x28..0x30].copy_from_slice(b"T\0e\0s\0t\0");
        asav[0x154..0x158].copy_from_slice(&0x1234_5678u32.to_le_bytes());

        let b1 = build_blob1_from_asav(&asav).unwrap();
        assert_eq!(b1.len(), 0x128);
        assert_eq!(u32::from_le_bytes(b1[0..4].try_into().unwrap()), 6);
        assert_eq!(u32::from_le_bytes(b1[4..8].try_into().unwrap()), 0x200);
        assert_eq!(u32::from_le_bytes(b1[8..12].try_into().unwrap()), joaat_signed(&asav, 0));
        assert_eq!(u32::from_le_bytes(b1[12..16].try_into().unwrap()), compute_blob1_header_hash(&b1));
        assert_eq!(&b1[0x24..0x2c], b"T\0e\0s\0t\0");
    }
}
