//! LinkoArts: whether the player is in the world yet: a ped of their own, the screen not faded
//! out, no switch of character under way, and all of it for a few seconds.  A LinkoArts server
//! greets a game two seconds after it starts, on the loading screen; the welcome window waits for
//! this (`status.ini`'s `in_world=1`) so it is not opened behind the loading screen and lost.
//!
//! The two checks are the ones Kerosene makes before it touches the player (`game.cpp`,
//! `wearlook.cpp`: "not settled"), with the same moment given a new ped (4 s, `kAfterControl`).

use std::time::{Duration, Instant};

use super::{Entity, Hook, Shared, cell};

const IS_SCREEN_FADED_OUT: u64 = 0x20D0_07B8_0AB8_D37F;
const IS_PLAYER_SWITCH_IN_PROGRESS: u64 = 0xAD68_86E2_12DF_34E0;

/// How long the same ped is in control before the player is taken to be in the world.
const SETTLE: Duration = Duration::from_secs(4);

/// How often the game is asked.
const EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Settled {
    /// The ped looked at last, and since when it has been settled.
    ped: Entity,
    since: Option<Instant>,
    at: Option<Instant>,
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
        shared.set_in_world(self.since.is_some_and(|since| now >= since + SETTLE));
    }
}
