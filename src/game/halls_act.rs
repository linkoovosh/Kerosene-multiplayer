//! LinkoArts: the fiber's side of the RP's public buildings (`crate::halls`): their places taken
//! off the game's list of places kept from the player while the player is near, their doors
//! unlocked, their service doors locked unless the server opens them to this player.
//!
//! The way, as the coordinator found it (`помещения-РП-что-есть-22.12.md`; Open All Interiors' way,
//! not its code): only the places the server lists, only on the RP
//! (`_SET_UNAVAILABLE_CONTENT_LOCATION(hash, false)`, not put back when the RP is left: its state
//! before is not known, and single player is a new start; all of them at once broke the story); doors looked for only near the player, in a building's radius: an object,
//! then «is it a door» (`_IS_PROP_A_DOOR`: asking a non-door its door crashes the game), then its
//! door, unlocked (lock state 0, the access type the game's scripts use for «unlocked»). Every few
//! seconds near a building the log says where the player is and whether the game marks it outside
//! (`IS_COLLISION_MARKED_OUTSIDE`): for the run «залы». Not watched in game yet.

use super::*;

mod nid {
    pub const SET_UNAVAILABLE_CONTENT_LOCATION: u64 = 0x4FE6_BB85_FEA3_3ED6;
    pub const CREATE_ITEMSET: u64 = 0xCCDF_F9A5_5E50_E9F7;
    pub const IS_ITEMSET_VALID: u64 = 0xAC10_A389_2CF8_9A2E;
    pub const CLEAR_ITEMSET: u64 = 0xF641_1EB9_DF5B_40F1;
    pub const GET_ITEMSET_SIZE: u64 = 0x539F_E756_AA0D_1C8A;
    pub const GET_INDEXED_ITEM_IN_ITEMSET: u64 = 0xF054_89ED_D8A5_D1D3;
    pub const GET_ENTITIES_NEAR_POINT: u64 = 0xF9AC_E1E1_A64A_83B4;
    pub const GET_ENTITY_FROM_ITEM: u64 = 0x2B10_50F1_11FB_3F50;
    pub const IS_ENTITY_AN_OBJECT: u64 = 0x5C8A_0210_F5D8_5AB9;
    pub const IS_PROP_A_DOOR: u64 = 0xB462_B7D1_CCF5_FD3E;
    pub const GET_DOOR_FROM_ENTITY: u64 = 0x00D3_1BCE_4663_9701;
    pub const IS_LOCKED_DOOR: u64 = 0x3ADE_A79D_DF95_AD81;
    pub const SET_DOOR_LOCK_STATE: u64 = 0x1DE8_79FD_25AF_2169;
    pub const SET_DOOR_ACCESS_TYPE: u64 = 0x0D3F_1ADC_72DB_F7CB;
    pub const IS_COLLISION_MARKED_OUTSIDE: u64 = 0xAE81_DA4D_0D6E_C694;
}

/// The door access type the game's scripts use for «unlocked».
const ACCESS_UNLOCKED: u64 = 0xB2B8_414B;
/// Objects listed by `_GET_ENTITIES_NEAR_POINT` (Open All Interiors' finding).
const OBJECTS: u64 = 3;
/// A building's place is opened while the player is this near it (beyond its radius), m.
const OPEN_NEAR: f32 = 150.0;
/// Doors are looked for this often, this near the player, at most this many a scan.
const SCAN_EVERY: Duration = Duration::from_millis(1500);
const SCAN_RADII: [f32; 2] = [12.0, 5.0];
const MOST_SCANNED: i32 = 256;
/// What the log says near a building, this often.
const SAY_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct HallsAct {
    rp: bool,
    /// The places taken off the list (for the log: not put back).
    opened: Vec<u32>,
    set: u64,
    next_scan: Option<Instant>,
    next_say: Option<Instant>,
    ring: usize,
    /// Entities asked once: their door (0: none), for a minute.
    doors: HashMap<(u64, u64), u64>,
    doors_born: Option<Instant>,
    unlocked: u32,
}

impl HallsAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() {
            if self.rp {
                // The places are not put back blind: their state before is not known (a place the
                // story opened would be closed). Out of the RP to single player is a new start of
                // the game, which sets them anew (the coordinator, 22.12).
                crate::halls::reset();
                log_line(hook, &format!("halls: off the RP; {} places left open until the game starts again", self.opened.len()));
                *self = HallsAct::default();
            }
            return;
        }
        self.rp = true;
        if !ped.valid() {
            return;
        }
        let (_, list) = crate::halls::list();
        if list.is_empty() {
            return;
        }
        let me = unsafe { coords(hook, ped) };
        let flat = |a: [f32; 3]| (a[0] - me[0]).hypot(a[1] - me[1]);
        // The places near taken off the list, once each.
        for h in list.iter().filter(|h| flat(h.p) <= h.radius + OPEN_NEAR) {
            if let Some(c) = h.content
                && !self.opened.contains(&c)
            {
                unsafe { call(hook, nid::SET_UNAVAILABLE_CONTENT_LOCATION, &[u64::from(c), 0]) };
                self.opened.push(c);
                log_line(hook, &format!("halls: {} open to the player (place {c:#010X})", h.id));
            }
        }
        // The building the player is at.
        let Some(here) = list.iter().find(|h| h.walk && flat(h.p) <= h.radius) else { return };
        if self.next_say.is_none_or(|t| now >= t) {
            self.next_say = Some(now + SAY_EVERY);
            let [xy, z] = pack(me);
            let outside = unsafe { cell(hook, nid::IS_COLLISION_MARKED_OUTSIDE, &[xy, z]) } & 0xFF != 0;
            log_line(
                hook,
                &format!(
                    "halls: at {} ({:.1}, {:.1}, {:.1}), {}; doors unlocked so far {}",
                    here.id,
                    me[0],
                    me[1],
                    me[2],
                    if outside { "outside" } else { "inside" },
                    self.unlocked
                ),
            );
        }
        if self.next_scan.is_some_and(|t| now < t) {
            return;
        }
        self.next_scan = Some(now + SCAN_EVERY);
        unsafe { self.scan(hook, here, me, now) };
    }

    /// The doors near the player in building `h`: public ones unlocked, service ones as the server says.
    unsafe fn scan(&mut self, hook: &Hook, h: &crate::halls::Hall, me: [f32; 3], now: Instant) {
        if self.doors_born.is_none_or(|t| now.saturating_duration_since(t) > Duration::from_secs(60)) {
            self.doors.clear();
            self.doors_born = Some(now);
        }
        if self.set == 0 || unsafe { cell(hook, nid::IS_ITEMSET_VALID, &[self.set]) } & 0xFF == 0 {
            self.set = unsafe { cell(hook, nid::CREATE_ITEMSET, &[1]) };
            if self.set == 0 {
                return;
            }
        }
        let r = SCAN_RADII[self.ring % SCAN_RADII.len()];
        self.ring += 1;
        let [xy, z] = pack(me);
        unsafe {
            call(hook, nid::CLEAR_ITEMSET, &[self.set]);
            call(hook, nid::GET_ENTITIES_NEAR_POINT, &[xy, z, u64::from(r.to_bits()), self.set, OBJECTS]);
        }
        let n = (unsafe { cell(hook, nid::GET_ITEMSET_SIZE, &[self.set]) } as u32 as i32).clamp(0, MOST_SCANNED);
        for i in 0..n {
            let item = unsafe { cell(hook, nid::GET_INDEXED_ITEM_IN_ITEMSET, &[i as u64, self.set]) };
            if item == 0 {
                continue;
            }
            let e = unsafe { entity_of(hook, nid::GET_ENTITY_FROM_ITEM, &[item]) };
            if !e.valid() {
                continue;
            }
            let door = match self.doors.get(&(e.a, e.b)) {
                Some(d) => *d,
                None => {
                    let [a, b] = e.cells();
                    let object = unsafe { cell(hook, nid::IS_ENTITY_AN_OBJECT, &[a, b]) } & 0xFF != 0;
                    let is_door = object && unsafe { cell(hook, nid::IS_PROP_A_DOOR, &[a, b]) } & 0xFF != 0;
                    let d = if is_door { unsafe { cell(hook, nid::GET_DOOR_FROM_ENTITY, &[a, b]) } } else { 0 };
                    self.doors.insert((e.a, e.b), d);
                    d
                }
            };
            if door == 0 {
                continue;
            }
            let at = unsafe { coords(hook, e) };
            if (at[0] - h.p[0]).hypot(at[1] - h.p[1]) > h.radius {
                continue;
            }
            let locked = unsafe { cell(hook, nid::IS_LOCKED_DOOR, &[door]) } & 0xFF != 0;
            match crate::halls::service_door(h, at) {
                Some(false) if !locked => {
                    unsafe { call(hook, nid::SET_DOOR_LOCK_STATE, &[door, 1]) };
                    log_line(hook, &format!("halls: a service door of {} locked at ({:.1}, {:.1}, {:.1})", h.id, at[0], at[1], at[2]));
                }
                Some(false) => {}
                _ if locked => {
                    unsafe {
                        call(hook, nid::SET_DOOR_LOCK_STATE, &[door, 0]);
                        call(hook, nid::SET_DOOR_ACCESS_TYPE, &[door, ACCESS_UNLOCKED]);
                    }
                    self.unlocked += 1;
                    log_line(hook, &format!("halls: a door of {} unlocked at ({:.1}, {:.1}, {:.1})", h.id, at[0], at[1], at[2]));
                }
                _ => {}
            }
        }
    }
}
