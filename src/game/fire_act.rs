//! LinkoArts: the RP server's fires in the world (`crate::fire`; the owner, 15.12: «пожары в мире:
//! если игра умеет поджигать или тушить — работают по-настоящему»).
//!
//! The game can both: `FIRE::START_SCRIPT_FIRE` lights a flame (Kerosene's trainer lights one
//! where a bullet hits, `weapons.cpp`), `FIRE::STOP_FIRE_IN_RANGE` puts out what burns round a
//! point (Kerosene's `world.cpp`), `FIRE::GET_NUMBER_OF_FIRES_IN_RANGE` counts.  So a fire of the
//! server's burns for real on every game that is within [`LIT_RANGE`] of it:
//!
//! * its flames ([`crate::fire::flames_for`] of what is left, at [`crate::fire::flame_points`]) are
//!   lit, looked at every [`CHECK_EVERY`] and lit again when the game let one die;
//! * as it shrinks its outer flames are put out, and when it is gone all that burns there is;
//! * the driver of a fire engine ([`ENGINE`]) holding the trigger within [`HOSE_REACH`] pours water
//!   on it (`fire_douse how: "hose"`, once a second); a flame that died while water was poured is
//!   counted too (`how: "flame"`): the engine's own water put it out;
//! * what the game lit by itself (a burning car, a bottle thrown) with no fire of the server's
//!   near is told to the server (`fire_seen`), which makes a fire of it.
//!
//! Not checked in game (the coordinator does): how wide one script flame is and whether it
//! spreads; whether the engine's cannon is a weapon `IS_PED_SHOOTING` answers for (the left mouse
//! button is read besides); what `GET_CLOSEST_FIRE_POS` writes (a place far from this player is
//! not believed, this player's own is sent).

use super::*;

/// `FIRE::START_SCRIPT_FIRE` (pos, f32, any, f32, i32) → the fire. Kerosene's `weapons.cpp` calls
/// it with `(at, 25.0, 0, 1.0, 0)`.
const START_SCRIPT_FIRE: u64 = 0xFBAF_C777_947C_9E81;
/// `FIRE::STOP_FIRE_IN_RANGE` (pos, radius). Kerosene's `world.cpp`.
const STOP_FIRE_IN_RANGE: u64 = 0x42BD_E8F7_24C7_0DB8;
/// `FIRE::GET_NUMBER_OF_FIRES_IN_RANGE` (pos, radius) → i32.
const GET_NUMBER_OF_FIRES_IN_RANGE: u64 = 0x0519_E1F7_069E_8439;
/// `FIRE::GET_CLOSEST_FIRE_POS` (out*, pos) → bool.
const GET_CLOSEST_FIRE_POS: u64 = 0x80BB_7D9E_49B9_049A;

/// The fire engine (`firetruk2`, the game's only one), whose driver pours water.
const ENGINE: &str = "firetruk2";
/// Flames are kept this near; farther they are put out here (the game keeps none so far anyway).
const LIT_RANGE: f32 = 150.0;
const LIT_SLACK: f32 = 30.0;
/// How often the server's list is laid over what burns here.
const SYNC_EVERY: Duration = Duration::from_millis(500);
/// How often each flame is looked at, and how near a flame counts as it.
const CHECK_EVERY: Duration = Duration::from_secs(4);
const FLAME_NEAR: f32 = 4.0;
/// A flame put out here when its fire shrinks: all that burns this near its point.
const FLAME_OUT: f32 = 4.5;
/// A flame is not counted as put out sooner after it was lit.
const FLAME_YOUNG: Duration = Duration::from_secs(3);
/// The engine's water reaches this far from the fire's middle (the server's `HOSE_M`).
const HOSE_REACH: f32 = 45.0;
const HOSE_EVERY: Duration = Duration::from_secs(1);
/// Water poured this lately counts for a flame that died.
const HOSE_FRESH: Duration = Duration::from_secs(3);
/// The game burning by itself: looked for this near, this often; told to the server when it burns
/// for [`SEEN_FOR`], once in [`SEEN_AGAIN`]; not within [`SEEN_CLEAR`] of a fire of the server's,
/// nor for [`ENDED_FOR`] where one has just been put out.
const SEEN_NEAR: f32 = 25.0;
const SEEN_EVERY: Duration = Duration::from_secs(3);
const SEEN_FOR: Duration = Duration::from_secs(3);
const SEEN_AGAIN: Duration = Duration::from_secs(30);
const SEEN_CLEAR: f32 = 90.0;
const ENDED_FOR: Duration = Duration::from_secs(90);
/// The bar («Пожар: 60 %») is drawn this near the fire's edge.
const BAR_RANGE: f32 = 60.0;

struct Flame {
    p: [f32; 3],
    lit: Instant,
}

struct Lit {
    id: String,
    name: String,
    at: [f32; 2],
    z: f32,
    radius: f32,
    flames: Vec<Flame>,
    checked: Instant,
}

#[derive(Default)]
pub(super) struct FireAct {
    lit: Vec<Lit>,
    next_sync: Option<Instant>,
    /// The engine's model, once known (`0`: the game has none by that name).
    engine: Option<u64>,
    next_hose: Option<Instant>,
    hosed: Option<Instant>,
    hosing: Option<String>,
    next_seen: Option<Instant>,
    burning_since: Option<Instant>,
    told: Option<Instant>,
    /// Where a fire was put out lately.
    ended: Vec<([f32; 2], Instant)>,
}

fn flat(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn bits(v: f32) -> u64 {
    u64::from(v.to_bits())
}

unsafe fn light(hook: &Hook, p: [f32; 3]) {
    let [xy, z] = pack(p);
    unsafe { call(hook, START_SCRIPT_FIRE, &[xy, z, bits(25.0), 0, bits(1.0), 0]) };
}

unsafe fn put_out(hook: &Hook, p: [f32; 3], r: f32) {
    let [xy, z] = pack(p);
    unsafe { call(hook, STOP_FIRE_IN_RANGE, &[xy, z, bits(r)]) };
}

unsafe fn burning(hook: &Hook, p: [f32; 3], r: f32) -> u32 {
    let [xy, z] = pack(p);
    let n = unsafe { cell(hook, GET_NUMBER_OF_FIRES_IN_RANGE, &[xy, z, bits(r)]) } as u32;
    // A count no game has is no count.
    if n > 4096 { 0 } else { n }
}

/// Where the game burns nearest to `me`, when it says so and the place is one to believe.
unsafe fn closest(hook: &Hook, me: [f32; 3]) -> Option<[f32; 3]> {
    #[repr(C, align(16))]
    struct Cells([f32; 4]);
    let mut out = Cells([f32::NAN; 4]);
    let [xy, z] = pack(me);
    let ok = unsafe { cell(hook, GET_CLOSEST_FIRE_POS, &[&mut out as *mut Cells as u64, xy, z]) } & 0xFF != 0;
    let p = [out.0[0], out.0[1], out.0[2]];
    (ok && believed(p, me)).then_some(p)
}

/// A place the game gave for its nearest fire: numbers, and near this player.
fn believed(p: [f32; 3], me: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite()) && flat([p[0], p[1]], me) <= SEEN_NEAR * 2.0 && (p[2] - me[2]).abs() <= 60.0
}

/// How far along the bar is and its words: what is left of the fire.
fn bar_of(name: &str, hp: i32) -> (f32, String) {
    let hp = hp.clamp(0, 100);
    let what = if name.is_empty() { "Пожар".to_string() } else { format!("Пожар: {name}") };
    (hp as f32 / 100.0, format!("{what} — {hp} %"))
}

impl FireAct {
    /// Everything lit here put out: the session is over, or the server has no RP.
    unsafe fn clear(&mut self, hook: &Hook) {
        for l in self.lit.drain(..) {
            unsafe { put_out(hook, [l.at[0], l.at[1], l.z], l.radius + 10.0) };
        }
        self.hosing = None;
        self.burning_since = None;
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() || !ped.valid() {
            if !self.lit.is_empty() {
                unsafe { self.clear(hook) };
            }
            return;
        }
        let me = unsafe { coords(hook, ped) };
        let (_, fires) = crate::fire::list();
        if self.next_sync.is_none_or(|t| now >= t) {
            self.next_sync = Some(now + SYNC_EVERY);
            unsafe { self.sync(hook, &fires, me, now) };
            unsafe { self.check(hook, me, now) };
        }
        unsafe { self.hose(hook, ped, &fires, me, now) };
        unsafe { self.seen(hook, &fires, me, now) };
        // The bar: the fire this player is at.
        if let Some((f, d)) = fires.iter().map(|f| (f, flat(f.at, me) - f.radius)).min_by(|a, b| a.1.total_cmp(&b.1))
            && d <= BAR_RANGE
        {
            let (part, words) = bar_of(&f.name, f.hp);
            let (left, top, width, height) = (0.38, 0.045, 0.24, 0.034);
            unsafe {
                rect(hook, left, top, width, height, ink::GLASS);
                rect(hook, left, top + height - 0.005, width * part, 0.005, if self.hosing.is_some() { ink::ACCENT } else { ink::WARN });
                text(hook, &words, left + width / 2.0, top + 0.006, 0.30, ink::TEXT, 1);
            }
        }
    }

    /// The server's list laid over what burns here: flames lit, put out, the fire gone.
    unsafe fn sync(&mut self, hook: &Hook, fires: &[crate::fire::Fire], me: [f32; 3], now: Instant) {
        // Gone from the list (put out, burnt out) or left far behind.
        let mut kept = Vec::new();
        for l in self.lit.drain(..) {
            let listed = fires.iter().any(|f| f.id == l.id);
            let far = flat(l.at, me) > LIT_RANGE + LIT_SLACK;
            if listed && !far {
                kept.push(l);
                continue;
            }
            unsafe { put_out(hook, [l.at[0], l.at[1], l.z], l.radius + 12.0) };
            if !listed {
                self.ended.push((l.at, now));
                log_line(hook, &format!("fire: out: {} ({}), all that burnt within {:.0} m put out", l.id, l.name, l.radius + 12.0));
            }
        }
        self.lit = kept;
        self.ended.retain(|(_, t)| now < *t + ENDED_FOR);
        for f in fires.iter().filter(|f| flat(f.at, me) <= LIT_RANGE) {
            let at = match self.lit.iter().position(|l| l.id == f.id) {
                Some(at) => at,
                None => {
                    // The ground there: the server's height, else what is under this player's.
                    let Some(z) = f.z.or_else(|| unsafe { ground_from(hook, [f.at[0], f.at[1], 0.0], me[2] + 30.0) }) else { continue };
                    self.lit.push(Lit { id: f.id.clone(), name: f.name.clone(), at: f.at, z, radius: f.radius, flames: Vec::new(), checked: now });
                    log_line(hook, &format!("fire: {} ({}) at ({:.0}, {:.0}, {z:.1}), {} % left", f.id, f.name, f.at[0], f.at[1], f.hp));
                    self.lit.len() - 1
                }
            };
            let l = &mut self.lit[at];
            l.radius = f.radius;
            let want = crate::fire::flames_for(f.hp);
            // Shrunk: its outer flames go.
            while l.flames.len() > want {
                if let Some(old) = l.flames.pop() {
                    unsafe { put_out(hook, old.p, FLAME_OUT) };
                    log_line(hook, &format!("fire: {}: a flame put out, {} left ({} %)", l.id, l.flames.len(), f.hp));
                }
            }
            // The points are the fire's first ones (its radius when it began is not known here;
            // they move little as it shrinks, and a flame already lit stays where it is).
            let points = crate::fire::flame_points(l.at, l.radius, want);
            while l.flames.len() < want {
                let q = points[l.flames.len()];
                let z = unsafe { ground_from(hook, [q[0], q[1], 0.0], l.z + 3.0) }.filter(|g| (g - l.z).abs() < 6.0).unwrap_or(l.z);
                let p = [q[0], q[1], z + 0.15];
                unsafe { light(hook, p) };
                l.flames.push(Flame { p, lit: now });
                log_line(hook, &format!("fire: lit: {} flame {} at ({:.1}, {:.1}, {:.1})", l.id, l.flames.len(), p[0], p[1], p[2]));
            }
        }
    }

    /// Each flame looked at: one the game let die is lit again; one that died under this player's
    /// water is counted for them first.
    unsafe fn check(&mut self, hook: &Hook, _me: [f32; 3], now: Instant) {
        let watered = self.hosed.is_some_and(|t| now < t + HOSE_FRESH);
        for l in self.lit.iter_mut().filter(|l| now >= l.checked + CHECK_EVERY) {
            l.checked = now;
            let mut counted = false;
            for (i, f) in l.flames.iter_mut().enumerate() {
                if now < f.lit + FLAME_YOUNG || unsafe { burning(hook, f.p, FLAME_NEAR) } > 0 {
                    continue;
                }
                if watered && !counted && self.hosing.as_deref() == Some(l.id.as_str()) {
                    counted = true;
                    crate::fire::douse(&l.id, "flame");
                    log_line(hook, &format!("fire: {}: flame {} died under the engine's water: counted", l.id, i + 1));
                }
                unsafe { light(hook, f.p) };
                f.lit = now;
            }
        }
    }

    /// The fire engine's water: its driver, the trigger held, a fire within reach.
    unsafe fn hose(&mut self, hook: &Hook, ped: Entity, fires: &[crate::fire::Fire], me: [f32; 3], now: Instant) {
        let near = fires.iter().map(|f| (f, flat(f.at, me))).filter(|(_, d)| *d <= HOSE_REACH).min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((f, d)) = near else {
            self.hosing = None;
            return;
        };
        if self.next_hose.is_some_and(|t| now < t) {
            return;
        }
        let engine = *self.engine.get_or_insert_with(|| crate::model::key(ENGINE));
        let car = unsafe { vehicle_in(hook, ped) }.filter(|c| engine != 0 && unsafe { cell(hook, id::GET_ENTITY_MODEL, &c.cells()) } == engine);
        let [a, b] = ped.cells();
        let trigger = (unsafe { GetAsyncKeyState(0x01) } as u16) & 0x8000 != 0 || unsafe { cell(hook, id::IS_PED_SHOOTING, &[a, b]) } & 0xFF != 0;
        if car.is_none() || !trigger {
            if self.hosing.take().is_some() {
                log_line(hook, "fire: hose off");
            }
            return;
        }
        self.next_hose = Some(now + HOSE_EVERY);
        self.hosed = Some(now);
        if self.hosing.as_deref() != Some(f.id.as_str()) {
            log_line(hook, &format!("fire: hose on {} from {d:.0} m", f.id));
            self.hosing = Some(f.id.clone());
        }
        crate::fire::douse(&f.id, "hose");
    }

    /// The game burning by itself, with no fire of the server's near: told to the server.
    unsafe fn seen(&mut self, hook: &Hook, fires: &[crate::fire::Fire], me: [f32; 3], now: Instant) {
        if self.next_seen.is_some_and(|t| now < t) {
            return;
        }
        self.next_seen = Some(now + SEEN_EVERY);
        let known = fires.iter().any(|f| flat(f.at, me) <= SEEN_CLEAR + f.radius) || self.ended.iter().any(|(at, _)| flat(*at, me) <= SEEN_CLEAR);
        if known || unsafe { burning(hook, me, SEEN_NEAR) } == 0 {
            self.burning_since = None;
            return;
        }
        let since = *self.burning_since.get_or_insert(now);
        if now < since + SEEN_FOR || self.told.is_some_and(|t| now < t + SEEN_AGAIN) {
            return;
        }
        self.told = Some(now);
        self.burning_since = None;
        let found = unsafe { closest(hook, me) };
        let at = found.unwrap_or(me);
        crate::fire::seen(at);
        log_line(hook, &format!("fire: seen: the game burns near ({:.0}, {:.0}, {:.1}){}: told to the server", at[0], at[1], at[2], if found.is_some() { "" } else { " (this player's place: the game named none to believe)" }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_says_what_is_left() {
        assert_eq!(bar_of("АЗС Xero, Салтон", 60), (0.6, "Пожар: АЗС Xero, Салтон — 60 %".to_string()));
        assert_eq!(bar_of("", 250), (1.0, "Пожар — 100 %".to_string()));
    }

    #[test]
    fn a_place_far_from_the_player_is_not_the_games_fire() {
        let me = [100.0, 100.0, 5.0];
        assert!(believed([110.0, 95.0, 6.0], me));
        assert!(!believed([0.0, 0.0, 0.0], me), "an empty cell");
        assert!(!believed([f32::NAN, 95.0, 6.0], me));
        assert!(!believed([110.0, 95.0, 400.0], me));
    }

    #[test]
    fn the_times_agree_with_the_servers() {
        // The server takes water once in 900 ms and a flame once in 1500 ms; a flame counts while
        // water was poured in the last 3 s.
        assert!(HOSE_EVERY >= Duration::from_millis(900));
        assert!(CHECK_EVERY >= Duration::from_millis(1500));
        assert!(HOSE_FRESH <= Duration::from_secs(3));
        assert!(SEEN_NEAR * 2.0 <= 80.0, "the server believes a place within 80 m of the player");
    }
}
