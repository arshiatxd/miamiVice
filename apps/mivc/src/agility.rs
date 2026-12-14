//! Microsoft's Agility SDK runtime for the host device.

/// The version of the runtime in `D3D12\` (`D3D12_SDK_VERSION` of package
/// 1.620.2).
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKVersion: u32 = 620;

/// A pointer to a constant string, as the export is declared in C
/// (`const char*`).
#[repr(transparent)]
pub struct Path(*const u8);
// SAFETY: it points to a constant.
unsafe impl Sync for Path {}

#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKPath: Path = Path(c".\\D3D12\\".as_ptr().cast());
