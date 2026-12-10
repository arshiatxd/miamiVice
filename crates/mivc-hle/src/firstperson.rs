//! The title's first-person view, which no control of its reaches
//! (`mivc_game::hooks::FirstPerson`): the settings' `first_person`, its
//! row of the menu, or F7.
//!
//! The title's own test for that view is true when its view mode is 2; its
//! camera selector then picks the first-person camera. While the option is
//! on, the mode is kept at 2 from the selector's entry ([`selecting`]),
//! which runs on the title's camera thread; switched off, the value found
//! there is put back. A short black cut, as when the title changes view.
//! The hook: `apps/mivc` `hooks.rs` `first_person`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;

static ON: AtomicBool = AtomicBool::new(false);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);

fn parse_mod_enabled(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// Whether the optional F7 first-person camera mod is enabled for this session.
pub fn mod_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let raw = mivc_core::env("MIVC_FIRST_PERSON_MOD").ok();
        parse_mod_enabled(raw.as_deref())
    })
}

/// The option's value (`crate::settings`).
pub fn set(on: bool) {
    ON.store(on && mod_enabled(), Ordering::Release);
}

pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// At the entry of the title's camera selector: the view mode at `mode`
/// is made first person while the option is on, and the title's own again
/// once it is off.
///
/// # Safety
/// `mode` is the title's view mode, readable and writable, on the thread
/// that selects the camera.
pub unsafe fn selecting(mode: *mut u32) {
    // SAFETY: the caller's view mode.
    let now = unsafe { mode.read_unaligned() };
    if on() {
        if now != FIRST_PERSON {
            if !HELD.swap(true, Ordering::Relaxed) {
                SAVED.store(now, Ordering::Relaxed);
                tracing::info!("first person: view mode held at {FIRST_PERSON} (the title's was {now})");
            }
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) {
        let saved = SAVED.load(Ordering::Relaxed);
        tracing::info!("first person: the title's view mode {saved} given back (it was {now})");
        // SAFETY: as above.
        unsafe { mode.write_unaligned(saved) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_first_person_and_gives_the_titles_mode_back() {
        let mut mode = 1u32;
        // SAFETY: a u32 of the test's own.
        let mut select = || unsafe {
            selecting(&mut mode);
            mode
        };
        assert_eq!(select(), 1);
        set(true);
        assert_eq!(select(), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(), FIRST_PERSON);
        set(false);
        assert_eq!(select(), 1);
        assert_eq!(select(), 1);
    }

    #[test]
    fn mod_enabled_parser_defaults_on_unless_explicitly_disabled() {
        assert!(parse_mod_enabled(None));
        assert!(parse_mod_enabled(Some("1")));
        assert!(parse_mod_enabled(Some("on")));
        assert!(parse_mod_enabled(Some("true")));
        assert!(!parse_mod_enabled(Some("0")));
        assert!(!parse_mod_enabled(Some("off")));
        assert!(!parse_mod_enabled(Some("FALSE")));
        assert!(!parse_mod_enabled(Some(" no ")));
    }
}
