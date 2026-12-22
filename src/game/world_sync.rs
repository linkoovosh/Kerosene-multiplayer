//! LinkoArts: the world the same on every screen, the game's half (`crate::sync` is the rest).
//!
//! * A driver's car goes out with its doors, windows, health, siren and version, and the copies
//!   of the others' cars are given theirs (`car_state`, `car_presets`, `car_wreck`).
//! * Each player's stars ride on their gun (`Gun::wl`), and so does a reload (`Gun::rl`).
//! * A player with stars sends the police around them on the packet of their own spawns
//!   (`t` = "o"), flagged as police; every other game draws it there, police cars in their
//!   police version with an officer at the wheel (`police_sync`).
//! * A grenade is followed in its thrower's game until it goes off, and set off in the others'
//!   games where it did (`explosions`).
//!
//! Every native is this build's (`Kerosene-src/sdk/vicehook/inc/natives.h`, build 1.0.2.1); the
//! confidence natives.h gives each is noted by it. None of this has been watched in game yet:
//! each part has its switch in `Multi\settings.ini`.

use super::*;
use crate::sync::{CarChange, CarLook, Throw, Thrown};

mod nid {
    /// corroborated
    pub const IS_VEHICLE_DOOR_FULLY_OPEN: u64 = 0xC385_6EF8_851E_6EEB;
    /// guide
    pub const IS_VEHICLE_DOOR_BROKEN: u64 = 0xFD52_CBFD_1686_44A9;
    /// corroborated
    pub const IS_VEHICLE_WINDOW_INTACT: u64 = 0xC1FA_4ED3_F186_EF59;
    /// corroborated
    pub const GET_VEHICLE_BODY_HEALTH: u64 = 0x81CC_3E91_BDEE_C47A;
    /// corroborated
    pub const GET_VEHICLE_ENGINE_HEALTH: u64 = 0xBC4D_DF7E_6F24_0053;
    /// inferred-medium
    pub const IS_VEHICLE_SIREN_ON: u64 = 0x2BD8_340A_7E06_12F6;
    /// corroborated
    pub const IS_ENTITY_DEAD: u64 = 0x18AF_B445_82A4_E077;
    /// corroborated
    pub const SET_VEHICLE_DOOR_OPEN: u64 = 0x5B98_DBED_AAF3_1C6D;
    /// corroborated
    pub const SET_VEHICLE_DOOR_SHUT: u64 = 0xE02F_15F6_95C3_DB46;
    /// corroborated
    pub const SET_VEHICLE_DOOR_BROKEN: u64 = 0x5E39_287F_6999_30DF;
    /// corroborated
    pub const REMOVE_VEHICLE_WINDOW: u64 = 0xEA0D_220E_8BA0_EA5D;
    /// corroborated
    pub const SET_VEHICLE_BODY_HEALTH: u64 = 0x0D73_985F_AA33_551B;
    /// corroborated
    pub const SET_VEHICLE_ENGINE_HEALTH: u64 = 0x74B9_AB10_7423_A466;
    /// corroborated
    pub const EXPLODE_VEHICLE: u64 = 0x13A8_9628_8A23_1261;
    /// `_GET_POSSIBLE_PRESETS_FOR_VEHICLE` (vehicle, out*): the presets of the car's current kit,
    /// as the game's managed array. Kerosene's `vehpresets.cpp`, checked in game.
    pub const GET_POSSIBLE_PRESETS: u64 = 0xC16C_62D9_131B_10A7;
    /// `_APPLY_VEHICLE_PRESET_BY_HASH` (vehicle, preset): kit, parts and livery. Kerosene, checked.
    pub const APPLY_PRESET: u64 = 0x6641_A3E9_5C5A_9BCF;
    /// corroborated
    pub const IS_PED_RELOADING: u64 = 0x739B_A6AE_DB4E_FF39;
    /// corroborated
    pub const MAKE_PED_RELOAD: u64 = 0x0081_04EC_861E_1AEE;
    /// corroborated
    pub const ADD_EXPLOSION: u64 = 0x6256_DACF_8290_A709;
    /// corroborated
    pub const GET_COORDS_OF_PROJECTILE_TYPE_WITHIN_DISTANCE: u64 = 0x97EF_AD20_28C3_69F5;
    /// corroborated
    pub const GET_PED_RELATIONSHIP_GROUP_HASH: u64 = 0x9D26_A0FB_8242_2FB7;
}

/// Presets that leave a car without its body (Kerosene 0.10.0): never sent, never applied.
const BODYLESS: [u32; 3] = [0x526B_C3A0, 0x6459_677B, 0x691E_2C3B];

/// How often the local player's car is read for its state.
const CAR_EVERY: Duration = Duration::from_millis(250);
/// How often a car's version is read again (it changes only in a garage or Kerosene's menu).
const PRESET_EVERY: Duration = Duration::from_secs(5);
/// How often the street around a wanted player is searched for police; in between, only the
/// police already found are read again, at the street's own rate.
const POLICE_SCAN: Duration = Duration::from_secs(1);
/// The game's officers around an officer: how far, how often looked at.
const COPS_M: f32 = 200.0;
const COPS_EVERY: Duration = Duration::from_millis(250);
/// How far a grenade is looked for around its thrower.
const THROW_REACH: f32 = 150.0;
/// Within this of the local player an explosion from another game takes nothing off here:
/// the thrower's game says what it took off this player (`crate::fight`).
const BLAST_SPARED: f32 = 12.0;
/// Tries at seating an officer of the sent model before a copy of a police car takes the
/// usual driver.
const OFFICER_TRIES: u8 = 3;

/// A float a native returned, from its cell.
fn float_of(cell: u64) -> f32 {
    f32::from_bits(cell as u32)
}

fn yes(cell: u64) -> bool {
    cell & 0xFF != 0
}

/// The game's managed array of 32-bit hashes a native writes a pointer to (Kerosene read it in
/// game: the count at +0x10, 4-byte hashes from +0x28).
unsafe fn hashes(hook: &Hook, native: u64, e: Entity) -> Vec<u32> {
    #[repr(align(16))]
    struct Aligned([u64; 8]);
    let mut buf = Aligned([0u64; 8]);
    let [a, b] = e.cells();
    unsafe { call(hook, native, &[a, b, buf.0.as_mut_ptr() as u64]) };
    let array = buf.0[0];
    // One check of the header and one of the hashes, then plain reads: `rd32` would ask the
    // system again for every hash.
    if array == 0 || !unsafe { readable(array, 0x28) } {
        return Vec::new();
    }
    let count = unsafe { ((array + 0x10) as *const u64).read_unaligned() };
    if count == 0 || count > 1024 || !unsafe { readable(array + 0x28, count as usize * 4) } {
        return Vec::new();
    }
    (0..count)
        .map(|i| unsafe { ((array + 0x28 + i * 4) as *const u32).read_unaligned() })
        .filter(|h| *h != 0)
        .collect()
}

/// The version a car is in: the first preset of its kit that keeps the body. `0`: none read.
unsafe fn preset_of(hook: &Hook, car: Entity) -> u32 {
    unsafe { hashes(hook, nid::GET_POSSIBLE_PRESETS, car) }
        .into_iter()
        .find(|p| !BODYLESS.contains(p))
        .unwrap_or(0)
}

/// A street car's version, for `street_act`.
pub(super) unsafe fn version_of(hook: &Hook, car: Entity) -> u32 {
    unsafe { preset_of(hook, car) }
}

/// What a car looks like now: its doors, windows, health and siren, whether it is a wreck.
pub(super) unsafe fn car_state(hook: &Hook, car: Entity) -> Ride {
    let [a, b] = car.cells();
    let mut look = Ride::default();
    for door in 0..crate::sync::DOORS {
        if yes(unsafe { cell(hook, nid::IS_VEHICLE_DOOR_BROKEN, &[a, b, u64::from(door)]) }) {
            look.db |= 1 << door;
        } else if yes(unsafe { cell(hook, nid::IS_VEHICLE_DOOR_FULLY_OPEN, &[a, b, u64::from(door)]) }) {
            look.dr |= 1 << door;
        }
    }
    for window in 0..crate::sync::WINDOWS {
        if !yes(unsafe { cell(hook, nid::IS_VEHICLE_WINDOW_INTACT, &[a, b, u64::from(window)]) }) {
            look.wb |= 1 << window;
        }
    }
    (look.bh, look.eh) = unsafe { car_health(hook, car) };
    look.sr = yes(unsafe { cell(hook, nid::IS_VEHICLE_SIREN_ON, &[a, b]) });
    look.dd = unsafe { wrecked(hook, car) };
    look
}

/// Its body's and its engine's health.
pub(super) unsafe fn car_health(hook: &Hook, car: Entity) -> (Option<i16>, Option<i16>) {
    let health = |native| {
        let v = float_of(unsafe { cell(hook, native, &car.cells()) });
        v.is_finite().then(|| v.clamp(-4000.0, 1000.0) as i16)
    };
    (health(nid::GET_VEHICLE_BODY_HEALTH), health(nid::GET_VEHICLE_ENGINE_HEALTH))
}

pub(super) unsafe fn wrecked(hook: &Hook, e: Entity) -> bool {
    yes(unsafe { cell(hook, nid::IS_ENTITY_DEAD, &e.cells()) })
}

/// Makes a car what `want` says beyond what `look` says it was given already (`street_act`).
pub(super) unsafe fn dress_street(hook: &Hook, cfg: &Config, look: &mut crate::sync::CarLook, car: Entity, want: &Ride) {
    let mut want = *want;
    if !cfg.car_state {
        want = Ride { pr: want.pr, sr: want.sr, ..Ride::at(want.m, want.p, want.h) };
    }
    if !cfg.car_presets {
        want.pr = 0;
    }
    let (changes, next) = crate::sync::car_changes(look, &want);
    *look = next;
    for change in changes {
        unsafe { apply(hook, cfg, car, change, want.lb == 2) };
    }
}

/// [`entities::SIREN`] while the car's siren is on.
pub(super) unsafe fn siren_on(hook: &Hook, car: Entity) -> u32 {
    if yes(unsafe { cell(hook, nid::IS_VEHICLE_SIREN_ON, &car.cells()) }) { u32::from(entities::SIREN) } else { 0 }
}

/// Puts a copy in the version `preset` comes from, unless its kit has that preset already (the
/// same kit: a plain car stays as the game made it).
unsafe fn give_preset(hook: &Hook, car: Entity, preset: u32) -> bool {
    if preset == 0 || BODYLESS.contains(&preset) {
        return false;
    }
    if unsafe { hashes(hook, nid::GET_POSSIBLE_PRESETS, car) }.contains(&preset) {
        return false;
    }
    let [a, b] = car.cells();
    unsafe { call(hook, nid::APPLY_PRESET, &[a, b, u64::from(preset)]) };
    true
}

/// A service's car in its version (`crate::perks::Dress`): `preset` by its hash when the car's kit
/// has it not already; else `n`: the kit's own preset of that number (round its count), the fire
/// engine's by its station. Returns how many presets the kit has and the one put on (`0`: none).
pub(super) unsafe fn dress(hook: &Hook, car: Entity, preset: Option<u32>, n: Option<u32>) -> (usize, u32) {
    let kit: Vec<u32> = unsafe { hashes(hook, nid::GET_POSSIBLE_PRESETS, car) }.into_iter().filter(|p| !BODYLESS.contains(p)).collect();
    let pick = dress_pick(&kit, preset, n);
    if pick != 0 {
        let [a, b] = car.cells();
        unsafe { call(hook, nid::APPLY_PRESET, &[a, b, u64::from(pick)]) };
    }
    (kit.len(), pick)
}

/// Which preset a service's car is given: see [`dress`].
fn dress_pick(kit: &[u32], preset: Option<u32>, n: Option<u32>) -> u32 {
    match (preset.filter(|p| *p != 0 && !BODYLESS.contains(p)), n) {
        // Of the car's kit already: the car is that version as the game made it.
        (Some(p), _) if kit.contains(&p) => 0,
        (Some(p), _) => p,
        (None, Some(n)) if !kit.is_empty() => kit[n as usize % kit.len()],
        _ => 0,
    }
}

/// Turns a copy's siren on or off: the game's own (`game_siren`; `quiet`: its lights alone), else with
/// the native `settings.ini` names, when it names one.
pub(super) unsafe fn siren(hook: &Hook, cfg: &Config, car: Entity, on: bool, quiet: bool) {
    if crate::police::game_siren(cfg) {
        unsafe { police_act::game_siren(hook, car, on, quiet) };
        return;
    }
    let Some(native) = crate::config::native_id(&cfg.siren_native) else { return };
    let [a, b] = car.cells();
    unsafe { call(hook, native, &[a, b, u64::from(on)]) };
}

/// The relationship group a ped is filed under.
unsafe fn group_of(hook: &Hook, ped: Entity) -> u32 {
    unsafe { cell(hook, nid::GET_PED_RELATIONSHIP_GROUP_HASH, &ped.cells()) as u32 }
}

/// Whether `ped` is fighting `target`.
unsafe fn fighting(hook: &Hook, ped: Entity, target: Entity) -> bool {
    let [a, b] = ped.cells();
    let [c, d] = target.cells();
    yes(unsafe { cell(hook, id::IS_PED_IN_COMBAT, &[a, b, c, d]) })
}

/// The driver of `car`, if it has one.
unsafe fn driver_of(hook: &Hook, car: Entity) -> Option<Entity> {
    let [v, w] = car.cells();
    let ped = unsafe { entity_of(hook, id::GET_PED_IN_VEHICLE_SEAT, &[v, w, DRIVER_SEAT as u64]) };
    ped.valid().then_some(ped)
}

/// What the local player's car looked like when last read.
#[derive(Default)]
struct OwnCar {
    car: Entity,
    at: Option<Instant>,
    preset_at: Option<Instant>,
    look: Ride,
}

/// One police officer or car found around the wanted player.
struct Cop {
    e: Entity,
    seen: entities::Seen,
}

/// The state of the world sync the script pass keeps between frames.
pub(super) struct WorldSync {
    own: OwnCar,
    /// The police around the local player while they have stars, and when it is next looked for
    /// and next read.
    police: Vec<Cop>,
    police_scan: Instant,
    police_read: Instant,
    /// Each car's version, read once in a while: `(entity, preset, when)`.
    presets: Vec<(Entity, u32, Instant)>,
    /// What the log last said of the police, so it says it once.
    police_said: String,
    /// The game's officers around ([`WorldSync::cops`]) and how those look.
    beat: Vec<Entity>,
    beat_models: std::collections::HashSet<u32>,
    beat_watch: crate::lawpass::Cops,
    beat_scan: Instant,
    beat_read: Instant,
    /// The grenade the local player threw, while it is followed.
    throw: Option<Throw>,
}

impl WorldSync {
    pub(super) fn new(now: Instant) -> WorldSync {
        WorldSync {
            own: OwnCar::default(),
            police: Vec::new(),
            police_scan: now,
            police_read: now,
            presets: Vec::new(),
            police_said: String::new(),
            beat: Vec::new(),
            beat_models: Default::default(),
            beat_watch: Default::default(),
            beat_scan: now,
            beat_read: now,
            throw: None,
        }
    }

    /// The local player's car as it goes out: `ride` (its model and place) and what it looks
    /// like, read every [`CAR_EVERY`].
    pub(super) unsafe fn own_car(&mut self, hook: &Hook, cfg: &Config, car: Option<Entity>, ride: Ride, now: Instant) -> Ride {
        let Some(car) = car.filter(|_| cfg.car_state || cfg.car_presets) else {
            self.own = OwnCar::default();
            return ride;
        };
        if self.own.car != car {
            self.own = OwnCar { car, ..OwnCar::default() };
        }
        if cfg.car_state && self.own.at.is_none_or(|at| now >= at + CAR_EVERY) {
            self.own.at = Some(now);
            let read = unsafe { car_state(hook, car) };
            self.own.look = Ride { pr: self.own.look.pr, ..read };
        }
        if cfg.car_presets && self.own.preset_at.is_none_or(|at| now >= at + PRESET_EVERY) {
            self.own.preset_at = Some(now);
            self.own.look.pr = unsafe { preset_of(hook, car) };
        }
        let look = self.own.look;
        Ride { dr: look.dr, db: look.db, wb: look.wb, bh: look.bh, eh: look.eh, sr: look.sr, dd: look.dd, pr: look.pr, ..ride }
    }

    /// The police around the local player while they have `wanted` stars: looked for every
    /// [`POLICE_SCAN`], the ones found read again at the street's rate. Their entities are what
    /// the host's street must leave out (they go on the police list instead).
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn police(&mut self, hook: &Hook, cfg: &Config, shared: &Shared, ped: Entity, wanted: i32, skip: &[Entity], now: Instant) {
        let connected = shared.status().connected;
        if !cfg.police_sync || !cfg.entities || wanted <= 0 || !ped.valid() || !connected {
            if !self.police.is_empty() {
                self.police.clear();
                self.say(hook, wanted, "police: none sent (no stars, or not in a lobby)".into());
            }
            return;
        }
        if now >= self.police_scan {
            self.police_scan = now + POLICE_SCAN;
            self.police_read = now;
            unsafe { self.scan(hook, cfg, ped, skip, now) };
            let cars = self.police.iter().filter(|c| c.seen.k == entities::VEHICLE).count();
            let line = format!(
                "police: {} around the player with {wanted} stars sent ({cars} cars, {} officers)",
                self.police.len(),
                self.police.len() - cars
            );
            self.say(hook, wanted, line);
            return;
        }
        if now < self.police_read {
            return;
        }
        self.police_read = now + Duration::from_millis(1000 / u64::from(cfg.ent_hz.clamp(1, 10)));
        let here = unsafe { coords(hook, ped) };
        let reach = cfg.police_radius * 1.25;
        self.police.retain_mut(|cop| {
            if !unsafe { exists(hook, cop.e) } {
                return false;
            }
            let (f, d, pr) = (cop.seen.f, cop.seen.d, cop.seen.pr);
            cop.seen = unsafe { seen_of(hook, cop.e) };
            cop.seen.f = f;
            cop.seen.d = d;
            cop.seen.pr = pr;
            if cop.seen.k == entities::VEHICLE {
                let [a, b] = cop.e.cells();
                let on = yes(unsafe { cell(hook, nid::IS_VEHICLE_SIREN_ON, &[a, b]) });
                cop.seen.f = (cop.seen.f & !entities::SIREN) | if on { entities::SIREN } else { 0 };
            }
            apart(here, cop.seen.p) <= reach
        });
    }

    fn say(&mut self, hook: &Hook, _wanted: i32, line: String) {
        if self.police_said != line {
            log_line(hook, &line);
            self.police_said = line;
        }
    }

    /// Looks for the police around the player: the nearest of what the game has around them,
    /// police by a siren, by fighting the player, or by its relationship group.
    unsafe fn scan(&mut self, hook: &Hook, cfg: &Config, ped: Entity, skip: &[Entity], now: Instant) {
        let here = unsafe { coords(hook, ped) };
        let own = unsafe { vehicle_in(hook, ped) };
        let radius = cfg.police_radius.clamp(20.0, 300.0);
        let groups = cfg.police_group_hashes();
        let mut found: Vec<Entity> = Vec::new();
        for (native, third) in [
            (id::GET_PED_NEARBY_PEDS, Some((-1i64) as u64)),
            (id::GET_PED_NEARBY_VEHICLES, None),
        ] {
            match unsafe { scan_managed(hook, native, ped, third) } {
                Some(list) => found.extend(list),
                None if native == id::GET_PED_NEARBY_PEDS => unsafe { closest_peds(hook, here, radius, &mut found) },
                None => unsafe { closest_vehicles(hook, here, radius, &mut found) },
            }
        }
        // The nearest first, and only what is in reach: the checks below cost a call or two
        // each, so they are made on as few as will do.
        let mut near: Vec<(f32, Entity)> = Vec::new();
        for e in found {
            if e == ped || Some(e) == own || skip.contains(&e) || near.iter().any(|(_, n)| *n == e) {
                continue;
            }
            let d = apart(here, unsafe { coords(hook, e) });
            if d <= radius {
                near.push((d, e));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let most = cfg.police_most.clamp(1, 16) as usize;
        let mut cops: Vec<Cop> = Vec::new();
        for (_, e) in near {
            if cops.len() >= most {
                break;
            }
            let cells = e.cells();
            if !unsafe { exists(hook, e) } {
                continue;
            }
            let a_vehicle = yes(unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &cells) });
            let a_ped = !a_vehicle && yes(unsafe { cell(hook, id::IS_ENTITY_A_PED, &cells) });
            let (flags, driver_model) = if a_vehicle {
                let on = yes(unsafe { cell(hook, nid::IS_VEHICLE_SIREN_ON, &cells) });
                let driver = unsafe { driver_of(hook, e) };
                let cop_driver = driver.is_some_and(|d| unsafe { fighting(hook, d, ped) || groups.contains(&group_of(hook, d)) });
                if !on && !cop_driver {
                    continue;
                }
                let model = driver.map(|d| unsafe { cell(hook, id::GET_ENTITY_MODEL, &d.cells()) }).unwrap_or(0);
                (entities::POLICE | if on { entities::SIREN } else { 0 }, model)
            } else if a_ped {
                // An officer in a car is drawn by the car, which seats one of its own.
                if yes(unsafe { cell(hook, id::IS_PED_A_PLAYER, &cells) }) || unsafe { riding(hook, e) } {
                    continue;
                }
                if !unsafe { fighting(hook, e, ped) } && !groups.contains(&unsafe { group_of(hook, e) }) {
                    continue;
                }
                (entities::POLICE, 0)
            } else {
                continue;
            };
            let mut seen = unsafe { seen_of(hook, e) };
            if seen.m == 0 {
                continue;
            }
            seen.f = flags;
            seen.d = driver_model;
            if a_vehicle && cfg.car_presets {
                seen.pr = unsafe { self.preset_cached(hook, e, now) };
            }
            cops.push(Cop { e, seen });
        }
        self.presets.retain(|(e, _, at)| now < *at + PRESET_EVERY * 6 && cops.iter().any(|c| c.e == *e));
        self.police = cops;
    }

    /// A police car's version, read once every [`PRESET_EVERY`].
    unsafe fn preset_cached(&mut self, hook: &Hook, car: Entity, now: Instant) -> u32 {
        if let Some((_, preset, at)) = self.presets.iter().find(|(e, _, _)| *e == car)
            && now < *at + PRESET_EVERY
        {
            return *preset;
        }
        let preset = unsafe { preset_of(hook, car) };
        self.presets.retain(|(e, _, _)| *e != car);
        self.presets.push((car, preset, now));
        preset
    }

    /// The game's officers around an officer (`crate::lawpass::watching`): one killed by this player is
    /// told to the server, the game's own stars being off. `players`: the others' doubles.
    pub(super) unsafe fn cops(&mut self, hook: &Hook, cfg: &Config, ped: Entity, players: &[Entity], now: Instant) {
        if !crate::lawpass::watching() || !ped.valid() {
            self.beat.clear();
            return;
        }
        if now < self.beat_read {
            return;
        }
        self.beat_read = now + COPS_EVERY;
        let here = unsafe { coords(hook, ped) };
        if now >= self.beat_scan {
            self.beat_scan = now + POLICE_SCAN;
            let mut found: Vec<Entity> = Vec::new();
            match unsafe { scan_managed(hook, id::GET_PED_NEARBY_PEDS, ped, Some((-1i64) as u64)) } {
                Some(list) => found.extend(list),
                None => unsafe { closest_peds(hook, here, COPS_M, &mut found) },
            }
            let groups = cfg.police_group_hashes();
            for e in found {
                if e == ped || players.contains(&e) || self.beat.contains(&e) || !unsafe { exists(hook, e) } {
                    continue;
                }
                if yes(unsafe { cell(hook, id::IS_PED_A_PLAYER, &e.cells()) }) {
                    continue;
                }
                // A copy of another's street has no group: known by the look of one that had.
                let model = unsafe { cell(hook, id::GET_ENTITY_MODEL, &e.cells()) } as u32;
                let cop = groups.contains(&unsafe { group_of(hook, e) });
                if cop && model != 0 {
                    self.beat_models.insert(model);
                }
                if cop || self.beat_models.contains(&model) {
                    self.beat.push(e);
                }
            }
        }
        self.beat.retain(|e| unsafe { exists(hook, *e) } && apart(here, unsafe { coords(hook, *e) }) <= COPS_M * 2.0);
        let car = unsafe { vehicle_in(hook, ped) };
        let key = |e: &Entity| {
            let [a, b] = e.cells();
            a ^ b.rotate_left(32)
        };
        let seen: Vec<(u64, bool, bool)> = self
            .beat
            .iter()
            .map(|e| {
                let [a, b] = e.cells();
                let dead = yes(unsafe { cell(hook, nid::IS_ENTITY_DEAD, &[a, b]) });
                let by = |[c, d]: [u64; 2]| yes(unsafe { cell(hook, id::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, &[a, b, c, d, 1, 1]) });
                (key(e), dead, dead && (by(ped.cells()) || car.is_some_and(|car| by(car.cells()))))
            })
            .collect();
        for k in self.beat_watch.step(&seen) {
            let Some(e) = self.beat.iter().find(|e| key(e) == k) else { continue };
            let p = unsafe { coords(hook, *e) };
            log_line(hook, &format!("police: one of the game's officers killed by this player at {:.0} {:.0}", p[0], p[1]));
            crate::rp::send_soon("cop_npc_killed", serde_json::json!({ "p": [p[0], p[1]] }));
        }
    }

    /// The police found, as they go on the wire.
    pub(super) fn police_seen(&self) -> Vec<entities::Seen> {
        self.police.iter().map(|cop| cop.seen).collect()
    }

    /// The police found: what the host's street leaves out and the sweep keeps.
    pub(super) fn police_entities(&self) -> Vec<Entity> {
        self.police.iter().map(|cop| cop.e).collect()
    }

    /// Follows a grenade the local player threw (`gun`, this frame), and sends where it went off.
    pub(super) unsafe fn throws(&mut self, hook: &Hook, cfg: &Config, shared: &Shared, ped: Entity, gun: Gun, now: Instant) {
        if !cfg.explosions || !ped.valid() {
            self.throw = None;
            return;
        }
        if self.throw.is_none() && gun.sg && unsafe { thrown(hook, gun.w) } {
            self.throw = Some(Throw::new(gun.w, now));
        }
        let Some(throw) = self.throw.as_mut() else { return };
        let [a, b] = ped.cells();
        #[repr(align(16))]
        struct Out([u64; 4]);
        let mut out = Out([0; 4]);
        let found = yes(unsafe {
            cell(
                hook,
                nid::GET_COORDS_OF_PROJECTILE_TYPE_WITHIN_DISTANCE,
                &[a, b, u64::from(throw.w), u64::from(THROW_REACH.to_bits()), out.0.as_mut_ptr() as u64, 1, 0],
            )
        });
        let at = unpack([out.0[0], out.0[1]]);
        match throw.look(found.then_some(at), now) {
            Thrown::Flying => {}
            Thrown::WentOff(p) => {
                let w = throw.w;
                self.throw = None;
                let status = shared.status();
                if status.enabled && status.connected {
                    shared.fire(crate::proto::Shot::explosion(w, p, cfg.explosion_type));
                    log_line(hook, &format!("explosions: a grenade went off at {:.1},{:.1},{:.1}; sent", p[0], p[1], p[2]));
                }
            }
            Thrown::Lost => self.throw = None,
        }
    }
}

/// Whether `weapon` is one that is thrown (`GROUP_THROWN`).
pub(super) unsafe fn thrown(hook: &Hook, weapon: u32) -> bool {
    weapon != 0 && unsafe { cell(hook, id::GET_WEAPONTYPE_GROUP, &[u64::from(weapon)]) } as u32 == joaat("GROUP_THROWN")
}

/// Whether the local player is reloading, when reloads are sent.
pub(super) unsafe fn reloading(hook: &Hook, cfg: &Config, ped: Entity) -> bool {
    cfg.reload_sync && ped.valid() && yes(unsafe { cell(hook, nid::IS_PED_RELOADING, &ped.cells()) })
}

/// What a double of a player has been given beyond what `Puppet` keeps.
#[derive(Default)]
pub(super) struct PuppetSync {
    /// What the copy of the player's car has been given.
    pub(super) look: CarLook,
    /// Whether the double has been made to reload for the reload going on.
    reloading: bool,
    /// LinkoArts: the double lies knocked out (`crate::rp`): how it was laid down, and which
    /// entity was laid down (one made anew is laid down again).
    pub(super) lying: Option<crate::downed::Lay>,
    pub(super) laid: Entity,
    pub(super) hold: crate::downed::Hold,
}

/// The player is reloading (`rl`): the double reloads once for it.
pub(super) unsafe fn reload(hook: &Hook, cfg: &Config, sync: &mut PuppetSync, double: Entity, rl: bool) {
    if !cfg.reload_sync || !double.valid() {
        return;
    }
    if rl && !sync.reloading {
        unsafe { call(hook, nid::MAKE_PED_RELOAD, &double.cells()) };
    }
    sync.reloading = rl;
}

/// Gives the copy of another player's car what their game says it has.
pub(super) unsafe fn dress_ride(hook: &Hook, cfg: &Config, sync: &mut PuppetSync, car: Entity, ride: &Ride) {
    if !cfg.car_state && !cfg.car_presets {
        return;
    }
    let mut want = *ride;
    if !cfg.car_state {
        want = Ride { pr: ride.pr, ..Ride::at(ride.m, ride.p, ride.h) };
    }
    if !cfg.car_presets {
        want.pr = 0;
    }
    let (changes, look) = crate::sync::car_changes(&sync.look, &want);
    sync.look = look;
    for change in changes {
        unsafe { apply(hook, cfg, car, change, ride.lb == 2) };
    }
}

/// One change on a copy of a car (`quiet`: its siren is the lights alone).
unsafe fn apply(hook: &Hook, cfg: &Config, car: Entity, change: CarChange, quiet: bool) {
    let [a, b] = car.cells();
    unsafe {
        match change {
            CarChange::OpenDoor(door) => {
                call(hook, nid::SET_VEHICLE_DOOR_OPEN, &[a, b, u64::from(door), 0, 0]);
            }
            CarChange::ShutDoor(door) => {
                call(hook, nid::SET_VEHICLE_DOOR_SHUT, &[a, b, u64::from(door), 0]);
            }
            CarChange::TearDoor(door) => {
                call(hook, nid::SET_VEHICLE_DOOR_BROKEN, &[a, b, u64::from(door), 1]);
            }
            CarChange::BreakWindow(window) => {
                call(hook, nid::REMOVE_VEHICLE_WINDOW, &[a, b, u64::from(window)]);
            }
            CarChange::Body(health) => {
                call(hook, nid::SET_VEHICLE_BODY_HEALTH, &[a, b, u64::from(health.to_bits())]);
            }
            CarChange::Engine(health) => {
                call(hook, nid::SET_VEHICLE_ENGINE_HEALTH, &[a, b, u64::from(health.to_bits())]);
            }
            CarChange::Siren(on) => siren(hook, cfg, car, on, quiet),
            CarChange::Preset(preset) => {
                if give_preset(hook, car, preset) {
                    log_line(hook, &format!("car state: a copy put in its driver's version 0x{preset:08X}"));
                }
            }
            CarChange::Wreck if cfg.car_wreck => {
                // A copy is made invincible; a wreck is not.
                call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]);
                call(hook, nid::EXPLODE_VEHICLE, &[a, b, 1, 0, 0, 0]);
                log_line(hook, "car state: a player's car was wrecked; its copy blown up");
            }
            CarChange::Dead if cfg.car_wreck => {
                call(hook, nid::SET_VEHICLE_ENGINE_HEALTH, &[a, b, u64::from((-4000.0f32).to_bits())]);
                call(hook, nid::SET_VEHICLE_BODY_HEALTH, &[a, b, u64::from(0.0f32.to_bits())]);
            }
            CarChange::Wreck | CarChange::Dead => {}
        }
    }
}

/// What a copy of an entity another game sent has been given beyond what `Remote` keeps.
#[derive(Default)]
pub(super) struct CopyLook {
    /// Whether it has been looked at once since it was made.
    dressed: bool,
    /// The siren it was last given.
    siren: bool,
    /// Tries at seating an officer of the sent model.
    pub(super) officer_tries: u8,
}

/// Gives a copy of a police car (or of any car sent with a version) its version and siren:
/// once when it is made, and the siren again whenever it changes.
pub(super) unsafe fn dress_copy(hook: &Hook, cfg: &Config, look: &mut CopyLook, car: Entity, seen: &entities::Seen) {
    if seen.k != entities::VEHICLE || !car.valid() {
        return;
    }
    let on = seen.f & entities::SIREN != 0;
    if !look.dressed {
        look.dressed = true;
        if cfg.car_presets && seen.pr != 0 && unsafe { give_preset(hook, car, seen.pr) } {
            log_line(hook, &format!("police: a copy of a police car put in its version 0x{:08X}", seen.pr));
        }
        if on {
            unsafe { siren(hook, cfg, car, true, false) };
        }
        look.siren = on;
        return;
    }
    if on != look.siren {
        look.siren = on;
        unsafe { siren(hook, cfg, car, on, false) };
    }
}

/// The model the driver of a copy is made of: the officer the sender's game had at the wheel,
/// for a few tries, then the mod's usual driver.
pub(super) fn driver_model(look: &mut CopyLook, seen: &entities::Seen) -> Option<u64> {
    if seen.d == 0 || look.officer_tries >= OFFICER_TRIES {
        return None;
    }
    look.officer_tries += 1;
    Some(seen.d)
}

/// Sets off, in this world, an explosion another player's grenade made in theirs.
pub(super) unsafe fn explode(hook: &Hook, shot: &crate::proto::Shot, me: Option<[f32; 3]>) {
    let Some(kind) = shot.ex else { return };
    let spared = me.is_some_and(|at| apart(at, shot.p) <= BLAST_SPARED);
    let [xy, z] = pack(shot.p);
    let damage = if spared { 0.0f32 } else { 1.0f32 };
    unsafe {
        call(
            hook,
            nid::ADD_EXPLOSION,
            &[xy, z, kind as u32 as u64, u64::from(damage.to_bits()), 1, 0, u64::from(1.0f32.to_bits())],
        );
    }
}

#[cfg(test)]
mod dress_tests {
    use super::*;

    #[test]
    fn a_services_car_takes_its_version_by_hash_or_by_number() {
        let kit = [0x1111_1111, 0x2222_2222, 0x3333_3333];
        // The police's boat: a preset of another kit is put on; of its own kit, the car is so already.
        assert_eq!(dress_pick(&kit, Some(0x283E_04D0), None), 0x283E_04D0);
        assert_eq!(dress_pick(&kit, Some(0x2222_2222), None), 0);
        assert_eq!(dress_pick(&kit, Some(BODYLESS[0]), None), 0, "never one without a body");
        // The fire engine by its station: the kit's own, round its count.
        assert_eq!(dress_pick(&kit, None, Some(1)), 0x2222_2222);
        assert_eq!(dress_pick(&kit, None, Some(7)), 0x2222_2222);
        assert_eq!(dress_pick(&[], None, Some(3)), 0, "no kit read: as the game made it");
        assert_eq!(dress_pick(&kit, None, None), 0);
    }
}
