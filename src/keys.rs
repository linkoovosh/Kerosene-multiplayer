//! LinkoArts: the keyboard for everything in the mod that asks whether a key is down.
//!
//! `GetAsyncKeyState` answers for the whole computer: with the game behind another window a «b» typed
//! there opened the police's tablet (22.12). So a key counts only while a window of the game's own
//! process is in front. A test run holds a key by an order instead (`command=key`, only under
//! `LINKOARTS_TEST_ORDERS=1`), whatever window is in front, and it goes up by itself.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The longest a test order holds a key.
const LONGEST: Duration = Duration::from_secs(60);
/// The bit `GetAsyncKeyState` sets for a key that is down now.
const DOWN: u16 = 0x8000;

/// The keys the test orders hold, each till its time.
static HELD: Mutex<Vec<(i32, Instant)>> = Mutex::new(Vec::new());

/// A test order: `vk` down from now for `ms`; one already held is held till the new time.
pub fn hold(vk: i32, ms: u64) {
    let now = Instant::now();
    if let Ok(mut held) = HELD.lock() {
        held.retain(|(k, till)| *k != vk && now < *till);
        held.push((vk, now + Duration::from_millis(ms).min(LONGEST)));
    }
}

/// What `GetAsyncKeyState` says of `vk`, for the game alone.
pub fn state(vk: i32) -> i16 {
    let held = HELD.lock().is_ok_and(|h| is_held(&h, vk, Instant::now()));
    // The window is asked for only when there is a key to believe.
    answer(held, async_state(vk), in_front)
}

fn is_held(held: &[(i32, Instant)], vk: i32, now: Instant) -> bool {
    held.iter().any(|(k, till)| *k == vk && now < *till)
}

fn answer(held: bool, real: i16, in_front: impl Fn() -> bool) -> i16 {
    if held {
        DOWN as i16
    } else if real != 0 && in_front() {
        real
    } else {
        0
    }
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> isize;
    fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
}

#[cfg(windows)]
fn async_state(vk: i32) -> i16 {
    unsafe { GetAsyncKeyState(vk) }
}

#[cfg(windows)]
fn in_front() -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

#[cfg(not(windows))]
fn async_state(_: i32) -> i16 {
    0
}

#[cfg(not(windows))]
fn in_front() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_typed_in_another_window_is_not_the_games() {
        assert_eq!(answer(false, DOWN as i16, || false), 0);
        assert_eq!(answer(false, DOWN as i16, || true), DOWN as i16);
        assert_eq!(answer(false, 0, || true), 0);
    }

    #[test]
    fn a_test_order_holds_its_key_for_its_time_and_lets_go() {
        let now = Instant::now();
        let held = [(0x48, now + Duration::from_millis(2200))];
        assert!(is_held(&held, 0x48, now));
        assert!(is_held(&held, 0x48, now + Duration::from_millis(2199)));
        assert!(!is_held(&held, 0x48, now + Duration::from_millis(2200)));
        assert!(!is_held(&held, 0x59, now));
        // Whatever window is in front.
        assert_eq!(answer(true, 0, || false), DOWN as i16);
    }
}
