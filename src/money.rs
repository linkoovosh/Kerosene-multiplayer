//! LinkoArts: the game's money is the server's $ (the owner's decisions of 14.12: $ live on the
//! server, can be bought for tokens, and the single-player balance does not come online).
//!
//! * On a server with accounts only (a host's own server and single player are never touched).
//! * The server's `money` (sign-in profile, every `profile`) is what the game is set to, less what
//!   was spent here and not yet accepted by the server.
//! * Spending in the game (shops, guns) lowers it here; the fiber sees the drop and keeps it as
//!   spent; the net thread sends it as `progress.spent` (server-core's field: the server takes it
//!   off, never below 0, and sends a `profile` back when the money changed).
//! * More money in the game than set (a trainer, F5, a robbery's payout) is put back to what was set.
//! * The game holds pocket cash up to $20 000 (above it its shops stop selling) and the rest in the
//!   bank (BuckMe), so no server amount is cut: the split is [`split`].
//!
//! No natives here: the arithmetic and the state the fiber and the net thread share.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What one `progress.spent` carries at most (server-core's limit).
pub const SPENT_MOST: i64 = 10_000_000;
/// Pocket cash kept for small purchases; the rest goes to the bank.
pub const POCKET: i64 = 10_000;
/// A `spent` sent and not yet reflected in a `profile` counts as on its way this long at most.
pub const IN_FLIGHT: Duration = Duration::from_secs(5);

/// How `target` dollars are held in the game: (pocket cash, bank). The pocket is never 0 (the game
/// drops an emptied cash item and it cannot be given back), so $0 is held as $1 in the pocket.
/// LinkoArts: money of the game's the server does not see is held at its least (the game keeps
/// $1 a stack): the stash on our servers, and on an RP server the bank (the server's account
/// there). `floor`: the least reached last time. `Some(0)`: set it now.
pub fn held_cut(held: bool, game: i64, floor: i64) -> Option<i64> {
    (held && game > floor.max(0)).then_some(0)
}

pub fn split(target: i64) -> (i64, i64) {
    let target = target.max(0);
    let pocket = target.clamp(1, POCKET);
    (pocket, (target - pocket).max(0))
}

/// What a reading of the game's money says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Same,
    /// Spent this much since the last reading (kept to send).
    Spent(i64),
    /// More than was set: put this back.
    Over(i64),
}

#[derive(Default)]
struct State {
    /// The server's money, from the last profile.
    server: Option<i64>,
    /// A new server amount to set in the game.
    apply: bool,
    /// Spent here, not sent yet.
    unsent: i64,
    /// Sent as `spent`, not yet seen in a `profile`, and since when.
    in_flight: i64,
    sent_at: Option<Instant>,
    /// What the game holds after the last set or the last reading (cash + bank as the game
    /// counts them), and what was asked for (more can be left: a part the game keeps no stack of).
    baseline: Option<i64>,
}

/// What the game holds now, as last set or read (`status.ini`'s `money_game`); `None` while the
/// game does not follow the server.
pub fn in_game() -> Option<i64> {
    state(|s| s.baseline)
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The server's `money` (a sign-in's profile, or a `profile`).
pub fn server(money: i64, now: Instant) {
    state(|s| {
        // A profile after a `spent` went out carries it (the server takes a `progress` as it comes,
        // before anything it sends later). Only one already on its way when the `spent` left would
        // not: a window of the connection's latency.
        let _ = now;
        s.in_flight = 0;
        s.sent_at = None;
        s.server = Some(money.max(0));
        s.apply = true;
    });
}

/// The fiber: the amount to set the game to now, if a new one came.
pub fn take_apply(now: Instant) -> Option<i64> {
    state(|s| {
        if s.sent_at.is_some_and(|at| now.saturating_duration_since(at) > IN_FLIGHT) {
            // No profile came for it (the money did not change on the server): it is taken.
            s.in_flight = 0;
            s.sent_at = None;
        }
        if !std::mem::take(&mut s.apply) {
            return None;
        }
        s.server.map(|m| (m - s.unsent - s.in_flight).max(0))
    })
}

/// The fiber: the game holds `have` now, after a set.
pub fn applied(have: i64) {
    state(|s| s.baseline = Some(have));
}

/// The fiber: the game holds `have` now (read about once a second).
pub fn observe(have: i64) -> Seen {
    state(|s| {
        let Some(base) = s.baseline else { return Seen::Same };
        if have < base {
            let spent = base - have;
            s.unsent = (s.unsent + spent).min(SPENT_MOST * 10);
            s.baseline = Some(have);
            Seen::Spent(spent)
        } else if have > base {
            Seen::Over(base)
        } else {
            Seen::Same
        }
    })
}

/// The net thread, sending `progress`: what was spent since the last one, at most [`SPENT_MOST`].
pub fn take_spent(now: Instant) -> Option<i64> {
    state(|s| {
        if s.unsent <= 0 {
            return None;
        }
        let spent = s.unsent.min(SPENT_MOST);
        s.unsent -= spent;
        s.in_flight += spent;
        s.sent_at = Some(now);
        Some(spent)
    })
}

/// A `spent` that could not be sent goes back to be sent with the next one.
pub fn unsend(spent: i64) {
    state(|s| {
        s.unsent += spent;
        s.in_flight = (s.in_flight - spent).max(0);
    });
}

/// Whether the server's money is known (this is a server whose money the game follows).
pub fn following() -> bool {
    state(|s| s.server.is_some())
}

/// The session is over: nothing of it is kept (the next sign-in brings the money again).
pub fn reset() {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_bank_and_stash_are_held_at_their_least() {
        assert_eq!(held_cut(true, 5000, 0), Some(0));
        assert_eq!(held_cut(true, 0, 0), None, "nothing to do");
        assert_eq!(held_cut(true, 2, 2), None, "$1 a stack stays: not set again every second");
        assert_eq!(held_cut(true, 2480, 2), Some(0), "grown since: emptied again");
        assert_eq!(held_cut(false, 5000, 0), None, "not held (the bank off an RP server)");
    }

    #[test]
    fn the_money_is_held_in_the_pocket_and_the_bank() {
        assert_eq!(split(0), (1, 0), "never an empty pocket");
        assert_eq!(split(500), (500, 0));
        assert_eq!(split(160_000), (POCKET, 150_000), "no server amount is cut");
        assert_eq!(split(-5), (1, 0));
        assert!(POCKET <= 20_000, "above $20 000 in the pocket the game's shops stop selling");
    }

    #[test]
    fn spending_goes_out_and_a_purchase_for_tokens_is_not_lost() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t0 = Instant::now();
        assert!(!following());
        assert_eq!(take_apply(t0), None);
        // First entry: the server's 0, whatever single player had.
        server(0, t0);
        assert_eq!(take_apply(t0), Some(0));
        assert_eq!(take_apply(t0), None, "once");
        applied(1);
        assert_eq!(observe(1), Seen::Same);
        // $100 000 bought for tokens.
        server(100_000, t0);
        assert_eq!(take_apply(t0), Some(100_000));
        applied(100_000);
        // A shop takes 2 500.
        assert_eq!(observe(97_500), Seen::Spent(2_500));
        // A trainer adds money: put back.
        assert_eq!(observe(500_000), Seen::Over(97_500));
        // Spent goes out; a purchase of 60 000 lands after the server took it: 97 500 + 60 000.
        assert_eq!(take_spent(t0), Some(2_500));
        assert_eq!(take_spent(t0), None);
        server(157_500, t0);
        assert_eq!(take_apply(t0), Some(157_500));
        applied(160_000);
        // Spent while a profile is on its way: not lost.
        assert_eq!(observe(150_000), Seen::Spent(10_000));
        server(170_000, t0 + IN_FLIGHT * 2);
        assert_eq!(take_apply(t0 + IN_FLIGHT * 2), Some(160_000), "the unsent 10 000 stays spent");
        // A send that failed is sent again.
        let spent = take_spent(t0).unwrap();
        unsend(spent);
        assert_eq!(take_spent(t0), Some(10_000));
        reset();
        assert!(!following());
    }
}
