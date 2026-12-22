//! LinkoArts: the fiber's side of the civil jobs (`crate::jobs`, rp-civil-jobs): the shift's work
//! vehicle put where the server says and taken away again, and a vehicle repaired for the
//! mechanic's call.
//!
//! * `job_vehicle`: the model streamed in, the vehicle made on the road node nearest the server's
//!   `pos` (`GET_CLOSEST_VEHICLE_NODE_WITH_HEADING`), facing the way the road runs, when one is
//!   within [`ROAD_NEAR`]; else at `pos` on the ground (found as a place's is, near the player's
//!   level; a boat on the water near it), a few metres aside when the player stands there, facing
//!   the way the player does, unlocked as a bought car
//!   is (`perks_act::unlock`). A `trailer` that is a vehicle model of this game is made behind it
//!   and hitched (`ATTACH_VEHICLE_TO_TRAILER`, natives.h «inferred-high», not watched in game;
//!   unhitched, the driver backs onto it). The plate is not set: natives.h has no
//!   `SET_VEHICLE_NUMBER_PLATE_TEXT` (TODO once a build's list has it).
//! * `job_vehicle {gone: true}`, a new one, or off the RP server: the old one and its trailer
//!   deleted, once the player is not in it.
//! * `park` (the taxi park's cab): never on the road: beside the place, along the road by it, clear of
//!   its lanes ([`beside`]), on level ground with nothing between. `preset`: the version it is made in.
//! * `breakdown`: the car of a city's call for the mechanic: by the road at the call, at its kerb, locked
//!   to everyone, its bonnet up and its engine smoking, held where it stands; repaired by
//!   `vehicle_repair {breakdown}` alone, taken away when the server says.
//! * A work vehicle that is a wreck, or gone though nobody took it away, is told to the server once
//!   (`crate::jobs::wrecked`): it says where the next one is.
//! * `vehicle_repair`: Kerosene's own repair (`vehicles.cpp`'s `repair`): `SET_VEHICLE_FIXED`, the
//!   engine's, body's and tank's health full, no dirt; on the vehicle nearest the server's `pos`
//!   within [`crate::jobs::REPAIR_REACH`], else the one the player sits in.
//!
//! Every native is this build's (`Kerosene-src/sdk/vicehook/inc/natives.h`). Not watched in game yet.

use super::*;
use crate::jobs::{BrokenAsk, Car, CarAsk};
use crate::perks::Kind;

mod nid {
    /// corroborated
    pub const IS_ENTITY_DEAD: u64 = 0x18AF_B445_82A4_E077;
    /// corroborated (`perks_act`): 1 open, 2 locked.
    pub const SET_VEHICLE_DOORS_LOCKED: u64 = 0xF8A2_AA26_6908_7595;
    /// corroborated (`world_sync`): the vehicle, the door (4: the bonnet), loose, at once.
    pub const SET_VEHICLE_DOOR_OPEN: u64 = 0x5B98_DBED_AAF3_1C6D;
    pub const SET_VEHICLE_DOOR_SHUT: u64 = 0xE02F_15F6_95C3_DB46;
    pub const IS_MODEL_VALID: u64 = 0xF848_F103_C6D3_7271;
    pub const IS_MODEL_A_VEHICLE: u64 = 0xD218_24F5_CAB0_9D98;
    pub const SET_MODEL_AS_NO_LONGER_NEEDED: u64 = 0xD742_B065_B526_9106;
    /// inferred-high (vehicle, trailer, radius).
    pub const ATTACH_VEHICLE_TO_TRAILER: u64 = 0x7423_906E_9A96_3923;
    /// corroborated; Kerosene's menu repairs with it (`vehicles.cpp`).
    pub const SET_VEHICLE_FIXED: u64 = 0x562E_51A9_867E_ED7D;
    /// corroborated
    pub const SET_VEHICLE_ENGINE_HEALTH: u64 = 0x74B9_AB10_7423_A466;
    /// corroborated
    pub const SET_VEHICLE_BODY_HEALTH: u64 = 0x0D73_985F_AA33_551B;
    /// corroborated
    pub const SET_VEHICLE_PETROL_TANK_HEALTH: u64 = 0x1C41_36B3_954D_6E71;
    /// corroborated
    pub const SET_VEHICLE_DIRT_LEVEL: u64 = 0x116E_A2F5_8A73_CB9F;
    /// natives.h (pos, out pos, out heading, node type, ...); the RP places' audit reads roads with
    /// it (`audit_act`).
    pub const GET_CLOSEST_VEHICLE_NODE_WITH_HEADING: u64 = 0x34DB_CCAB_DC30_02B3;
}

/// A work vehicle not made in this long (the model, the ground) is given up.
const MAKE_MOST: Duration = Duration::from_secs(30);
/// How long a model may take to stream in; a trailer's past it is left out.
const MODEL_WAIT: Duration = Duration::from_secs(10);
/// Farther than this from the server's place the vehicle waits for the player to come near.
const WAIT_FAR: f32 = 250.0;
/// Nearer than this the ground is asked for at the player's own level.
const GROUND_NEAR: f32 = 60.0;
/// The player standing this near the place: the vehicle goes [`ASIDE`] metres aside.
const CROWD: f32 = 4.0;
const ASIDE: f32 = 6.0;
/// A trailer is made this far behind the vehicle.
const TRAILER_BEHIND: f32 = 10.0;
/// A road node this near the server's place: a car is made on it, facing along the road (not on
/// the pavement's bollards at a depot's door).
const ROAD_NEAR: f32 = 40.0;

/// Kerosene's own repair (`vehicles.cpp`).
unsafe fn fix(hook: &Hook, car: Entity) {
    let [a, b] = car.cells();
    let full = u64::from(1000.0f32.to_bits());
    unsafe {
        call(hook, nid::SET_VEHICLE_FIXED, &[a, b]);
        call(hook, nid::SET_VEHICLE_ENGINE_HEALTH, &[a, b, full]);
        call(hook, nid::SET_VEHICLE_BODY_HEALTH, &[a, b, full]);
        call(hook, nid::SET_VEHICLE_PETROL_TANK_HEALTH, &[a, b, full]);
        call(hook, nid::SET_VEHICLE_DIRT_LEVEL, &[a, b, u64::from(0.0f32.to_bits())]);
    }
}

/// Research only: the vehicle nearest the player, within [`crate::jobs::REPAIR_REACH`].
unsafe fn nearest_vehicle(hook: &Hook, ped: Entity) -> Option<Entity> {
    let me = unsafe { coords(hook, ped) };
    let mut found: Vec<Entity> = unsafe { scan_managed(hook, id::GET_PED_NEARBY_VEHICLES, ped, None) }.unwrap_or_default();
    unsafe { closest_vehicles(hook, me, crate::jobs::REPAIR_REACH * 2.0, &mut found) };
    found
        .into_iter()
        .filter(|e| e.valid() && unsafe { exists(hook, *e) } && unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &e.cells()) } & 0xFF != 0)
        .map(|e| (flat2([me[0], me[1]], unsafe { coords(hook, e) }), e))
        .filter(|(d, _)| *d <= crate::jobs::REPAIR_REACH)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, e)| e)
}

/// The bonnet, and the engine's health a broken car smokes at.
const BONNET: u64 = 4;
const SMOKING: f32 = 180.0;
/// How far from the middle of the road a parked cab is at least, metres, and from the place itself
/// (someone stands there).
const LANES: f32 = 5.5;
const KEEP: f32 = 3.5;

/// Where a cab may be parked by `place`, the best first, each with its heading: in a row along the
/// road (`node`: its middle near the place and the way it runs), on the place's side of it and out
/// of its lanes; no road near: around the place.
/// `kerb`: the nearest to the road first (a car broken down).
fn beside(place: [f32; 2], node: Option<([f32; 3], f32)>, kerb: bool) -> Vec<([f32; 2], Option<f32>)> {
    let mut out = Vec::new();
    match node {
        Some((p, h)) => {
            let (dx, dy) = (-h.to_radians().sin(), h.to_radians().cos());
            let (rx, ry) = (place[0] - p[0], place[1] - p[1]);
            let along = rx * dx + ry * dy;
            // To the right of the way it runs, metres.
            let off = rx * dy - ry * dx;
            let side = if off < 0.0 { -1.0 } else { 1.0 };
            let first = if kerb { LANES } else { (off.abs() - 2.5).max(LANES) };
            for lane in [first, off.abs().max(LANES), off.abs().max(LANES) + 3.0] {
                for step in [5.0, -5.0, 8.0, -8.0, 12.0, -12.0, 0.0] {
                    let (a, s) = (along + step, side * lane);
                    out.push(([p[0] + dx * a + dy * s, p[1] + dy * a - dx * s], Some(h)));
                }
            }
        }
        None => {
            for r in [6.0f32, 9.0] {
                for k in 0..8 {
                    let a = k as f32 * std::f32::consts::FRAC_PI_4;
                    out.push(([place[0] + r * a.cos(), place[1] + r * a.sin()], None));
                }
            }
        }
    }
    out.retain(|(at, _)| ((at[0] - place[0]).powi(2) + (at[1] - place[1]).powi(2)).sqrt() >= KEEP);
    out
}

/// A vehicle burnt out or sunk.
unsafe fn dead(hook: &Hook, e: Entity) -> bool {
    let [a, b] = e.cells();
    (unsafe { cell(hook, nid::IS_ENTITY_DEAD, &[a, b]) }) as u8 != 0
}

/// The road node a car is made on: the node near enough to the server's place, else none.
fn on_road(place: [f32; 2], node: Option<([f32; 3], f32)>) -> Option<([f32; 3], f32)> {
    node.filter(|(p, h)| flat2(place, *p) <= ROAD_NEAR && h.is_finite())
}

#[derive(Default)]
pub(super) struct JobCarAct {
    /// The work vehicle out, and its trailer.
    car: Option<Entity>,
    trailer: Option<Entity>,
    /// The old one to go, once the player is out of it.
    leaving: Vec<Entity>,
    make: Option<Make>,
    /// The one the server was told is a wreck.
    told: Option<Entity>,
    /// A city's call's car to be made (the call's id), and the one standing: when it goes.
    break_make: Option<(String, Make)>,
    broken: Option<(String, Entity, Option<Instant>)>,
}

struct Make {
    car: Car,
    key: u64,
    kind: Kind,
    trailer: Option<u64>,
    asked: Option<Instant>,
    since: Instant,
    tries: u8,
}

/// The road node nearest `at` and the way the road runs there (degrees), if the game finds one.
unsafe fn road_node(hook: &Hook, at: [f32; 3]) -> Option<([f32; 3], f32)> {
    #[repr(C, align(16))]
    struct Out([f32; 8]);
    let mut pos = Out([f32::NAN; 8]);
    let mut hdg = Out([f32::NAN; 8]);
    let [xy, z] = pack(at);
    let ok = unsafe {
        cell(
            hook,
            nid::GET_CLOSEST_VEHICLE_NODE_WITH_HEADING,
            &[xy, z, &mut pos as *mut Out as u64, &mut hdg as *mut Out as u64, 1, u64::from(3.0f32.to_bits()), 0],
        )
    } & 0xFF
        != 0;
    let p = [pos.0[0], pos.0[1], pos.0[2]];
    (ok && p.iter().all(|v| v.is_finite()) && (p[0] != 0.0 || p[1] != 0.0)).then_some((p, hdg.0[0]))
}

/// Whether `key` is a vehicle model of this game.
unsafe fn a_vehicle_model(hook: &Hook, key: u64) -> bool {
    key != 0 && (unsafe { cell(hook, nid::IS_MODEL_VALID, &[key]) } & 0xFF) != 0 && (unsafe { cell(hook, nid::IS_MODEL_A_VEHICLE, &[key]) } & 0xFF) != 0
}

unsafe fn loaded(hook: &Hook, key: u64) -> bool {
    (unsafe { cell(hook, id::HAS_MODEL_LOADED, &[key]) } & 0xFF) != 0
}

fn flat2(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl JobCarAct {
    /// The work vehicle and its trailer, while they exist: this player's own spawns (`Spawns::publish`).
    pub(super) fn made(&self) -> Vec<Entity> {
        self.car.into_iter().chain(self.trailer).collect()
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        if !crate::rp::is_rp() {
            self.make = None;
            self.go();
            self.break_make = None;
            self.leaving.extend(self.broken.take().map(|b| b.1));
        }
        unsafe { self.breakdown(hook, spawner, ped, now) };
        while let Some(ask) = crate::jobs::take_car() {
            match ask {
                CarAsk::Gone => {
                    self.make = None;
                    self.go();
                    log_line(hook, "jobs: the work vehicle goes");
                }
                CarAsk::Make(car) => {
                    let key = crate::model::key(&car.model);
                    if !unsafe { a_vehicle_model(hook, key) } {
                        log_line(hook, &format!("jobs: the work vehicle {} is no vehicle of this game", car.model));
                        continue;
                    }
                    let trailer = car.trailer.as_deref().map(crate::model::key).filter(|k| unsafe { a_vehicle_model(hook, *k) });
                    if let (Some(t), None) = (&car.trailer, trailer) {
                        log_line(hook, &format!("jobs: the trailer {t} is no vehicle of this game: none"));
                    }
                    let kind = crate::perks::list().vehicle(&car.model).map_or(Kind::Car, |v| v.kind);
                    self.make = Some(Make { car, key, kind, trailer, asked: None, since: now, tries: 0 });
                }
            }
        }
        if ped.valid() {
            unsafe { self.let_go(hook, ped) };
        }
        // A wreck, or gone though nobody took it away: the server says where the next one is.
        if let Some(car) = self.car
            && self.told != Some(car)
            && (!unsafe { exists(hook, car) } || unsafe { dead(hook, car) })
        {
            self.told = Some(car);
            crate::jobs::wrecked();
            log_line(hook, "jobs: the work vehicle is a wreck: told to the server");
        }
        if let Some(mut m) = self.make.take()
            && ped.valid()
            && !unsafe { self.make_step(hook, spawner, ped, &mut m, now) }
        {
            self.make = Some(m);
        }
        // Research only (`drive_to`): the player at the wheel of the work vehicle, else of the one
        // they sit in or the nearest (the taxi has no work vehicle), the game driving.
        if let Some([x, y]) = crate::places::take_drive()
            && ped.valid()
        {
            let mine = self.car.filter(|c| unsafe { exists(hook, *c) }).or_else(|| unsafe { vehicle_in(hook, ped) });
            match mine.or_else(|| unsafe { nearest_vehicle(hook, ped) }) {
                Some(car) => {
                    if unsafe { vehicle_in(hook, ped) } != Some(car) {
                        unsafe { sit_in(hook, ped, car, -1) };
                    }
                    let z = unsafe { coords(hook, ped) }[2];
                    // 12 m/s: at 20 the game's driving crashed the van and knocked the player out (21.12).
                    unsafe { task_drive(hook, ped, car, [x, y, z], 12.0) };
                    log_line(hook, &format!("jobs: the test order drive_to: the work vehicle driven to ({x:.1}, {y:.1})"));
                }
                None => log_line(hook, "jobs: the test order drive_to: no work vehicle"),
            }
        }
        while let Some(r) = crate::jobs::take_repair() {
            if ped.valid() {
                unsafe { self.repair(hook, ped, r) };
            }
        }
    }

    /// The city's call's car standing now.
    pub(super) fn broken(&self) -> Option<Entity> {
        self.broken.as_ref().map(|b| b.1)
    }

    /// The car of a city's call: made when the mechanic is near, taken away when told.
    unsafe fn breakdown(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        while let Some(ask) = crate::jobs::take_broken() {
            match ask {
                BrokenAsk::Make { id, car } => {
                    // One call at a time: the last one's car goes.
                    self.leaving.extend(self.broken.take().map(|b| b.1));
                    let key = crate::model::key(&car.model);
                    if !unsafe { a_vehicle_model(hook, key) } {
                        log_line(hook, &format!("jobs: the broken car {} is no vehicle of this game", car.model));
                        continue;
                    }
                    self.break_make = Some((id, Make { car, key, kind: Kind::Car, trailer: None, asked: None, since: now, tries: 0 }));
                }
                BrokenAsk::Gone { id, after_s } => {
                    if self.break_make.as_ref().is_some_and(|m| m.0 == id) {
                        self.break_make = None;
                    }
                    if let Some(b) = self.broken.as_mut().filter(|b| b.0 == id) {
                        b.2 = Some(now + Duration::from_secs(after_s));
                    }
                }
            }
        }
        if self.broken.as_ref().is_some_and(|b| b.2.is_some_and(|at| now >= at) || !unsafe { exists(hook, b.1) }) {
            self.leaving.extend(self.broken.take().map(|b| b.1));
        }
        if !ped.valid() {
            return;
        }
        let Some((id, mut m)) = self.break_make.take() else { return };
        let me = unsafe { coords(hook, ped) };
        if flat2(m.car.at, me) > WAIT_FAR {
            m.since = now;
            self.break_make = Some((id, m));
            return;
        }
        if now.duration_since(m.since) > MAKE_MOST {
            log_line(hook, &format!("jobs: the broken car {} not made in {} s: given up", m.car.model, MAKE_MOST.as_secs()));
            return;
        }
        if m.asked.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1)) {
            m.asked = Some(now);
            unsafe { call(hook, id::REQUEST_MODEL, &[m.key, 0]) };
        }
        let spot = if unsafe { loaded(hook, m.key) } { unsafe { spot_for(hook, ped, &m.car, m.kind, me) } } else { None };
        let Some((spot, road)) = spot else {
            self.break_make = Some((id, m));
            return;
        };
        match spawner.vehicle(hook, m.key, spot, road.unwrap_or(0.0)) {
            Ok(car) => {
                let [a, b] = car.cells();
                unsafe {
                    call(hook, nid::SET_MODEL_AS_NO_LONGER_NEEDED, &[m.key]);
                    call(hook, nid::SET_VEHICLE_DOORS_LOCKED, &[a, b, 2]);
                    call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]);
                    call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 1]);
                    call(hook, nid::SET_VEHICLE_ENGINE_HEALTH, &[a, b, u64::from(SMOKING.to_bits())]);
                    call(hook, nid::SET_VEHICLE_DOOR_OPEN, &[a, b, BONNET, 0, 1]);
                }
                log_line(hook, &format!("jobs: the call {id}'s broken {} by the road at ({:.1}, {:.1}, {:.1})", m.car.model, spot[0], spot[1], spot[2]));
                self.broken = Some((id, car, None));
            }
            Err(why) => {
                m.tries += 1;
                log_line(hook, &format!("jobs: the broken car was not made: {why}"));
                if m.tries < 2 {
                    self.break_make = Some((id, m));
                }
            }
        }
    }

    /// The work vehicle and its trailer to go.
    fn go(&mut self) {
        self.leaving.extend(self.car.take().into_iter().chain(self.trailer.take()));
    }

    /// Those to go are deleted, each once the player is not in it.
    unsafe fn let_go(&mut self, hook: &Hook, ped: Entity) {
        if self.leaving.is_empty() {
            return;
        }
        let own = unsafe { vehicle_in(hook, ped) };
        self.leaving.retain(|&e| {
            if !unsafe { exists(hook, e) } {
                return false;
            }
            if Some(e) == own {
                return true;
            }
            unsafe { delete(hook, e) };
            false
        });
        for e in [&mut self.car, &mut self.trailer] {
            if e.is_some_and(|c| !unsafe { exists(hook, c) }) {
                *e = None;
            }
        }
    }

    /// One step of the work vehicle: the models streamed in, the place found, the vehicle made.
    /// `true`: over (made or given up).
    unsafe fn make_step(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, m: &mut Make, now: Instant) -> bool {
        let me = unsafe { coords(hook, ped) };
        // Far from the place (the player left the depot): it waits for them.
        if flat2(m.car.at, me) > WAIT_FAR {
            m.since = now;
            return false;
        }
        if now.duration_since(m.since) > MAKE_MOST {
            log_line(hook, &format!("jobs: the work vehicle {} not made in {} s: given up", m.car.model, MAKE_MOST.as_secs()));
            return true;
        }
        if m.asked.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1)) {
            m.asked = Some(now);
            unsafe { call(hook, id::REQUEST_MODEL, &[m.key, 0]) };
            if let Some(t) = m.trailer {
                unsafe { call(hook, id::REQUEST_MODEL, &[t, 0]) };
            }
        }
        if !unsafe { loaded(hook, m.key) } {
            return false;
        }
        if let Some(t) = m.trailer
            && !unsafe { loaded(hook, t) }
        {
            if now.duration_since(m.since) < MODEL_WAIT {
                return false;
            }
            log_line(hook, "jobs: the trailer did not stream in: none");
            m.trailer = None;
        }
        let Some((spot, road)) = (unsafe { spot_for(hook, ped, &m.car, m.kind, me) }) else { return false };
        let heading = road.unwrap_or_else(|| unsafe { heading(hook, ped) });
        let car = match spawner.vehicle(hook, m.key, spot, heading) {
            Ok(car) => car,
            Err(why) => {
                log_line(hook, &format!("jobs: the work vehicle was not made: {why}"));
                m.tries += 1;
                return m.tries >= 2;
            }
        };
        unsafe {
            call(hook, nid::SET_MODEL_AS_NO_LONGER_NEEDED, &[m.key]);
            perks_act::unlock(hook, car);
        }
        if m.car.preset.is_some() {
            let (kit, worn) = unsafe { super::world_sync::dress(hook, car, m.car.preset, None) };
            log_line(hook, &format!("jobs: asked version {:#010X}, its kit has {kit}, put on {worn:#010X}", m.car.preset.unwrap_or(0)));
        }
        // The last one goes (once the player is out of it).
        self.go();
        self.car = Some(car);
        log_line(
            hook,
            &format!(
                "jobs: the work vehicle {} ({}) made at ({:.1}, {:.1}, {:.1}){}{}; its plate {} not set (no native for it)",
                m.car.model,
                m.car.job,
                spot[0],
                spot[1],
                spot[2],
                if road.is_some() { " on the road" } else { "" },
                if m.car.again { ", again" } else { "" },
                m.car.plate
            ),
        );
        if let Some(t) = m.trailer {
            self.trailer = unsafe { hitch(hook, spawner, car, t, heading) };
            unsafe { call(hook, nid::SET_MODEL_AS_NO_LONGER_NEEDED, &[t]) };
        }
        true
    }

    /// `vehicle_repair`: a city's call's own car and no other; else the vehicle nearest `pos` within
    /// the reach (never a mechanic's truck), else the player's own.
    unsafe fn repair(&mut self, hook: &Hook, ped: Entity, r: crate::jobs::Repair) {
        let crate::jobs::Repair { id, at, mechanic, breakdown } = r;
        if breakdown {
            match self.broken.as_ref().filter(|b| b.0 == id).map(|b| b.1) {
                Some(car) => {
                    unsafe { fix(hook, car) };
                    let [a, b] = car.cells();
                    unsafe { call(hook, nid::SET_VEHICLE_DOOR_SHUT, &[a, b, BONNET, 0]) };
                    log_line(hook, &format!("jobs: repair {id}: the call's own car"));
                }
                None => log_line(hook, &format!("jobs: repair {id}: the call's car is not here: nothing else is touched")),
            }
            return;
        }
        // The mechanic's truck is not what is broken.
        let own = unsafe { vehicle_in(hook, ped) }.filter(|_| !mechanic);
        let truck = if mechanic { self.car } else { None };
        let near = at.and_then(|(at, z)| {
            let me = unsafe { coords(hook, ped) };
            let mut found: Vec<Entity> = own.into_iter().chain(self.car).collect();
            if let Some(list) = unsafe { scan_managed(hook, id::GET_PED_NEARBY_VEHICLES, ped, None) } {
                found.extend(list);
            }
            unsafe { closest_vehicles(hook, [at[0], at[1], z.unwrap_or(me[2])], crate::jobs::REPAIR_REACH * 2.0, &mut found) };
            found
                .into_iter()
                .filter(|e| Some(*e) != truck && e.valid() && unsafe { exists(hook, *e) } && unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &e.cells()) } & 0xFF != 0)
                .map(|e| (flat2(at, unsafe { coords(hook, e) }), e))
                .filter(|(d, _)| *d <= crate::jobs::REPAIR_REACH)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, e)| e)
        });
        let Some(car) = near.or(own) else {
            log_line(hook, &format!("jobs: repair {id}: no vehicle near"));
            return;
        };
        unsafe { fix(hook, car) };
        log_line(hook, &format!("jobs: repair {id}: {} repaired", if Some(car) == own { "the player's vehicle" } else { "the vehicle nearest the call" }));
    }
}

/// Where the work vehicle is made: at the server's place on the ground (near the player, the
/// ground at their level), a few metres aside when the player stands there; a boat on the water
/// near it; a car on the road node nearest the place (with the road's heading) when one is within
/// [`ROAD_NEAR`]. `None` while no ground is found there yet.
unsafe fn spot_for(hook: &Hook, ped: Entity, car: &Car, kind: Kind, me: [f32; 3]) -> Option<([f32; 3], Option<f32>)> {
    let near = flat2(car.at, me) <= GROUND_NEAR;
    let ground_at = |x: f32, y: f32| -> Option<f32> {
        let mut from = Vec::with_capacity(2);
        if let Some(z) = car.z {
            from.push(z + 1.0);
        }
        if near {
            from.push(me[2] + 3.0);
        }
        if from.is_empty() {
            from.push(SKY);
        }
        let found: Vec<f32> = from.iter().filter_map(|&h| unsafe { ground_from(hook, [x, y, 0.0], h) }).collect();
        places_act::pick_ground(&found, near.then_some(me[2]))
    };
    let ground = ground_at(car.at[0], car.at[1]).or(car.z)?;
    let lift = match kind {
        Kind::Car | Kind::Boat => 0.6,
        Kind::Heli | Kind::Plane => 1.0,
    };
    // A cab of the park: beside it, off the road.
    if car.park {
        let node = on_road(car.at, unsafe { road_node(hook, [car.at[0], car.at[1], ground]) });
        for ([x, y], h) in beside(car.at, node, car.kerb) {
            // Level at the middle and at both ends, nothing between it and the place.
            let (fx, fy) = h.map_or((0.0, 1.0), |h| (-h.to_radians().sin(), h.to_radians().cos()));
            let level = [0.0, 2.2, -2.2].into_iter().all(|k| ground_at(x + fx * k, y + fy * k).is_some_and(|g| (g - ground).abs() < 0.6));
            if level && unsafe { probe(hook, [car.at[0], car.at[1], ground + 1.2], [x, y, ground + 1.2], ped) }.is_none() {
                return Some(([x, y, ground + lift], h));
            }
        }
    } else if kind == Kind::Car
        && let Some((p, h)) = on_road(car.at, unsafe { road_node(hook, [car.at[0], car.at[1], ground]) })
    {
        let g = unsafe { ground_from(hook, [p[0], p[1], 0.0], p[2] + 2.0) }.unwrap_or(p[2]);
        return Some(([p[0], p[1], g + lift], Some(h)));
    }
    let f = unsafe { forward(hook, ped) };
    let (fx, fy) = {
        let n = (f[0] * f[0] + f[1] * f[1]).sqrt();
        if n > 0.01 { (f[0] / n, f[1] / n) } else { (0.0, 1.0) }
    };
    let ways = [(fx, fy), (fy, -fx), (-fy, fx), (-fx, -fy)];
    // A boat: the water at the place, else near it.
    if kind == Kind::Boat {
        for reach in [0.0, 8.0, 15.0, 25.0] {
            for (dx, dy) in ways {
                let (x, y) = (car.at[0] + dx * reach, car.at[1] + dy * reach);
                let g = unsafe { ground_from(hook, [x, y, 0.0], SKY) }.unwrap_or(ground);
                if let Some(w) = unsafe { perks_act::water_at(hook, x, y, g) } {
                    return Some(([x, y, w + lift], None));
                }
                if reach == 0.0 {
                    break;
                }
            }
        }
    }
    // The player stands on the place: aside, where the ground is level with it and nothing is between.
    if flat2(car.at, me) < CROWD {
        let eye = [me[0], me[1], me[2] + 1.0];
        for (dx, dy) in ways {
            let (x, y) = (car.at[0] + dx * ASIDE, car.at[1] + dy * ASIDE);
            if let Some(g) = ground_at(x, y)
                && (g - ground).abs() < 2.0
                && unsafe { probe(hook, eye, [x, y, g + 1.0], ped) }.is_none()
            {
                return Some(([x, y, g + lift], None));
            }
        }
    }
    Some(([car.at[0], car.at[1], ground + lift], None))
}

/// A trailer of `key` made behind `car` and hitched to it; `None` when it was not made.
unsafe fn hitch(hook: &Hook, spawner: &mut create::Spawner, car: Entity, key: u64, heading: f32) -> Option<Entity> {
    let at = unsafe { coords(hook, car) };
    let f = unsafe { forward(hook, car) };
    let (x, y) = (at[0] - f[0] * TRAILER_BEHIND, at[1] - f[1] * TRAILER_BEHIND);
    let z = unsafe { ground_from(hook, [x, y, 0.0], at[2] + 3.0) }.map_or(at[2], |g| g + 0.6);
    match spawner.vehicle(hook, key, [x, y, z], heading) {
        Ok(trailer) => {
            let [a, b] = car.cells();
            let [c, d] = trailer.cells();
            unsafe { call(hook, nid::ATTACH_VEHICLE_TO_TRAILER, &[a, b, c, d, u64::from(1.0f32.to_bits())]) };
            log_line(hook, &format!("jobs: a trailer made behind the work vehicle at ({x:.1}, {y:.1}, {z:.1}) and hitched"));
            Some(trailer)
        }
        Err(why) => {
            log_line(hook, &format!("jobs: the trailer was not made: {why}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_car_goes_on_the_road_node_near_the_depot_along_the_road() {
        let depot = [-566.4, -183.0];
        let node = ([-560.0, -190.0, 3.0], 87.5);
        assert_eq!(on_road(depot, Some(node)), Some(node));
        // Too far from the depot: the place itself, the player's heading.
        assert_eq!(on_road(depot, Some(([-566.4, -230.0, 3.0], 87.5))), None);
        assert_eq!(on_road(depot, None), None);
        assert_eq!(on_road(depot, Some(([-560.0, -190.0, 3.0], f32::NAN))), None);
        // The park's cab: in a row along the road, on the park's side, out of its lanes, not on
        // whoever stands at the place; a road running north, the park 8 m east of its middle.
        let park = [8.0, 100.0];
        let spots = beside(park, Some(([0.0, 90.0, 3.0], 0.0)), false);
        assert_eq!(spots[0], ([5.5, 105.0], Some(0.0)));
        assert!(spots.iter().all(|(p, _)| p[0] >= LANES - 0.01 && flat2(park, [p[0], p[1], 0.0]) >= KEEP));
        // The park on the other side; the road running east (270).
        assert!(beside([-8.0, 100.0], Some(([0.0, 90.0, 3.0], 0.0)), false).iter().all(|(p, _)| p[0] <= -LANES + 0.01));
        assert!(beside([50.0, 7.0], Some(([40.0, 0.0, 3.0], 270.0)), false).iter().all(|(p, _)| p[1] >= LANES - 0.01));
        // The place in the lanes themselves: still out of them. No road: around it.
        assert!(beside([1.0, 100.0], Some(([0.0, 90.0, 3.0], 0.0)), false).iter().all(|(p, _)| p[0] >= LANES - 0.01));
        assert_eq!(beside(park, None, false).len(), 16);
        // A car broken down: at the kerb, as near the road as is out of its lanes.
        let kerb = beside([20.0, 100.0], Some(([0.0, 90.0, 3.0], 0.0)), true);
        assert_eq!(kerb[0], ([LANES, 105.0], Some(0.0)));
        // At the edge: still the road.
        assert!(on_road([0.0, 0.0], Some(([ROAD_NEAR, 0.0, 0.0], 0.0))).is_some());
    }
}
