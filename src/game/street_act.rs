//! LinkoArts: the one street for everyone, in the game (`crate::street` has the numbers and the
//! wire).
//!
//! Every game goes on making the street round its player: as much of it as the server says is that
//! player's part of the place ([`Town::place`]: the cars by `crate::traffic`, the pedestrians
//! here). What is nearest to this player is given numbers and read for the packet; what the game
//! made on another's side goes again; the others' near the player are drawn, played back as
//! players' cars are (`crate::glide`).
//!
//! One handed over is not made anew. The copy at its new owner comes alive where it is
//! ([`enliven`]: its driver drives on by the game's own mind, and the game may take it away far
//! off as any of its own); the car at its old owner becomes a copy ([`calm`]). One the player gets
//! into is asked for at once ([`Town::want`]), so that the driver is pulled out of the car itself.

use super::*;
use crate::street::{self, Change, Row, Still, World as Town};

mod nid {
    pub const TASK_VEHICLE_DRIVE_WANDER: u64 = 0x62CC_82FF_B7FE_BD6A;
    pub const SET_PED_AS_NO_LONGER_NEEDED: u64 = 0xC9AB_631C_DA6A_22BD;
    pub const SET_VEHICLE_AS_NO_LONGER_NEEDED: u64 = 0xBE72_9DC6_9D64_058B;
    pub const HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY: u64 = 0xEEBC_5379_8491_8413;
    pub const CLEAR_ENTITY_LAST_DAMAGE_ENTITY: u64 = 0xB231_02F0_44E6_5382;
    pub const IS_ENTITY_ON_SCREEN: u64 = 0x2724_87E0_9EC3_EA2A;
    pub const GET_INTERIOR_FROM_ENTITY: u64 = 0xA89B_909E_4BE8_9767;
    /// A car's item in a slot, one fitted, one taken off: how the mod shop paints (Kerosene's
    /// `vehcustom.cpp`; there is no setter of colours in this game).
    pub const VEHICLE_ITEM_IN_SLOT: u64 = 0x5F92_5840_40AF_FA8B;
    pub const FIT_VEHICLE_ITEM: u64 = 0xF8D9_720A_B963_3C40;
    pub const REMOVE_VEHICLE_ITEM: u64 = 0xBAF4_5734_DD93_7C4E;
}

/// The slots a car's paint is in.
const PAINT_SLOTS: [u32; 4] = [0xFDB5_08CB, 0x9685_3611, 0x5A3D_8325, 0x32A8_7BF6];

/// How far from the player this game's car or pedestrian is given a number, metres.
const NUMBER_REACH: f32 = 180.0;
/// Farther than this from the player it is let go of.
const LET_GO: f32 = 300.0;
/// How often an owner looks for new ones, and at what those it has are (driver, siren, gun).
const SCAN_EVERY: Duration = Duration::from_millis(500);
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// This near the most, the game makes no more: what is not numbered only this player would see.
const NEARLY: usize = street::MOST - 4;
/// How often it is asked whether the player is in a building; twice the same is believed.
const INDOORS_EVERY: Duration = Duration::from_secs(1);
/// How long a copy the player gets into stands, waiting to be this game's own.
const WANT_WAIT: Duration = Duration::from_secs(2);
/// How long a hit has to go to the owner and back: no health is given to the copy meanwhile.
const HIT_WAIT: Duration = Duration::from_secs(3);
/// A copy blown up here and not at its owner is made again after this.
const WRECK_WAIT: Duration = Duration::from_secs(6);
/// One handed over that could not be made here in this long is let go of.
const MAKE_IN: Duration = Duration::from_secs(10);
/// How far a guest's own street is swept.
const SWEEP_REACH: f32 = 300.0;
/// The most copies drawn at once, the nearest.
const DRAWN_MOST: usize = 90;
/// A copy this near its line is brought onto it by its speed even when the line starts anew
/// (another owner's clock): placed, it would jump.
const SMOOTH_NEAR: f32 = 8.0;
/// How fast one handed over drives on, metres a second, till its driver settles.
const CRUISE: f32 = 12.0;

/// One of this game's own that is the street's.
struct Own {
    /// Its entity, and for one handed over the rest a copy has.
    remote: Remote,
    /// Handed over: made by this mod, not by the game.
    taken: Option<Instant>,
    /// It goes by the game's own mind (one of the game's always does).
    alive: bool,
    /// It stands for the player who opens its door; driven on if they do not get in.
    waits: bool,
    look_at: Instant,
    still: Still,
}

pub(super) struct StreetAct {
    town: Town,
    copies: HashMap<u32, Remote>,
    own: HashMap<u32, Own>,
    /// What each copy of a car has been given of its owner's (doors, windows, health).
    looks: HashMap<u32, crate::sync::CarLook>,
    /// The copies painted as their owners' are.
    painted: HashMap<u32, [u32; 4]>,
    /// The copy the player gets into, and when it was asked for.
    wanted: Option<(u32, Instant)>,
    inside: bool,
    next_inside: Instant,
    /// When this player last hurt a copy: until its owner has answered, it stays as it is here.
    hit_at: HashMap<u32, Instant>,
    next_read: Instant,
    next_scan: Instant,
    next_sweep: Instant,
    /// For the log: when it last said, what, and how far the copies were from their lines.
    noted: Instant,
    next_check: Instant,
    part: Option<(bool, bool)>,
    worst: f32,
    sum: f32,
    count: u32,
    handed: u32,
    /// How many of its own were taken off here since the last word, and how near the nearest of
    /// those in view was.
    trimmed: u32,
    in_view: Option<f32>,
    /// How many of the game's own a guest's sweep took away since the last word.
    swept: usize,
}

/// The process's, not a thread's: the game moves the mod's fiber between its threads at WAIT
/// (`teb`). Kept by the thread it was five streets, one a thread, and what the server says
/// went to whichever came first: the others took themselves for guests and swept the city of the
/// player who led it (23.12).
static STREET: Mutex<Option<StreetAct>> = Mutex::new(None);

fn kept<T>(f: impl FnOnce(&mut Option<StreetAct>) -> T) -> T {
    f(&mut STREET.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The street, for one pass. Out of its lock meanwhile: arming a copy waits for the game
/// (`Spawner::give`), and the fiber may come back from that on another thread.
fn with_street<T>(now: Instant, f: impl FnOnce(&mut StreetAct) -> T) -> T {
    let mut street = kept(Option::take).unwrap_or_else(|| StreetAct::new(now));
    let out = f(&mut street);
    kept(|s| *s = Some(street));
    out
}

/// The copies drawn (not this game's own, though the street's): no one else's to read or take.
pub(super) fn copies() -> Vec<Entity> {
    kept(|s| s.as_ref().map(StreetAct::drawn).unwrap_or_default())
}

/// All this mod made: what a hot reload would leave behind.
pub(super) fn made() -> Vec<Entity> {
    kept(|s| {
        s.as_ref().map_or_else(Vec::new, |s| {
            let mut all = s.drawn();
            all.extend(s.own.values().filter(|o| o.taken.is_some()).flat_map(|o| parts(&o.remote)));
            all
        })
    })
}

/// Once a pass. `skip`: what is not the street's (the players, their cars, what mods made, the
/// police that goes on its own packet); `driven`: the cars this player has driven.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn tick(
    hook: &Hook,
    spawner: &mut create::Spawner,
    stream: &mut Stream,
    shared: &Shared,
    cfg: &Config,
    ped: Entity,
    skip: &[Entity],
    driven: &[Entity],
    now: Instant,
) {
    with_street(now, |s| unsafe { s.tick(hook, spawner, stream, shared, cfg, ped, skip, driven, now) });
}

fn parts(r: &Remote) -> impl Iterator<Item = Entity> {
    [r.entity, r.driver.unwrap_or_default()].into_iter().filter(Entity::valid)
}

fn remote_of(seen: entities::Seen, now: Instant) -> Remote {
    Remote {
        entity: Entity::default(),
        seen,
        retry: now,
        gun: 0,
        gun_at: now,
        hp: 0,
        walk: Walk::new(seen.p, now),
        driver: None,
        driver_retry: now,
        speed: 1.0,
        fresh: true,
        next_check: now,
        look: world_sync::CopyLook::default(),
        pending: None,
        driver_pending: None,
        made_at: now,
        play: Playback::new(now),
    }
}

/// Takes a copy away, whoever rides in it too; one the player sits in is left to the player.
unsafe fn drop_copy(hook: &Hook, remote: &mut Remote, ped: Entity) {
    if remote.entity.valid() && remote.seen.k == entities::VEHICLE {
        if ped.valid() && unsafe { vehicle_in(hook, ped) } == Some(remote.entity) {
            unsafe { release(hook, remote) };
            return;
        }
        // The game's own car had passengers of its own.
        for seat in 0..3 {
            let rider = unsafe { seated(hook, remote.entity, seat) };
            if let Some(rider) = rider.filter(|r| unsafe { !player(hook, *r) }) {
                unsafe { delete(hook, rider) };
            }
        }
    }
    unsafe { retire(hook, remote) };
}

unsafe fn seated(hook: &Hook, car: Entity, seat: i32) -> Option<Entity> {
    let [v, w] = car.cells();
    let ped = unsafe { entity_of(hook, id::GET_PED_IN_VEHICLE_SEAT, &[v, w, seat as u64]) };
    ped.valid().then_some(ped)
}

unsafe fn player(hook: &Hook, ped: Entity) -> bool {
    unsafe { cell(hook, id::IS_PED_A_PLAYER, &ped.cells()) & 0xFF != 0 }
}

/// Leaves one to the game, as one of its own street's: the game takes it away when it is far.
unsafe fn release(hook: &Hook, remote: &mut Remote) {
    unsafe {
        if let Some(driver) = remote.driver.take().filter(Entity::valid) {
            let mut reference = driver;
            call(hook, nid::SET_PED_AS_NO_LONGER_NEEDED, &[&mut reference as *mut Entity as u64]);
        }
        if remote.entity.valid() {
            let native =
                if remote.seen.k == entities::VEHICLE { nid::SET_VEHICLE_AS_NO_LONGER_NEEDED } else { nid::SET_PED_AS_NO_LONGER_NEEDED };
            let mut reference = remote.entity;
            call(hook, native, &[&mut reference as *mut Entity as u64]);
        }
    }
    remote.entity = Entity::default();
    // Creates under way: what they make goes at once.
    for pending in [remote.pending.take(), remote.driver_pending.take()].into_iter().flatten() {
        leave_create(pending);
    }
}

/// The paint items on a car, 0 where there is none.
unsafe fn paint_of(hook: &Hook, car: Entity) -> [u32; 4] {
    let [a, b] = car.cells();
    PAINT_SLOTS.map(|slot| {
        let item = unsafe { cell(hook, nid::VEHICLE_ITEM_IN_SLOT, &[a, b, u64::from(slot)]) } as u32;
        // It leaves the question where the answer goes when it has none.
        if item == slot { 0 } else { item }
    })
}

/// Paints a copy as its owner's car is: in each slot what is there off, the other on.
unsafe fn paint_as(hook: &Hook, car: Entity, want: [u32; 4]) {
    let [a, b] = car.cells();
    let had = unsafe { paint_of(hook, car) };
    for (want, had) in want.into_iter().zip(had).filter(|(want, had)| *want != 0 && want != had) {
        unsafe {
            if had != 0 {
                call(hook, nid::REMOVE_VEHICLE_ITEM, &[a, b, u64::from(had)]);
            }
            call(hook, nid::FIT_VEHICLE_ITEM, &[a, b, u64::from(want), 0]);
        }
    }
}

/// A copy handed to this game: from now on it goes by the game's own mind, and drives or walks on
/// (`on`).
unsafe fn enliven(hook: &Hook, remote: &Remote, on: bool) {
    let free = |e: Entity| {
        let [a, b] = e.cells();
        unsafe {
            call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]);
            call(hook, id::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &[a, b, 0]);
        }
    };
    free(remote.entity);
    if remote.seen.k == entities::VEHICLE {
        if let Some(driver) = remote.driver {
            free(driver);
            if on {
                let ([a, b], [v, w]) = (driver.cells(), remote.entity.cells());
                let speed = remote.play.car().map_or(0.0, |d| (d.v[0].powi(2) + d.v[1].powi(2)).sqrt()).max(CRUISE);
                unsafe { call(hook, nid::TASK_VEHICLE_DRIVE_WANDER, &[a, b, v, w, u64::from(speed.to_bits()), DRIVING_STYLE, 0]) };
            }
        }
    } else if on {
        let [a, b] = remote.entity.cells();
        unsafe {
            call(hook, id::CLEAR_PED_TASKS, &[a, b, 0, 0]);
            call(hook, id::TASK_WANDER_STANDARD, &[a, b, u64::from(10.0f32.to_bits()), 10]);
        }
    }
    // Its entities stay this mod's to read, and the game's to take away.
    for (e, native) in [
        (Some(remote.entity), if remote.seen.k == entities::VEHICLE { nid::SET_VEHICLE_AS_NO_LONGER_NEEDED } else { nid::SET_PED_AS_NO_LONGER_NEEDED }),
        (remote.driver, nid::SET_PED_AS_NO_LONGER_NEEDED),
    ] {
        if let Some(mut reference) = e {
            unsafe { call(hook, native, &[&mut reference as *mut Entity as u64]) };
        }
    }
}

/// One of this game's own handed to another: a copy from now on, led by the packets.
unsafe fn calm(hook: &Hook, remote: &mut Remote) {
    let quiet = |e: Entity, a_ped: bool| unsafe {
        show_ped(hook, e);
        give_body(hook, e);
        if a_ped {
            let [a, b] = e.cells();
            call(hook, id::CLEAR_PED_TASKS, &[a, b, 0, 0]);
        }
    };
    let car = remote.seen.k == entities::VEHICLE;
    quiet(remote.entity, !car);
    if car {
        remote.driver = remote.driver.or(unsafe { seated(hook, remote.entity, DRIVER_SEAT) }).filter(|d| unsafe { !player(hook, *d) });
        if let Some(driver) = remote.driver {
            quiet(driver, true);
        }
        // As one made here (`build`): what the player does to it is to be seen.
        let [a, b] = remote.entity.cells();
        unsafe { call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]) };
    } else {
        unsafe { damageable(hook, remote.entity) };
    }
}

/// Makes the entity of a copy (or of one handed over before it was drawn); once it is there.
#[allow(clippy::too_many_arguments)]
unsafe fn build(
    hook: &Hook,
    spawner: &mut create::Spawner,
    stream: &mut Stream,
    remote: &mut Remote,
    under_way: &mut usize,
    now: Instant,
) {
    let done = match remote.pending.take() {
        Some(mut pending) => match spawner.poll(&mut pending) {
            None => {
                remote.pending = Some(pending);
                return;
            }
            Some(done) => done,
        },
        None => {
            if now < remote.retry || !spawner.room() || *under_way >= PENDING_MOST {
                return;
            }
            remote.retry = now + Duration::from_secs(2);
            let model = remote.seen.m;
            if !unsafe { stream.ready(hook, model, now) } {
                return;
            }
            let started = if remote.seen.k == entities::VEHICLE {
                spawner.start_vehicle(hook, model, remote.seen.p, remote.seen.h)
            } else {
                spawner.start_ped(hook, model, remote.seen.p, remote.seen.h)
            };
            match started {
                Ok(mut pending) => match spawner.poll(&mut pending) {
                    None => {
                        *under_way += 1;
                        remote.pending = Some(pending);
                        return;
                    }
                    Some(done) => done,
                },
                Err(why) => Err(why),
            }
        }
    };
    let entity = match done {
        Ok(entity) => entity,
        Err(why) => return spawn_note(hook, &format!("street 0x{:016X}: {why}", remote.seen.m)),
    };
    unsafe {
        show_ped(hook, entity);
        give_body(hook, entity);
        if remote.seen.k == entities::VEHICLE {
            if remote.seen.d != 0 {
                start_engine(hook, entity);
            }
            // What it looks like it is given with its next look (`looks`).
            let [a, b] = entity.cells();
            call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]);
        } else {
            give_gait(hook, entity);
            if remote.seen.hp > 0 {
                damageable(hook, entity);
                set_health(hook, entity, remote.seen.hp);
                remote.hp = remote.seen.hp;
            }
        }
    }
    remote.entity = entity;
    remote.driver = None;
    remote.walk = Walk::new(remote.seen.p, now);
    remote.fresh = true;
    remote.next_check = now;
    remote.made_at = now;
}

/// Whether this player hurt it, by hand or with the car they are in, since that was last asked.
unsafe fn hit_by(hook: &Hook, e: Entity, by: [Option<Entity>; 2]) -> bool {
    let [a, b] = e.cells();
    let mut hit = false;
    for who in by.into_iter().flatten() {
        let [c, d] = who.cells();
        hit |= unsafe { cell(hook, nid::HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, &[a, b, c, d, 1, 0]) & 0xFF != 0 };
    }
    unsafe { call(hook, nid::CLEAR_ENTITY_LAST_DAMAGE_ENTITY, &[a, b]) };
    hit
}

/// A copy of a car along its line. How far it was from it.
unsafe fn ride_line(hook: &Hook, remote: &Remote) -> Option<f32> {
    let mut d = remote.play.car()?;
    let car = remote.entity;
    let at = unsafe { coords(hook, car) };
    let off = apart(at, d.p);
    d.cut &= off > SMOOTH_NEAR;
    unsafe {
        match crate::glide::drive(at, &d) {
            Drive::Leave => {}
            Drive::Push(v) => {
                turn_car(hook, car, &d);
                push(hook, car, v);
            }
            Drive::Place => {
                place(hook, car, d.p);
                turn_car(hook, car, &d);
                push(hook, car, d.v);
            }
        }
    }
    Some(off)
}

/// A copy of a pedestrian after its line on its own legs: sent on ahead of its spot, a little
/// faster when it is behind. How far it was from it.
unsafe fn walk_line(hook: &Hook, remote: &mut Remote, now: Instant) -> Option<f32> {
    let d = remote.play.foot()?;
    let at = unsafe { coords(hook, remote.entity) };
    let off = apart(at, d.p);
    let speed = (d.v[0].powi(2) + d.v[1].powi(2)).sqrt();
    match crate::glide::carrot(&d, 3.0).filter(|_| speed > 0.3) {
        Some(ahead) if off <= WALK_RESYNC => {
            if apart(remote.walk.to, ahead) > WALK_STEP && now.duration_since(remote.walk.at) > WALK_COMMAND {
                unsafe { task_walk(hook, remote.entity, ahead, speed * (1.0 + off * 0.25)) };
                remote.walk.commanded(ahead, off, now);
            }
        }
        _ => unsafe { walk_to(hook, remote.entity, d.p, d.h, &mut remote.walk, 1.4, now) },
    }
    Some(off)
}

impl StreetAct {
    fn new(now: Instant) -> StreetAct {
        StreetAct {
            town: Town::default(),
            copies: HashMap::new(),
            own: HashMap::new(),
            looks: HashMap::new(),
            painted: HashMap::new(),
            wanted: None,
            inside: false,
            next_inside: now,
            hit_at: HashMap::new(),
            next_read: now,
            next_scan: now,
            next_sweep: now,
            noted: now,
            next_check: now,
            part: None,
            worst: 0.0,
            sum: 0.0,
            count: 0,
            handed: 0,
            trimmed: 0,
            in_view: None,
            swept: 0,
        }
    }

    fn drawn(&self) -> Vec<Entity> {
        self.copies.values().flat_map(parts).collect()
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn tick(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        stream: &mut Stream,
        shared: &Shared,
        cfg: &Config,
        ped: Entity,
        skip: &[Entity],
        driven: &[Entity],
        now: Instant,
    ) {
        let ms = u64::from(crate::glide::stamp(now));
        let (reset, heard) = street::take_heard();
        let mut changes = if reset { self.town.reset() } else { Vec::new() };
        for h in heard {
            changes.extend(self.town.hear(h, ms));
        }
        for change in changes {
            unsafe { self.change(hook, cfg, change, ped, now) };
        }
        if !self.town.on || !cfg.entities {
            crate::traffic::set_place(1.0);
            return;
        }
        let part = (self.town.own, self.town.old);
        if self.part != Some(part) {
            self.part = Some(part);
            let what = match part {
                (true, _) => "this game leads the street nearest to its player",
                (_, true) => "an old mod's street is here; it is drawn as before",
                _ => "others' cars and pedestrians are drawn here, this game makes none",
            };
            log_line(hook, &format!("street: {what}"));
        }
        let me = shared.local().map(|l| l.p);
        // Its own part of the place is what this game makes; full, no more than it can say.
        let guest = !self.town.own && !self.town.old && !cfg.local_population;
        let place = if cfg.local_population { 1.0 } else if self.own.len() >= NEARLY { 0.01 } else { self.town.place() };
        crate::traffic::set_place(place);
        if guest {
            unsafe { quiet_city(hook) };
        } else if place < 1.0 && !self.town.old {
            let share = u64::from(place.to_bits());
            unsafe {
                call(hook, id::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME, &[share]);
                call(hook, id::SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME, &[share]);
            }
        }
        if ped.valid() && now >= self.next_inside {
            self.next_inside = now + INDOORS_EVERY;
            // A tunnel is rooms too: one who drives is on the street.
            let inside = unsafe { !riding(hook, ped) && cell(hook, nid::GET_INTERIOR_FROM_ENTITY, &ped.cells()) as u32 != 0 };
            if inside == self.inside
                && let Some(word) = self.town.indoors(inside)
            {
                log_line(hook, if inside { "street: the player is in a building" } else { "street: the player is outside again" });
                street::say(word);
            }
            self.inside = inside;
        }
        if guest && ped.valid() && now >= self.next_sweep {
            self.next_sweep = now + SWEEP_EVERY;
            let mut keep = skip.to_vec();
            keep.extend(driven.iter().copied());
            keep.extend(self.drawn());
            let here = unsafe { coords(hook, ped) };
            self.swept += unsafe { sweep_city(hook, ped, SWEEP_REACH, &keep, ([here[0], here[1]], SWEEP_REACH)) }.0;
        }
        unsafe { self.draw(hook, spawner, stream, cfg, ped, me, now) };
        if self.town.own && ped.valid() {
            unsafe { self.read(hook, spawner, stream, cfg, ped, skip, now) };
        }
        self.note(hook, now);
        if TESTING.with(|t| *t) && now >= self.next_check {
            self.next_check = now + Duration::from_secs(1);
            unsafe { self.check(hook) };
        }
    }

    unsafe fn change(&mut self, hook: &Hook, cfg: &Config, change: Change, ped: Entity, now: Instant) {
        match change {
            Change::Copy(id) => {
                if let Some(c) = self.town.copy(id) {
                    self.copies.insert(id, remote_of(c.still.seen(&c.row), now));
                    self.looks.remove(&id);
                }
            }
            Change::Moved { id, row, ts, at, anew } => {
                if let Some(r) = self.copies.get_mut(&id)
                    && let Some(c) = self.town.copy(id)
                {
                    r.seen = c.still.seen(&row);
                    r.fresh = true;
                    if anew {
                        r.play = Playback::new(now);
                    }
                    if ts != 0 {
                        r.play.heard(&copy_move(&r.seen, Some(ts), at));
                    }
                }
            }
            Change::Dressed(id) => {
                if let Some(r) = self.copies.get_mut(&id)
                    && let Some(c) = self.town.copy(id)
                {
                    r.seen = c.still.seen(&c.row);
                    // Its driver got out, or somebody got in.
                    if r.seen.d == 0
                        && let Some(driver) = r.driver.take()
                    {
                        unsafe { delete(hook, driver) };
                    }
                }
            }
            Change::Took(id) => {
                let Some((row, still)) = self.town.mine_row(id) else { return };
                let remote = self.copies.remove(&id).unwrap_or_else(|| remote_of(still.seen(&row), now));
                self.handed += 1;
                self.looks.remove(&id);
                self.painted.remove(&id);
                self.own.insert(id, Own { remote, taken: Some(now), alive: false, waits: false, look_at: now + LOOK_EVERY, still });
            }
            Change::Gave(id) => {
                let Some(mut own) = self.own.remove(&id) else { return };
                if let Some(c) = self.town.copy(id) {
                    own.remote.seen = c.still.seen(&c.row);
                }
                own.remote.play = Playback::new(now);
                own.remote.fresh = true;
                self.handed += 1;
                if own.remote.entity.valid() && unsafe { exists(hook, own.remote.entity) } {
                    unsafe { calm(hook, &mut own.remote) };
                }
                self.looks.remove(&id);
                self.painted.insert(id, own.still.paint());
                self.copies.insert(id, own.remote);
            }
            Change::Gone(id) => {
                if let Some(mut r) = self.copies.remove(&id) {
                    unsafe { drop_copy(hook, &mut r, ped) };
                }
                // Driven off by another player: it is drawn as that player's car now.
                // Or this game made it on another's side.
                if let Some(mut o) = self.own.remove(&id) {
                    if o.remote.entity.valid() && ped.valid() {
                        let far = unsafe { apart(coords(hook, ped), coords(hook, o.remote.entity)) };
                        self.trimmed += 1;
                        if unsafe { cell(hook, nid::IS_ENTITY_ON_SCREEN, &o.remote.entity.cells()) } & 0xFF != 0 {
                            self.in_view = Some(self.in_view.map_or(far, |f| f.min(far)));
                        }
                    }
                    unsafe { drop_copy(hook, &mut o.remote, ped) };
                }
            }
            Change::Hurt { id, hp, eh } => {
                let Some(o) = self.own.get_mut(&id).filter(|o| o.remote.entity.valid()) else { return };
                let e = o.remote.entity;
                // Said to all with the next packet.
                o.look_at = now;
                if o.still.k == entities::VEHICLE {
                    let (bh, had) = unsafe { world_sync::car_health(hook, e) };
                    let left = |had: Option<i16>, to: i32| had.map(|h| h.min(to.clamp(-4000, 1000) as i16));
                    let want = crate::proto::Ride { bh: left(bh, hp), eh: left(had, eh), dd: eh <= -4000, ..Default::default() };
                    let dead = unsafe { world_sync::wrecked(hook, e) };
                    let mut look = crate::sync::CarLook { dressed: true, bh, eh: had, dd: dead, ..Default::default() };
                    unsafe { world_sync::dress_street(hook, cfg, &mut look, e, &want) };
                } else if hp < unsafe { health(hook, e) } {
                    unsafe { set_health(hook, e, hp) };
                }
            }
            Change::Unnumbered(id) => {
                if let Some(mut o) = self.own.remove(&id)
                    && o.taken.is_some()
                {
                    unsafe { release(hook, &mut o.remote) };
                }
            }
        }
    }

    /// The copies: made near the player, taken along their lines.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        stream: &mut Stream,
        cfg: &Config,
        ped: Entity,
        me: Option<[f32; 3]>,
        now: Instant,
    ) {
        let own_car = if ped.valid() { unsafe { vehicle_in(hook, ped) } } else { None };
        // The nearest are made first, and are the ones drawn when there are too many.
        let mut order: Vec<(f32, u32)> =
            self.copies.iter().map(|(id, r)| (me.map_or(0.0, |m| apart(m, r.seen.p)), *id)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut under_way = self.copies.values().chain(self.own.values().map(|o| &o.remote)).filter(|r| r.pending.is_some()).count();
        let (mut dropped, mut arming) = (0, 0);
        let mut claimed: Vec<u32> = Vec::new();
        let mut hits: Vec<(u32, i32, i32)> = Vec::new();
        let by = [ped.valid().then_some(ped), own_car];
        // The copy the player opens the door of: asked for, and it stands till it is this game's.
        let entering = if ped.valid() {
            let [a, b] = ped.cells();
            unsafe { entity_of(hook, id::GET_VEHICLE_PED_IS_ENTERING, &[a, b, 0]) }
        } else {
            Entity::default()
        };
        let into = entering.valid().then(|| self.copies.iter().find(|(_, r)| r.entity == entering).map(|(id, _)| *id)).flatten();
        match (into, self.wanted) {
            (Some(id), Some((was, at))) if id == was && now.duration_since(at) < Duration::from_secs(5) => {}
            (Some(id), _) if !self.town.old => {
                self.wanted = Some((id, now));
                street::say(Town::want(id));
            }
            (Some(_), _) => {}
            // This game's own by now, and the player still at its door.
            (None, Some((id, _))) if entering.valid() && self.own.get(&id).is_some_and(|o| o.remote.entity == entering) => {}
            (None, _) => self.wanted = None,
        }
        for (rank, (far, id)) in order.into_iter().enumerate() {
            let Some(remote) = self.copies.get_mut(&id) else { continue };
            if !remote.entity.valid() {
                if remote.pending.is_some() || (far <= DRAW_REACH && rank < DRAWN_MOST) {
                    unsafe { build(hook, spawner, stream, remote, &mut under_way, now) };
                }
                continue;
            }
            if (far > DRAW_REACH + DRAW_SLACK || rank >= DRAWN_MOST + 10) && dropped < 2 {
                dropped += 1;
                unsafe { drop_copy(hook, remote, ped) };
                remote.retry = now;
                self.looks.remove(&id);
                self.painted.remove(&id);
                continue;
            }
            remote.play.frame(now);
            // The player is at its wheel: theirs now, not a copy to be led.
            let mut off = None;
            if remote.seen.k == entities::VEHICLE {
                if Some(remote.entity) == own_car && unsafe { seated(hook, remote.entity, DRIVER_SEAT) } == Some(ped) {
                    claimed.push(id);
                    continue;
                }
                if self.wanted.is_some_and(|(w, at)| w == id && now.duration_since(at) < WANT_WAIT) {
                    unsafe { push(hook, remote.entity, [0.0; 3]) };
                } else {
                    off = unsafe { ride_line(hook, remote) };
                }
            }
            let fresh = std::mem::take(&mut remote.fresh);
            if fresh || now >= remote.next_check {
                remote.next_check = now + Duration::from_millis(500);
                if !unsafe { exists(hook, remote.entity) } {
                    remote.entity = Entity::default();
                    remote.driver = None;
                    self.looks.remove(&id);
                    self.painted.remove(&id);
                    if now.duration_since(remote.made_at) < GONE_SOON {
                        remote.retry = now + GONE_WAIT;
                    }
                    continue;
                }
                if remote.seen.k == entities::VEHICLE {
                    let Some(c) = self.town.copy(id) else { continue };
                    let want = c.still.ride(&c.row);
                    let look = self.looks.entry(id).or_default();
                    // What this player did to it is its owner's to do; what else befell the copy here
                    // (it was pushed into something) did not befall the car, and is undone.
                    if look.dressed && !want.dd && cfg.car_state {
                        let (bh, eh) = unsafe { world_sync::car_health(hook, remote.entity) };
                        let dead = unsafe { world_sync::wrecked(hook, remote.entity) };
                        let less = |now: Option<i16>, was: Option<i16>| now.zip(was).is_some_and(|(n, w)| n < w - crate::sync::HEALTH_STEP);
                        let worse = dead || less(bh, look.bh) || less(eh, look.eh);
                        if worse && unsafe { hit_by(hook, remote.entity, by) } {
                            self.hit_at.insert(id, now);
                            (look.bh, look.eh, look.dd) = (bh, eh, dead);
                            hits.push((id, bh.unwrap_or(1000).into(), if dead { -4000 } else { eh.unwrap_or(1000).into() }));
                        } else if self.hit_at.get(&id).is_some_and(|t| now.duration_since(*t) < HIT_WAIT) {
                            // Its owner has not answered yet.
                        } else if dead && now.duration_since(remote.made_at) > WRECK_WAIT {
                            // Blown up here alone: made again as its owner has it.
                            unsafe { drop_copy(hook, remote, ped) };
                            self.looks.remove(&id);
                            self.painted.remove(&id);
                            continue;
                        } else if worse && !dead {
                            (look.bh, look.eh) = (None, None);
                        }
                    }
                    if want.dd || !self.hit_at.get(&id).is_some_and(|t| now.duration_since(*t) < HIT_WAIT) {
                        unsafe { world_sync::dress_street(hook, cfg, look, remote.entity, &want) };
                    }
                    let paint = c.still.paint();
                    if cfg.car_presets && self.painted.get(&id) != Some(&paint) {
                        self.painted.insert(id, paint);
                        unsafe { paint_as(hook, remote.entity, paint) };
                    }
                    if remote.seen.d != 0 {
                        unsafe { seat_driver(hook, stream, spawner, remote, cfg, now) };
                    }
                } else {
                    let left = unsafe { health(hook, remote.entity) };
                    if remote.hp > 0 && left < remote.hp && unsafe { hit_by(hook, remote.entity, by) } {
                        remote.hp = left;
                        self.hit_at.insert(id, now);
                        hits.push((id, left, 0));
                    }
                    let waits = self.hit_at.get(&id).is_some_and(|t| now.duration_since(*t) < HIT_WAIT);
                    if remote.seen.hp > 0 && remote.seen.hp != remote.hp && (!waits || remote.seen.hp < remote.hp) {
                        remote.hp = remote.seen.hp;
                        unsafe { set_health(hook, remote.entity, remote.hp) };
                    }
                    if remote.seen.w != remote.gun && arming < 1 && now >= remote.gun_at {
                        arming += 1;
                        remote.gun_at = now + Duration::from_secs(6);
                        if unsafe { arm_puppet(hook, spawner, remote.entity, remote.seen.w) } {
                            remote.gun = remote.seen.w;
                        }
                    }
                    // One who lies there lies here, or is let finish falling.
                    let lies = self.town.copy(id).is_some_and(|c| c.row.f & street::LYING != 0);
                    if !lies && !unsafe { cell(hook, id::IS_PED_RAGDOLL, &remote.entity.cells()) & 0xFF != 0 } {
                        off = unsafe { walk_line(hook, remote, now) };
                    }
                }
            }
            if let Some(off) = off.filter(|_| now.duration_since(remote.made_at) > Duration::from_secs(2)) {
                self.worst = self.worst.max(off);
                self.sum += off;
                self.count += 1;
            }
        }
        if !hits.is_empty() {
            hits.truncate(8);
            street::say(Town::hits(&hits));
        }
        for id in claimed {
            let Some(packet) = self.town.claim(id, u64::from(crate::glide::stamp(now))) else { continue };
            street::say(packet);
            // The car stays, as any the player took; whoever sat in it is the game's.
            self.looks.remove(&id);
            if let Some(mut remote) = self.copies.remove(&id) {
                let [a, b] = remote.entity.cells();
                unsafe { call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 0]) };
                unsafe { release(hook, &mut remote) };
            }
        }
    }

    /// An owner's half: what this game has is numbered and read, and said.
    #[allow(clippy::too_many_arguments)]
    unsafe fn read(
        &mut self,
        hook: &Hook,
        spawner: &mut create::Spawner,
        stream: &mut Stream,
        cfg: &Config,
        ped: Entity,
        skip: &[Entity],
        now: Instant,
    ) {
        let here = unsafe { coords(hook, ped) };
        // Those handed over come alive, once they are there.
        let mut under_way = self.copies.values().chain(self.own.values().map(|o| &o.remote)).filter(|r| r.pending.is_some()).count();
        for (_, o) in self.own.iter_mut().filter(|(id, o)| o.waits && self.wanted.is_none_or(|(w, _)| w != **id)) {
            o.waits = false;
            // Left at the door: its driver, if still there, goes on.
            let there = unsafe { seated(hook, o.remote.entity, DRIVER_SEAT) };
            if there.is_some() && there == o.remote.driver {
                unsafe { enliven(hook, &o.remote, true) };
            } else {
                o.remote.driver = there.filter(|d| unsafe { !player(hook, *d) });
            }
        }
        for (id, o) in self.own.iter_mut().filter(|(_, o)| !o.alive) {
            if !o.remote.entity.valid() {
                unsafe { build(hook, spawner, stream, &mut o.remote, &mut under_way, now) };
                continue;
            }
            // A car waits for its driver, a while.
            let waits = o.remote.seen.k == entities::VEHICLE && o.still.d != 0 && o.remote.driver.is_none();
            if waits && o.taken.is_some_and(|t| now.duration_since(t) < MAKE_IN) {
                unsafe { seat_driver(hook, stream, spawner, &mut o.remote, cfg, now) };
                if o.remote.driver.is_none() {
                    continue;
                }
            }
            o.alive = true;
            // The player is at its door: it waits for that, by the game's own mind.
            o.waits = self.wanted.is_some_and(|(w, _)| w == *id);
            unsafe { enliven(hook, &o.remote, !o.waits) };
            // One made here only now has no paint of its owner's yet.
            if o.still.k == entities::VEHICLE && cfg.car_presets {
                unsafe { paint_as(hook, o.remote.entity, o.still.paint()) };
            }
        }
        if now < self.next_read {
            return;
        }
        self.next_read = now + Duration::from_millis(1000 / u64::from(cfg.ent_hz.clamp(1, 10)));
        let own_car = unsafe { vehicle_in(hook, ped) };
        if now >= self.next_scan {
            self.next_scan = now + SCAN_EVERY;
            unsafe { self.number(hook, ped, own_car, skip, here, now) };
        }
        let mut gone: Vec<(u32, bool)> = Vec::new();
        for (id, o) in &mut self.own {
            let e = o.remote.entity;
            if !e.valid() {
                // Not made here in time.
                if o.taken.is_none_or(|t| now.duration_since(t) > MAKE_IN) {
                    gone.push((*id, true));
                }
                continue;
            }
            // Gone; the player drives it; the police packet's now.
            if !unsafe { exists(hook, e) } || Some(e) == own_car || skip.contains(&e) {
                gone.push((*id, false));
                continue;
            }
            let p = unsafe { coords(hook, e) };
            if apart(here, p) > LET_GO {
                gone.push((*id, o.taken.is_some()));
                continue;
            }
            let car = o.still.k == entities::VEHICLE;
            if now >= o.look_at {
                o.look_at = now + LOOK_EVERY;
                // The game gave the place of one that went to another.
                if unsafe { cell(hook, id::GET_ENTITY_MODEL, &e.cells()) } != o.still.m || (!car && unsafe { riding(hook, e) }) {
                    gone.push((*id, false));
                    continue;
                }
                if car {
                    let driver = unsafe { seated(hook, e, DRIVER_SEAT) };
                    // A player's at the wheel: it comes with that player.
                    if driver.is_some_and(|d| unsafe { player(hook, d) }) {
                        gone.push((*id, false));
                        continue;
                    }
                    o.still.d = driver.map_or(0, |d| unsafe { cell(hook, id::GET_ENTITY_MODEL, &d.cells()) });
                    if cfg.car_state {
                        let s = unsafe { world_sync::car_state(hook, e) };
                        // Health in steps, or a scratch a second would be said.
                        let step = |now: Option<i16>, was: Option<i16>| match (now, was) {
                            (Some(n), Some(w)) if (n - w).abs() < crate::sync::HEALTH_STEP => Some(w),
                            (Some(n), None) if n > 1000 - crate::sync::HEALTH_STEP => None,
                            (n, _) => n,
                        };
                        let was = o.still;
                        o.still = Still { dr: s.dr, db: s.db, wb: s.wb, bh: step(s.bh, was.bh), eh: step(s.eh, was.eh), dd: s.dd, ..was };
                    }
                } else {
                    o.still.w = unsafe { weapon_of(hook, e) };
                }
                self.town.dress(*id, o.still);
            }
            let row = Row {
                id: *id,
                p,
                h: unsafe { heading(hook, e) },
                v: [0.0; 3],
                f: if car {
                    unsafe { world_sync::siren_on(hook, e) }
                } else if unsafe { cell(hook, id::IS_PED_RAGDOLL, &e.cells()) & 0xFF != 0 || world_sync::wrecked(hook, e) } {
                    street::LYING
                } else {
                    0
                },
                hp: if car { 0 } else { unsafe { health(hook, e) } },
            };
            // For one that goes back to being a copy.
            o.remote.seen = o.still.seen(&row);
            self.town.at(row);
        }
        for (id, ours) in gone {
            self.town.lost(id);
            if let Some(mut o) = self.own.remove(&id)
                && ours
            {
                unsafe { drop_copy(hook, &mut o.remote, ped) };
            }
        }
        if street::take_lost() {
            self.town.say_all();
        }
        if let Some(packet) = self.town.packet(crate::glide::stamp(now), u64::from(crate::glide::stamp(now))) {
            street::say(packet);
        }
    }

    /// Gives numbers to what the game made near the players since the last look.
    #[allow(clippy::too_many_arguments)]
    unsafe fn number(
        &mut self,
        hook: &Hook,
        ped: Entity,
        own_car: Option<Entity>,
        skip: &[Entity],
        here: [f32; 3],
        now: Instant,
    ) {
        let mut found: Vec<Entity> = Vec::new();
        for (native, third) in [(id::GET_PED_NEARBY_PEDS, Some((-1i64) as u64)), (id::GET_PED_NEARBY_VEHICLES, None)] {
            match unsafe { scan_managed(hook, native, ped, third) } {
                Some(list) => found.extend(list),
                None if native == id::GET_PED_NEARBY_PEDS => unsafe { closest_peds(hook, here, NUMBER_REACH, &mut found) },
                None => unsafe { closest_vehicles(hook, here, NUMBER_REACH, &mut found) },
            }
        }
        let mut known: Vec<Entity> = self.drawn();
        known.extend(self.own.values().flat_map(|o| parts(&o.remote)));
        let mut new: Vec<(f32, Entity, bool)> = Vec::new();
        for e in found {
            if e == ped || Some(e) == own_car || skip.contains(&e) || known.contains(&e) || !unsafe { exists(hook, e) } {
                continue;
            }
            known.push(e);
            let cells = e.cells();
            let car = unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &cells) } & 0xFF != 0;
            if !car && unsafe { cell(hook, id::IS_ENTITY_A_PED, &cells) } & 0xFF == 0 {
                continue;
            }
            // The game's own street only: not a mission's, not a player, not one who rides.
            let kind = unsafe { cell(hook, id::GET_ENTITY_POPULATION_TYPE, &cells) } as u32;
            if !RANDOM_POPULATION.contains(&kind) || (!car && unsafe { player(hook, e) || riding(hook, e) }) {
                continue;
            }
            if car && unsafe { seated(hook, e, DRIVER_SEAT) }.is_some_and(|d| unsafe { player(hook, d) }) {
                continue;
            }
            let d = apart(here, unsafe { coords(hook, e) });
            if d <= NUMBER_REACH {
                new.push((d, e, car));
            }
        }
        new.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, e, car) in new {
            let seen = unsafe { seen_of(hook, e) };
            let still = if car {
                let driver = unsafe { seated(hook, e, DRIVER_SEAT) };
                Still {
                    k: entities::VEHICLE,
                    m: seen.m,
                    pr: unsafe { world_sync::version_of(hook, e) },
                    d: driver.map_or(0, |d| unsafe { cell(hook, id::GET_ENTITY_MODEL, &d.cells()) }),
                    ..Still::default()
                }
                .painted(unsafe { paint_of(hook, e) })
            } else {
                Still { k: entities::PED, m: seen.m, w: seen.w, ..Still::default() }
            };
            let row = Row { id: 0, p: seen.p, h: seen.h, v: [0.0; 3], f: 0, hp: seen.hp };
            let Some(number) = self.town.number(row, still) else { break };
            let mut remote = remote_of(still.seen(&row), now);
            remote.entity = e;
            self.own.insert(number, Own { remote, taken: None, alive: true, waits: false, look_at: now + LOOK_EVERY, still });
        }
    }

    fn note(&mut self, hook: &Hook, now: Instant) {
        if now.duration_since(self.noted) < SWEEP_NOTE {
            return;
        }
        self.noted = now;
        self.painted.retain(|id, _| self.copies.contains_key(id));
        self.hit_at.retain(|_, t| now.duration_since(*t) < HIT_WAIT);
        let drawn = self.copies.values().filter(|r| r.entity.valid()).count();
        log_line(
            hook,
            &format!(
                "street: {} of this game's own said, {} copies known, {drawn} drawn; off their lines {:.2} m on average, {:.2} m at most; {} handed over; {:.0} % of the place, {} taken off{}{}",
                self.own.len(),
                self.copies.len(),
                self.sum / self.count.max(1) as f32,
                self.worst,
                self.handed,
                self.town.place() * 100.0,
                self.trimmed,
                self.in_view.map_or(String::new(), |d| format!(", in view {d:.0} m off")),
                if self.swept > 0 { format!("; {} of the game's own swept", self.swept) } else { String::new() }
            ),
        );
        (self.trimmed, self.in_view, self.swept) = (0, None, 0);
        (self.worst, self.sum, self.count) = (0.0, 0.0, 0);
    }

    /// For the check by number, tests only: where each of the street is in this game now, to be set
    /// beside a bot's in the same lobby (`streetbot --say`).
    unsafe fn check(&self, hook: &Hook) {
        let ms = street::wall_ms();
        let copies = self.copies.iter().map(|(id, r)| ("copy", id, r.entity));
        let own = self.own.iter().map(|(id, o)| ("own", id, o.remote.entity));
        for (what, number, e) in copies.chain(own).filter(|(_, _, e)| e.valid()).take(60) {
            let p = unsafe { coords(hook, e) };
            log_line(hook, &format!("street-check {ms} {what} {number} {:.2} {:.2} {:.2}", p[0], p[1], p[2]));
            if unsafe { cell(hook, id::IS_ENTITY_A_VEHICLE, &e.cells()) } & 0xFF != 0 {
                let c = unsafe { paint_of(hook, e) };
                log_line(hook, &format!("street-paint {what} {number} {:08X} {:08X} {:08X} {:08X}", c[0], c[1], c[2], c[3]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    fn on_a_thread<T: Send>(f: impl FnOnce() -> T + Send) -> T {
        std::thread::scope(|s| s.spawn(f).join().unwrap())
    }

    #[test]
    fn the_street_is_the_same_on_every_thread_the_game_runs_the_mod_on() {
        let now = Instant::now();
        let part = |own| street::read_part(&serde_json::json!({ "own": own, "tag": 3, "place": 100 }));
        // Only one of the passes hears what the server says.
        on_a_thread(|| with_street(now, |s| s.town.hear(part(true), 1)));
        for _ in 0..4 {
            assert!(on_a_thread(|| with_street(now, |s| s.town.on && s.town.own)), "a guest on another thread: it would sweep this player's city");
        }
        // Nor is a copy lost sight of.
        let e = Entity { a: 7, b: 9 };
        on_a_thread(|| {
            with_street(now, |s| {
                let mut r = remote_of(entities::Seen::default(), now);
                r.entity = e;
                s.copies.insert(1, r);
            })
        });
        assert_eq!(on_a_thread(copies), [e]);
        assert_eq!(on_a_thread(made), [e]);
        kept(|s| *s = None);
    }

    static DELETED: AtomicU64 = AtomicU64::new(0);
    static ANSWER: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

    #[test]
    fn a_create_left_behind_on_one_thread_is_taken_away_on_another() {
        unsafe extern "system" fn init(native: u64) {
            if native == id::DELETE_ENTITY {
                DELETED.fetch_add(1, Ordering::Relaxed);
            }
        }
        unsafe extern "system" fn push(_: u64) {}
        unsafe extern "system" fn answer() -> *mut u64 {
            ANSWER.as_ptr() as *mut u64
        }
        unsafe extern "system" fn register(_: Module, _: ScriptMain) {}
        unsafe extern "system" fn wait(_: u32) {}
        unsafe extern "system" fn spawn(_: u64, _: Vec3, _: f32, _: *mut Entity) -> i32 {
            0
        }
        unsafe extern "system" fn text(_: *const u8, _: f32, _: f32, _: f32, _: u32, _: i32) {}
        let hook = Hook {
            script_register: register,
            script_unregister: None,
            script_wait: wait,
            native_init: init,
            native_push: push,
            native_call: answer,
            spawn_ped: spawn,
            draw_text: text,
            draw_rect: None,
            create_texture: None,
            draw_image: None,
            notify: None,
            log: None,
            keyboard_register: None,
        };
        on_a_thread(|| leave_create(create::Pending::Ready(Entity { a: 7, b: 9 })));
        on_a_thread(|| unsafe { let_orphans_go(&hook, &mut create::Spawner::new()) });
        assert_eq!(DELETED.load(Ordering::Relaxed), 1);
    }
}
