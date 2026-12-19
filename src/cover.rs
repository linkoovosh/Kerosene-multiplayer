//! LinkoArts: what covers the game now, as larp tells it (`larp-hle` `src/cover.rs`): one `u32`
//! in a block of the page file named `Local\LinkoArts-Cover.<pid>`. Bit 1: one of larp's windows
//! (F10, Home, the RP windows) is open; bit 2: the game's pause map. While either is set the
//! mod draws none of its own over them: players' name tags, the status strip, a place's sign and
//! key prompt (the F10 session's run of 19.12 had name tags over Home and over the map).
//!
//! A larp that does not write it leaves the block at 0: everything drawn as before.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// One of larp's windows is open.
pub const WINDOW: u32 = 1;
/// The game's pause map is open.
pub const MAP: u32 = 2;

/// The block's view (`0` until opened; `1`: it could not be).
static VIEW: AtomicUsize = AtomicUsize::new(0);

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
    bits() & (WINDOW | MAP) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_is_larps_own_name_and_bits() {
        // larp-hle `src/cover.rs` makes the same name and writes the same bits.
        assert_eq!(name(42), "Local\\LinkoArts-Cover.42");
        assert_eq!((WINDOW, MAP), (1, 2));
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
