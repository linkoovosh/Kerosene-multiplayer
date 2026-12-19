//! LinkoArts: the fiber's side of going into a home (`crate::indoors`): the server's `teleport`
//! with `hold` puts the player on a floor that may be far away and not in memory yet. The player is
//! kept still over it while its collision is asked for, then stood on the floor, turned and let go
//! (put there at once, one falls through rooms that are not there yet: the owner's «под
//! текстурами»).

use super::*;

const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5F_CC36_F5C8_DF0E;
const HAS_COLLISION_LOADED_AROUND_ENTITY: u64 = 0xAD46_30A3_414E_9FF6;

/// The ped's origin over its feet, m.
const LIFT: f32 = 1.0;
/// The floor is looked for from this far over the point, and taken when this near it, m.
const LOOK_FROM: f32 = 1.2;
const FLOOR_NEAR: f32 = 1.6;
/// Not let go sooner than this, nor held longer than that.
const HOLD_LEAST: Duration = Duration::from_millis(600);
const HOLD_MOST: Duration = Duration::from_secs(9);
/// The floor found this long in a row: it is there.
const STEADY: Duration = Duration::from_millis(250);

struct Held {
    at: crate::indoors::Hold,
    since: Instant,
    floor_since: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Enter {
    held: Option<Held>,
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
            let over = [at.p[0], at.p[1], at.p[2] + LIFT];
            unsafe {
                freeze(hook, ped, true);
                place(hook, ped, over);
            }
            log_line(hook, &format!("enter: held at {:.1} {:.1} {:.1} ({}) until its floor is there", at.p[0], at.p[1], at.p[2], at.name));
            self.held = Some(Held { at, since: now, floor_since: None });
            return;
        }
        let Some(h) = self.held.as_mut() else { return };
        let p = h.at.p;
        let [xy, z] = pack(p);
        unsafe { call(hook, REQUEST_COLLISION_AT_COORD, &[xy, z]) };
        // Kept over the point (a frozen ped does not fall, but the game may nudge it).
        unsafe { place(hook, ped, [p[0], p[1], p[2] + LIFT]) };
        let loaded = (unsafe { cell(hook, HAS_COLLISION_LOADED_AROUND_ENTITY, &ped.cells()) }) & 0xFF != 0;
        let floor = unsafe { ground_from(hook, p, p[2] + LOOK_FROM) }.filter(|g| (g - p[2]).abs() <= FLOOR_NEAR);
        let held = now.duration_since(h.since);
        match (loaded, floor) {
            (true, Some(_)) => {
                h.floor_since.get_or_insert(now);
            }
            _ => h.floor_since = None,
        }
        let steady = h.floor_since.is_some_and(|t| now.duration_since(t) >= STEADY);
        if held < HOLD_LEAST || (!steady && held < HOLD_MOST) {
            unsafe { text(hook, "Загрузка…", 0.5, 0.46, 0.03, ink::TEXT, 1) };
            return;
        }
        let stand = floor.unwrap_or(p[2]) + LIFT;
        unsafe {
            place(hook, ped, [p[0], p[1], stand]);
            if let Some(deg) = h.at.h {
                let [a, b] = ped.cells();
                call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(deg.to_radians().to_bits())]);
            }
            freeze(hook, ped, false);
        }
        let how = match (steady, floor) {
            (true, Some(g)) => format!("the floor at {g:.2}"),
            (false, Some(g)) => format!("the floor at {g:.2}, its collision not said to be in after {} ms", held.as_millis()),
            (_, None) => format!("no floor found after {} ms: put at the server's height", held.as_millis()),
        };
        log_line(hook, &format!("enter: let go at {:.1} {:.1} {:.2} ({how})", p[0], p[1], stand));
        self.held = None;
    }
}
