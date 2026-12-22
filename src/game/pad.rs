//! LinkoArts: a gamepad at an RP place. The places' key is read as a real key (`GetAsyncKeyState`),
//! which a player with a gamepad has none of: the pad's own button, the one the game enters a car
//! with (Y), does the same there, and the prompt shows it while the pad is what is played with.
//! XInput's pads (Xbox and those that say they are); another kind is shown the keyboard's key.

use std::time::{Duration, Instant};

/// The button and its name in the prompt.
const USE: u16 = 0x8000;
pub(super) const NAME: &str = "Y";
/// A slot without a pad is asked again this often (each such question is slow).
const ASK_EVERY: Duration = Duration::from_secs(3);
/// A stick or a trigger moved less than this is not played with.
const STICK: i16 = 9000;
const TRIGGER: u8 = 40;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct State {
    packet: u32,
    buttons: u16,
    triggers: [u8; 2],
    sticks: [i16; 4],
}

#[repr(C)]
struct LastInput {
    size: u32,
    time: u32,
}

#[cfg(windows)]
#[link(name = "xinput1_4", kind = "raw-dylib")]
unsafe extern "system" {
    fn XInputGetState(slot: u32, state: *mut State) -> u32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetLastInputInfo(info: *mut LastInput) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount() -> u32;
}

#[derive(Default)]
pub(super) struct Pad {
    slot: Option<u32>,
    ask: Option<Instant>,
    /// When it was last played with, by the system's clock.
    used: Option<u32>,
    pub(super) down: bool,
    /// The pad, not the keyboard or the mouse, was used last.
    pub(super) on: bool,
}

fn played(s: &State) -> bool {
    s.buttons != 0 || s.triggers.iter().any(|t| *t > TRIGGER) || s.sticks.iter().any(|v| v.unsigned_abs() > STICK as u16)
}

/// Whether the pad was used after the keyboard and the mouse (both by the system's clock, which
/// turns over in 49 days).
fn latest(pad: Option<u32>, keys: u32) -> bool {
    pad.is_some_and(|p| p.wrapping_sub(keys) as i32 > 0)
}

impl Pad {
    pub(super) fn read(&mut self, now: Instant) {
        let mut s = State::default();
        if self.slot.is_none() && self.ask.is_none_or(|t| now >= t) {
            self.ask = Some(now + ASK_EVERY);
            self.slot = (0..4).find(|i| unsafe { XInputGetState(*i, &mut s) } == 0);
        }
        let Some(slot) = self.slot else {
            (self.down, self.on) = (false, false);
            return;
        };
        if unsafe { XInputGetState(slot, &mut s) } != 0 {
            *self = Pad { ask: Some(now + ASK_EVERY), ..Default::default() };
            return;
        }
        if played(&s) {
            self.used = Some(unsafe { GetTickCount() });
        }
        let mut last = LastInput { size: 8, time: 0 };
        let keys = if unsafe { GetLastInputInfo(&mut last) } != 0 { last.time } else { 0 };
        self.on = latest(self.used, keys);
        self.down = s.buttons & USE != 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pad_is_what_is_played_with_once_used_after_the_keyboard() {
        assert_eq!(std::mem::size_of::<State>(), 16);
        assert!(!latest(None, 5) && !latest(Some(5), 9) && !latest(Some(5), 5));
        assert!(latest(Some(9), 5) && latest(Some(3), u32::MAX - 2), "over the clock's turn too");
        assert!(!played(&State { packet: 7, sticks: [500, -500, 0, 0], ..Default::default() }), "a stick at rest");
        assert!(played(&State { sticks: [0, i16::MIN, 0, 0], ..Default::default() }) && played(&State { buttons: USE, ..Default::default() }));
    }
}
