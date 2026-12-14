//! LinkoArts: the mod and a hot reload of ViceHook's plugins (Insert, or Kerosene's
//! "Reload Kerosene" after a change of language).
//!
//! ViceHook stops a plugin's fibers and keyboard handlers, `FreeLibrary`s it and loads a new
//! copy of the file (from `%TEMP%\ViceHook\<pid>-<n>\`, a new path each time). A plugin's own
//! threads are its business. This mod has four that never end (`multi-live`, `multi-net`,
//! `multi-lobbies`, the dial threads), and the game calls its step on the pose routine
//! (`game`'s faces) from its own threads. Once the image was unmapped, the next of them to
//! wake up executed nothing: two players' games went down that way on 2026-12-14
//! (`0xc0000005 … execute … nothing mapped there`, inside the old Multi.asi's range, right
//! after "plugins unloaded (2)"; rsi held 100 000 000 ns, a 100 ms sleep, `multi-lobbies`'
//! or the net thread's).
//!
//! Joining them in `DllMain` cannot be done under the loader lock (a thread that ends needs
//! it). So the image is never unmapped: [`claim`] pins it (`GetModuleHandleExW`,
//! `GET_MODULE_HANDLE_EX_FLAG_PIN`), and its code stays callable for as long as the game
//! runs. The new copy is another module beside it, and the two must not both be online. Every
//! copy in the game takes a number from one block of shared memory named after the process
//! ([`Slot`]): the newest number is the copy that runs, and an older copy is
//! [`retired`]. A retired copy leaves its lobby (its progress sent, as on any leaving), lets
//! go of the connection ([`let_go`]), stops writing `status.ini` and reading `command.ini`,
//! removes what it drew in the world, and its threads park. The newer copy dials once the
//! older one let go ([`wait_turn`], at most a few seconds).
//!
//! A ViceHook that loads the plugins in place (it logs "GetModuleFileName not hooked") hands
//! the pinned module back on the reload: no new copy starts, and nothing crashes, but the
//! mod's fiber stays stopped until the game is started again.

use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// What every copy of the mod in this game shares: one block per process.
#[repr(C)]
#[derive(Debug, Default)]
pub struct Slot {
    /// The newest copy's number: each copy that starts takes the next one.
    newest: AtomicU64,
    /// The number of the copy whose connection is open, 0 for none.
    online: AtomicU64,
}

/// How [`wait_turn`] found the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// No other copy had it: the first start of the game, or a copy before this fix.
    Free,
    /// The older copy let go of it.
    Handed,
    /// The older copy still had it after the wait: this one dials all the same.
    Taken,
    /// A newer copy started meanwhile: this one is retired before it began.
    Retired,
}

impl Slot {
    /// A copy starts: its number.
    pub fn join(&self) -> u64 {
        self.newest.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Whether copy `me` was replaced by a newer one.
    pub fn retired(&self, me: u64) -> bool {
        me != 0 && self.newest.load(Ordering::Acquire) != me
    }

    /// Copy `me` asks for the connection: at once when nobody has it, else once the copy that
    /// has it let go, or after `most` all the same. `nap` between looks.
    pub fn wait_turn(&self, me: u64, most: Duration, nap: Duration) -> Turn {
        let started = Instant::now();
        let mut waited = false;
        loop {
            if self.retired(me) {
                return Turn::Retired;
            }
            let held = self.online.load(Ordering::Acquire);
            if held == 0 || held == me {
                if self.online.compare_exchange(held, me, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                    return if waited { Turn::Handed } else { Turn::Free };
                }
                continue;
            }
            if started.elapsed() >= most {
                self.online.store(me, Ordering::Release);
                return Turn::Taken;
            }
            waited = true;
            std::thread::sleep(nap);
        }
    }

    /// Copy `me` closed its connection. A newer copy that took it over already keeps it.
    pub fn let_go(&self, me: u64) {
        let _ = self.online.compare_exchange(me, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// The block, once [`claim`] found it; this copy's number in it.
static SLOT: AtomicPtr<Slot> = AtomicPtr::new(std::ptr::null_mut());
static ME: AtomicU64 = AtomicU64::new(0);
/// 1 when [`claim`] pinned the image, 2 when it could not, 0 before.
static PINNED: AtomicU64 = AtomicU64::new(0);

fn slot() -> Option<&'static Slot> {
    let p = SLOT.load(Ordering::Acquire);
    // The block is mapped once and never unmapped: it lives as long as the process.
    if p.is_null() { None } else { Some(unsafe { &*p }) }
}

/// This copy's number among the copies of this game (1 for the first), 0 without the block.
pub fn number() -> u64 {
    ME.load(Ordering::Acquire)
}

/// Whether the image is pinned: `Some(true)` pinned, `Some(false)` refused, `None` not tried.
pub fn pinned() -> Option<bool> {
    match PINNED.load(Ordering::Acquire) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Whether a newer copy of the mod replaced this one (a hot reload). Any thread.
pub fn retired() -> bool {
    slot().is_some_and(|s| s.retired(number()))
}

/// The net thread, before it dials for the first time: see [`Slot::wait_turn`].
pub fn wait_turn(most: Duration) -> Turn {
    match slot() {
        Some(s) => s.wait_turn(number(), most, Duration::from_millis(50)),
        None => Turn::Free,
    }
}

/// The net thread of a retired copy, its connection closed.
pub fn let_go() {
    if let Some(s) = slot() {
        s.let_go(number());
    }
}

/// A thread of a retired copy ends here: it sleeps for the rest of the game, in code that
/// stays mapped.
pub fn park() -> ! {
    loop {
        std::thread::park();
    }
}

#[cfg(windows)]
mod win {
    use core::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateFileMappingW(
            file: *mut c_void,
            attributes: *const c_void,
            protect: u32,
            size_high: u32,
            size_low: u32,
            name: *const u16,
        ) -> *mut c_void;
        pub fn MapViewOfFile(mapping: *mut c_void, access: u32, offset_high: u32, offset_low: u32, bytes: usize) -> *mut c_void;
        pub fn GetCurrentProcessId() -> u32;
        pub fn GetModuleHandleExW(flags: u32, name: *const u16, out: *mut *mut c_void) -> i32;
    }

    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_WRITE: u32 = 0x02;
    pub const FILE_MAP_READ: u32 = 0x04;
    pub const GET_MODULE_HANDLE_EX_FLAG_PIN: u32 = 0x01;
    pub const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x04;
}

/// `DllMain`, `DLL_PROCESS_ATTACH`: this copy takes its number, which retires every older copy
/// at once (before Kerosene, loaded just before it, looks for addons), and pins its image.
/// Only kernel32 is called: nothing here loads a library.
#[cfg(windows)]
pub fn claim() {
    use core::ffi::c_void;
    let name: Vec<u16> = format!("Local\\KeroseneMulti-LinkoArts.{}", unsafe { win::GetCurrentProcessId() })
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // A block of the page file; a second copy opens the same one. The handle stays open, so
    // the block lives as long as the game.
    let mapping = unsafe {
        win::CreateFileMappingW(
            -1isize as *mut c_void,
            std::ptr::null(),
            win::PAGE_READWRITE,
            0,
            std::mem::size_of::<Slot>() as u32,
            name.as_ptr(),
        )
    };
    if !mapping.is_null() {
        let view = unsafe {
            win::MapViewOfFile(mapping, win::FILE_MAP_READ | win::FILE_MAP_WRITE, 0, 0, std::mem::size_of::<Slot>())
        };
        if !view.is_null() {
            // A new block is zeroed: every number 0.
            let slot = unsafe { &*(view as *const Slot) };
            ME.store(slot.join(), Ordering::Release);
            SLOT.store(view as *mut Slot, Ordering::Release);
        }
    }
    let mut module = std::ptr::null_mut();
    let ok = unsafe {
        win::GetModuleHandleExW(
            win::GET_MODULE_HANDLE_EX_FLAG_PIN | win::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            claim as *const () as *const u16,
            &mut module,
        )
    };
    PINNED.store(if ok != 0 { 1 } else { 2 }, Ordering::Release);
}

/// The boot's line for ViceHook.log: this copy, the pin, and how it got the connection.
pub fn note(turn: Turn) -> String {
    let pin = match pinned() {
        Some(true) => "pinned (a hot reload leaves it in memory)",
        Some(false) => "NOT pinned (a hot reload may crash the game)",
        None => "not pinned",
    };
    let how = match turn {
        Turn::Free => "",
        Turn::Handed => "; the copy before it left the lobby and let go",
        Turn::Taken => "; the copy before it did not let go in time, dialling all the same",
        Turn::Retired => "; a newer copy started meanwhile, so this one stays off",
    };
    format!("hot reload: copy {} of the mod in this game, {pin}{how}", number())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_newer_copy_retires_the_older_one() {
        let slot = Slot::default();
        let first = slot.join();
        assert!(!slot.retired(first));
        let second = slot.join();
        assert!(slot.retired(first));
        assert!(!slot.retired(second));
        // A copy without the block (number 0) is never retired.
        assert!(!slot.retired(0));
    }

    #[test]
    fn the_first_copy_takes_the_free_connection() {
        let slot = Slot::default();
        let me = slot.join();
        assert_eq!(slot.wait_turn(me, Duration::from_secs(1), Duration::from_millis(1)), Turn::Free);
        // And keeps it when it asks again (a session dialled anew).
        assert_eq!(slot.wait_turn(me, Duration::from_secs(1), Duration::from_millis(1)), Turn::Free);
    }

    #[test]
    fn the_newer_copy_dials_once_the_older_let_go() {
        let slot = Arc::new(Slot::default());
        let old = slot.join();
        assert_eq!(slot.wait_turn(old, Duration::from_secs(1), Duration::from_millis(1)), Turn::Free);
        let new = slot.join();
        let leaving = Arc::clone(&slot);
        let older = std::thread::spawn(move || {
            while !leaving.retired(old) {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(30));
            leaving.let_go(old);
        });
        assert_eq!(slot.wait_turn(new, Duration::from_secs(5), Duration::from_millis(1)), Turn::Handed);
        older.join().unwrap();
        assert_eq!(slot.online.load(Ordering::Acquire), new);
    }

    #[test]
    fn an_older_copy_that_hangs_on_is_taken_over_and_its_late_let_go_changes_nothing() {
        let slot = Slot::default();
        let old = slot.join();
        slot.wait_turn(old, Duration::from_secs(1), Duration::from_millis(1));
        let new = slot.join();
        assert_eq!(slot.wait_turn(new, Duration::from_millis(20), Duration::from_millis(1)), Turn::Taken);
        slot.let_go(old);
        assert_eq!(slot.online.load(Ordering::Acquire), new);
    }

    #[test]
    fn a_copy_replaced_before_it_dialled_stays_off() {
        let slot = Slot::default();
        let old = slot.join();
        slot.wait_turn(old, Duration::from_secs(1), Duration::from_millis(1));
        let middle = slot.join();
        let _newest = slot.join();
        assert_eq!(slot.wait_turn(middle, Duration::from_secs(1), Duration::from_millis(1)), Turn::Retired);
    }

    #[test]
    fn the_block_is_two_numbers() {
        // Copies of other builds open the same block: its layout is fixed.
        assert_eq!(std::mem::size_of::<Slot>(), 16);
    }
}
