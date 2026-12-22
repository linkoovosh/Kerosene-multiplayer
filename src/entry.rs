//! LinkoArts: whether this session's player has come into the world, once (the owner, 22.12: «почему
//! начинает показывать когда даже в игру не загрузился? … нужно только после прогруза в игру»).
//!
//! The server greets two seconds after the game starts, the game may load its shaders for ten minutes
//! more. Till the first way in the RP start shows nothing (`crate::rpstart`: the slots, the editor, «Откуда
//! ты прибыл», the guide), no choice is timed, no position is sent (so nobody sees the player, `crate::net`)
//! and the player takes no harm (`game::settled`).
//!
//! `in_world` (`game::settled`) goes off at every fade and swap of character: a window tied to it would
//! close. Here the first time counts: in the world for [`STEADY`] on end and no veil over it
//! (`crate::veil`). Kept until the next greeting or the session's end. The world loads by itself, the
//! connection waits for the character: neither waits for the other.

use std::time::{Duration, Instant};

pub const STEADY: Duration = Duration::from_secs(1);
/// A veil seen this lately is still there (nobody says when it stops being drawn).
const VEIL_SEEN: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Entry {
    entered: bool,
    since: Option<Instant>,
    veil: Option<Instant>,
}

impl Entry {
    const NEW: Entry = Entry { entered: false, since: None, veil: None };

    fn dark(&self, now: Instant) -> bool {
        self.veil.is_some_and(|t| now.saturating_duration_since(t) < VEIL_SEEN)
    }

    fn open(&self, now: Instant) -> bool {
        self.entered && !self.dark(now)
    }

    fn frame(&mut self, in_world: bool, now: Instant) -> bool {
        if !in_world || self.dark(now) {
            self.since = None;
        } else if now.saturating_duration_since(*self.since.get_or_insert(now)) >= STEADY {
            self.entered = true;
        }
        self.entered
    }
}

#[cfg(not(test))]
fn state<T>(f: impl FnOnce(&mut Entry) -> T) -> T {
    static STATE: std::sync::Mutex<Entry> = std::sync::Mutex::new(Entry::NEW);
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
thread_local! {
    /// The tests of the windows are of a player in the world, unless one says otherwise.
    static MINE: std::cell::RefCell<Entry> = const { std::cell::RefCell::new(Entry { entered: true, ..Entry::NEW }) };
}

#[cfg(test)]
fn state<T>(f: impl FnOnce(&mut Entry) -> T) -> T {
    MINE.with(|s| f(&mut s.borrow_mut()))
}

/// The fiber, each look: whether the player is in the world now. Whether they have come into it.
pub fn frame(in_world: bool, now: Instant) -> bool {
    state(|s| s.frame(in_world, now))
}

/// The fiber: the veil is over the screen.
pub fn veiled(now: Instant) {
    state(|s| s.veil = Some(now));
}

/// Whether this session's player has come into the world.
pub fn entered() -> bool {
    state(|s| s.entered)
}

/// Whether the veil is over the screen.
pub fn dark(now: Instant) -> bool {
    state(|s| s.dark(now))
}

/// Whether the RP's own marks may be drawn: in the world, and no veil over it (22.12, in the game: the
/// rings of the places over the black «Загрузка…»).
pub fn open(now: Instant) -> bool {
    state(|s| s.open(now))
}

/// A server's greeting, the session's end: the way in is looked for anew (a second for one who
/// stands in the world).
pub fn reset() {
    #[cfg(not(test))]
    state(|s| (s.entered, s.since) = (false, None));
}

#[cfg(test)]
pub(crate) fn set(on: bool) {
    state(|s| *s = Entry { entered: on, ..Entry::NEW });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_way_in_counts_after_the_veil_and_no_fade_takes_it_back() {
        let t = Instant::now();
        let at = |ms: u64| t + Duration::from_millis(ms);
        let mut e = Entry::NEW;
        // Ten minutes of loading.
        assert!((0..600).all(|s| !e.frame(false, at(s * 1000))));
        assert!(!e.frame(true, at(600_000)));
        // The veil comes a frame later and stands for 8 s.
        for ms in (600_050..608_000).step_by(50) {
            e.veil = Some(at(ms));
            assert!(!e.frame(true, at(ms)));
        }
        assert!(!e.frame(true, at(608_600)));
        assert!(!e.open(at(608_600)), "no ring of a place before the way in");
        assert!(e.frame(true, at(609_700)));
        assert!(e.open(at(609_700)));
        // A fade, a swap of character: still entered.
        e.veil = Some(at(620_000));
        assert!(e.frame(false, at(620_000)) && !e.open(at(620_100)), "nor over a later veil");
        assert!(e.frame(true, at(630_000)) && e.open(at(630_000)));
        // A flicker on the loading screen is no way in.
        let mut e = Entry::NEW;
        assert!((0..40).all(|i| !e.frame(i % 2 == 0, at(i * 900))));
    }
}
