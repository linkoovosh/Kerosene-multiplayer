//! LinkoArts, 22.12: the fiber's side of the street's traffic (`crate::traffic`, the owner: «в РП
//! порезать трафик машин, оставить 10 %»).
//!
//! * Each frame on an RP server that said a share: the game's two traffic multipliers
//!   (`SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`, `SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`)
//!   at the share, and the parked cars' (`SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME`) only when
//!   the server set it below 100. The moving share is times this game's part of the street
//!   ([`crate::traffic::set_place`], world-sync's shared street owned by place: two players side by side
//!   about half each), the parked only zero at zero. The car multipliers are held here alone; world-sync
//!   holds the pedestrians'. Off RP: only the place below 1.0.
//! * For [`crate::traffic::TRIM_FOR`] after the way in (a change of host keeps the share: nothing to
//!   trim): the street's random cars (population types 1 and 5: the engine's permanent and ambient traffic; not parked, patrol or
//!   scenario ones) over the share, one each [`crate::traffic::TRIM_EVERY`], the farthest that is off
//!   the screen and [`crate::traffic::FAR_M`] from every player, with its driver. Never what a script
//!   or mission made (players' cars, the services', a job's, the taxi park's: population type 7), the
//!   cars this mod made or the player drove, a car with a passenger or a player in it, a train.
//!
//! Natives: this build's (`Kerosene-src/sdk/vicehook/inc/natives.h`). Not watched in game yet.

use super::*;

const SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME: u64 = 0xC729_E2B5_0120_5689;
const IS_ENTITY_ON_SCREEN: u64 = 0x2724_87E0_9EC3_EA2A;
const GET_PED_IN_VEHICLE_SEAT: u64 = 0x8F49_AC99_44BF_22DD;
const GET_VEHICLE_NUMBER_OF_PASSENGERS: u64 = 0x8832_864D_A60C_0E9A;
const IS_THIS_MODEL_A_TRAIN: u64 = 0x3E12_0E8B_03F7_3707;
/// The engine's own moving traffic: permanent and ambient.
const TRAFFIC_TYPES: [u32; 2] = [1, 5];
/// Cars the player drove, remembered.
const DRIVEN_MOST: usize = 8;
/// How often the street's cars are counted for the log (the measure of 100 % against the share).
const CENSUS_EVERY: Duration = Duration::from_secs(10);

static ACT: Mutex<Option<TrafficAct>> = Mutex::new(None);

#[derive(Default)]
struct TrafficAct {
    plan: crate::traffic::Plan,
    driven: Vec<Entity>,
    census_at: Option<Instant>,
    census_line: String,
}

/// Once a frame, before the neighbourhood's: the share held, the street trimmed. `keep`: what this
/// mod made and the player's own cars.
pub(super) unsafe fn tick(hook: &Hook, shared: &Shared, ped: Entity, keep: &[Entity], now: Instant) {
    let Ok(mut act) = ACT.lock() else { return };
    let act = act.get_or_insert_with(Default::default);
    unsafe { act.tick(hook, shared, ped, keep, now) };
}

fn bits(x: f32) -> u64 {
    u64::from(x.to_bits())
}

impl TrafficAct {
    unsafe fn tick(&mut self, hook: &Hook, shared: &Shared, ped: Entity, keep: &[Entity], now: Instant) {
        let share = if crate::rp::is_rp() { crate::traffic::share() } else { None };
        let role = shared.status().role;
        self.plan.watch(&role, share, now);
        if let Some((taken, kept)) = self.plan.ended(now) {
            let kept = kept.map_or("?".to_string(), |k| k.to_string());
            log_line(hook, &format!("traffic: {taken} of the street's random cars taken off in {} s, {kept} kept ({role})", crate::traffic::TRIM_FOR.as_secs()));
        }
        // This game's part of the street (world-sync's, by place): the moving share times it; at zero
        // (indoors, beside an older mod that owns the street) nothing held up and nothing trimmed.
        let place = crate::traffic::place();
        let Some(share) = crate::traffic::held(share, place) else { return };
        unsafe {
            call(hook, id::SET_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, &[bits(share.traffic)]);
            call(hook, id::SET_RANDOM_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, &[bits(share.traffic)]);
            if let Some(parked) = share.parked {
                call(hook, SET_PARKED_VEHICLE_DENSITY_MULTIPLIER_THIS_FRAME, &[bits(parked)]);
            }
        }
        if !ped.valid() {
            return;
        }
        if let Some(car) = unsafe { vehicle_in(hook, ped) }
            && !self.driven.contains(&car)
        {
            self.driven.push(car);
            if self.driven.len() > DRIVEN_MOST {
                self.driven.remove(0);
            }
        }
        if self.census_at.is_none_or(|at| now.saturating_duration_since(at) >= CENSUS_EVERY) {
            self.census_at = Some(now);
            let line = unsafe { census(hook, ped, share) };
            if line != self.census_line {
                log_line(hook, &line);
                self.census_line = line;
            }
        }
        if place <= 0.0 || !self.plan.due(now) {
            return;
        }
        let me = unsafe { coords(hook, ped) };
        let (cars, found) = unsafe { self.street(hook, ped, me, keep) };
        if !self.plan.step(now, cars.len()) {
            return;
        }
        let others: Vec<[f32; 3]> = shared.peers().into_iter().map(|(_, p)| p.p).collect();
        let Some(i) = crate::traffic::pick(&cars, me, &others) else { return };
        unsafe { take_off(hook, found[i]) };
        self.plan.took();
    }

    /// The street's random moving cars around the player, as `crate::traffic` reads them, and their
    /// entities.
    unsafe fn street(&self, hook: &Hook, ped: Entity, me: [f32; 3], keep: &[Entity]) -> (Vec<crate::traffic::Car>, Vec<Entity>) {
        let radius = crate::traffic::RADIUS_M;
        let mut found = Vec::new();
        match unsafe { scan_managed(hook, id::GET_PED_NEARBY_VEHICLES, ped, None) } {
            Some(list) => found.extend(list),
            None => unsafe { closest_vehicles(hook, me, radius, &mut found) },
        }
        let own = unsafe { vehicle_in(hook, ped) };
        let mut cars = Vec::new();
        let mut entities: Vec<Entity> = Vec::new();
        for e in found {
            if Some(e) == own || keep.contains(&e) || self.driven.contains(&e) || entities.contains(&e) || !unsafe { exists(hook, e) } {
                continue;
            }
            let cells = e.cells();
            if unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &cells) } & 0xFF == 0 {
                continue;
            }
            let kind = unsafe { cell(hook, id::GET_ENTITY_POPULATION_TYPE, &cells) } as u32;
            if !TRAFFIC_TYPES.contains(&kind) {
                continue;
            }
            let at = unsafe { coords(hook, e) };
            if flat_apart(me, at) > radius {
                continue;
            }
            let model = unsafe { cell(hook, id::GET_ENTITY_MODEL, &cells) } as u32;
            if unsafe { cell(hook, IS_THIS_MODEL_A_TRAIN, &[u64::from(model)]) } & 0xFF != 0 {
                continue;
            }
            if unsafe { cell(hook, GET_VEHICLE_NUMBER_OF_PASSENGERS, &cells) } as u32 as i32 > 0 {
                continue;
            }
            let driver = unsafe { entity_of(hook, GET_PED_IN_VEHICLE_SEAT, &[cells[0], cells[1], (-1i64) as u64]) };
            if driver.valid() && unsafe { cell(hook, id::IS_PED_A_PLAYER, &driver.cells()) } & 0xFF != 0 {
                continue;
            }
            let on_screen = unsafe { cell(hook, IS_ENTITY_ON_SCREEN, &cells) } & 0xFF != 0;
            cars.push(crate::traffic::Car { at, on_screen });
            entities.push(e);
        }
        (cars, entities)
    }
}

/// One line: the vehicles within [`crate::traffic::RADIUS_M`] of the player by kind (moving: population
/// 1 and 5; parked: 2; patrol and scenario: 3 and 4; scripts' and missions': 7, the players' and the
/// jobs' among them), and the share held.
unsafe fn census(hook: &Hook, ped: Entity, share: crate::traffic::Share) -> String {
    let me = unsafe { coords(hook, ped) };
    let mut found = Vec::new();
    match unsafe { scan_managed(hook, id::GET_PED_NEARBY_VEHICLES, ped, None) } {
        Some(list) => found.extend(list),
        None => unsafe { closest_vehicles(hook, me, crate::traffic::RADIUS_M, &mut found) },
    }
    found.sort_by_key(|e| (e.a, e.b));
    found.dedup();
    let mut n = [0usize; 4];
    for e in found {
        if !unsafe { exists(hook, e) } || flat_apart(me, unsafe { coords(hook, e) }) > crate::traffic::RADIUS_M {
            continue;
        }
        let cells = e.cells();
        if unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &cells) } & 0xFF == 0 {
            continue;
        }
        match unsafe { cell(hook, id::GET_ENTITY_POPULATION_TYPE, &cells) } as u32 {
            1 | 5 => n[0] += 1,
            2 => n[1] += 1,
            3 | 4 => n[2] += 1,
            _ => n[3] += 1,
        }
    }
    let parked = share.parked.map_or("game's own".to_string(), |p| format!("{:.0} %", p * 100.0));
    format!(
        "traffic: within {:.0} m: {} moving, {} parked, {} patrol or scenario, {} scripts'; share {:.0} % (place {:.2}), parked {parked}",
        crate::traffic::RADIUS_M,
        n[0],
        n[1],
        n[2],
        n[3],
        share.traffic * 100.0,
        crate::traffic::place()
    )
}

/// A street car gone with its driver, as `sweep_city` takes the street's own: ours first, then by
/// its own native, and by the generic one if that left it standing.
unsafe fn take_off(hook: &Hook, car: Entity) {
    let cells = car.cells();
    let driver = unsafe { entity_of(hook, GET_PED_IN_VEHICLE_SEAT, &[cells[0], cells[1], (-1i64) as u64]) };
    unsafe {
        if driver.valid() && exists(hook, driver) && cell(hook, id::IS_PED_A_PLAYER, &driver.cells()) & 0xFF == 0 {
            let d = driver.cells();
            let mut r = driver;
            call(hook, id::SET_ENTITY_AS_MISSION_ENTITY, &[d[0], d[1], 1, 1]);
            call(hook, id::DELETE_PED, &[&mut r as *mut Entity as u64]);
            if exists(hook, driver) {
                delete(hook, driver);
            }
        }
        let mut r = car;
        call(hook, id::SET_ENTITY_AS_MISSION_ENTITY, &[cells[0], cells[1], 1, 1]);
        call(hook, id::DELETE_VEHICLE, &[&mut r as *mut Entity as u64]);
        if exists(hook, car) {
            delete(hook, car);
        }
    }
}
