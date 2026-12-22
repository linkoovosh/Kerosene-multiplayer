//! LinkoArts: the order a player is dressed in at an entry (the run of 23.12): the hero swapped into,
//! then the character's base look (`crate::rpstart`), then the clothes the server keeps, and the
//! shift's uniform (`crate::uniform`) last.
//!
//! They were asked all at once: the first piece of Jason's uniform was handed to Kerosene in the
//! pass that asked for the swap to Lucia, and his cap stayed on her head; the clothes kept went on
//! the hero about to be left, and were lost when he could not be read.
//!
//! Each waits for those before it, but not for ever: an answer that never comes (or clothes this
//! build cannot put on) holds nobody longer than [`MOST`].

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The longest wait for what goes on before.
pub const MOST: Duration = Duration::from_secs(45);

/// A wait nobody asked about for this long was left (the player went out of the world in it): the
/// next is a new one.
const LEFT: Duration = Duration::from_secs(5);

/// A wait for what goes on before.
#[derive(Debug, Default)]
pub struct Wait {
    since: Option<Instant>,
    /// When it was last asked about.
    asked: Option<Instant>,
}

impl Wait {
    /// Whether it may go on now; `busy`: what goes on before is not done.
    pub fn over(&mut self, busy: bool, now: Instant) -> bool {
        if !busy {
            self.since = None;
            return true;
        }
        if self.asked.replace(now).is_none_or(|at| now.saturating_duration_since(at) > LEFT) {
            self.since = None;
        }
        now.saturating_duration_since(*self.since.get_or_insert(now)) >= MOST
    }

    /// Not in the world yet: the wait has not begun.
    pub fn not_yet(&mut self) {
        self.since = None;
    }
}

/// The uniform's wait: the process's, not a thread's. The game moves the mod's fiber between its
/// threads, and a wait begun and forgotten on one was long over at the next entry (23.12).
static UNIFORM: Mutex<Wait> = Mutex::new(Wait { since: None, asked: None });

/// Whether the shift's uniform may go on now, the last of all; `busy`: what goes on before it is
/// not done.
pub fn uniform_turn(in_world: bool, busy: bool, now: Instant) -> bool {
    let mut w = UNIFORM.lock().unwrap_or_else(|e| e.into_inner());
    if !in_world {
        w.not_yet();
        return false;
    }
    w.over(busy, now)
}

/// The hero's swap or the base look (its tattoos and hair too) is still to go on.
pub fn base_going() -> bool {
    crate::lead::going() || crate::rpstart::look_going()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_for_what_goes_before_but_not_for_ever() {
        let t = Instant::now();
        let mut w = Wait::default();
        assert!(w.over(false, t), "nothing before it");
        assert!(!w.over(true, t));
        for s in 1..MOST.as_secs() {
            assert!(!w.over(true, t + Duration::from_secs(s)));
        }
        assert!(w.over(true, t + MOST), "an answer that never came");
        // Done meanwhile: the next wait is a new one.
        assert!(w.over(false, t + MOST));
        assert!(!w.over(true, t + MOST));
        w.not_yet();
        assert!(!w.over(true, t + MOST * 3), "the loading screen does not count");
        // Left in the middle and nobody asked meanwhile (out of the world): begun anew.
        assert!(!w.over(true, t + MOST * 5), "the wait of the entry before does not count");
    }

    /// 23.12: the mod's fiber goes on on another of the game's threads after any WAIT.
    #[test]
    fn the_uniforms_wait_is_one_for_all_the_games_threads() {
        let t = Instant::now();
        let on_another = |s: u64, busy: bool| {
            let at = t + Duration::from_secs(s);
            std::thread::spawn(move || uniform_turn(true, busy, at)).join().unwrap()
        };
        // Begun here, asked about here and there by turns: one wait, over in its time.
        for s in 0..MOST.as_secs() {
            let over = if s % 2 == 0 { uniform_turn(true, true, t + Duration::from_secs(s)) } else { on_another(s, true) };
            assert!(!over, "{s} s");
        }
        assert!(on_another(MOST.as_secs(), true), "begun on the other thread, it is the same wait");
        // Done there: what was begun here is forgotten too, and the next entry waits.
        assert!(!uniform_turn(true, true, t + MOST * 2));
        assert!(on_another(MOST.as_secs() * 2 + 1, false));
        assert!(!uniform_turn(true, true, t + MOST * 2 + Duration::from_secs(2)));
        assert!(!uniform_turn(false, true, t + MOST * 2 + Duration::from_secs(3)), "not in the world: no uniform");
    }
}
