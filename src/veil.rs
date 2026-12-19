//! LinkoArts: the veil over a fresh place on an RP server (the owner, 19.12: «пол и асфальт под навесом чёрные»
//! for 17-47 s after the way in at door 4). When the player comes into the world, or the server moves them (the
//! spawn, a hospital, a jail, a home's door), the screen is kept dark and the player's moving keys off until the place is in (frozen only for the first moments with
//! no floor under them: a frozen hero was there at every «Автосохранение не удалось»):
//! its collision around the player and the load scene asked for there, then [`STEADY`] more; never longer than
//! [`MOST`]. Then it lifts over [`FADE`]. The fiber draws it (`game::veil_act`); here only when, and why.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// After the place says it is in, this much more.
pub const STEADY: Duration = Duration::from_secs(3);
/// Never held longer than this.
pub const MOST: Duration = Duration::from_secs(30);
/// Not lifted sooner than this.
pub const LEAST: Duration = Duration::from_secs(2);
/// The veil lifts over this.
pub const FADE: Duration = Duration::from_millis(900);

#[derive(Default)]
struct State {
    /// Asked for (the net thread, the fiber), with why; the fiber takes it.
    asked: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The player is about to stand somewhere new: veil it.
pub fn ask(why: &str) {
    state(|s| s.asked = Some(why.to_string()));
}

/// The fiber: a veil asked for since it last looked.
pub fn take() -> Option<String> {
    state(|s| s.asked.take())
}

/// Where a veil stands: how dark (0..1) at `now`, and whether it is over.
#[derive(Debug, Clone, PartialEq)]
pub struct Veil {
    pub since: Instant,
    /// When the place first said it was in, and stayed so.
    pub ready_since: Option<Instant>,
    /// When it began to lift.
    pub lifting: Option<Instant>,
}

impl Veil {
    pub fn new(now: Instant) -> Veil {
        Veil { since: now, ready_since: None, lifting: None }
    }

    /// One look at the place: `ready` when its collision and scene are in. Returns the darkness, `None` when done.
    pub fn step(&mut self, ready: bool, now: Instant) -> Option<f32> {
        if let Some(t) = self.lifting {
            let gone = now.duration_since(t).as_secs_f32() / FADE.as_secs_f32();
            return (gone < 1.0).then(|| 1.0 - gone);
        }
        if ready {
            self.ready_since.get_or_insert(now);
        } else {
            self.ready_since = None;
        }
        let held = now.duration_since(self.since);
        let steady = self.ready_since.is_some_and(|t| now.duration_since(t) >= STEADY);
        if held >= MOST || (held >= LEAST && steady) {
            self.lifting = Some(now);
        }
        Some(1.0)
    }

    /// Whether the player is still kept still (not while it lifts).
    pub fn holding(&self) -> bool {
        self.lifting.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_veil_waits_for_the_place_then_lifts_and_never_stays_past_its_most() {
        let t0 = Instant::now();
        let mut v = Veil::new(t0);
        assert_eq!(v.step(false, t0 + Duration::from_secs(5)), Some(1.0));
        // In at 6 s: 3 s more, then it lifts over FADE.
        assert_eq!(v.step(true, t0 + Duration::from_secs(6)), Some(1.0));
        assert_eq!(v.step(true, t0 + Duration::from_millis(8_900)), Some(1.0));
        assert!(v.holding());
        assert_eq!(v.step(true, t0 + Duration::from_secs(9)), Some(1.0));
        assert!(!v.holding());
        let half = v.step(true, t0 + Duration::from_secs(9) + FADE / 2).unwrap();
        assert!(half > 0.4 && half < 0.6);
        assert_eq!(v.step(true, t0 + Duration::from_secs(9) + FADE), None);
        // A place that never says it is in: lifted at MOST.
        let mut w = Veil::new(t0);
        assert_eq!(w.step(false, t0 + MOST - Duration::from_millis(1)), Some(1.0));
        assert!(w.holding());
        w.step(false, t0 + MOST);
        assert!(!w.holding());
        // In, out again: the wait starts over.
        let mut u = Veil::new(t0);
        u.step(true, t0 + Duration::from_secs(1));
        u.step(false, t0 + Duration::from_secs(3));
        u.step(true, t0 + Duration::from_secs(4));
        u.step(true, t0 + Duration::from_millis(6_900));
        assert!(u.holding());
    }

    #[test]
    fn an_ask_is_taken_once() {
        ask("spawn");
        assert_eq!(take().as_deref(), Some("spawn"));
        assert_eq!(take(), None);
    }
}
