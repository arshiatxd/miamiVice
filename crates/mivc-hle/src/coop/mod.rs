// --- Native 2-PC UDP Free-Roam Co-op Module ---

pub mod bridge;
pub mod interp;
pub mod protocol;
pub mod transport;

pub use transport::{
    CoopStatus, LanHostEntry, Role, copy_clipboard_text, discovered_lan_hosts, init_from_env,
    join_target, paste_clipboard_text, request_reunite, set_friendly_fire, set_sync_world,
    start_host, status_snapshot, stop_session,
};
