//! LinkoArts: the fiber's side of going into a home (`crate::indoors`): the server's `teleport`
//! with `hold` puts the player on a floor that may be far away and not in memory yet. The player is
//! kept still over it while its collision is asked for, then stood on the floor, turned and let go
//! (put there at once, one falls through rooms that are not there yet: the owner's «под
//! текстурами»).

use super::*;

const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5F_CC36_F5C8_DF0E;
const HAS_COLLISION_LOADED_AROUND_ENTITY: u64 = 0xAD46_30A3_414E_9FF6;
/// `INTERIOR::` of 1.0.2.1 (VISE's `interiors-props-timecycles-1.0.2.1.md`): the rooms at a point
/// (a packed vector), kept in memory while one is in them, and whether they are ready.
const GET_INTERIOR_AT_COORDS: u64 = 0xA3B9_6F8F_322C_9361;
const PIN_INTERIOR_IN_MEMORY: u64 = 0x4097_FE97_42C2_CC15;
const UNPIN_INTERIOR: u64 = 0x7EB0_9FAA_F802_E5F4;
const IS_INTERIOR_READY: u64 = 0x2BA2_4037_6BEA_9F2D;

/// The ped's origin over its feet, m.
const LIFT: f32 = 1.0;
/// The floor is looked for from this far over the point, and taken when this near it, m.
const LOOK_FROM: f32 = 1.2;
const FLOOR_NEAR: f32 = 1.6;
/// Not let go sooner than this, nor held longer than that.
const HOLD_LEAST: Duration = Duration::from_millis(600);
const HOLD_MOST: Duration = Duration::from_secs(9);
/// No ground at all this long: the player goes back where they stood, never under the map (21.12).
const HOLD_GIVE_UP: Duration = Duration::from_secs(30);
/// After letting go: watched this long, and put back on the ground if sunk this far under it.
const WATCH: Duration = Duration::from_secs(4);
const SUNK: f32 = 2.0;
const RESCUES: u8 = 3;
/// The floor found this long in a row: it is there.
const STEADY: Duration = Duration::from_millis(250);

struct Held {
    at: crate::indoors::Hold,
    /// Where the player stood before: where they go back to if no ground is ever found.
    from: [f32; 3],
    since: Instant,
    floor_since: Option<Instant>,
    /// The rooms at the point, once the game says which.
    rooms: i32,
}

#[derive(Default)]
pub(super) struct Enter {
    held: Option<Held>,
    /// Let go on this ground: watched until then, put back on it if sunk (and how many times).
    watch: Option<([f32; 3], Instant, u8)>,
    /// The rooms kept in memory for the player who is in them.
    pinned: i32,
}

static ENTER: Mutex<Option<Enter>> = Mutex::new(None);

/// Each pass of the fiber, with the player's ped.
pub(super) unsafe fn tick(hook: &Hook, ped: Entity, now: Instant) {
    if let Ok(mut e) = ENTER.lock() {
        unsafe { e.get_or_insert_with(Enter::default).tick(hook, ped, now) };
    }
}

unsafe fn freeze(hook: &Hook, e: Entity, on: bool) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, u64::from(on)]) };
}

impl Enter {
    unsafe fn tick(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if !ped.valid() {
            return;
        }
        if let Some(at) = crate::indoors::take_hold() {
            let from = unsafe { coords(hook, ped) };
            let over = [at.p[0], at.p[1], at.p[2] + LIFT];
            unsafe {
                freeze(hook, ped, true);
                place(hook, ped, over);
            }
            log_line(hook, &format!("enter: held at {:.1} {:.1} {:.1} ({}) until its floor is there", at.p[0], at.p[1], at.p[2], at.name));
            // The rooms one was in before are let go of.
            if self.pinned != 0 {
                unsafe { call(hook, UNPIN_INTERIOR, &[self.pinned as u32 as u64]) };
                self.pinned = 0;
            }
            self.held = Some(Held { at, from, since: now, floor_since: None, rooms: 0 });
            self.watch = None;
            return;
        }
        // Just let go: never left sunk under the ground it was put on.
        if self.held.is_none() {
            if let Some((stand, until, rescues)) = self.watch {
                let z = unsafe { coords(hook, ped) }[2];
                if z < stand[2] - LIFT - SUNK && rescues < RESCUES {
                    unsafe { place(hook, ped, stand) };
                    log_line(hook, &format!("enter: sank to {z:.1} under the ground at {:.2}: put back on it", stand[2] - LIFT));
                    self.watch = Some((stand, now + WATCH, rescues + 1));
                } else if now >= until {
                    self.watch = None;
                }
            }
            return;
        }
        let Some(h) = self.held.as_mut() else { return };
        let p = h.at.p;
        let [xy, z] = pack(p);
        unsafe { call(hook, REQUEST_COLLISION_AT_COORD, &[xy, z]) };
        // Kept over the point (a frozen ped does not fall, but the game may nudge it).
        unsafe { place(hook, ped, [p[0], p[1], p[2] + LIFT]) };
        // Rooms there: kept in memory, and waited for.
        if h.rooms == 0 {
            let [rxy, rz] = pack([p[0], p[1], p[2] + LIFT]);
            h.rooms = (unsafe { cell(hook, GET_INTERIOR_AT_COORDS, &[rxy, rz]) }) as u32 as i32;
            if h.rooms != 0 {
                unsafe { call(hook, PIN_INTERIOR_IN_MEMORY, &[h.rooms as u32 as u64]) };
                self.pinned = h.rooms;
                log_line(hook, &format!("enter: rooms {} there, kept in memory", h.rooms));
            }
        }
        let rooms_ready = h.rooms == 0 || (unsafe { cell(hook, IS_INTERIOR_READY, &[h.rooms as u32 as u64]) }) & 0xFF != 0;
        let loaded = rooms_ready && (unsafe { cell(hook, HAS_COLLISION_LOADED_AROUND_ENTITY, &ped.cells()) }) & 0xFF != 0;
        // The floor at the point (a home's rooms), else the topmost ground from the sky (a street
        // where the server or a test gave no height: z 0, 21.12).
        let near = unsafe { ground_from(hook, p, p[2] + LOOK_FROM) };
        let sky = unsafe { ground_from(hook, p, SKY) };
        let floor = landing(p[2], near, sky);
        let held = now.duration_since(h.since);
        match (loaded, floor) {
            (true, Some(_)) => {
                h.floor_since.get_or_insert(now);
            }
            _ => h.floor_since = None,
        }
        let steady = h.floor_since.is_some_and(|t| now.duration_since(t) >= STEADY);
        // No ground yet: held on (never let go under the map), and after long enough put back where
        // the player stood before.
        if held < HOLD_LEAST || (!steady && held < HOLD_MOST) || (floor.is_none() && held < HOLD_GIVE_UP) {
            // Only where there is nothing to see yet (the owner, 22.12: it was over the character in a street).
            if !rooms_ready {
                unsafe { text(hook, "Загрузка…", 0.5, 0.46, 0.03, ink::TEXT, 1) };
            }
            return;
        }
        let Some(ground) = floor else {
            let back = h.from;
            unsafe {
                place(hook, ped, back);
                freeze(hook, ped, false);
            }
            log_line(hook, &format!("enter: no ground at {:.1} {:.1} after {} ms: put back where the player stood ({:.1} {:.1} {:.1})", p[0], p[1], held.as_millis(), back[0], back[1], back[2]));
            self.held = None;
            return;
        };
        let stand = ground + LIFT;
        unsafe {
            place(hook, ped, [p[0], p[1], stand]);
            if let Some(deg) = h.at.h {
                let [a, b] = ped.cells();
                call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(deg.to_radians().to_bits())]);
            }
            freeze(hook, ped, false);
        }
        let how = if steady {
            format!("the ground at {ground:.2}")
        } else {
            format!("the ground at {ground:.2}, its collision not said to be in after {} ms", held.as_millis())
        };
        log_line(hook, &format!("enter: let go at {:.1} {:.1} {:.2} ({how})", p[0], p[1], stand));
        self.watch = Some(([p[0], p[1], stand], now + WATCH, 0));
        self.held = None;
    }
}

/// Where to stand for a held move to `z`: the floor near the point (a home's rooms, within
/// [`FLOOR_NEAR`]), else the topmost ground from the sky when the point is not over it (a street
/// asked for at z 0); `None`: no ground known there yet, never a height with nothing under it.
fn landing(z: f32, near: Option<f32>, sky: Option<f32>) -> Option<f32> {
    near.filter(|g| (g - z).abs() <= FLOOR_NEAR).or(sky.filter(|g| *g > z - FLOOR_NEAR))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 21.12: hold to (x, y, 0) in the city left the player at z 1 under the street and the next
    /// autosave failed. The street's ground from the sky is taken; a home's floor near the point
    /// wins over the roof above it; with no ground known the player is not let go there.
    #[test]
    fn a_held_move_lands_on_ground_never_under_it() {
        assert_eq!(landing(0.0, None, Some(2.34)), Some(2.34), "the street, asked for at z 0");
        assert_eq!(landing(30.0, Some(30.1), Some(55.0)), Some(30.1), "a home's floor under its roof");
        assert_eq!(landing(0.0, None, None), None, "nothing known: held, then put back");
        assert_eq!(landing(40.0, None, Some(2.0)), None, "the ground far under a floor not in yet: waited for");
    }
}
