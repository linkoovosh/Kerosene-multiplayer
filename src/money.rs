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
//! * LinkoArts, an RP server (the owner, 22.12: «деньги должны соответствовать тем что в самой
//!   игре»): the character's cash is the game's pocket and its bank account the game's bank
//!   ([`rp_plan`]), each followed on its own; what the game's shops charge to the bank goes out as
//!   `progress.spent_bank`. Money only moved between the two in the game (its own ATM) is put back:
//!   the server's bank moves it.
//! * What the game held before is kept ([`Before`], a file a saves profile) and given back on
//!   leaving, or at the next start off a server when the game went down in between.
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

/// Which of the two is meant: `Cash` is all there is off an RP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acct {
    Cash,
    Bank,
}

/// How an RP character's money is held in the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The bank's own stacks (what big purchases are charged to).
    pub main: Vec<i64>,
    /// The bucket only the game's bank getter adds, and the one only its map and total add.
    pub getter: Vec<i64>,
    pub map: Vec<i64>,
}

/// The bank's three buckets so that the getter (`main + getter`) and the map (`main + map`) both say
/// `target`. A stack is never emptied (the game drops an emptied one for good), so the least a bank
/// shows is $1 a stack. The two that only one of them adds are kept equal and at their least.
pub fn rp_plan(main: usize, getter: usize, map: usize, target: i64) -> Shown {
    let side = getter.max(map) as i64;
    let least = |n: usize, sum: i64| -> Vec<i64> {
        (0..n).map(|k| if k == 0 { sum - (n as i64 - 1) } else { 1 }).collect()
    };
    Shown {
        main: least(main, (target - side).max(main as i64)),
        getter: least(getter, side),
        map: least(map, side),
    }
}

/// One sum over `n` stacks: the first holds it, the rest $1 each; never an emptied one.
pub fn one_sum(n: usize, target: i64) -> Vec<i64> {
    let rest = n as i64 - 1;
    (0..n).map(|k| if k == 0 { (target - rest).max(1) } else { 1 }).collect()
}

/// A bucket's stacks as they were (`old`, and `old_extra`: those only the game's map adds), for the
/// `n` and `n_extra` there are now: what has no stack any more goes to the first, so no sum is lost.
pub fn as_before(old: &[i64], old_extra: &[i64], n: usize, n_extra: usize) -> (Vec<i64>, Vec<i64>) {
    let lost: i64 = old.iter().skip(n).sum::<i64>() + old_extra.iter().skip(n_extra).sum::<i64>();
    let first = (0..n).map(|k| (old.get(k).copied().unwrap_or(1) + if k == 0 { lost } else { 0 }).max(1)).collect();
    let extra = (0..n_extra).map(|k| old_extra.get(k).copied().unwrap_or(0)).collect();
    (first, extra)
}

/// A row of [`Before`]: whose (0: shared by the leads), which bucket, and whether they are the
/// stacks only the game's map adds.
pub fn key(owner: u32, bucket: u32, extra: bool) -> String {
    format!("{owner:08X}.{bucket:08X}{}", if extra { "+" } else { "" })
}

/// The pocket for `cash` of an RP character: all of it, but in a building no more than the game's
/// shops still sell at (`cap`).
pub fn rp_pocket(cash: i64, indoors: bool, cap: i64) -> i64 {
    let cash = cash.max(1);
    if indoors { cash.min(cap) } else { cash }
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
/// An RP character's bank account.
static BANK: Mutex<Option<State>> = Mutex::new(None);
/// Out of every server, by choice (not a connection that dropped): the game's own money is due back.
static LEFT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    state_in(Acct::Cash, f)
}

fn state_in<T>(acct: Acct, f: impl FnOnce(&mut State) -> T) -> T {
    let of = if acct == Acct::Bank { &BANK } else { &STATE };
    let mut guard = of.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The server's `money` (a sign-in's profile, or a `profile`).
pub fn server(money: i64, now: Instant) {
    server_in(Acct::Cash, money, now)
}

pub fn server_in(acct: Acct, money: i64, now: Instant) {
    state_in(acct, |s| {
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
    take_apply_in(Acct::Cash, now)
}

pub fn take_apply_in(acct: Acct, now: Instant) -> Option<i64> {
    state_in(acct, |s| {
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
    applied_in(Acct::Cash, have)
}

pub fn applied_in(acct: Acct, have: i64) {
    state_in(acct, |s| s.baseline = Some(have));
}

/// The fiber: the game holds `have` now (read about once a second).
pub fn observe(have: i64) -> Seen {
    observe_in(Acct::Cash, have)
}

pub fn observe_in(acct: Acct, have: i64) -> Seen {
    state_in(acct, |s| {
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
    take_spent_in(Acct::Cash, now)
}

pub fn take_spent_in(acct: Acct, now: Instant) -> Option<i64> {
    state_in(acct, |s| {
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
    unsend_in(Acct::Cash, spent)
}

pub fn unsend_in(acct: Acct, spent: i64) {
    state_in(acct, |s| {
        s.unsent += spent;
        s.in_flight = (s.in_flight - spent).max(0);
    });
}

/// The fiber, on an RP server: the pocket and the bank read together. What only went from one to the
/// other (the game's own ATM) is neither spent nor more: both are put back.
pub fn observe_both(cash: i64, bank: i64) -> (Seen, Seen) {
    let base = |a| state_in(a, |s| s.baseline);
    if let (Some(c0), Some(b0)) = (base(Acct::Cash), base(Acct::Bank)) {
        let (dc, db) = (cash - c0, bank - b0);
        if dc.signum() * db.signum() < 0 {
            let moved = dc.abs().min(db.abs());
            let back = |acct, d: i64, have: i64, base: i64| {
                // The part that did go (a price, on top of the move) is spent.
                if d < 0 && -d > moved { observe_in(acct, base + d + moved) } else if have == base { Seen::Same } else { Seen::Over(base) }
            };
            let seen = (back(Acct::Cash, dc, cash, c0), back(Acct::Bank, db, bank, b0));
            // Spent and moved at once: the rest of the move is still to be put back.
            let again = |acct, s: Seen| if let Seen::Spent(_) = s { state_in(acct, |st| st.apply = true) };
            again(Acct::Cash, seen.0);
            again(Acct::Bank, seen.1);
            return seen;
        }
    }
    (observe_in(Acct::Cash, cash), observe_in(Acct::Bank, bank))
}

/// Whose wallet was read last; and whose had no cash item, for how many readings in a row.
static HOLDER: Mutex<(u64, u64, u8)> = Mutex::new((0, 0, 0));
/// Since when the wallet is another one, or its player dead, loading or not in the world.
static UNSETTLED: Mutex<Option<Instant>> = Mutex::new(None);
/// So long after that the game's own doings (a hospital's bill, a lead's things coming) are not the
/// player's: nothing counts as spent, the server's sums are set again. A free dollar rather than a lost one.
const SETTLE: Duration = Duration::from_secs(10);
/// A wallet with no cash item this many readings in a row is an empty one, not one still loading.
const EMPTY_FOR: u8 = 3;

/// While settling: a sum that is not the one last set is due to be set again. Whether it was so.
pub fn hold(acct: Acct, have: i64) -> bool {
    let differs = state_in(acct, |s| s.baseline.is_some_and(|b| b != have));
    if differs {
        again(acct);
    }
    differs
}

/// One reading of the game's wallet against the last: what was spent or is too much in the pocket and
/// the bank, once it is known to be the player's own doing ([`wallet_is`]). `None`: it says nothing yet.
pub fn reading(who: u64, there: bool, cash: i64, bank: i64, now: Instant) -> Option<(Seen, Seen)> {
    match wallet_is(who, there, now) {
        Wallet::Loading => None,
        Wallet::Same => Some(observe_both(cash, bank)),
        Wallet::Other => Some((Seen::Same, Seen::Same)),
        Wallet::Settling => {
            hold(Acct::Cash, cash);
            hold(Acct::Bank, bank);
            Some((Seen::Same, Seen::Same))
        }
    }
}

/// The player is dead, loading or out of the world: what the pocket does meanwhile and [`SETTLE`]
/// after is not spent.
pub fn unsettle(now: Instant) {
    *UNSETTLED.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
}

/// What the wallet read now is to the one read last ([`wallet_is`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wallet {
    /// The same: its sums are held against the last ones.
    Same,
    /// Another one's: nothing is spent and nothing is more, the server's sums are set again.
    Other,
    /// The same, but not for [`SETTLE`] yet: a sum that differs is set again ([`hold`]), not counted.
    Settling,
    /// No cash item in it (yet): this reading says nothing.
    Loading,
}

/// Whether what the game's wallet says now may be held against the last reading. `who`: the ped and
/// its lead; on 22.12 the other lead's $1 was taken for $12 344 spent. `there`: it holds a cash item;
/// a ped still loading has none, only one that stays so for [`EMPTY_FOR`] readings is empty.
pub fn wallet_is(who: u64, there: bool, now: Instant) -> Wallet {
    let mut held = HOLDER.lock().unwrap_or_else(|e| e.into_inner());
    if there {
        held.2 = 0;
    } else {
        held.2 = if held.1 == who { held.2.saturating_add(1) } else { 1 };
        held.1 = who;
        if held.2 < EMPTY_FOR {
            return Wallet::Loading;
        }
    }
    let same = held.0 == who;
    held.0 = who;
    drop(held);
    let mut since = UNSETTLED.lock().unwrap_or_else(|e| e.into_inner());
    if same {
        if since.is_some_and(|at| now.saturating_duration_since(at) < SETTLE) {
            return Wallet::Settling;
        }
        *since = None;
        return Wallet::Same;
    }
    *since = Some(now);
    drop(since);
    again(Acct::Cash);
    again(Acct::Bank);
    Wallet::Other
}

/// The amount last asked for is to be set again (into a building or out of one: [`rp_pocket`]).
pub fn again(acct: Acct) {
    state_in(acct, |s| s.apply = s.server.is_some());
}

/// Whether the server said this one's sum.
pub fn known(acct: Acct) -> bool {
    state_in(acct, |s| s.server.is_some())
}

/// The net thread: out of every server by choice (switched off, «leave», or a server that keeps no
/// accounts): the game's own money is given back.
pub fn left() {
    LEFT.store(true, std::sync::atomic::Ordering::Release);
}

/// The net thread: a server with accounts again.
pub fn stays() {
    LEFT.store(false, std::sync::atomic::Ordering::Release);
}

pub fn has_left() -> bool {
    LEFT.load(std::sync::atomic::Ordering::Acquire)
}

/// What the game held before the server's money came in: the stacks of its five buckets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Before(pub Vec<(String, Vec<i64>)>);

impl Before {
    pub fn get(&self, key: &str) -> Option<&[i64]> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_slice())
    }

    pub fn text(&self) -> String {
        let mut t = String::from("# The game's own money before the server's: given back on leaving. Not to be edited.\n");
        for (bucket, stacks) in &self.0 {
            let list: Vec<String> = stacks.iter().map(i64::to_string).collect();
            t.push_str(&format!("{bucket}={}\n", list.join(",")));
        }
        t.push_str("end\n");
        t
    }

    /// `None` for a file cut short: never half a wallet.
    pub fn read(text: &str) -> Option<Self> {
        if text.lines().last().map(str::trim) != Some("end") {
            return None;
        }
        let mut out = Vec::new();
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && *l != "end") {
            let (bucket, list) = l.split_once('=')?;
            let stacks = list.split(',').filter(|n| !n.is_empty()).map(|n| n.parse().ok().filter(|n| *n >= 0)).collect::<Option<Vec<i64>>>()?;
            out.push((bucket.to_string(), stacks));
        }
        (!out.is_empty()).then_some(Before(out))
    }

    /// The file for a saves profile: another profile's wallet is another save's.
    pub fn file(profile: Option<&str>) -> String {
        let name: String = profile.unwrap_or("none").chars().filter(char::is_ascii_alphanumeric).collect();
        format!("money-before-{}.txt", if name.is_empty() { "single" } else { &name })
    }
}

/// Whether the server's money is known (this is a server whose money the game follows).
pub fn following() -> bool {
    state(|s| s.server.is_some())
}

/// The session is over: nothing of it is kept (the next sign-in brings the money again).
pub fn reset() {
    for of in [&STATE, &BANK] {
        *of.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    *HOLDER.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0, 0);
    *UNSETTLED.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
    fn an_rp_bank_shows_the_same_in_the_getter_and_on_the_map() {
        let sum = |v: &[i64]| v.iter().sum::<i64>();
        for target in [3, 4, 250, 5_000, 25_000, 999_999_999] {
            // The getter and the map each add a bucket of their own (both empty in this build).
            for (m, g, k) in [(1, 1, 1), (2, 1, 1), (1, 1, 2), (1, 0, 0)] {
                let p = rp_plan(m, g, k, target);
                let all = [&p.main, &p.getter, &p.map];
                assert!(all.iter().all(|v| v.iter().all(|q| *q >= 1)), "never an emptied stack: {p:?}");
                if target >= (m + g.max(k)) as i64 {
                    assert_eq!(sum(&p.main) + sum(&p.getter), target, "{p:?}");
                    assert_eq!(sum(&p.main) + sum(&p.map), target, "{p:?}");
                }
            }
        }
        assert_eq!(rp_plan(1, 1, 1, 0), Shown { main: vec![1], getter: vec![1], map: vec![1] }, "the least there is");
    }

    #[test]
    fn an_rp_pocket_is_the_servers_cash_but_a_shops_limit_holds_indoors() {
        assert_eq!(rp_pocket(150_000, false, 20_000), 150_000);
        assert_eq!(rp_pocket(150_000, true, 20_000), 20_000);
        assert_eq!(rp_pocket(700, true, 20_000), 700);
        assert_eq!(rp_pocket(0, false, 20_000), 1);
    }

    #[test]
    fn an_rp_servers_cash_and_bank_are_followed_each_on_its_own() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t0 = Instant::now();
        server(1_000, t0);
        assert!(!known(Acct::Bank), "the bank comes with the character");
        server_in(Acct::Bank, 50_000, t0);
        assert_eq!((take_apply(t0), take_apply_in(Acct::Bank, t0)), (Some(1_000), Some(50_000)));
        applied(1_000);
        applied_in(Acct::Bank, 50_000);
        assert_eq!(observe_both(1_000, 50_000), (Seen::Same, Seen::Same));
        // A shop charges a car to the bank.
        assert_eq!(observe_both(1_000, 20_000), (Seen::Same, Seen::Spent(30_000)));
        assert_eq!((take_spent(t0), take_spent_in(Acct::Bank, t0)), (None, Some(30_000)));
        server_in(Acct::Bank, 20_000, t0);
        assert_eq!(take_apply_in(Acct::Bank, t0), Some(20_000));
        applied_in(Acct::Bank, 20_000);
        // Found in the game: put back, nothing made on the server.
        assert_eq!(observe_both(1_500, 20_000), (Seen::Over(1_000), Seen::Same));
        assert_eq!(observe_both(1_000, 29_000), (Seen::Same, Seen::Over(20_000)));
        // The game's own ATM: $400 out of its bank is no spending, and nothing is lost either.
        assert_eq!(observe_both(1_400, 19_600), (Seen::Over(1_000), Seen::Over(20_000)));
        assert_eq!((take_spent(t0), take_spent_in(Acct::Bank, t0)), (None, None));
        // With a fee of $5 on top: the fee alone is spent, both set again.
        assert_eq!(observe_both(1_400, 19_595), (Seen::Over(1_000), Seen::Spent(5)));
        assert_eq!(take_apply_in(Acct::Bank, t0), Some(19_995));
        assert_eq!(take_spent_in(Acct::Bank, t0), Some(5));
        reset();
        assert!(!known(Acct::Bank) && !following());
    }

    #[test]
    fn a_change_of_lead_with_12345_in_the_pocket_spends_nothing() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (lucia, jason) = (0x1_0000_0001, 0x2_0000_0002);
        let t0 = Instant::now();
        let t1 = t0 + SETTLE;
        let start = || {
            reset();
            server(12_345, t0);
            server_in(Acct::Bank, 500, t0);
            assert_eq!(wallet_is(lucia, true, t0), Wallet::Other, "the first reading is held against nothing");
            assert_eq!((take_apply(t0), take_apply_in(Acct::Bank, t0)), (Some(12_345), Some(500)));
            applied(12_345);
            applied_in(Acct::Bank, 500);
            assert_eq!(wallet_is(lucia, true, t1), Wallet::Same);
            assert_eq!(observe_both(12_345, 500), (Seen::Same, Seen::Same));
        };
        // Unguarded, the other lead's $1 is what it was on 22.12: $12 344 off the character.
        start();
        assert_eq!(observe_both(1, 500).0, Seen::Spent(12_344));
        assert_eq!(take_spent(t0), Some(12_344));
        // Guarded: there and back in two seconds, nothing spent, the server's sums set each time.
        start();
        let mut now = t1;
        for who in [jason, lucia] {
            assert_eq!(wallet_is(who, false, now), Wallet::Loading, "its things are not there yet");
            now += Duration::from_secs(1);
            assert_eq!(wallet_is(who, true, now), Wallet::Other);
            assert_eq!((take_apply(now), take_apply_in(Acct::Bank, now)), (Some(12_345), Some(500)));
            applied(12_345);
            applied_in(Acct::Bank, 500);
            now += Duration::from_secs(1);
            assert_eq!(wallet_is(who, true, now), Wallet::Settling);
            assert!(!hold(Acct::Cash, 12_345) && take_apply(now).is_none(), "set once, not every second");
        }
        now += SETTLE;
        assert_eq!(wallet_is(lucia, true, now), Wallet::Same);
        assert_eq!(observe_both(12_345, 500), (Seen::Same, Seen::Same));
        assert_eq!((take_spent(now), take_spent_in(Acct::Bank, now)), (None, None));
        // What was spent before the change and not sent yet stays spent, once.
        assert_eq!(observe_both(12_000, 500).0, Seen::Spent(345));
        assert_eq!(wallet_is(jason, true, now), Wallet::Other);
        assert_eq!(take_apply(now), Some(12_000));
        assert_eq!((take_spent(now), take_spent(now)), (Some(345), None));
        // A wallet that lost its cash item: the third reading in a row is a real one, and only then.
        start();
        assert_eq!([(); 3].map(|_| wallet_is(lucia, false, t1)), [Wallet::Loading, Wallet::Loading, Wallet::Same]);
        start();
        assert_eq!(wallet_is(lucia, false, t1), Wallet::Loading);
        assert_eq!(wallet_is(lucia, true, t1), Wallet::Same);
        assert_eq!(wallet_is(lucia, false, t1), Wallet::Loading, "counted anew");
        // Another lead with no cash at all: the bank is still set there.
        start();
        assert_eq!([(); 3].map(|_| wallet_is(jason, false, t1)), [Wallet::Loading, Wallet::Loading, Wallet::Other]);
        assert_eq!((take_spent(t1), take_apply_in(Acct::Bank, t1)), (None, Some(500)));
        reset();
    }

    /// The coordinator's rule, 23.12: none of these sends the server a `spent` or a `spent_bank`, nor
    /// changes a sum by a dollar. A pass a second as `rp_money` makes them; the game's side in `game`.
    #[test]
    fn a_lead_change_a_death_a_reconnect_and_leaving_send_no_spent_and_change_no_sum() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let mut now = Instant::now();
        // One pass: what it sends (`spent`, `spent_bank`), the server's sums written where due.
        let pass = |who: u64, game: &mut (i64, i64), now: &mut Instant| {
            *now += Duration::from_secs(1);
            reading(who, true, game.0, game.1, *now);
            if let Some(n) = take_apply(*now) {
                game.0 = n;
                applied(n);
            }
            if let Some(n) = take_apply_in(Acct::Bank, *now) {
                game.1 = n;
                applied_in(Acct::Bank, n);
            }
            (take_spent(*now), take_spent_in(Acct::Bank, *now))
        };
        let sign_in = |now: Instant| {
            server(12_345, now);
            server_in(Acct::Bank, 56_789, now);
        };
        let (nothing, held) = ((None, None), (12_345, 56_789));
        sign_in(now);
        let mut lucia = (20_000, 997_000_004);
        for _ in 0..15 {
            assert_eq!((pass(1, &mut lucia, &mut now), lucia), (nothing, held), "signing in");
        }
        // The other lead with $1 and a bank of $4, and back two seconds later.
        let mut jason = (1, 4);
        for _ in 0..2 {
            assert_eq!((pass(2, &mut jason, &mut now), jason), (nothing, held), "the other lead");
        }
        for _ in 0..15 {
            assert_eq!((pass(1, &mut lucia, &mut now), lucia), (nothing, held), "the first lead again");
        }
        // Dead; the hospital takes $500 of the pocket and $1 000 of the bank as the player gets up.
        unsettle(now);
        lucia = (11_845, 55_789);
        for _ in 0..15 {
            assert_eq!((pass(1, &mut lucia, &mut now), lucia), (nothing, held), "after a death");
        }
        // The connection drops (`reset`), the game's own sums meanwhile, and in again.
        reset();
        lucia = (1, 4);
        assert_eq!((pass(1, &mut lucia, &mut now), lucia), (nothing, (1, 4)), "off the server nothing is touched");
        sign_in(now);
        for _ in 0..15 {
            assert_eq!((pass(1, &mut lucia, &mut now), lucia), (nothing, held), "in again");
        }
        // A purchase then is a purchase, in both.
        lucia = (12_300, 56_000);
        assert_eq!(pass(1, &mut lucia, &mut now), (Some(45), Some(789)));
        // Leaving with the save's own money back.
        reset();
        lucia = (20_000, 4);
        assert_eq!(pass(1, &mut lucia, &mut now), nothing, "out of the server");
        reset();
    }

    #[test]
    fn a_death_or_a_load_spends_nothing_and_a_purchase_after_it_does() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t0 = Instant::now();
        server(12_345, t0);
        assert_eq!(wallet_is(7, true, t0), Wallet::Other);
        take_apply(t0);
        applied(12_345);
        let dead = t0 + SETTLE * 3;
        assert_eq!(wallet_is(7, true, dead), Wallet::Same);
        unsettle(dead);
        // The same ped again, and the hospital took $500: the server's cash is set again.
        let up = dead + Duration::from_secs(5);
        assert_eq!(wallet_is(7, true, up), Wallet::Settling);
        assert!(hold(Acct::Cash, 11_845));
        assert_eq!((take_spent(up), take_apply(up)), (None, Some(12_345)));
        applied(12_345);
        let later = dead + SETTLE;
        assert_eq!(wallet_is(7, true, later), Wallet::Same);
        assert_eq!(observe(12_300), Seen::Spent(45));
        assert_eq!(take_spent(later), Some(45));
        reset();
    }

    #[test]
    fn the_games_own_sums_come_back_to_the_dollar_even_if_it_dropped_emptied_stacks() {
        let extra = vec![1_500_000i64; 665];
        assert_eq!(as_before(&[1, 1, 1, 1], &extra, 4, 665), (vec![1, 1, 1, 1], extra.clone()));
        // The game threw away what was emptied: the whole sum is still there, in the first.
        let (first, left) = as_before(&[1, 1, 1, 1], &extra, 4, 0);
        assert_eq!((first.iter().sum::<i64>(), left.len()), (4 + 665 * 1_500_000, 0));
        let (first, left) = as_before(&[20_000, 5], &[], 1, 2);
        assert_eq!((first, left), (vec![20_005], vec![0, 0]), "nothing new is made in stacks that were not there");
        assert_eq!(one_sum(4, 56_789).iter().sum::<i64>(), 56_789);
        assert_eq!(one_sum(1, 0), vec![1], "an emptied first stack is gone for good");
        assert_ne!(key(1, 2, false), key(0, 2, false), "each lead's wallet is kept on its own");
    }

    #[test]
    fn what_the_game_held_is_kept_whole_or_not_at_all() {
        let b = Before(vec![
            (key(0xDEA7_1BFA, 0x96F2_DE61, false), vec![20_000]),
            (key(0xD07C_7F8D, 0x96F2_DE61, false), vec![1]),
            (key(0, 0x545A_A73A, false), vec![1, 1, 1, 1]),
            (key(0, 0x545A_A73A, true), vec![1_500_000, 1_000_000]),
            (key(0, 0xA176_8710, false), vec![]),
        ]);
        assert_eq!(Before::read(&b.text()), Some(b.clone()));
        let cut = b.text().replace("end\n", "");
        assert_eq!(Before::read(&cut), None, "written half");
        assert_eq!(Before::read(""), None);
        assert_eq!(Before::read("00000000.96F2DE61=-5\nend\n"), None);
        assert_ne!(Before::file(Some("rp")), Before::file(Some("")), "the RP saves' money never reaches single player's");
        assert_ne!(Before::file(Some("")), Before::file(None));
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
