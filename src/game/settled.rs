//! LinkoArts: whether the player is in the world yet: a ped of their own, the screen not faded
//! out, no switch of character under way, and all of it for a few seconds.  A LinkoArts server
//! greets a game two seconds after it starts, on the loading screen; the welcome window waits for
//! this (`status.ini`'s `in_world=1`) so it is not opened behind the loading screen and lost.
//!
//! The two checks are the ones Kerosene makes before it touches the player (`game.cpp`,
//! `wearlook.cpp`: "not settled"), with the same moment given a new ped (4 s, `kAfterControl`).

use std::time::{Duration, Instant};

use super::{Entity, Hook, Shared, call, cell, id, log_line};

const IS_SCREEN_FADED_OUT: u64 = 0x20D0_07B8_0AB8_D37F;
const IS_PLAYER_SWITCH_IN_PROGRESS: u64 = 0xAD68_86E2_12DF_34E0;

/// How long the same ped is in control before the player is taken to be in the world.
const SETTLE: Duration = Duration::from_secs(4);

const IS_ENTITY_IN_WATER: u64 = 0x53BB_98DC_221A_3EDA;
/// Where one who chooses in the water is put: the airport's way out, a dry pavement of the arrivals
/// (`arrival.rs` of the server, «Рабочая виза»); facing, degrees. The choice made, the server moves them.
const DRY: ([f32; 3], f32) = ([-2240.8, -652.4, 2.13], 210.0);
/// Choosing this long first (a server gone and back says the character in a moment), put again this
/// long after.
const CHOOSING: Duration = Duration::from_secs(3);
const DRY_AGAIN: Duration = Duration::from_secs(45);

/// How often the game is asked.
const EVERY: Duration = Duration::from_millis(250);

/// Whether the player is kept from harm. On till the way in and through the start's choices, and taken
/// off by itself once neither holds: the last choice made, the line lost, the server left.
#[derive(Default)]
struct Safe(bool);

impl Safe {
    /// What to tell the game now: on (each time, a ped may be new), off (once), or nothing.
    fn step(&mut self, rp: bool, entered: bool, choosing: bool) -> Option<bool> {
        let was = self.0;
        self.0 = rp && (!entered || choosing);
        (self.0 || was).then_some(self.0)
    }
}

#[derive(Default)]
pub(super) struct Settled {
    /// The ped looked at last, and since when it has been settled.
    ped: Entity,
    since: Option<Instant>,
    at: Option<Instant>,
    /// Kept from harm till the way into an RP server's world (`crate::entry`) and the start's last
    /// choice (`crate::rpstart::choosing`).
    safe: Safe,
    choosing: Option<Instant>,
    dried: Option<Instant>,
    /// The way in said in the log.
    told: bool,
}

impl Settled {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, shared: &Shared, me: Entity, now: Instant) {
        if self.at.is_some_and(|at| now < at + EVERY) {
            return;
        }
        self.at = Some(now);
        let calm = me.valid()
            && unsafe { cell(hook, IS_SCREEN_FADED_OUT, &[]) } & 0xFF == 0
            && unsafe { cell(hook, IS_PLAYER_SWITCH_IN_PROGRESS, &[]) } & 0xFF == 0;
        if !calm || me != self.ped {
            // A new ped (a load, a switch) starts the count again.
            self.ped = me;
            self.since = calm.then_some(now);
        } else if self.since.is_none() {
            self.since = Some(now);
        }
        let in_world = self.since.is_some_and(|since| now >= since + SETTLE);
        shared.set_in_world(in_world);
        let entered = crate::entry::frame(in_world, now);
        if !me.valid() {
            return;
        }
        let [a, b] = me.cells();
        let choosing = crate::rp::is_rp() && crate::rpstart::choosing();
        if !choosing {
            self.choosing = None;
        } else if now.duration_since(*self.choosing.get_or_insert(now)) >= CHOOSING
            && in_world
            && !crate::rp::is_down()
            && self.dried.is_none_or(|t| now.duration_since(t) >= DRY_AGAIN)
            && unsafe { cell(hook, IS_ENTITY_IN_WATER, &[a, b]) } & 0xFF != 0
        {
            // Dark first; moved at a later look, once the veil is over the screen.
            crate::veil::ask("out of the water");
            if !crate::entry::dark(now) {
                return;
            }
            self.dried = Some(now);
            log_line(hook, "entry: in the water while the start is chosen: put on the airport's pavement");
            crate::indoors::hold(&serde_json::json!({ "hold": true, "p": DRY.0, "h": DRY.1, "name": "start" }));
        }
        if entered && !self.told && crate::rp::is_rp() {
            self.told = true;
            log_line(hook, "entry: in the world: the RP windows may open");
        }
        self.told &= entered;
        let step = self.safe.step(crate::rp::is_rp(), entered, choosing);
        if step == Some(true) {
            unsafe { call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]) };
        } else if step == Some(false) {
            // One who lies knocked out is kept so by `rp_act`, which lets go of them itself.
            if !crate::rp::is_down() {
                unsafe { call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]) };
            }
            log_line(hook, "entry: the start is chosen: the player is no longer kept from harm");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Safe;

    #[test]
    fn harm_is_back_after_the_last_choice_after_a_lost_line_and_after_leaving_the_server() {
        let mut s = Safe::default();
        assert_eq!(s.step(false, false, false), None, "no RP server: never touched");
        for (rp, entered, choosing) in [(true, true, false), (false, true, false), (false, false, false)] {
            assert_eq!(s.step(true, false, true), Some(true), "loading");
            assert_eq!(s.step(true, true, true), Some(true), "the windows are open");
            assert_eq!(s.step(rp, entered, choosing), Some(false), "{rp} {entered}");
            assert_eq!(s.step(rp, entered, choosing), None, "once");
        }
    }

    #[test]
    fn a_line_lost_before_the_choice_ends_the_keeping() {
        use serde_json::json;
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = Safe::default();
        crate::rpstart::welcome(Some(&json!({ "mode": "rp" })));
        assert_eq!(s.step(true, true, crate::rpstart::choosing()), Some(true));
        crate::rpstart::lost();
        assert_eq!(s.step(true, true, crate::rpstart::choosing()), Some(false));
        crate::rpstart::welcome(None);
    }
}
