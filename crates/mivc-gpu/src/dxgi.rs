// --- Title DXGI shim & host swapchain frame-latency helpers ---
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::object::{
    self, ADAPTER, DXGI_DEVICE, E_INVALIDARG, FACTORY, HRESULT, Iid, MORE_DATA, NOT_FOUND, OUTPUT,
    Object, S_OK, Table, This, guid,
};

/// The DXGI device interfaces, base first (as on PC).
pub(crate) const DEVICE_IIDS: [Iid; 3] = [
    guid(
        0x54ec77fa,
        0x1377,
        0x44e6,
        [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
    ),
    guid(
        0x77db970f,
        0x6276,
        0x48ba,
        [0xba, 0x28, 0x07, 0x01, 0x43, 0xb4, 0x39, 0x2c],
    ),
    guid(
        0x05008617,
        0xfbfd,
        0x4051,
        [0xa7, 0x90, 0x14, 0x48, 0x84, 0xb4, 0xf6, 0xa9],
    ),
];
const ADAPTER_IIDS: [Iid; 3] = [
    guid(
        0x2411e7e1,
        0x12ac,
        0x4ccf,
        [0xbd, 0x14, 0x97, 0x98, 0xe8, 0x53, 0x4d, 0xc0],
    ),
    guid(
        0x29038f61,
        0x3839,
        0x4626,
        [0x91, 0xfd, 0x08, 0x68, 0x79, 0x01, 0x1a, 0x05],
    ),
    guid(
        0x0aa1ae0a,
        0xfa0e,
        0x4b84,
        [0x86, 0x44, 0xe0, 0x5f, 0xf8, 0xe5, 0xac, 0xb5],
    ),
];
const FACTORY_IIDS: [Iid; 3] = [
    guid(
        0x7b7166ec,
        0x21c7,
        0x44ae,
        [0xb2, 0x1a, 0xc9, 0xae, 0x32, 0x1a, 0xe3, 0x69],
    ),
    guid(
        0x770aae78,
        0xf26f,
        0x4dba,
        [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    ),
    guid(
        0x50c83a1c,
        0xe072,
        0x4c48,
        [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
    ),
];
const OUTPUT_IIDS: [Iid; 1] = [guid(
    0xae02eedb,
    0xc735,
    0x4690,
    [0x8d, 0x52, 0x5a, 0x8d, 0xc2, 0x02, 0x13, 0xaa],
)];

static DEVICE: Object = Object::new(&DEVICE_FUNCTIONS);
static ADAPTER_OBJECT: Object = Object::new(&ADAPTER_FUNCTIONS);
static FACTORY_OBJECT: Object = Object::new(&FACTORY_FUNCTIONS);
static OUTPUT_OBJECT: Object = Object::new(&OUTPUT_FUNCTIONS);

pub(crate) fn device() -> This {
    &DEVICE
}

/// `found` if `iid` is one of `known`.
fn query(kind: usize, iid: *const Iid, known: &[Iid], found: This, out: *mut This) -> HRESULT {
    object::answer(kind, iid, object::is(iid, known).then_some(found), out)
}

/// The DXGI device also answers for the D3D12 device.
extern "system" fn device_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    if crate::device::is_device(iid) {
        return object::answer(DXGI_DEVICE, iid, Some(crate::device::device()), out);
    }
    query(DXGI_DEVICE, iid, &DEVICE_IIDS, this, out)
}
extern "system" fn device_parent(_: This, iid: *const Iid, out: *mut This) -> HRESULT {
    query(DXGI_DEVICE, iid, &ADAPTER_IIDS, &ADAPTER_OBJECT, out)
}
extern "system" fn device_adapter(_: This, out: *mut This) -> HRESULT {
    object::answer(DXGI_DEVICE, &ADAPTER_IIDS[0], Some(&ADAPTER_OBJECT), out)
}

extern "system" fn adapter_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    query(ADAPTER, iid, &ADAPTER_IIDS, this, out)
}
extern "system" fn adapter_parent(_: This, iid: *const Iid, out: *mut This) -> HRESULT {
    query(ADAPTER, iid, &FACTORY_IIDS, &FACTORY_OBJECT, out)
}
extern "system" fn adapter_outputs(_: This, index: u32, out: *mut This) -> HRESULT {
    if index != 0 {
        return NOT_FOUND;
    }
    object::answer(ADAPTER, &OUTPUT_IIDS[0], Some(&OUTPUT_OBJECT), out)
}

#[repr(C)]
struct AdapterDescription {
    name: [u16; 128],
    vendor: u32,
    device: u32,
    subsystem: u32,
    revision: u32,
    dedicated_video_memory: usize,
    dedicated_system_memory: usize,
    shared_system_memory: usize,
    luid: [u32; 2],
}
const _: () = assert!(size_of::<AdapterDescription>() == 0x130);

const AMD: u32 = 0x1002;

extern "system" fn adapter_description(_: This, out: *mut AdapterDescription) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let mut name = [0; 128];
    for (slot, unit) in name.iter_mut().zip("mivc console GPU".encode_utf16()) {
        *slot = unit;
    }
    // shortcut: memory sizes are the title's split (GPU-optimal, standard),
    // not measured; revisit once memory is emulated.
    let (gpu_optimal, standard) = crate::console::current().title_memory();
    let description = AdapterDescription {
        name,
        vendor: AMD,
        device: 0,
        subsystem: 0,
        revision: 0,
        dedicated_video_memory: gpu_optimal,
        dedicated_system_memory: 0,
        shared_system_memory: standard,
        luid: [1, 0],
    };
    // SAFETY: checked non-null; the title passes room for the description.
    unsafe { out.write(description) };
    S_OK
}

extern "system" fn factory_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    query(FACTORY, iid, &FACTORY_IIDS, this, out)
}
extern "system" fn factory_adapters(_: This, index: u32, out: *mut This) -> HRESULT {
    if index != 0 {
        return NOT_FOUND;
    }
    object::answer(FACTORY, &ADAPTER_IIDS[0], Some(&ADAPTER_OBJECT), out)
}

extern "system" fn output_query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    query(OUTPUT, iid, &OUTPUT_IIDS, this, out)
}
extern "system" fn output_parent(_: This, iid: *const Iid, out: *mut This) -> HRESULT {
    query(OUTPUT, iid, &ADAPTER_IIDS, &ADAPTER_OBJECT, out)
}

/// IUnknown 3, object 4, device 5 + 2 + 3.
static DEVICE_FUNCTIONS: Table<32> = {
    let mut f = object::missing_table::<DXGI_DEVICE, 32>();
    f[0] = device_query as *const ();
    f[6] = device_parent as *const (); // 0x30
    f[7] = device_adapter as *const (); // 0x38
    Table(f)
};

/// IUnknown 3, object 4, adapter 3 + 1 + 1.
static ADAPTER_FUNCTIONS: Table<24> = {
    let mut f = object::missing_table::<ADAPTER, 24>();
    f[0] = adapter_query as *const ();
    f[6] = adapter_parent as *const (); // 0x30
    f[7] = adapter_outputs as *const (); // 0x38
    f[8] = adapter_description as *const (); // 0x40
    Table(f)
};

/// IUnknown 3, object 4, factory 5 + 2 + 11.
static FACTORY_FUNCTIONS: Table<32> = {
    let mut f = object::missing_table::<FACTORY, 32>();
    f[0] = factory_query as *const ();
    f[7] = factory_adapters as *const (); // 0x38
    f[12] = factory_adapters as *const (); // 0x60, the same for version 1
    Table(f)
};

/// A display mode as the console lists it: size, refresh rate (numerator,
/// denominator), format, scanline order, scaling, flags.
#[repr(C)]
struct Mode {
    width: u32,
    height: u32,
    refresh: [u32; 2],
    format: u32,
    scanlines: u32,
    scaling: u32,
    flags: u32,
}
const _: () = assert!(size_of::<Mode>() == 32);

/// Report the native mode selected at startup. Other profiles keep the
/// console's default 4K display. The title enumerates one mode at 60 Hz.
extern "system" fn modes(
    _: This,
    _format: u32,
    _flags: u32,
    count: *mut u32,
    out: *mut Mode,
) -> HRESULT {
    // SAFETY: the title passes its count (null is tolerated).
    let Some(count) = (unsafe { count.as_mut() }) else {
        return E_INVALIDARG;
    };
    if out.is_null() {
        *count = 1;
        return S_OK;
    }
    if *count < 1 {
        return MORE_DATA;
    }
    *count = 1;
    let (width, height) = mivc_core::NATIVE_OUTPUT.get().copied().unwrap_or((3840, 2160));
    let mode = Mode {
        width,
        height,
        refresh: [60, 1],
        format: 0,
        scanlines: 1, // progressive
        scaling: 0,
        flags: 0,
    };
    // SAFETY: checked non-null; room for `count` >= 1 modes.
    unsafe { out.write(mode) };
    S_OK
}

/// IUnknown 3, object 4, output 15 (12 as on PC, then 3 console ones).
static OUTPUT_FUNCTIONS: Table<32> = {
    let mut f = object::missing_table::<OUTPUT, 32>();
    f[0] = output_query as *const ();
    f[6] = output_parent as *const (); // 0x30
    f[21] = modes as *const (); // 0xa8
    Table(f)
};

// --- Host Swapchain Latency Helpers ---

fn waitable_enabled(
    external_proxy_fg: bool,
    mfg_proxy: bool,
    tearing: bool,
    env_raw: Option<&str>,
) -> bool {
    if external_proxy_fg || mfg_proxy || !tearing {
        return false;
    }
    !matches!(env_raw.map(str::trim), Some("0" | "false" | "off"))
}

/// Returns true iff waitable swapchain latency is safe (disabled on non-tearing VSync, MFG, or external FG proxies).
#[allow(dead_code)]
pub(crate) fn should_use_waitable_swapchain(
    external_proxy_fg: bool,
    mfg_proxy: bool,
    tearing: bool,
) -> bool {
    let env = mivc_core::env("MIVC_WAITABLE_SWAPCHAIN").ok();
    waitable_enabled(external_proxy_fg, mfg_proxy, tearing, env.as_deref())
}

/// Returns `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` only when waitable pacing is safe.
pub(crate) fn swapchain_waitable_flag(
    external_proxy_fg: bool,
) -> windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_PRESENT_ALLOW_TEARING, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    };
    let mfg_proxy = crate::mfg::external_loaded() || crate::mfg::sm86_loaded();
    let tearing = crate::host::present_flags().0 == DXGI_PRESENT_ALLOW_TEARING.0;
    if should_use_waitable_swapchain(external_proxy_fg, mfg_proxy, tearing) {
        DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT
    } else {
        DXGI_SWAP_CHAIN_FLAG(0)
    }
}

/// Target DXGI frame latency (`1` without FG; `2..=3` with FG so it never exceeds 3-buffer swapchains).
pub(crate) fn target_frame_latency(fg_active: bool, generated_each: u32) -> u32 {
    if !fg_active {
        1
    } else {
        generated_each.saturating_add(1).clamp(2, 3)
    }
}

/// Waitable swapchain latency handle; closed on drop.
pub(crate) struct SwapChainLatency {
    waitable: Option<usize>,
}

impl SwapChainLatency {
    /// Configures `SetMaximumFrameLatency` and retrieves the waitable latency handle if available.
    pub(crate) fn configure(
        swap_chain: &windows::Win32::Graphics::Dxgi::IDXGISwapChain3,
        max_latency: u32,
    ) -> Self {
        let clamped = max_latency.clamp(1, 16);
        // SAFETY: valid swap chain interface; call succeeds only when created with WAITABLE_OBJECT.
        let _ = unsafe { swap_chain.SetMaximumFrameLatency(clamped) };
        let handle = unsafe { swap_chain.GetFrameLatencyWaitableObject() };
        let waitable = (!handle.is_invalid() && !handle.0.is_null()).then_some(handle.0 as usize);
        Self { waitable }
    }

    /// Updates `SetMaximumFrameLatency` dynamically when FG toggles.
    pub(crate) fn set_max_latency(
        &self,
        swap_chain: &windows::Win32::Graphics::Dxgi::IDXGISwapChain3,
        max_latency: u32,
    ) -> bool {
        // SAFETY: valid swap chain interface.
        unsafe { swap_chain.SetMaximumFrameLatency(max_latency.clamp(1, 16)) }.is_ok()
    }

    /// Waits up to `timeout_ms` for a swapchain frame slot (no-op returning `true` when unavailable).
    pub(crate) fn wait(&self, timeout_ms: u32) -> bool {
        let Some(raw) = self.waitable else { return true };
        use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::WaitForSingleObjectEx;
        // SAFETY: owned waitable handle retrieved from `GetFrameLatencyWaitableObject`.
        let res = unsafe { WaitForSingleObjectEx(HANDLE(raw as *mut core::ffi::c_void), timeout_ms, false) };
        res == WAIT_OBJECT_0
    }
}

impl Drop for SwapChainLatency {
    fn drop(&mut self) {
        if let Some(raw) = self.waitable.take() {
            // SAFETY: owned waitable handle from `GetFrameLatencyWaitableObject`.
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(
                    windows::Win32::Foundation::HANDLE(raw as *mut core::ffi::c_void),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{target_frame_latency, waitable_enabled};

    #[test]
    fn waitable_flag_skips_external_proxy_fg_and_respects_opt_out() {
        assert!(waitable_enabled(false, false, true, None));
        assert!(!waitable_enabled(true, false, true, None));
        assert!(!waitable_enabled(false, true, true, None));
        assert!(!waitable_enabled(false, false, false, None));
        assert!(!waitable_enabled(false, false, true, Some("0")));
        assert!(!waitable_enabled(false, false, true, Some("off")));
        assert!(waitable_enabled(false, false, true, Some("1")));
    }

    #[test]
    fn frame_latency_bounds_match_fg_mode() {
        assert_eq!(target_frame_latency(false, 0), 1);
        assert_eq!(target_frame_latency(true, 1), 2);
        assert_eq!(target_frame_latency(true, 3), 3);
        assert_eq!(target_frame_latency(true, 7), 3);
    }
}
