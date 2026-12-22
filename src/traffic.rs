//! LinkoArts: the street's share of the game's own traffic on an RP server (the owner, 22.12: «в РП
//! порезать трафик машин, оставить 10 %»). The server says it in `welcome.rp.traffic_pct` (0–100;
//! server-core's `[rp] traffic_pct`, 10 by default) and, for the parked cars, `parked_pct` (100: the
//! game's own). A server that says nothing (an older one, the free online): the game's own traffic.
//!
//! The fiber's side is `game/traffic_act.rs`: each frame the game's two traffic multipliers held at
//! the share (the host's street is what its clients see; a client's own street, away from the host's,
//! the same), and for two minutes after the way in (the share first known) the street's random cars over
//! the share taken off one by one, far from every player and off the screen. What this file keeps:
//! the share and the plan of that trimming.

use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The share of the moving traffic, and of the parked cars when it is set below all of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Share {
    pub traffic: f32,
    pub parked: Option<f32>,
}

static SHARE: Mutex<Option<Share>> = Mutex::new(None);
/// The part of the circle around this player where this game is the nearest (world-sync's shared
/// street, owned by place, sets it each frame): 1.0 alone, about 0.5 for two side by side, 0.0
/// indoors. The bits of an `f32`; 1.0 until it is said.
static PLACE: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// How long after the way in the street is trimmed, and how often a car goes.
pub const TRIM_FOR: Duration = Duration::from_secs(120);
pub const TRIM_EVERY: Duration = Duration::from_millis(1500);
/// A car is taken off only this far from every player, metres.
pub const FAR_M: f32 = 150.0;
/// The street counted around the player, metres.
pub const RADIUS_M: f32 = 250.0;

/// The share a `welcome` says (`None`: the game's own).
pub fn from_welcome(payload: Option<&Value>) -> Option<Share> {
    let rp = payload?.get("rp")?;
    let pct = |k: &str| rp.get(k).and_then(Value::as_f64).map(|p| (p.clamp(0.0, 100.0) / 100.0) as f32);
    let traffic = pct("traffic_pct")?;
    Some(Share { traffic, parked: pct("parked_pct").filter(|p| *p < 1.0) })
}

/// `welcome`: the server's share, or none.
pub fn welcome(payload: Option<&Value>) {
    let share = from_welcome(payload);
    if let Ok(mut s) = SHARE.lock() {
        *s = share;
    }
}

pub fn share() -> Option<Share> {
    SHARE.lock().ok().and_then(|s| *s)
}

/// `[rp]` of status.ini for F10 (the windows' session, 22.12): `traffic_pct=<0–100>` while the
/// server's share is held; no line at all without one (an older server, out of the lobby: `0`
/// would mean no cars). With it larp holds its own `traffic_density` at 1.0 (moving and parked
/// alike), so the share is not multiplied by the player's setting.
pub fn rp_keys() -> String {
    share().map_or(String::new(), |s| format!("traffic_pct={:.0}\n", s.traffic * 100.0))
}

/// world-sync's way in (22.12), each pass of the mod's fiber: this game's part of the street around
/// its player, 0.0–1.0 (1.0 with no shared street: an older server, `--street off`; 0.0 beside an
/// older mod that owns the street). Without it two players side by side would each draw a full
/// street, twice the traffic. Kept within 0..1; not a number is 1.0.
pub fn set_place(part: f32) {
    let part = if part.is_nan() { 1.0 } else { part.clamp(0.0, 1.0) };
    PLACE.store(part.to_bits(), Ordering::Release);
}

pub fn place() -> f32 {
    f32::from_bits(PLACE.load(Ordering::Acquire))
}

/// What this game holds this frame. Moving cars: the server's share times the place (no share, off
/// RP: the place alone when below 1.0, the game's own at 1.0). Parked cars stand where the game puts
/// them, and world-sync takes the extra ones off on the other side: not times the place, only zero at
/// zero; else as the server says.
pub fn held(share: Option<Share>, place: f32) -> Option<Share> {
    let none = place <= 0.0;
    match share {
        Some(s) => Some(Share { traffic: s.traffic * place, parked: if none { Some(0.0) } else { s.parked } }),
        None if place < 1.0 => Some(Share { traffic: place, parked: none.then_some(0.0) }),
        None => None,
    }
}

/// When to trim and how far: a window after the way in (or a new share); its first count of the
/// street's random cars, times the share, is what is kept.
#[derive(Debug, Default)]
pub struct Plan {
    role: Option<String>,
    share: Option<Share>,
    window: Option<Instant>,
    next: Option<Instant>,
    target: Option<usize>,
    /// What this window took off.
    pub taken: usize,
}

impl Plan {
    /// Looks at the role and the share each frame: the share first known (the way in) or changed
    /// opens a window. A change of host does not: every game here already held the share (or, on
    /// the host's street, zero), so the street is at it, and trimming it again would take the share
    /// of the share.
    pub fn watch(&mut self, role: &str, share: Option<Share>, now: Instant) {
        let fresh = self.share != share;
        self.role = Some(role.to_string());
        self.share = share;
        if fresh && share.is_some() {
            self.window = Some(now);
            self.next = Some(now);
            self.target = None;
            self.taken = 0;
        }
    }

    /// Whether the street is to be counted now.
    pub fn due(&self, now: Instant) -> bool {
        match (self.window, self.next) {
            (Some(w), Some(next)) => now < w + TRIM_FOR && now >= next,
            _ => false,
        }
    }

    /// The window is over: what it took and kept, once (then `None`).
    pub fn ended(&mut self, now: Instant) -> Option<(usize, Option<usize>)> {
        let w = self.window?;
        if now < w + TRIM_FOR {
            return None;
        }
        self.window = None;
        Some((self.taken, self.target))
    }

    /// `count` random cars on the street now: whether one goes.
    pub fn step(&mut self, now: Instant, count: usize) -> bool {
        self.next = Some(now + TRIM_EVERY);
        let Some(share) = self.share else { return false };
        let target = *self.target.get_or_insert_with(|| (count as f32 * share.traffic).ceil() as usize);
        count > target
    }

    pub fn took(&mut self) {
        self.taken += 1;
    }
}

/// A random car of the street as the fiber found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Car {
    pub at: [f32; 3],
    pub on_screen: bool,
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The car to take off: the farthest from this player of those off the screen and at least
/// [`FAR_M`] from every player.
pub fn pick(cars: &[Car], me: [f32; 3], others: &[[f32; 3]]) -> Option<usize> {
    cars.iter()
        .enumerate()
        .filter(|(_, c)| !c.on_screen && flat(c.at, me) >= FAR_M && others.iter().all(|o| flat(c.at, *o) >= FAR_M))
        .max_by(|a, b| flat(a.1.at, me).total_cmp(&flat(b.1.at, me)))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_share_is_the_servers_and_none_from_an_older_one() {
        let w = json!({ "rp": { "traffic_pct": 10, "parked_pct": 100 } });
        assert_eq!(from_welcome(Some(&w)), Some(Share { traffic: 0.1, parked: None }));
        let w = json!({ "rp": { "traffic_pct": 250, "parked_pct": 40 } });
        assert_eq!(from_welcome(Some(&w)), Some(Share { traffic: 1.0, parked: Some(0.4) }));
        assert_eq!(from_welcome(Some(&json!({ "rp": { "traffic_pct": 0 } }))), Some(Share { traffic: 0.0, parked: None }));
        // An older server (no field), the free online (no `rp`), no welcome: the game's own.
        assert_eq!(from_welcome(Some(&json!({ "rp": { "slots": 1 } }))), None);
        assert_eq!(from_welcome(Some(&json!({ "mode": "free" }))), None);
        assert_eq!(from_welcome(None), None);
    }

    #[test]
    fn the_way_in_trims_to_the_share_once_and_a_new_host_keeps_it() {
        let t0 = Instant::now();
        let share = Some(Share { traffic: 0.1, parked: None });
        let mut p = Plan::default();
        // No share (an older server): nothing to do, ever.
        p.watch("host", None, t0);
        assert!(!p.due(t0));
        // The way in: 40 cars, 4 kept.
        p.watch("host", share, t0);
        assert!(p.due(t0));
        assert!(p.step(t0, 40));
        p.took();
        assert!(!p.due(t0 + Duration::from_millis(100)), "one at a time");
        let t1 = t0 + TRIM_EVERY;
        assert!(p.due(t1) && p.step(t1, 39));
        assert!(!p.step(t1 + TRIM_EVERY, 4), "the share is kept");
        // The same host each frame: no new window.
        p.watch("host", share, t1);
        assert_eq!(p.taken, 1);
        // Two minutes on: over, said once.
        let end = t0 + TRIM_FOR;
        assert!(!p.due(end));
        assert_eq!(p.ended(end), Some((1, Some(4))));
        assert_eq!(p.ended(end), None);
        // Another host: the share is the same, the street already at it: no new window.
        p.watch("client", share, end);
        assert!(!p.due(end));
        p.watch("host", share, end + TRIM_EVERY);
        assert!(!p.due(end + TRIM_EVERY));
        // The server's share changed (a new server): a new window, counted afresh.
        let half = Some(Share { traffic: 0.5, parked: None });
        p.watch("host", half, end + TRIM_EVERY);
        assert!(p.due(end + TRIM_EVERY));
        assert!(p.step(end + TRIM_EVERY, 2), "1 of 2 kept: one goes");
        assert!(!p.step(end + TRIM_EVERY * 2, 1));
        // Off the RP server: nothing.
        let mut q = Plan::default();
        q.watch("host", None, end);
        assert!(!q.due(end) && !q.step(end, 50));
    }

    #[test]
    fn f10_is_told_the_servers_share_and_nothing_without_one() {
        welcome(Some(&json!({ "rp": { "traffic_pct": 10, "parked_pct": 100 } })));
        assert_eq!(rp_keys(), "traffic_pct=10\n");
        welcome(Some(&json!({ "rp": { "traffic_pct": 0 } })));
        assert_eq!(rp_keys(), "traffic_pct=0\n");
        welcome(Some(&json!({ "rp": { "slots": 1 } })));
        assert_eq!(rp_keys(), "", "an older server: no line");
        welcome(None);
        assert_eq!(rp_keys(), "");
    }

    #[test]
    fn the_moving_share_is_the_servers_times_the_place_and_the_parked_only_at_none() {
        let s = Some(Share { traffic: 0.1, parked: None });
        let low = Some(Share { traffic: 0.1, parked: Some(0.5) });
        // Alone (1.0): the server's share, the parking as the server says.
        assert_eq!(held(s, 1.0), s);
        assert_eq!(held(low, 1.0), low);
        // Two side by side (about half each): half the share each, the parking untouched.
        assert_eq!(held(s, 0.5), Some(Share { traffic: 0.05, parked: None }));
        assert_eq!(held(low, 0.5), Some(Share { traffic: 0.05, parked: Some(0.5) }));
        // Indoors (0.0): nothing moving, nothing parked.
        assert_eq!(held(s, 0.0), Some(Share { traffic: 0.0, parked: Some(0.0) }));
        // Off RP (no share): the place alone below 1.0, the game's own at 1.0.
        assert_eq!(held(None, 1.0), None);
        assert_eq!(held(None, 0.5), Some(Share { traffic: 0.5, parked: None }));
        assert_eq!(held(None, 0.0), Some(Share { traffic: 0.0, parked: Some(0.0) }));
        // The way in from world-sync: 1.0 until it says, kept within 0..1, nonsense is 1.0.
        assert_eq!(place(), 1.0);
        set_place(0.4);
        assert_eq!(place(), 0.4);
        set_place(-2.0);
        assert_eq!(place(), 0.0);
        set_place(7.0);
        assert_eq!(place(), 1.0);
        set_place(f32::NAN);
        assert_eq!(place(), 1.0);
        // A change of place opens no window: the neighbour's street is already at the share.
        let t0 = Instant::now();
        let mut p = Plan::default();
        p.watch("host", s, t0);
        let end = t0 + TRIM_FOR;
        let _ = p.ended(end);
        set_place(0.5);
        p.watch("host", s, end);
        assert!(!p.due(end));
        set_place(1.0);
    }

    #[test]
    fn a_car_goes_only_off_the_screen_and_far_from_every_player() {
        let me = [0.0, 0.0, 0.0];
        let cars = vec![
            Car { at: [100.0, 0.0, 0.0], on_screen: false },
            Car { at: [240.0, 0.0, 0.0], on_screen: true },
            Car { at: [0.0, 200.0, 0.0], on_screen: false },
            Car { at: [0.0, -230.0, 0.0], on_screen: false },
        ];
        assert_eq!(pick(&cars, me, &[]), Some(3));
        // Another player stands by the farthest: the next.
        assert_eq!(pick(&cars, me, &[[0.0, -200.0, 0.0]]), Some(2));
        assert_eq!(pick(&cars[..2], me, &[]), None);
    }
}
