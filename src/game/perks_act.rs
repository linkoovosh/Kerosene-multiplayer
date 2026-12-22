//! LinkoArts: what a purchase of the Home menu does in the game, once its `grant` came
//! (`crate::perks` is the list and the queue; the plan's «Этап 2 (14.12)»).
//!
//! * `spawn_car` / `spawn_air`: the vehicle is made in front of the player (a boat on water when
//!   there is some, a helicopter or a plane where the sky over it is open), the player is put at
//!   the wheel, the engine runs, and the car starts without the Key Cloner. The last bought
//!   vehicle goes when the next one comes, so they do not pile up. It is an ordinary car of this
//!   game: driven, it goes out as the player's ride; parked, as one of the player's own spawns.
//! * `teleport_place` / `teleport_waypoint`: Kerosene's landing (`teleport.cpp`), one step a
//!   frame instead of a worker fiber: held over the spot, low first, until the ground's collision
//!   streams in, then put on it (on the water where there is water), and watched for a moment in
//!   case it sinks through. A driver goes with the car; a passenger alone (the car is someone
//!   else's).
//! * Twice a second the waypoint and whether the player is in the world are read for
//!   `perks::check`, so a teleport to a waypoint that is not there is never paid for.
//!
//! Natives: this build's (`natives.h`); the unlock and the tracker removal are Kerosene's,
//! checked in game (`research/vehicles/NOTES.md`). Nothing here has been watched in game yet.

use super::*;
use crate::perks::{self, Act, Grant, Kind};

mod nid {
    /// The game's autosave: asked for, waiting, being written (session 3's S3TRACE, 20.12).
    pub const AUTOSAVE_QUEUED: u64 = 0x0F62_045B_14D3_B3B1;
    pub const AUTOSAVE_PENDING: u64 = 0xCAF5_A18E_7A23_4107;
    pub const AUTOSAVE_IN_PROGRESS: u64 = 0xF5B0_5E48_C919_637E;
    pub const IS_WAYPOINT_ACTIVE: u64 = 0x3954_A11B_DFD4_E440;
    /// `_GET_WAYPOINT_COORDS`: a Vector3 (x, y in one cell, z in the next).
    pub const GET_WAYPOINT_COORDS: u64 = 0x3C08_78C4_D64C_F2F8;
    pub const GET_IS_LOADING_SCREEN_ACTIVE: u64 = 0x6F9A_64F3_8E2B_40A7;
    pub const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5F_CC36_F5C8_DF0E;
    pub const HAS_COLLISION_LOADED_AROUND_ENTITY: u64 = 0xAD46_30A3_414E_9FF6;
    /// (Vector3, float* out): Kerosene's `waterAt`.
    pub const GET_WATER_HEIGHT_NO_WAVES: u64 = 0x5D9D_3FC0_230C_96F5;
    pub const IS_MODEL_VALID: u64 = 0xF848_F103_C6D3_7271;
    pub const IS_MODEL_A_VEHICLE: u64 = 0xD218_24F5_CAB0_9D98;
    pub const SET_MODEL_AS_NO_LONGER_NEEDED: u64 = 0xD742_B065_B526_9106;
    /// The Key Cloner off (Kerosene `nokey.cpp`, solved in game 2026-12-09): doors unlocked (1),
    /// then the two immobiliser flags cleared.
    pub const SET_VEHICLE_DOORS_LOCKED: u64 = 0xF8A2_AA26_6908_7595;
    pub const CLEAR_IMMOBILISER: u64 = 0xE0EF_4FFB_6A7C_23C7;
    pub const CLEAR_HOTWIRE: u64 = 0xEF71_85CF_3B34_C7C6;
    /// (vehicle, item): the game's scripts take a tracker off with it (Kerosene `trackers.cpp`).
    pub const REMOVE_VEHICLE_PART: u64 = 0xBAF4_5734_DD93_7C4E;
}

/// The tracker items and the slot's name (Kerosene `trackers.cpp`): a tracked car draws the police.
const TRACKERS: [u32; 6] = [0x8BC8_BE8D, 0x3A40_2C7E, 0xBCD8_A25F, 0x6CFD_DD3E, 0x2147_F71C, 0x8C57_0222];

/// How often the waypoint and the player's state are read for `perks::check`.
const WORLD_EVERY: Duration = Duration::from_millis(500);
/// LinkoArts: a department car given back is deleted at most this long after, the player out of
/// it or not (`crate::depts`).
const GIVE_BACK_MOST: Duration = Duration::from_secs(4);
/// A purchase not carried out in this long is given up (the player is put back where they were).
const JOB_MOST: Duration = Duration::from_secs(25);
/// How long a model may take to stream in.
const MODEL_WAIT: Duration = Duration::from_secs(10);
/// Kerosene's hold heights (m) and times (ms) while the ground's collision streams in.
const STEPS: [(f32, u64); 7] = [(40.0, 1400), (140.0, 700), (8.0, 700), (280.0, 600), (450.0, 600), (650.0, 600), (850.0, 600)];
/// How long the ground is looked for at most.
const GROUND_BUDGET: Duration = Duration::from_secs(10);
const SETTLE_MIN: Duration = Duration::from_millis(200);
const SETTLE_MAX: Duration = Duration::from_millis(1500);
const EXACT_MIN: Duration = Duration::from_millis(250);
const EXACT_MAX: Duration = Duration::from_secs(3);
/// After landing: watched this long for a fall through the ground.
const WATCH: Duration = Duration::from_millis(2500);
/// Put back on top this many times at most, then taken back where the teleport started.
const RESCUES: u8 = 2;

pub(super) struct PerksAct {
    next_world: Instant,
    job: Option<Job>,
    /// The last vehicle bought: it goes when the next one comes.
    bought: Option<Entity>,
    /// LinkoArts: how putting the player back where they left went (`crate::progress`), once.
    restored: Option<Result<(), &'static str>>,
    /// LinkoArts: the police department's car out (`crate::depts`), and one being taken away
    /// (the player put out of it first) since when.
    service: Option<Entity>,
    taking: Option<(Entity, Instant)>,
    /// LinkoArts: until when the game's autosave is near (asked for, waiting, being written, and
    /// [`AFTER_SAVE`] after): no putting back starts then, and one under way lets go at once.
    save_near: Option<Instant>,
    /// LinkoArts: the autosave watch's last pass saw the game saving (a line once per autosave).
    saving: bool,
}

/// What the autosave watch does to the player while the game saves (`watch_save`): nothing, or
/// put on the ground found from the sky when nothing is under the feet (under the world).
fn under_the_world(z: f32, under_feet: Option<f32>, sky: Option<f32>) -> Option<f32> {
    match (under_feet, sky) {
        (None, Some(g)) if g > z + 0.5 => Some(g),
        _ => None,
    }
}

/// After the game's autosave, this long before the player is moved or held (21.12: every failed
/// autosave was the entry's first, 25–60 s after a spawn with the veil and «putting back»).
const AFTER_SAVE: Duration = Duration::from_secs(10);

/// Whether the game's autosave is asked for, waiting or being written now.
unsafe fn autosave_busy(hook: &Hook) -> bool {
    [nid::AUTOSAVE_QUEUED, nid::AUTOSAVE_PENDING, nid::AUTOSAVE_IN_PROGRESS]
        .into_iter()
        .any(|n| unsafe { cell(hook, n, &[]) } & 0xFF != 0)
}

/// Whether the autosave is near at `now`, given until when it was last seen (`near`).
fn save_near(busy: bool, near: Option<Instant>, now: Instant) -> (bool, Option<Instant>) {
    let near = if busy { Some(now + AFTER_SAVE) } else { near.filter(|t| now < *t) };
    (near.is_some(), near)
}

struct Job {
    /// The purchase carried out; `None`: the player put back where they left (`crate::progress`).
    grant: Option<Grant>,
    since: Instant,
    work: Work,
}

enum Work {
    Spawn(Spawn),
    Move(Move),
}

struct Spawn {
    key: u64,
    kind: Kind,
    asked: Option<Instant>,
    made: Option<Entity>,
    tries: u8,
    seat_tries: u8,
    next_seat: Instant,
    /// A service's car: the version it is made in (`crate::perks::Dress`).
    dress: Option<crate::perks::Dress>,
    /// LinkoArts: a police department's car (`crate::depts`): taken away when the server takes it back.
    service: bool,
    /// LinkoArts: a garage's car (`crate::garage`): its look, plate and place.
    garage: Option<crate::garage::Made>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Find,
    Settle,
    Exact,
    Watch,
    Hold,
}

struct Move {
    mover: Entity,
    lift: f32,
    x: f32,
    y: f32,
    /// The place's own height: an exact spot when the list gives one, else a hint.
    z: f32,
    heading: Option<f32>,
    home: [f32; 3],
    home_heading: f32,
    phase: Phase,
    phase_since: Instant,
    steps: Vec<(f32, u64)>,
    step: usize,
    step_since: Instant,
    ground: f32,
    same_since: Instant,
    probe_since: Option<Instant>,
    landed: [f32; 3],
    floor: f32,
    rescues: u8,
}

impl PerksAct {
    pub(super) fn new(now: Instant) -> PerksAct {
        PerksAct { next_world: now, job: None, bought: None, restored: None, service: None, taking: None, save_near: None, saving: false }
    }

    /// LinkoArts, the owner (21.12): «нужно что-то делать с этими автосохранениями». Every pass:
    /// while the game's autosave is asked for, waiting or being written, the player (and the car
    /// they sit in) is never frozen, a move under way lets go (`tick`), and a player under the
    /// world is put on the ground from the sky; nothing else is moved meanwhile. A line once per
    /// autosave.
    pub(super) unsafe fn watch_save(&mut self, hook: &Hook, ped: Entity) {
        let busy = unsafe { autosave_busy(hook) };
        if !busy || !ped.valid() || !unsafe { exists(hook, ped) } {
            self.saving = busy && self.saving;
            if !busy {
                self.saving = false;
            }
            return;
        }
        let car = unsafe { vehicle_in(hook, ped) };
        for e in car.into_iter().chain([ped]) {
            unsafe { freeze(hook, e, false) };
        }
        let at = unsafe { coords(hook, ped) };
        let mut fixed = String::new();
        if car.is_none() {
            let under_feet = unsafe { ground_from(hook, [at[0], at[1], 0.0], at[2] + 2.0) };
            let sky = unsafe { ground_from(hook, [at[0], at[1], 0.0], SKY) };
            if let Some(g) = under_the_world(at[2], under_feet, sky) {
                unsafe { place(hook, ped, [at[0], at[1], g + 0.5]) };
                fixed = format!("; under the world at z {:.1}: put on the ground at {:.1}", at[2], g);
            }
        }
        if !self.saving || !fixed.is_empty() {
            log_line(hook, &format!("autosave watch: the game saves; the player not held ({:.0}, {:.0}, {:.0}){fixed}", at[0], at[1], at[2]));
        }
        self.saving = true;
    }

    /// Whether a purchase or a putting back is under way.
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// LinkoArts: the player back where they left (`crate::progress`): the exact spot, held there
    /// until its collision has loaded and watched for a fall through, as a teleport to a place is;
    /// facing `heading` (radians). `false` while something else is under way.
    /// `exact`: the spot itself (a place the player stood on); else the ground under `p`'s x, y
    /// (the spawn), found as a teleport to a place finds it.
    pub(super) unsafe fn restore_place(
        &mut self,
        hook: &Hook,
        ped: Entity,
        p: [f32; 3],
        exact: bool,
        heading: Option<f32>,
        now: Instant,
    ) -> bool {
        if self.job.is_some() {
            return false;
        }
        // Not while the game's autosave is near: asked again on a later pass.
        let (near, until) = save_near(unsafe { autosave_busy(hook) }, self.save_near, now);
        self.save_near = until;
        if near {
            return false;
        }
        let work = Work::Move(unsafe { begin_move(hook, ped, p, exact, heading, now) });
        self.job = Some(Job { grant: None, since: now, work });
        self.restored = None;
        true
    }

    /// How the putting back went, once it is over.
    pub(super) fn take_restored(&mut self) -> Option<Result<(), &'static str>> {
        self.restored.take()
    }

    /// The last vehicle bought, while it exists: one of this player's own spawns.
    pub(super) fn bought(&self) -> Option<Entity> {
        self.bought
    }

    /// Once a pass of the fiber: reads the world for `perks::check` twice a second, takes the
    /// next paid purchase and carries the one under way a step further.
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        if now >= self.next_world {
            self.next_world = now + WORLD_EVERY;
            perks::set_enabled(cfg.perks);
            let in_world = ped.valid()
                && unsafe { exists(hook, ped) }
                && !unsafe { dead_or_dying(hook, ped) }
                && unsafe { cell(hook, nid::GET_IS_LOADING_SCREEN_ACTIVE, &[]) } & 0xFF == 0;
            perks::set_world(in_world, unsafe { waypoint(hook) });
            if let Some(car) = self.bought
                && !unsafe { exists(hook, car) }
            {
                self.bought = None;
            }
            unsafe { self.give_back(hook, ped, now) };
        }
        if self.job.is_none() {
            let Some(grant) = perks::take() else { return };
            log_line(hook, &format!("perks: grant {} - {} {}", grant.grant, grant.item, grant.arg));
            match unsafe { self.start(hook, ped, grant, now) } {
                Ok(job) => self.job = Some(job),
                Err((grant, why)) => {
                    log_line(hook, &format!("perks: grant {} not carried out: {why}", grant.grant));
                    perks::finished(&grant, Err(why));
                }
            }
            return;
        }
        let Some(mut job) = self.job.take() else { return };
        // The game's autosave come while the player is held up: let go where it was to go, at once
        // (a held, frozen player when the game saves: the autosave failed and the game stopped).
        let (near, until) = save_near(unsafe { autosave_busy(hook) }, self.save_near, now);
        self.save_near = until;
        if near
            && let Work::Move(go) = &job.work
            && unsafe { exists(hook, go.mover) }
        {
            unsafe {
                place(hook, go.mover, go.landed);
                let_go(hook, go.mover);
            }
            log_line(hook, "perks: putting back let go at once: the game's autosave is near");
            if job.grant.is_none() {
                self.restored = Some(Ok(()));
            }
            return;
        }
        let outcome = if !ped.valid() || unsafe { dead_or_dying(hook, ped) } {
            Some(Err("not_in_world"))
        } else if now.duration_since(job.since) > JOB_MOST {
            Some(Err("timeout"))
        } else {
            match &mut job.work {
                Work::Spawn(spawn) => unsafe { self.spawn_step(hook, spawner, ped, spawn, now) },
                Work::Move(go) => unsafe { move_step(hook, go, now) },
            }
        };
        match outcome {
            None => self.job = Some(job),
            Some(outcome) => {
                if outcome.is_err() {
                    unsafe { abandon(hook, &job) };
                }
                log_line(
                    hook,
                    &format!(
                        "perks: {} {} in {} ms",
                        job.grant.as_ref().map_or("putting back".to_string(), |g| format!("grant {}", g.grant)),
                        match outcome {
                            Ok(()) => "done".to_string(),
                            Err(why) => format!("not carried out ({why})"),
                        },
                        now.duration_since(job.since).as_millis()
                    ),
                );
                match &job.grant {
                    Some(grant) => perks::finished(grant, outcome),
                    None => self.restored = Some(outcome),
                }
            }
        }
    }

    /// LinkoArts: the server took the department car back (`fleet_car {car: null, despawn: true}`,
    /// `crate::depts`): the player is put out of it (the game's own way, then set beside it), and
    /// it is deleted; after [`GIVE_BACK_MOST`] it is deleted all the same.
    unsafe fn give_back(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if crate::depts::despawn()
            && let Some(car) = self.service.take()
        {
            log_line(hook, "depts: the department car taken back: taken away");
            self.taking = Some((car, now));
        }
        let Some((car, since)) = self.taking else { return };
        if !unsafe { exists(hook, car) } {
            self.taking = None;
        } else if ped.valid() && unsafe { vehicle_in(hook, ped) } == Some(car) && now < since + GIVE_BACK_MOST {
            let [a, b] = ped.cells();
            if now < since + Duration::from_millis(1200) {
                unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
            } else {
                let p = unsafe { coords(hook, car) };
                let [xy, zw] = pack([p[0] + 3.0, p[1], p[2] + 0.5]);
                unsafe { call(hook, id::SET_ENTITY_COORDS_NO_OFFSET, &[a, b, xy, zw, 0, 0, 0, 0]) };
            }
            return;
        } else {
            unsafe { delete(hook, car) };
            log_line(hook, &format!("depts: the department car deleted ({} s)", now.duration_since(since).as_secs()));
            self.taking = None;
        }
        if self.bought == Some(car) {
            self.bought = None;
        }
    }

    unsafe fn start(&mut self, hook: &Hook, ped: Entity, grant: Grant, now: Instant) -> Result<Job, (Grant, &'static str)> {
        let work = match &grant.act {
            Act::Spawn { model, kind } => {
                let key = crate::model::key(model);
                let valid = unsafe { cell(hook, nid::IS_MODEL_VALID, &[key]) } & 0xFF != 0;
                let vehicle = unsafe { cell(hook, nid::IS_MODEL_A_VEHICLE, &[key]) } & 0xFF != 0;
                if key == 0 || (!valid && !vehicle) {
                    return Err((grant, "no_model"));
                }
                Work::Spawn(Spawn {
                    key,
                    kind: *kind,
                    asked: None,
                    made: None,
                    tries: 0,
                    seat_tries: 0,
                    next_seat: now,
                    dress: crate::perks::take_dress(&grant.grant),
                    garage: crate::garage::take_made(&grant.grant),
                    service: crate::depts::is_service(&grant.grant),
                })
            }
            Act::Place { p, heading } => {
                Work::Move(unsafe { begin_move(hook, ped, *p, p[2] != 0.0, Some(heading.to_radians()), now) })
            }
            Act::Waypoint => {
                // Read again now: the one `check` saw may have been moved or taken away since.
                let Some(p) = (unsafe { waypoint(hook) }) else { return Err((grant, "no_waypoint")) };
                Work::Move(unsafe { begin_move(hook, ped, p, false, None, now) })
            }
        };
        Ok(Job { grant: Some(grant), since: now, work })
    }

    /// One step of a purchased vehicle: the model streamed in, the car made, the player seated.
    unsafe fn spawn_step(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        ped: Entity,
        spawn: &mut Spawn,
        now: Instant,
    ) -> Option<Result<(), &'static str>> {
        if let Some(car) = spawn.made {
            // Seated: done. Not yet: put in again, a few times.
            if unsafe { vehicle_in(hook, ped) } == Some(car) {
                return Some(Ok(()));
            }
            if !unsafe { exists(hook, car) } {
                return Some(Err("no_vehicle"));
            }
            if now >= spawn.next_seat {
                if spawn.seat_tries >= 4 {
                    // Made and left there: it is the player's all the same.
                    return Some(Ok(()));
                }
                spawn.seat_tries += 1;
                spawn.next_seat = now + Duration::from_millis(400);
                unsafe { sit_in(hook, ped, car, -1) };
            }
            return None;
        }
        // Streamed in first: asked once a second, as the puppets' models are.
        if spawn.asked.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1)) {
            if spawn.asked.is_none() {
                spawn.asked = Some(now);
            }
            unsafe { call(hook, id::REQUEST_MODEL, &[spawn.key, 0]) };
        }
        if unsafe { cell(hook, id::HAS_MODEL_LOADED, &[spawn.key]) } & 0xFF == 0 {
            let waited = spawn.asked.map_or(Duration::ZERO, |at| now.duration_since(at));
            return (waited > MODEL_WAIT).then_some(Err("no_model"));
        }
        let mover = unsafe { vehicle_in(hook, ped) }.unwrap_or(ped);
        // LinkoArts: a garage's car at its place, when the player is near it (`crate::garage`).
        let me = unsafe { coords(hook, ped) };
        let parked = spawn.garage.as_ref().and_then(|g| g.spot).filter(|(p, _)| {
            (p[0] - me[0]).hypot(p[1] - me[1]) <= crate::garage::SPOT_NEAR && p[2] != 0.0
        });
        let (spot, heading) = match parked {
            Some((p, h)) => ([p[0], p[1], p[2] + 0.3], h),
            None => unsafe { spot_for(hook, ped, mover, spawn.kind) },
        };
        // The car the player sits in holds still while the new one is made beside it.
        let held = mover != ped;
        if held {
            unsafe { freeze(hook, mover, true) };
        }
        let made = spawner.vehicle(hook, spawn.key, spot, heading);
        if held && unsafe { exists(hook, mover) } {
            unsafe { freeze(hook, mover, false) };
        }
        let car = match made {
            Ok(car) => car,
            Err(why) => {
                log_line(hook, &format!("perks: the vehicle was not made: {why}"));
                spawn.tries += 1;
                return (spawn.tries >= 2).then_some(Err("no_vehicle"));
            }
        };
        unsafe { call(hook, nid::SET_MODEL_AS_NO_LONGER_NEEDED, &[spawn.key]) };
        let [a, b] = car.cells();
        unsafe {
            unlock(hook, car);
            call(hook, id::SET_VEHICLE_ENGINE_ON, &[a, b, 1, 1, 0]);
            sit_in(hook, ped, car, -1);
        }
        // A service's car (the RP server's fleet): in its service's version.
        if let Some(d) = spawn.dress {
            let (kit, worn) = unsafe { super::world_sync::dress(hook, car, d.preset, d.n) };
            log_line(hook, &format!("perks: a service's vehicle: asked preset {:#010X} n {}, its kit has {kit}, put on {worn:#010X}", d.preset.unwrap_or(0), d.n.map_or(-1, i64::from)));
        }
        // LinkoArts: a garage's car: its look, the player's own, its plate (`crate::garage`).
        if let Some(g) = spawn.garage.as_ref() {
            unsafe { super::garage_act::fit(hook, car, g, now) };
        }
        // LinkoArts: a police department's car, remembered to be taken away (`crate::depts`).
        self.service = spawn.service.then_some(car);
        // The last one goes, once the player is out of it (just put in the new one).
        if let Some(old) = self.bought.replace(car)
            && old != car
            && unsafe { exists(hook, old) }
        {
            unsafe { delete(hook, old) };
        }
        log_line(
            hook,
            &format!("perks: vehicle made at ({:.1}, {:.1}, {:.1})", spot[0], spot[1], spot[2]),
        );
        spawn.made = Some(car);
        spawn.next_seat = now + Duration::from_millis(400);
        None
    }
}

/// A car made by this mod the player may drive: doors unlocked, the Key Cloner off, no tracker
/// (LinkoArts: a bought car's, and a civil job's work vehicle, `jobcar_act`).
pub(super) unsafe fn unlock(hook: &Hook, car: Entity) {
    let [a, b] = car.cells();
    unsafe {
        call(hook, nid::SET_VEHICLE_DOORS_LOCKED, &[a, b, 1]);
        call(hook, nid::CLEAR_IMMOBILISER, &[a, b, 0]);
        call(hook, nid::CLEAR_HOTWIRE, &[a, b, 0]);
        for item in TRACKERS {
            call(hook, nid::REMOVE_VEHICLE_PART, &[a, b, u64::from(item)]);
        }
    }
}

/// The map's waypoint, if one is set.
unsafe fn waypoint(hook: &Hook) -> Option<[f32; 3]> {
    if unsafe { cell(hook, nid::IS_WAYPOINT_ACTIVE, &[]) } & 0xFF == 0 {
        return None;
    }
    let ret = unsafe { call(hook, nid::GET_WAYPOINT_COORDS, &[]) };
    if ret.is_null() {
        return None;
    }
    let p = unpack(unsafe { [*ret, *ret.add(1)] });
    (p[0].is_finite() && p[1].is_finite() && (p[0] != 0.0 || p[1] != 0.0)).then_some(p)
}

unsafe fn freeze(hook: &Hook, e: Entity, on: bool) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, u64::from(on)]) };
}

unsafe fn request_collision(hook: &Hook, p: [f32; 3]) {
    let [xy, z] = pack(p);
    unsafe { call(hook, nid::REQUEST_COLLISION_AT_COORD, &[xy, z]) };
}

unsafe fn collision_loaded(hook: &Hook, e: Entity) -> bool {
    (unsafe { cell(hook, nid::HAS_COLLISION_LOADED_AROUND_ENTITY, &e.cells()) }) & 0xFF != 0
}

/// The topmost surface under `(x, y)`, from the sky down.
unsafe fn ground_at(hook: &Hook, x: f32, y: f32) -> Option<f32> {
    unsafe { ground_from(hook, [x, y, 0.0], SKY) }
}

/// The water's surface at `(x, y)` over `ground`, if the game has water there (Kerosene's
/// `waterAt`: asked just over the ground and higher up).
pub(super) unsafe fn water_at(hook: &Hook, x: f32, y: f32, ground: f32) -> Option<f32> {
    #[repr(C, align(16))]
    struct Cells([f32; 4]);
    for reference in [ground + 3.0, ground.max(0.0) + 40.0] {
        let mut h = Cells([f32::NAN, 0.0, 0.0, 0.0]);
        let [xy, z] = pack([x, y, reference]);
        let ok = unsafe { cell(hook, nid::GET_WATER_HEIGHT_NO_WAVES, &[xy, z, &mut h as *mut Cells as u64]) } & 0xFF != 0;
        let w = h.0[0];
        if ok && w.is_finite() && w > ground + 0.3 && w < ground + 80.0 && w > -20.0 && w < 300.0 {
            return Some(w);
        }
    }
    None
}

/// Whether nothing is between two points.
unsafe fn clear(hook: &Hook, from: [f32; 3], to: [f32; 3], ignore: Entity) -> bool {
    unsafe { probe(hook, from, to, ignore) }.is_none()
}

/// Where a bought vehicle is made, and its heading: in front of the player (else right, left,
/// behind) where nothing stands between, on the ground there; a boat on water when there is
/// water near; an aircraft where the sky over it is open, a plane with room ahead to take off.
/// Where none of that is found: where the player stands.
unsafe fn spot_for(hook: &Hook, ped: Entity, mover: Entity, kind: Kind) -> ([f32; 3], f32) {
    let here = unsafe { coords(hook, mover) };
    let heading = unsafe { heading(hook, mover) };
    let f = unsafe { forward(hook, mover) };
    let (fx, fy) = {
        let n = (f[0] * f[0] + f[1] * f[1]).sqrt();
        if n > 0.01 { (f[0] / n, f[1] / n) } else { (0.0, 1.0) }
    };
    let ways = [(fx, fy), (fy, -fx), (-fy, fx), (-fx, -fy)];
    let riding = mover != ped;
    let reaches: &[f32] = match kind {
        Kind::Car => if riding { &[8.0] } else { &[5.5] },
        // A pier's boat: the water may be a pier's width away.
        Kind::Boat => &[8.0, 15.0, 25.0, 40.0, 60.0],
        Kind::Heli => &[12.0],
        Kind::Plane => &[18.0],
    };
    let eye = [here[0], here[1], here[2] + 1.0];
    let ignore = if riding { mover } else { ped };
    // A boat looks for water first, at every reach; then for ground, like a car.
    let passes: &[bool] = if kind == Kind::Boat { &[true, false] } else { &[false] };
    for &wet in passes {
        for &reach in reaches {
            for (dx, dy) in ways {
                let (x, y) = (here[0] + dx * reach, here[1] + dy * reach);
                let Some(ground) = (unsafe { ground_from(hook, [x, y, here[2]], here[2] + 4.0) }) else { continue };
                let water = unsafe { water_at(hook, x, y, ground) };
                if wet && water.is_none() {
                    continue;
                }
                if !wet && (ground - here[2]).abs() > 4.0 {
                    continue;
                }
                let base = water.filter(|_| wet).unwrap_or(ground);
                let lift = match kind {
                    Kind::Car | Kind::Boat => 0.6,
                    Kind::Heli | Kind::Plane => 1.0,
                };
                let at = [x, y, base + lift];
                if !unsafe { clear(hook, eye, [x, y, base + 1.0], ignore) } {
                    continue;
                }
                if matches!(kind, Kind::Heli | Kind::Plane) && !unsafe { clear(hook, [x, y, base + 1.5], [x, y, base + 25.0], ignore) } {
                    continue;
                }
                if kind == Kind::Plane
                    && !unsafe { clear(hook, [x, y, base + 1.5], [x + fx * 40.0, y + fy * 40.0, base + 1.5], ignore) }
                {
                    continue;
                }
                return (at, heading);
            }
        }
    }
    ([here[0], here[1], here[2] + 0.5], heading)
}

/// The start of a teleport: who goes (the car with its driver, a passenger alone), held still.
unsafe fn begin_move(hook: &Hook, ped: Entity, p: [f32; 3], exact: bool, heading: Option<f32>, now: Instant) -> Move {
    let car = unsafe { vehicle_in(hook, ped) };
    let driver = car.is_some_and(|car| unsafe { seat_of(hook, ped, car) } == Some(-1));
    let mover = match car {
        Some(car) if driver => car,
        Some(_) => {
            // A passenger leaves the car behind: it is someone else's.
            let [a, b] = ped.cells();
            unsafe { call(hook, id::CLEAR_PED_TASKS_IMMEDIATELY, &[a, b, 0, 0]) };
            ped
        }
        None => ped,
    };
    let lift = if mover == ped { 1.0 } else { 1.3 };
    let mut steps: Vec<(f32, u64)> = Vec::new();
    if p[2] > 1.0 {
        steps.push((p[2] + 30.0, 700));
    }
    steps.extend(STEPS);
    unsafe { freeze(hook, mover, true) };
    Move {
        mover,
        lift,
        x: p[0],
        y: p[1],
        z: p[2],
        heading,
        home: unsafe { coords(hook, mover) },
        home_heading: unsafe { heading_of(hook, mover) },
        phase: if exact { Phase::Exact } else { Phase::Find },
        phase_since: now,
        steps,
        step: 0,
        step_since: now,
        ground: 0.0,
        same_since: now,
        probe_since: None,
        landed: [p[0], p[1], p[2]],
        floor: f32::MIN,
        rescues: 0,
    }
}

unsafe fn heading_of(hook: &Hook, e: Entity) -> f32 {
    unsafe { heading(hook, e) }
}

unsafe fn face(hook: &Hook, e: Entity, h: f32) {
    let [a, b] = e.cells();
    unsafe { call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(h.to_bits())]) };
}

/// Let go where it stands, with no speed.
unsafe fn let_go(hook: &Hook, e: Entity) {
    if unsafe { exists(hook, e) } {
        unsafe { freeze(hook, e, false) };
        let [a, b] = e.cells();
        unsafe { call(hook, id::SET_ENTITY_VELOCITY, &[a, b, 0, 0]) };
    }
}

/// A purchase given up: whatever it held is let go; a teleport puts the player back where it
/// started.
unsafe fn abandon(hook: &Hook, job: &Job) {
    if let Work::Move(go) = &job.work
        && unsafe { exists(hook, go.mover) }
    {
        unsafe {
            place(hook, go.mover, go.home);
            face(hook, go.mover, go.home_heading);
            let_go(hook, go.mover);
        }
    }
}

/// One step of a teleport (Kerosene's `teleport.cpp`, a frame at a time).
unsafe fn move_step(hook: &Hook, go: &mut Move, now: Instant) -> Option<Result<(), &'static str>> {
    let e = go.mover;
    if !unsafe { exists(hook, e) } {
        return Some(Err("not_in_world"));
    }
    match go.phase {
        Phase::Find => {
            let (h, ms) = go.steps[go.step % go.steps.len()];
            let at = [go.x, go.y, h];
            unsafe {
                place(hook, e, at);
                request_collision(hook, at);
                if h > 60.0 {
                    request_collision(hook, [go.x, go.y, 20.0]);
                }
            }
            if let Some(ground) = unsafe { ground_at(hook, go.x, go.y) } {
                go.ground = ground;
                go.phase = Phase::Settle;
                go.phase_since = now;
                go.same_since = now;
                return None;
            }
            if now.duration_since(go.phase_since) >= GROUND_BUDGET {
                // Nothing solid came: open sea, or off the map. Water still counts.
                if let Some(w) = unsafe { water_at(hook, go.x, go.y, -30.0) } {
                    go.ground = -30.0;
                    return unsafe { land(hook, go, [go.x, go.y, w], now) };
                }
                return Some(Err("no_ground"));
            }
            if now.duration_since(go.step_since) >= Duration::from_millis(ms) {
                go.step += 1;
                go.step_since = now;
            }
            None
        }
        Phase::Settle => {
            let at = [go.x, go.y, go.ground + go.lift];
            unsafe {
                place(hook, e, at);
                request_collision(hook, [go.x, go.y, go.ground]);
            }
            if let Some(again) = unsafe { ground_at(hook, go.x, go.y) }
                && (again - go.ground).abs() > 0.3
            {
                // More came in (a hilltop's detail, a roof): follow it.
                go.ground = again;
                go.same_since = now;
            }
            let loaded = unsafe { collision_loaded(hook, e) };
            let same = now.duration_since(go.same_since);
            let total = now.duration_since(go.phase_since);
            if (same >= SETTLE_MIN && (loaded || total >= Duration::from_millis(600))) || total >= SETTLE_MAX {
                let z = match unsafe { water_at(hook, go.x, go.y, go.ground) } {
                    Some(w) => w,
                    // The sea bed: the surface is sea level.
                    None if go.ground < -0.5 => 0.0,
                    None => go.ground + go.lift,
                };
                return unsafe { land(hook, go, [go.x, go.y, z], now) };
            }
            None
        }
        Phase::Exact => {
            let at = [go.x, go.y, go.z];
            unsafe {
                place(hook, e, at);
                request_collision(hook, at);
            }
            if unsafe { ground_from(hook, at, go.z + HEAD_ROOM) }.is_some() {
                go.probe_since.get_or_insert(now);
            } else {
                go.probe_since = None;
            }
            let loaded = unsafe { collision_loaded(hook, e) };
            let probed = go.probe_since.is_some_and(|at| now.duration_since(at) >= Duration::from_millis(600));
            let total = now.duration_since(go.phase_since);
            if (total >= EXACT_MIN && (loaded || probed)) || total >= EXACT_MAX {
                go.ground = go.z - go.lift;
                return unsafe { land(hook, go, at, now) };
            }
            None
        }
        Phase::Hold => {
            unsafe {
                place(hook, e, go.landed);
                request_collision(hook, go.landed);
            }
            if now.duration_since(go.phase_since) >= Duration::from_secs(1) {
                unsafe { let_go(hook, e) };
                go.phase = Phase::Watch;
                go.phase_since = now;
            }
            None
        }
        Phase::Watch => {
            let z = unsafe { coords(hook, e) }[2];
            if z < go.floor {
                if go.rescues >= RESCUES {
                    return Some(Err("no_ground"));
                }
                // Sank through: put back on top and held a moment more.
                go.rescues += 1;
                unsafe { freeze(hook, e, true) };
                go.phase = Phase::Hold;
                go.phase_since = now;
                return None;
            }
            (now.duration_since(go.phase_since) >= WATCH).then_some(Ok(()))
        }
    }
}

/// Put on the spot found, facing the place's way, and let go; then watched.
unsafe fn land(hook: &Hook, go: &mut Move, at: [f32; 3], now: Instant) -> Option<Result<(), &'static str>> {
    let e = go.mover;
    unsafe {
        place(hook, e, at);
        if let Some(h) = go.heading {
            face(hook, e, h);
        }
        let_go(hook, e);
    }
    go.landed = at;
    go.floor = go.ground - 2.0;
    go.phase = Phase::Watch;
    go.phase_since = now;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hold_heights_are_kerosenes() {
        // Low first: most of Leonida is lower than 40 m, and the game streams collision around
        // where the player is held.
        assert_eq!(STEPS[0], (40.0, 1400));
        let total: u64 = STEPS.iter().map(|s| s.1).sum();
        assert!(Duration::from_millis(total) < GROUND_BUDGET, "two laps at most");
        assert!(GROUND_BUDGET + SETTLE_MAX + WATCH < JOB_MOST);
    }
}

#[cfg(test)]
mod save_near_tests {
    use super::*;

    #[test]
    fn a_player_under_the_world_is_put_on_the_ground_while_the_game_saves() {
        // Nothing under the feet, the street above: on the street.
        assert_eq!(under_the_world(-0.2, None, Some(2.3)), Some(2.3));
        // A floor under the feet (a home under its roof): left there.
        assert_eq!(under_the_world(30.0, Some(30.0), Some(55.0)), None);
        // Nothing known, or already over the ground: left there.
        assert_eq!(under_the_world(0.0, None, None), None);
        assert_eq!(under_the_world(5.0, None, Some(4.8)), None);
    }

    #[test]
    fn no_move_while_the_autosave_is_near_and_ten_seconds_after() {
        let t = Instant::now();
        assert_eq!(save_near(false, None, t), (false, None));
        let (near, until) = save_near(true, None, t);
        assert!(near);
        assert_eq!(until, Some(t + AFTER_SAVE));
        // Over: still near for its ten seconds, then not.
        assert!(save_near(false, until, t + Duration::from_secs(9)).0);
        assert_eq!(save_near(false, until, t + AFTER_SAVE), (false, None));
    }
}
