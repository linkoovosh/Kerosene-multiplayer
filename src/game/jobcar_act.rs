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
//! * `vehicle_repair`: Kerosene's own repair (`vehicles.cpp`'s `repair`): `SET_VEHICLE_FIXED`, the
//!   engine's, body's and tank's health full, no dirt; on the vehicle nearest the server's `pos`
//!   within [`crate::jobs::REPAIR_REACH`], else the one the player sits in.
//!
//! Every native is this build's (`Kerosene-src/sdk/vicehook/inc/natives.h`). Not watched in game yet.

use super::*;
use crate::jobs::{Car, CarAsk};
use crate::perks::Kind;

mod nid {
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
        }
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
        if let Some(mut m) = self.make.take()
            && ped.valid()
            && !unsafe { self.make_step(hook, spawner, ped, &mut m, now) }
        {
            self.make = Some(m);
        }
        // Research only (`drive_to`): the player at the wheel of the work vehicle, the game driving.
        if let Some([x, y]) = crate::places::take_drive()
            && ped.valid()
        {
            match self.car.filter(|c| unsafe { exists(hook, *c) }) {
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

    /// The work vehicle and its trailer to go.
    fn go(&mut self) {
        self.leaving.extend(self.car.take().into_iter().chain(self.trailer.take()));
    }

    /// Those to go are deleted, each once the player is not in it.
    unsafe fn let_go(&mut self, hook: &Hook, ped: Entity) {
        if self.leaving.is_empty() || !crate::savewatch::may_change(Instant::now()) {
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
        // Not while the game's autosave may come (`crate::savewatch`): made in its quiet, the wait
        // not counted against MAKE_MOST.
        if !crate::savewatch::may_change(now) {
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

    /// `vehicle_repair {id, pos}`: the vehicle nearest `pos` within the reach, else the player's own.
    unsafe fn repair(&mut self, hook: &Hook, ped: Entity, (id, at): crate::jobs::Repair) {
        let own = unsafe { vehicle_in(hook, ped) };
        let near = at.and_then(|(at, z)| {
            let me = unsafe { coords(hook, ped) };
            let mut found: Vec<Entity> = own.into_iter().chain(self.car).collect();
            if let Some(list) = unsafe { scan_managed(hook, id::GET_PED_NEARBY_VEHICLES, ped, None) } {
                found.extend(list);
            }
            unsafe { closest_vehicles(hook, [at[0], at[1], z.unwrap_or(me[2])], crate::jobs::REPAIR_REACH * 2.0, &mut found) };
            found
                .into_iter()
                .filter(|e| e.valid() && unsafe { exists(hook, *e) } && unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &e.cells()) } & 0xFF != 0)
                .map(|e| (flat2(at, unsafe { coords(hook, e) }), e))
                .filter(|(d, _)| *d <= crate::jobs::REPAIR_REACH)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, e)| e)
        });
        let Some(car) = near.or(own) else {
            log_line(hook, &format!("jobs: repair {id}: no vehicle near"));
            return;
        };
        let [a, b] = car.cells();
        let full = u64::from(1000.0f32.to_bits());
        unsafe {
            call(hook, nid::SET_VEHICLE_FIXED, &[a, b]);
            call(hook, nid::SET_VEHICLE_ENGINE_HEALTH, &[a, b, full]);
            call(hook, nid::SET_VEHICLE_BODY_HEALTH, &[a, b, full]);
            call(hook, nid::SET_VEHICLE_PETROL_TANK_HEALTH, &[a, b, full]);
            call(hook, nid::SET_VEHICLE_DIRT_LEVEL, &[a, b, u64::from(0.0f32.to_bits())]);
        }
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
    // A car: on the road by the depot, along it.
    if kind == Kind::Car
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
        // At the edge: still the road.
        assert!(on_road([0.0, 0.0], Some(([ROAD_NEAR, 0.0, 0.0], 0.0))).is_some());
    }
}
