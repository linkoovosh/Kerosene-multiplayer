//! LinkoArts: what covers the game now, as larp tells it (`larp-hle` `src/cover.rs`): one `u32`
//! in a block of the page file named `Local\LinkoArts-Cover.<pid>`. Bit 1: one of larp's windows
//! (F10, Home, the RP windows) is open; bit 2: the game's pause map. While either is set the
//! mod draws none of its own over them: players' name tags, the status strip, a place's sign and
//! key prompt (the F10 session's run of 19.12 had name tags over Home and over the map).
//!
//! A larp that does not write it leaves the block at 0: everything drawn as before.
//!
//! The server's greeting is a window of larp's too, opened from this mod's `welcome=1` and
//! answered only by its «Далее» (`welcome_done`): while it waits the mod draws none of its own
//! either, whatever the block says yet (the candidate's run of 19.12: the key's plate and the
//! status strip over the greeting in its first seconds) — on the loading screen, and in the world
//! for [`GREETING_HIDES`] at most: a greeting larp shows sets the block's window bit itself, and one
//! it does not show (0.49.7, 21.12: none on screen, `welcome=1`) no longer hides the places' signs
//! and keys for good.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// One of larp's windows is open.
pub const WINDOW: u32 = 1;
/// The game's pause map is open.
pub const MAP: u32 = 2;

/// Larp's knockout window (or its strip, while this player is carried) is open and says the server's
/// line for the one lying (`aid_text`) itself: the mod's plates over it would say it again.
pub const DOWNED: u32 = 4;

/// The block's view (`0` until opened; `1`: it could not be).
static VIEW: AtomicUsize = AtomicUsize::new(0);

/// In the world, an unanswered greeting hides the mod's drawings this long at most (larp's window,
/// once open, says so in the block).
pub const GREETING_HIDES: Duration = Duration::from_secs(15);

/// The server's greeting: whether it waits for its «Далее», and since when the player is in the
/// world while it does (the fiber sets it from the account).
static GREETING: Mutex<(bool, Option<Instant>)> = Mutex::new((false, None));

/// The fiber: whether the server's greeting waits for its answer, and whether the player is in the
/// world.
pub fn set_greeting(waiting: bool, in_world: bool, now: Instant) {
    let mut g = GREETING.lock().unwrap_or_else(|e| e.into_inner());
    let since = if waiting && in_world { Some(g.1.unwrap_or(now)) } else { None };
    *g = (waiting, since);
}

/// Whether the greeting hides the mod's drawings at `now`: waiting, on the loading screen or in the
/// world's first [`GREETING_HIDES`].
fn greeting_hides(waiting: bool, in_world_since: Option<Instant>, now: Instant) -> bool {
    waiting && in_world_since.is_none_or(|t| now < t + GREETING_HIDES)
}

/// The block's name: the process's own (larp makes the same).
pub fn name(pid: u32) -> String {
    format!("Local\\LinkoArts-Cover.{pid}")
}

#[cfg(windows)]
mod win {
    use core::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateFileMappingW(file: *mut c_void, attributes: *const c_void, protect: u32, size_high: u32, size_low: u32, name: *const u16) -> *mut c_void;
        pub fn MapViewOfFile(mapping: *mut c_void, access: u32, offset_high: u32, offset_low: u32, bytes: usize) -> *mut c_void;
        pub fn GetCurrentProcessId() -> u32;
    }

    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_WRITE: u32 = 0x02;
    pub const FILE_MAP_READ: u32 = 0x04;
}

#[cfg(windows)]
fn view() -> Option<&'static AtomicU32> {
    use core::ffi::c_void;
    match VIEW.load(Ordering::Acquire) {
        0 => {}
        1 => return None,
        // SAFETY: a view of four bytes, mapped for the life of the process.
        at => return Some(unsafe { &*(at as *const AtomicU32) }),
    }
    let wide: Vec<u16> = name(unsafe { win::GetCurrentProcessId() }).encode_utf16().chain(Some(0)).collect();
    // SAFETY: plain kernel32 calls; the handle stays open, so the block lives as long as the game.
    let at = unsafe {
        let mapping = win::CreateFileMappingW(-1isize as *mut c_void, std::ptr::null(), win::PAGE_READWRITE, 0, 4, wide.as_ptr());
        if mapping.is_null() { std::ptr::null_mut() } else { win::MapViewOfFile(mapping, win::FILE_MAP_READ | win::FILE_MAP_WRITE, 0, 0, 4) }
    } as usize;
    VIEW.store(if at == 0 { 1 } else { at }, Ordering::Release);
    // SAFETY: as above.
    (at != 0).then(|| unsafe { &*(at as *const AtomicU32) })
}

#[cfg(not(windows))]
fn view() -> Option<&'static AtomicU32> {
    None
}

/// The bits larp wrote ([`WINDOW`], [`MAP`]); 0 without larp's block.
pub fn bits() -> u32 {
    view().map_or(0, |v| v.load(Ordering::Acquire))
}

/// Whether larp's window or the game's map covers the game now: the mod draws none of its own.
pub fn covered() -> bool {
    let (waiting, since) = *GREETING.lock().unwrap_or_else(|e| e.into_inner());
    hides(bits(), greeting_hides(waiting, since, Instant::now()))
}

/// Whether what larp wrote (`bits`) or the greeting waiting hides the mod's own drawings.
fn hides(bits: u32, greeting: bool) -> bool {
    greeting || bits & (WINDOW | MAP) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_is_larps_own_name_and_bits() {
        // larp-hle `src/cover.rs` makes the same name and writes the same bits.
        assert_eq!(name(42), "Local\\LinkoArts-Cover.42");
        assert_eq!((WINDOW, MAP, DOWNED), (1, 2, 4));
        // The knockout's own bit hides the lying one's plates only, not names nor signs.
        assert!(!hides(DOWNED, false));
    }

    #[test]
    fn the_greeting_waiting_hides_the_mods_drawings_before_larp_says_so() {
        assert!(!hides(0, false));
        // The greeting's first seconds: larp's bit not seen yet, the greeting waits.
        assert!(hides(0, true));
        assert!(hides(WINDOW, false));
        assert!(hides(MAP, false));
        // Answered and nothing of larp's open: drawn again.
        assert!(!hides(0, false));
    }

    #[test]
    fn a_greeting_nobody_shows_stops_hiding_the_signs_after_a_while() {
        let t = Instant::now();
        // On the loading screen: hidden.
        assert!(greeting_hides(true, None, t));
        // In the world: its first seconds, then no more (larp's own window sets the block's bit).
        assert!(greeting_hides(true, Some(t), t + Duration::from_secs(10)));
        assert!(!greeting_hides(true, Some(t), t + GREETING_HIDES));
        assert!(!greeting_hides(false, None, t));
        // The clock starts once in the world, and again when the greeting comes back.
        set_greeting(true, false, t);
        assert_eq!(GREETING.lock().unwrap().1, None);
        set_greeting(true, true, t);
        set_greeting(true, true, t + Duration::from_secs(5));
        assert_eq!(GREETING.lock().unwrap().1, Some(t));
        set_greeting(false, true, t);
        assert_eq!(*GREETING.lock().unwrap(), (false, None));
    }

    #[cfg(windows)]
    #[test]
    fn what_larp_writes_is_read() {
        let v = view().expect("the block");
        v.store(0, Ordering::Release);
        assert!(!covered());
        v.store(MAP, Ordering::Release);
        assert!(covered());
        v.store(WINDOW, Ordering::Release);
        assert!(covered());
        v.store(0, Ordering::Release);
    }
}
