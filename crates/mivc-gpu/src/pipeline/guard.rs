//! A guard around the host driver's pipeline compiles (`Create*PipelineState`).
//!
//! A fault in the driver's shader compiler (access violation, in-page error, illegal
//! instruction, divide by zero, a C++ exception escaping the driver) while a pipeline is made
//! is caught: the pipeline is logged with the faulting module and offset, its blob name and
//! shaders, and refused, instead of ending the process. Seen on an RX 9070 XT
//! (`amdxc64.dll+0x861b9f`); play went on and thousands of pipelines were made after it.
//!
//! `MIVC_COMPILER_GUARD` (or `LARP_COMPILER_GUARD`): `1`/`on` turns it on, `0`/`off` off;
//! unset, on for AMD cards. `MIVC_LOG_PIPELINE_COMPILE`: `1`/`stderr`, or a file path, writes
//! each pipeline's name and shaders before its compile, so a crash the guard cannot catch
//! still leaves its last line.

use std::sync::{Mutex, OnceLock};

#[repr(C)]
#[derive(Default)]
struct SehFault {
    code: u32,
    access_kind: u32,
    address: u64,
    access_address: u64,
}

unsafe extern "C" {
    fn mivc_seh_call(
        f: unsafe extern "C" fn(*mut std::ffi::c_void),
        ctx: *mut std::ffi::c_void,
        fault: *mut SehFault,
    ) -> i32;
}

/// Whether the guard is on, for `asked` (`MIVC_COMPILER_GUARD`) on a host that is AMD's or not.
fn guard_switch(asked: Option<&str>, amd: bool) -> bool {
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true") => true,
        Some("0" | "off" | "false") => false,
        _ => amd,
    }
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = mivc_core::env("MIVC_COMPILER_GUARD").ok();
        let on = guard_switch(asked.as_deref(), crate::host::host().is_some_and(|h| h.is_amd()));
        tracing::info!(on, "pipelines: guard around the host's pipeline compiles (MIVC_COMPILER_GUARD)");
        on
    })
}

enum CompileLog {
    Off,
    Stderr,
    File(Mutex<std::fs::File>),
}

fn compile_log() -> &'static CompileLog {
    static LOG: OnceLock<CompileLog> = OnceLock::new();
    LOG.get_or_init(|| {
        let Ok(raw) = mivc_core::env("MIVC_LOG_PIPELINE_COMPILE") else { return CompileLog::Off };
        let v = raw.trim();
        match v.to_ascii_lowercase().as_str() {
            "" | "0" | "off" | "false" => CompileLog::Off,
            "1" | "true" | "stderr" => CompileLog::Stderr,
            _ => match std::fs::OpenOptions::new().create(true).append(true).open(v) {
                Ok(f) => CompileLog::File(Mutex::new(f)),
                Err(e) => {
                    tracing::warn!(path = v, error = %e, "pipelines: MIVC_LOG_PIPELINE_COMPILE cannot be opened, written to stderr");
                    CompileLog::Stderr
                }
            },
        }
    })
}

fn compile_line(line: &str) {
    use std::io::Write;
    match compile_log() {
        CompileLog::Off => {}
        CompileLog::Stderr => {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{line}");
            let _ = err.flush();
        }
        CompileLog::File(file) => {
            let mut f = file.lock().unwrap_or_else(|e| e.into_inner());
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    }
}

/// `module+offset` for a code address, or the address alone.
fn locate(address: usize) -> String {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    let mut module: HMODULE = std::ptr::null_mut();
    // SAFETY: asks which module holds `address`, without changing its count.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    };
    if found == 0 {
        return format!("{address:#x}");
    }
    let mut path = [0u16; 260];
    // SAFETY: a loaded module and the buffer's length.
    let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = String::from_utf16_lossy(&path[..len as usize]);
    let file = path.rsplit('\\').next().unwrap_or(&path);
    format!("{file}+{:#x}", address.saturating_sub(module as usize))
}

/// `create`, under the guard when it is on: a driver compiler fault is logged and returned as
/// `E_FAIL` (the pipeline is refused, its draws skipped) instead of ending the process.
pub(crate) fn guarded<T, F>(name: &str, kind: &str, mode: &str, shaders: &str, create: F) -> windows::core::Result<T>
where
    F: FnOnce() -> windows::core::Result<T>,
{
    let tid = crate::host::thread_id();
    if !matches!(compile_log(), CompileLog::Off) {
        compile_line(&format!("pipeline-compile tid={tid} mode={mode} kind={kind} blob={name} shaders={shaders}"));
    }
    if !enabled() {
        return create();
    }
    struct Ctx<F, T> {
        func: Option<F>,
        result: Option<windows::core::Result<T>>,
    }
    unsafe extern "C" fn trampoline<G, U>(raw: *mut std::ffi::c_void)
    where
        G: FnOnce() -> windows::core::Result<U>,
    {
        // SAFETY: `raw` points at the live `Ctx` on `guarded`'s stack.
        let ctx = unsafe { &mut *raw.cast::<Ctx<G, U>>() };
        if let Some(func) = ctx.func.take() {
            ctx.result = Some(func());
        }
    }
    let mut ctx = Ctx { func: Some(create), result: None };
    let mut fault = SehFault::default();
    // SAFETY: the trampoline runs synchronously inside the SEH frame with a pointer to `ctx`,
    // which outlives the call.
    let ok = unsafe { mivc_seh_call(trampoline::<F, T>, (&raw mut ctx).cast(), &raw mut fault) };
    if ok != 0 {
        return ctx.result.unwrap_or_else(|| Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL)));
    }
    let at = locate(fault.address as usize);
    let access = if fault.code == 0xC000_0005 {
        let what = match fault.access_kind {
            0 => "read",
            1 => "write",
            8 => "execute",
            _ => "access",
        };
        format!("{what} of {:#x}", fault.access_address)
    } else {
        String::new()
    };
    tracing::error!(
        tid,
        mode,
        kind,
        blob = name,
        shaders,
        exception = %format_args!("{:#010x}", fault.code),
        at = %at,
        access = %access,
        "host pipeline: the driver's shader compiler faulted, caught by MIVC_COMPILER_GUARD; the pipeline is refused"
    );
    compile_line(&format!(
        "pipeline-compile-CRASH tid={tid} mode={mode} kind={kind} blob={name} shaders={shaders} code={:#010x} at={at} {access}",
        fault.code
    ));
    Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

#[cfg(test)]
mod tests {
    use super::{guard_switch, guarded};

    #[test]
    fn the_guard_is_on_for_amd_unless_asked() {
        assert!(guard_switch(None, true));
        assert!(!guard_switch(None, false));
        assert!(guard_switch(Some(" ON "), false));
        assert!(!guard_switch(Some("off"), true));
        assert!(!guard_switch(Some("0"), true));
        assert!(guard_switch(Some("what"), true));
    }

    #[test]
    fn a_compile_that_returns_keeps_its_result() {
        let made: windows::core::Result<u32> = guarded("test", "compute", "make", "", || Ok(7));
        assert_eq!(made.unwrap(), 7);
        let refused: windows::core::Result<u32> = guarded("test", "compute", "make", "", || {
            Err(windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))
        });
        assert_eq!(refused.unwrap_err().code(), windows::Win32::Foundation::E_INVALIDARG);
    }
}
