//! LinkoArts: the fiber's side of a garage's car on an RP server (`crate::garage`).
//!
//! * **Made** ([`fit`], from `perks_act` when it makes a garage's car): its parts put back (again
//!   after 1.5 s and 4 s: a part applies a moment after the call), its dirt; its body's health after
//!   3 s (set at once on a freshly made car it wrecked it, Real Garages' finding; the engine's is
//!   kept by the server only); the player's own car to the game (not stolen, no keys, no
//!   hotwiring, owned by the player); its plate written when `garage_plate=1` ([`plate`]).
//! * **Driven**: its mileage and every 10 s its look read and sent ([`read_parts`]).
//! * **Put away**: taken out of the world (the player out of it first): its parked copy is shown.
//! * **Parked copies** (`garage_cars`): made frozen (no car pushes them off), locked (nobody gets
//!   in or steals them) and the script's (no traffic clean-up takes them) at their places, with
//!   their look; the game's street-car generators off over each place while it is there. Their
//!   entities are the mod's own ([`entities`]): the shared street does not send them again.
//! * **Taken away** (`vehicle_gone`, the police or a tow while out): out of the world, as put away.
//! * **Others' cars**: a copy whose packets carry `gl` gets the parts the server said
//!   (`car_look`), once ([`heard`]).
//!
//! Parts are read and fitted as Real Garages for GTA VI does (korpsicle, MIT): the car's list of
//! parts and its own slots read; a part not wanted removed, a missing one added (with its third
//! cell false). The plate (`garage_plate=1`, off by default): the vehicle's mod component's eight
//! characters (+0x508), the component got through the title's own resolver (0xD35050) and getter
//! (0x4E681D0) as VISE's `docs/re-deep/vehicle-physics-controls-1.0.2.1.md` maps them; written only
//! when both start as in build 1.0.2.1 and the eight bytes there read as a plate. Not watched in
//! game yet.

use super::*;

mod nid {
    pub const GET_MOD_ITEMS_ON_VEHICLE: u64 = 0xA94B_764B_C661_FD57;
    pub const GET_MOD_SLOTS_FOR_VEHICLE: u64 = 0x2E56_04C4_8290_4422;
    pub const GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE: u64 = 0x5F92_5840_40AF_FA8B;
    pub const ADD_MOD_ITEM_TO_VEHICLE: u64 = 0xF8D9_720A_B963_3C40;
    pub const REMOVE_MOD_ITEM_FROM_VEHICLE: u64 = 0xBAF4_5734_DD93_7C4E;
    pub const GET_VEHICLE_ENGINE_HEALTH: u64 = 0xBC4D_DF7E_6F24_0053;
    pub const GET_VEHICLE_BODY_HEALTH: u64 = 0x81CC_3E91_BDEE_C47A;
    pub const SET_VEHICLE_BODY_HEALTH: u64 = 0x0D73_985F_AA33_551B;
    pub const GET_VEHICLE_DIRT_LEVEL: u64 = 0x08DE_C777_10F8_6AAA;
    pub const SET_VEHICLE_DIRT_LEVEL: u64 = 0x116E_A2F5_8A73_CB9F;
    pub const IS_VEHICLE_DRIVEABLE: u64 = 0xF09D_8C86_4792_D64E;
    pub const SET_VEHICLE_IS_STOLEN: u64 = 0x200D_A365_93CD_037E;
    pub const SET_VEHICLE_NEEDS_KEYS: u64 = 0xE0EF_4FFB_6A7C_23C7;
    pub const SET_VEHICLE_NEEDS_TO_BE_HOTWIRED: u64 = 0xE645_C633_8528_5F13;
    pub const SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER: u64 = 0x12C6_863A_44A5_C057;
    pub const SET_VEHICLE_DOORS_LOCKED: u64 = 0xF8A2_AA26_6908_7595;
    pub const SET_VEHICLE_ON_GROUND_PROPERLY: u64 = 0xFE1F_80AD_8D9C_CCDA;
    pub const SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA: u64 = 0x62AF_3F33_444E_CB04;
    pub const SET_MODEL_AS_NO_LONGER_NEEDED: u64 = 0xD742_B065_B526_9106;
    pub const SET_ENTITY_AS_MISSION_ENTITY: u64 = 0xF7D1_A791_23E6_3D77;
}

/// The parked copies' entities (the shared street and the traffic leave them alone).
static COPY_LIST: Mutex<Vec<Entity>> = Mutex::new(Vec::new());

/// The parked copies this mod made: its own, not the world's.
pub(super) fn entities() -> Vec<Entity> {
    COPY_LIST.lock().map(|l| l.clone()).unwrap_or_default()
}

/// LinkoArts' plate on the car (`garage_plate=1`; off by default until it is seen in game, the
/// coordinator, 22.12). The title's vehicle resolver (a script handle to its entity) and its mod component's getter
/// (an entity's ECS handle to it), with their first bytes in build 1.0.2.1; the plate's offset
/// in the component and the ECS handle's in the entity.
const RESOLVE_VEHICLE_RVA: u64 = 0xD3_5050;
const RESOLVE_VEHICLE_HEAD: [u8; 12] = [0x56, 0x48, 0x83, 0xEC, 0x20, 0xE8, 0x76, 0x22, 0x70, 0xFF, 0x48, 0x85];
const MOD_COMPONENT_RVA: u64 = 0x4E6_81D0;
const MOD_COMPONENT_HEAD: [u8; 12] = [0xB8, 0x11, 0x05, 0x00, 0x00, 0x48, 0x8D, 0x15, 0xD4, 0x71, 0xD5, 0x05];
const ECS_HANDLE_AT: u64 = 0x9C;
const PLATE_AT: u64 = 0x508;
type FnResolveVehicle = unsafe extern "C" fn(*const u64) -> u64;
type FnModComponent = unsafe extern "C" fn(u32) -> u64;

/// `garage_plate` as settings.ini says it.
static PLATE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Parts read at most from one list.
const MOST_LIST: u32 = 400;
/// The body's health is put back this long after the car is made; the parts again at these.
const BODY_AFTER: Duration = Duration::from_secs(3);
const REFIT_AT: [Duration; 2] = [Duration::from_millis(1500), Duration::from_secs(4)];
/// The parked copies made at most at once a pass; drawn while this near the player.
const COPIES_A_PASS: usize = 1;
/// The street-car generators are off this far around a parked place (metres, up and down).
const GEN_BOX: [f32; 3] = [4.0, 4.0, 3.0];

/// The parts fitted on others' copies: the copy's first cell → the parts' hash, and tries left.
static FITTED: Mutex<Vec<(u64, u64, u8)>> = Mutex::new(Vec::new());

fn parts_hash(parts: &[u32]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// This player's car goes out with its garage id (`Ride.gl`) when it is their garage's car.
pub(super) fn outgoing(car: Option<Entity>, mut ride: Ride) -> Ride {
    if let Some(car) = car {
        ride.gl = crate::garage::outgoing_id(car.a);
    }
    ride
}

/// A packet of another player's car was applied to its copy: its garage's parts on it, once
/// (three tries: a part applies a moment after the call).
pub(super) unsafe fn heard(hook: &Hook, car: Entity, ride: &Ride) {
    if ride.gl == 0 || !crate::rp::is_rp() {
        return;
    }
    let Some(parts) = crate::garage::look_of(ride.gl as i64) else { return };
    let hash = parts_hash(&parts);
    let Ok(mut fitted) = FITTED.lock() else { return };
    let entry = fitted.iter_mut().find(|f| f.0 == car.a);
    match entry {
        Some(f) if f.1 == hash && f.2 == 0 => return,
        Some(f) if f.1 == hash => f.2 -= 1,
        Some(f) => *f = (car.a, hash, 2),
        None => {
            if fitted.len() > 64 {
                fitted.remove(0);
            }
            fitted.push((car.a, hash, 2));
        }
    }
    drop(fitted);
    unsafe { apply_parts(hook, car, &parts) };
}

/// A script array the game wrote a pointer to in `out[0]`: its u32 items.
unsafe fn read_array(out: &[u64; 8]) -> Option<Vec<u32>> {
    let at = out[0];
    if at == 0 {
        return Some(Vec::new());
    }
    if !unsafe { readable(at, 0x28) } {
        return None;
    }
    let count = unsafe { std::ptr::read_unaligned((at + 0x08) as *const u32) };
    let cap = unsafe { std::ptr::read_unaligned((at + 0x0C) as *const u32) };
    if count == 0 {
        return Some(Vec::new());
    }
    if count > MOST_LIST || count > cap || !unsafe { readable(at + 0x28, count as usize * 4) } {
        return None;
    }
    Some(
        (0..count as u64)
            .map(|i| unsafe { std::ptr::read_unaligned((at + 0x28 + i * 4) as *const u32) })
            .filter(|x| *x != 0)
            .collect(),
    )
}

unsafe fn array_of(hook: &Hook, native: u64, car: Entity) -> Option<Vec<u32>> {
    let mut out = [0u64; 8];
    let [a, b] = car.cells();
    unsafe { call(hook, native, &[a, b, out.as_mut_ptr() as u64]) };
    unsafe { read_array(&out) }
}

/// The part in a slot, 0 for none (an empty slot reads as the slot's own hash).
unsafe fn part_in(hook: &Hook, car: Entity, slot: u32) -> u32 {
    let [a, b] = car.cells();
    let item = unsafe { cell(hook, nid::GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE, &[a, b, u64::from(slot)]) } as u32;
    if item == slot { 0 } else { item }
}

/// Every part on a car: its list of parts and what its own slots hold; never a tracker.
pub(super) unsafe fn read_parts(hook: &Hook, car: Entity) -> Vec<u32> {
    let mut items: Vec<u32> = unsafe { array_of(hook, nid::GET_MOD_ITEMS_ON_VEHICLE, car) }.unwrap_or_default();
    for slot in unsafe { array_of(hook, nid::GET_MOD_SLOTS_FOR_VEHICLE, car) }.unwrap_or_default() {
        let item = unsafe { part_in(hook, car, slot) };
        if item != 0 {
            items.push(item);
        }
    }
    items.retain(|x| !TRACKERS.contains(x));
    items.sort_unstable();
    items.dedup();
    items
}

/// The trackers (Kerosene's `trackers.cpp`, as `perks_act` takes them off).
const TRACKERS: [u32; 6] = [0x8BC8_BE8D, 0x3A40_2C7E, 0xBCD8_A25F, 0x6CFD_DD3E, 0x2147_F71C, 0x8C57_0222];

/// Puts `parts` on a car: what its slots hold that is not wanted off, what is missing on.
unsafe fn apply_parts(hook: &Hook, car: Entity, parts: &[u32]) {
    if parts.is_empty() {
        return;
    }
    let [a, b] = car.cells();
    let mut have: Vec<u32> = Vec::new();
    for slot in unsafe { array_of(hook, nid::GET_MOD_SLOTS_FOR_VEHICLE, car) }.unwrap_or_default() {
        let cur = unsafe { part_in(hook, car, slot) };
        if cur == 0 {
            continue;
        }
        if parts.contains(&cur) {
            have.push(cur);
        } else {
            unsafe { call(hook, nid::REMOVE_MOD_ITEM_FROM_VEHICLE, &[a, b, u64::from(cur)]) };
        }
    }
    have.extend(unsafe { array_of(hook, nid::GET_MOD_ITEMS_ON_VEHICLE, car) }.unwrap_or_default());
    for p in parts {
        if !have.contains(p) {
            unsafe { call(hook, nid::ADD_MOD_ITEM_TO_VEHICLE, &[a, b, u64::from(*p), 0]) };
        }
    }
}

/// The player's own car to the game: not stolen, no keys, no hotwiring, owned by the player.
unsafe fn own(hook: &Hook, car: Entity) {
    let [a, b] = car.cells();
    unsafe {
        call(hook, nid::SET_VEHICLE_IS_STOLEN, &[a, b, 0]);
        call(hook, nid::SET_VEHICLE_NEEDS_KEYS, &[a, b, 0]);
        call(hook, nid::SET_VEHICLE_NEEDS_TO_BE_HOTWIRED, &[a, b, 0]);
        call(hook, nid::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER, &[a, b, 1]);
    }
}

fn f32_cell(v: f32) -> u64 {
    u64::from(v.to_bits())
}

unsafe fn dirt(hook: &Hook, car: Entity, pct: u8) {
    let [a, b] = car.cells();
    unsafe { call(hook, nid::SET_VEHICLE_DIRT_LEVEL, &[a, b, f32_cell((f32::from(pct) / 100.0).clamp(0.0, 1.0))]) };
}

/// A plate as the game keeps it: eight characters, A–Z, 0–9, spaces, padded with spaces.
fn plate_bytes(plate: &str) -> Option<[u8; 8]> {
    let t: Vec<u8> = plate.trim().bytes().map(|c| c.to_ascii_uppercase()).collect();
    if t.is_empty() || t.len() > 8 || !t.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b' ') {
        return None;
    }
    let mut out = [b' '; 8];
    out[..t.len()].copy_from_slice(&t);
    Some(out)
}

/// Whether eight bytes read as a plate (so the place is the plate's).
fn plate_like(b: &[u8; 8]) -> bool {
    b.iter().any(|c| *c != 0 && *c != b' ') && b.iter().all(|c| *c == 0 || *c == b' ' || c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The car's plate written (see the module's notes). What came of it, for the log.
unsafe fn plate(car: Entity, text: &str) -> &'static str {
    if !PLATE_ON.load(std::sync::atomic::Ordering::Relaxed) {
        return "off (garage_plate=0)";
    }
    let Some(want) = plate_bytes(text) else { return "not a plate" };
    let Some(base) = (unsafe { title_base() }) else { return "no title image" };
    if !unsafe { head_is(base, RESOLVE_VEHICLE_RVA, &RESOLVE_VEHICLE_HEAD) && head_is(base, MOD_COMPONENT_RVA, &MOD_COMPONENT_HEAD) } {
        return "another build: not written";
    }
    let resolve: FnResolveVehicle = unsafe { std::mem::transmute(base + RESOLVE_VEHICLE_RVA) };
    let component: FnModComponent = unsafe { std::mem::transmute(base + MOD_COMPONENT_RVA) };
    let guid = car.cells();
    let entity = unsafe { resolve(guid.as_ptr()) };
    if entity == 0 || !unsafe { readable(entity + ECS_HANDLE_AT, 4) } {
        return "no entity";
    }
    let handle = unsafe { std::ptr::read_unaligned((entity + ECS_HANDLE_AT) as *const u32) };
    let record = unsafe { component(handle) };
    if record == 0 || !unsafe { readable(record + PLATE_AT, 8) } {
        return "no mod component";
    }
    let now: [u8; 8] = unsafe { std::ptr::read_unaligned((record + PLATE_AT) as *const [u8; 8]) };
    if !plate_like(&now) {
        return "the place holds no plate: not written";
    }
    unsafe { std::ptr::write_unaligned((record + PLATE_AT) as *mut [u8; 8], want) };
    "written"
}

/// A car made from the garage's answer: its look, the player's own (`perks_act`).
pub(super) unsafe fn fit(hook: &Hook, car: Entity, made: &crate::garage::Made, now: Instant) {
    let [a, b] = car.cells();
    unsafe {
        call(hook, nid::SET_VEHICLE_ON_GROUND_PROPERLY, &[a, b, 0, 0, 0]);
        apply_parts(hook, car, &made.look.parts);
        dirt(hook, car, made.look.dirt);
        own(hook, car);
    }
    let said = unsafe { plate(car, &made.plate) };
    crate::garage::made(made.id, car.a, made.look.clone());
    if let Ok(mut m) = MADE.lock() {
        *m = Some((made.id, car));
    }
    if let Ok(mut f) = FITS.lock() {
        f.retain(|x| x.0 != car);
        f.push((car, made.look.parts.clone(), made.look.body, now, 0));
    }
    log_line(
        hook,
        &format!(
            "garage: car {} made{}: {} parts, body {}%, dirt {}%, {:.1} km; plate {}: {said}",
            made.id,
            if made.spot.is_some() { " at its place" } else { "" },
            made.look.parts.len(),
            made.look.body,
            made.look.dirt,
            made.look.km / 1000.0,
            made.plate
        ),
    );
}

/// The garage's car made last (for [`GarageAct`] to follow).
static MADE: Mutex<Option<(i64, Entity)>> = Mutex::new(None);

/// Cars just made: the parts again, the body's health later: (car, parts, body %, when made, steps done).
static FITS: Mutex<Vec<(Entity, Vec<u32>, u8, Instant, u8)>> = Mutex::new(Vec::new());

/// A parked copy: the car, its model, its look's hash, the box its generators are off in.
struct ParkedCopy {
    car: Entity,
    key: u64,
    boxed: ([f32; 3], [f32; 3]),
}

#[derive(Default)]
pub(super) struct GarageAct {
    rp: bool,
    /// The garage's car out: its id and entity.
    car: Option<(i64, Entity)>,
    copies: HashMap<i64, ParkedCopy>,
    rev: u64,
    /// The parked cars waiting for their model.
    asked: HashMap<u64, Instant>,
}

impl GarageAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        PLATE_ON.store(cfg.garage_plate, std::sync::atomic::Ordering::Relaxed);
        if !crate::rp::is_rp() {
            if self.rp {
                unsafe { self.clear(hook) };
                crate::garage::reset();
                *self = GarageAct::default();
            }
            return;
        }
        self.rp = true;
        unsafe { self.refits(hook, now) };
        unsafe { self.own_car(hook, ped, now) };
        unsafe { self.parked(hook, spawner, ped, now) };
    }

    /// The parts again and the body's health, on the cars just made.
    unsafe fn refits(&mut self, hook: &Hook, now: Instant) {
        let Ok(mut fits) = FITS.lock() else { return };
        fits.retain_mut(|(car, parts, body, made, step)| {
            if !unsafe { exists(hook, *car) } {
                return false;
            }
            let age = now.saturating_duration_since(*made);
            if *step < REFIT_AT.len() as u8 && age >= REFIT_AT[*step as usize] {
                unsafe { apply_parts(hook, *car, parts) };
                *step += 1;
            }
            if age >= BODY_AFTER && *body < 100 && *step >= 1 {
                let [a, b] = car.cells();
                unsafe { call(hook, nid::SET_VEHICLE_BODY_HEALTH, &[a, b, f32_cell(f32::from((*body).max(30)) / 100.0)]) };
                let drives = unsafe { cell(hook, nid::IS_VEHICLE_DRIVEABLE, &[a, b, 0, 0]) } & 0xFF != 0;
                log_line(hook, &format!("garage: body {}% put back, {}", *body, if drives { "it drives" } else { "NOT driveable" }));
                *body = 100;
            }
            *step < REFIT_AT.len() as u8 || *body < 100
        });
    }

    /// The car out: its mileage, its look read and sent; put away: taken out of the world.
    unsafe fn own_car(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if let Some((id, cell_a)) = crate::garage::mine()
            && self.car.is_none_or(|c| c.0 != id || c.1.a != cell_a)
            && let Some(car) = MADE.lock().ok().and_then(|m| *m).filter(|m| m.0 == id && m.1.a == cell_a).map(|m| m.1)
        {
            self.car = Some((id, car));
        }
        if let Some((id, entity)) = crate::garage::take_stored() {
            let car = self.car.filter(|c| c.0 == id && c.1.a == entity).map(|c| c.1);
            self.car = None;
            if let Some(car) = car.filter(|c| unsafe { exists(hook, *c) }) {
                if unsafe { vehicle_in(hook, ped) } == Some(car) {
                    let [a, b] = ped.cells();
                    unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
                    let p = unsafe { coords(hook, car) };
                    let h = unsafe { heading(hook, car) }.to_radians();
                    unsafe { place(hook, ped, [p[0] - h.cos() * 2.5, p[1] - h.sin() * 2.5, p[2] + 0.5]) };
                }
                unsafe { delete(hook, car) };
                log_line(hook, &format!("garage: car {id} put away: out of the world"));
            }
            return;
        }
        let Some((_, car)) = self.car else { return };
        if !unsafe { exists(hook, car) } {
            self.car = None;
            crate::garage::forget();
            return;
        }
        let driven = ped.valid()
            && unsafe { vehicle_in(hook, ped) } == Some(car)
            && unsafe { seat_of(hook, ped, car) } == Some(DRIVER_SEAT);
        let p = unsafe { coords(hook, car) };
        let h = unsafe { heading(hook, car) };
        if crate::garage::moved(p, h, driven, now) {
            let [a, b] = car.cells();
            let pct = |n: u64| {
                let f = f32::from_bits(unsafe { cell(hook, n, &[a, b]) } as u32);
                if f.is_finite() { (f * 100.0).round().clamp(0.0, 100.0) as u8 } else { 100 }
            };
            let (eng, body, dirt) = (pct(nid::GET_VEHICLE_ENGINE_HEALTH), pct(nid::GET_VEHICLE_BODY_HEALTH), pct(nid::GET_VEHICLE_DIRT_LEVEL));
            let parts = unsafe { read_parts(hook, car) };
            crate::garage::looked(parts, eng, body, dirt);
        }
    }

    /// The parked cars near: made, kept, taken away as the server's list says.
    unsafe fn parked(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        let (rev, list) = crate::garage::parked();
        // Gone from the list: taken away, their generators on again.
        if rev != self.rev {
            let keep: Vec<i64> = list.iter().map(|p| p.id).collect();
            let gone: Vec<i64> = self.copies.keys().filter(|id| !keep.contains(id)).copied().collect();
            for id in gone {
                if let Some(c) = self.copies.remove(&id) {
                    unsafe { drop_copy(hook, &c) };
                }
            }
            self.rev = rev;
        }
        self.publish();
        if !ped.valid() {
            return;
        }
        let mut made = 0;
        let todo: Vec<&crate::garage::Parked> = list.iter().filter(|p| !self.copies.contains_key(&p.id)).collect();
        for p in todo {
            if made >= COPIES_A_PASS {
                break;
            }
            let key = crate::model::key(&p.model);
            if key == 0 {
                continue;
            }
            if self.asked.get(&key).is_none_or(|t| now.saturating_duration_since(*t) >= Duration::from_secs(1)) {
                self.asked.insert(key, now);
                unsafe { call(hook, id::REQUEST_MODEL, &[key, 0]) };
            }
            if unsafe { cell(hook, id::HAS_MODEL_LOADED, &[key]) } & 0xFF == 0 {
                continue;
            }
            let car = match spawner.vehicle(hook, key, [p.p[0], p.p[1], p.p[2] + 0.3], p.h) {
                Ok(car) => car,
                Err(why) => {
                    log_line(hook, &format!("garage: the parked car {} not made: {why}", p.id));
                    continue;
                }
            };
            made += 1;
            let [a, b] = car.cells();
            let lo = [p.p[0] - GEN_BOX[0], p.p[1] - GEN_BOX[1], p.p[2] - GEN_BOX[2]];
            let hi = [p.p[0] + GEN_BOX[0], p.p[1] + GEN_BOX[1], p.p[2] + GEN_BOX[2]];
            unsafe {
                call(hook, nid::SET_VEHICLE_ON_GROUND_PROPERLY, &[a, b, 0, 0, 0]);
                call(hook, nid::SET_ENTITY_AS_MISSION_ENTITY, &[a, b, 1, 1]);
                freeze(hook, car, true);
                call(hook, nid::SET_VEHICLE_DOORS_LOCKED, &[a, b, 2]);
                apply_parts(hook, car, &p.look.parts);
                dirt(hook, car, p.look.dirt);
                generators(hook, lo, hi, false);
            }
            if let Ok(mut f) = FITS.lock() {
                f.push((car, p.look.parts.clone(), p.look.body, now, 0));
            }
            let said = unsafe { plate(car, &p.plate) };
            self.copies.insert(p.id, ParkedCopy { car, key, boxed: (lo, hi) });
            self.publish();
            log_line(
                hook,
                &format!(
                    "garage: parked {} ({}{}) at ({:.1}, {:.1}, {:.1}), {} parts; plate: {said}",
                    p.plate,
                    p.model,
                    if p.mine { ", mine" } else { "" },
                    p.p[0],
                    p.p[1],
                    p.p[2],
                    p.look.parts.len()
                ),
            );
        }
    }

    fn publish(&self) {
        if let Ok(mut l) = COPY_LIST.lock() {
            l.clear();
            l.extend(self.copies.values().map(|c| c.car));
        }
    }

    unsafe fn clear(&mut self, hook: &Hook) {
        for (_, c) in self.copies.drain() {
            unsafe { drop_copy(hook, &c) };
        }
        self.publish();
    }
}

unsafe fn generators(hook: &Hook, lo: [f32; 3], hi: [f32; 3], on: bool) {
    let [l0, l1] = pack(lo);
    let [h0, h1] = pack(hi);
    unsafe { call(hook, nid::SET_ALL_VEHICLE_GENERATORS_ACTIVE_IN_AREA, &[l0, l1, h0, h1, u64::from(on)]) };
}

unsafe fn drop_copy(hook: &Hook, c: &ParkedCopy) {
    if unsafe { exists(hook, c.car) } {
        unsafe { delete(hook, c.car) };
    }
    unsafe {
        generators(hook, c.boxed.0, c.boxed.1, true);
        call(hook, nid::SET_MODEL_AS_NO_LONGER_NEEDED, &[c.key]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plate_is_eight_letters_and_digits_padded() {
        assert_eq!(plate_bytes("le00001"), Some(*b"LE00001 "));
        assert_eq!(plate_bytes("ABCDEFGHI"), None);
        assert_eq!(plate_bytes("АБ123"), None);
        assert_eq!(plate_bytes(""), None);
        assert!(plate_like(b"46EEK572") && plate_like(b"LE001\0\0\0"));
        assert!(!plate_like(&[0; 8]) && !plate_like(&[0xFF, 1, 2, 3, 4, 5, 6, 7]));
    }

    #[test]
    fn a_script_array_is_read_from_its_pointer() {
        let mut arr = [0u8; 0x28 + 3 * 4];
        arr[0x08..0x0C].copy_from_slice(&3u32.to_le_bytes());
        arr[0x0C..0x10].copy_from_slice(&4u32.to_le_bytes());
        for (i, v) in [5u32, 0, 7].iter().enumerate() {
            arr[0x28 + i * 4..0x2C + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let out = [arr.as_ptr() as u64, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(unsafe { read_array(&out) }, Some(vec![5, 7]));
        assert_eq!(unsafe { read_array(&[0; 8]) }, Some(vec![]));
        arr[0x08..0x0C].copy_from_slice(&9u32.to_le_bytes());
        let out = [arr.as_ptr() as u64, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(unsafe { read_array(&out) }, None, "more than its capacity: not trusted");
    }
}
