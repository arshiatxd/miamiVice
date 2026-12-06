// --- Windows Process Tree Control ---

#[cfg(windows)]
mod imp {
    use std::collections::HashSet;
    use std::ffi::c_void;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;

    /// Win32 Toolhelp snapshot entry describing one process and its parent PID.
    #[repr(C)]
    #[allow(non_snake_case)]
    struct PROCESSENTRY32W {
        dwSize: u32,
        cntUsage: u32,
        th32ProcessID: u32,
        th32DefaultHeapID: usize,
        th32ModuleID: u32,
        cntThreads: u32,
        th32ParentProcessID: u32,
        pcPriClassBase: i32,
        dwFlags: u32,
        szExeFile: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
        fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut PROCESSENTRY32W) -> i32;
        fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut PROCESSENTRY32W) -> i32;
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSuspendProcess(process_handle: *mut c_void) -> i32;
        fn NtResumeProcess(process_handle: *mut c_void) -> i32;
    }

    /// Collects `root_pid` and all descendant PIDs in topological parent-first order.
    fn collect_tree_pids(root_pid: u32) -> Vec<u32> {
        let mut pairs = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if !snap.is_null() && snap as isize != -1 {
                let mut pe: PROCESSENTRY32W = std::mem::zeroed();
                pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                if Process32FirstW(snap, &mut pe) != 0 {
                    loop {
                        pairs.push((pe.th32ProcessID, pe.th32ParentProcessID));
                        if Process32NextW(snap, &mut pe) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snap);
            }
        }
        let mut tree = vec![root_pid];
        let mut seen = HashSet::from([root_pid]);
        let mut idx = 0;
        while idx < tree.len() {
            let cur = tree[idx];
            idx += 1;
            for &(pid, ppid) in &pairs {
                if ppid == cur && seen.insert(pid) {
                    tree.push(pid);
                }
            }
        }
        tree
    }

    /// Suspends `root_pid` and any child processes using `NtSuspendProcess`.
    pub fn suspend_tree(root_pid: u32) -> bool {
        let mut ok = false;
        let mut suspended = HashSet::new();
        for _ in 0..2 {
            for pid in collect_tree_pids(root_pid) {
                if !suspended.insert(pid) {
                    continue;
                }
                unsafe {
                    let h = OpenProcess(PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE, 0, pid);
                    if !h.is_null() {
                        let st = NtSuspendProcess(h);
                        CloseHandle(h);
                        if pid == root_pid && st >= 0 {
                            ok = true;
                        }
                    }
                }
            }
        }
        ok
    }

    /// Resumes `root_pid` and all descendant processes using `NtResumeProcess`.
    pub fn resume_tree(root_pid: u32) -> bool {
        let mut ok = false;
        for pid in collect_tree_pids(root_pid).into_iter().rev() {
            unsafe {
                let h = OpenProcess(PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE, 0, pid);
                if !h.is_null() {
                    let st = NtResumeProcess(h);
                    CloseHandle(h);
                    if pid == root_pid && st >= 0 {
                        ok = true;
                    }
                }
            }
        }
        ok
    }
}

#[cfg(not(windows))]
mod imp {
    /// Non-Windows no-op fallback for process suspension.
    pub fn suspend_tree(_root_pid: u32) -> bool {
        false
    }

    /// Non-Windows no-op fallback for process resumption.
    pub fn resume_tree(_root_pid: u32) -> bool {
        false
    }
}

pub use imp::{resume_tree, suspend_tree};
