//! LinkoArts: the people at an RP server's places (`crate::npcs`): the guides of the arrivals, a
//! job's employer, a hospital's desk, a shop's seller. Made round the player, taken away when they
//! are far; frozen, unhurt and deaf to the street. Each player's game makes its own, so they are in
//! no street sent to others ([`NpcAct::made`]).
//!
//! What was wrong with the one guide before (`host_act`, 0.49): made at the ground's own height,
//! where the game wants a ped's middle, and turned by degrees where it wants radians; made by a call
//! that held the whole fiber for up to 300 frames, and left to appear later when it took longer; and
//! a lobby's host sent it to the others as a passer-by.
//!
//! Nobody is made before the player is in the world (`Shared::in_world`): the candidate of 0.49.0
//! made the guide on the first frame at the arrival point and the fiber faulted once in four
//! entries, 19.12.

use super::*;
use crate::npcs::{self, Npc};

const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6_EAB0_ADB4_ABC9;
const EVERY: Duration = Duration::from_millis(500);
/// What still keeps one from being made (their model, the ground) is said this often.
const SAY_WAIT: Duration = Duration::from_secs(15);
/// A create running longer is left to end by itself; what it makes then is deleted.
const CREATE_WAIT: Duration = Duration::from_secs(20);
/// After one could not be made, or was taken by the game; twice as long each time, to four times.
const AGAIN: Duration = Duration::from_secs(5);
/// One who is not there to be seen ([`npcs::stands`]) for this long is made anew.
const PROVE_WAIT: Duration = Duration::from_secs(5);
const IS_ENTITY_VISIBLE: u64 = 0x805B_FB35_0036_9134;

/// What the game says of `who`.
unsafe fn seen(hook: &Hook, who: Entity) -> npcs::Seen {
    let [a, b] = who.cells();
    unsafe {
        if !exists(hook, who) {
            return npcs::Seen { exists: false, model: 0, visible: false, at: [f32::NAN; 3], ground: None };
        }
        let at = coords(hook, who);
        npcs::Seen {
            exists: true,
            model: cell(hook, id::GET_ENTITY_MODEL, &[a, b]),
            visible: cell(hook, IS_ENTITY_VISIBLE, &[a, b]) & 0xFF != 0,
            at,
            ground: ground_z(hook, at),
        }
    }
}

const GET_CLOSEST_VEHICLE_NODE_WITH_HEADING: u64 = 0x34DB_CCAB_DC30_02B3;

/// The road's point nearest to `at`, when the game knows one.
unsafe fn road_by(hook: &Hook, at: [f32; 3]) -> Option<[f32; 2]> {
    #[repr(C, align(16))]
    struct Out([f32; 8]);
    let (mut pos, mut way) = (Out([f32::NAN; 8]), Out([f32::NAN; 8]));
    let [xy, z] = pack(at);
    let args = [xy, z, &mut pos as *mut Out as u64, &mut way as *mut Out as u64, 1, u64::from(3.0f32.to_bits()), 0];
    let ok = unsafe { cell(hook, GET_CLOSEST_VEHICLE_NODE_WITH_HEADING, &args) } & 0xFF != 0;
    let [x, y, ..] = pos.0;
    (ok && x.is_finite() && y.is_finite() && (x != 0.0 || y != 0.0)).then_some([x, y])
}

/// How long after one was made what they wear is said in the log.
const WORN_AFTER: Duration = Duration::from_secs(4);

/// Their look put on: a body made a moment before takes no clothes; given up after; read back after;
/// put on this many times at most. They are hidden till it is on, for [`BARE`] at most.
const DRESS_AFTER: Duration = Duration::from_millis(800);
const DRESS_MOST: Duration = Duration::from_secs(8);
const DRESS_READ: Duration = Duration::from_millis(1500);
const DRESS_TIMES: u8 = 3;
const BARE: Duration = Duration::from_secs(4);
/// The sight of a guide from where a newcomer appears is looked at this often, the player this near
/// that point (the street round it is in), at the height of a player's eyes.
const SIGHT_EVERY: Duration = Duration::from_secs(2);
const SIGHT_NEAR: f32 = 40.0;
const EYES: f32 = 1.6;

/// Where the dressing of one is.
#[derive(Clone, Copy)]
enum Dress {
    /// To be put on, not before.
    At(Instant),
    /// The outfit made for it, its items being loaded since.
    Loads(u32, Instant),
    /// To be read back then.
    Read(Instant),
    Done,
}

struct Up {
    wear: Vec<u64>,
    dress: Dress,
    dressed: u8,
    /// Not shown yet: since when.
    bare: Option<Instant>,
    /// The sight of them from `npc.from`: looked at next, and what was said of it.
    sight_at: Instant,
    sight: Option<Result<(), String>>,
    /// When to say what they wear (once).
    worn_at: Option<Instant>,
    npc: Npc,
    who: Entity,
    feet: [f32; 3],
    key: u64,
    /// Where their middle was put, and when.
    at: [f32; 3],
    since: Instant,
    /// Seen on the ground at their point: only then do they stand for the sign and the log.
    proven: bool,
    /// Not there to be seen since.
    bad: Option<Instant>,
}

struct Coming {
    npc: Npc,
    key: u64,
    pending: create::Pending,
    at: [f32; 3],
    h: f32,
    since: Instant,
}

#[derive(Default)]
pub(super) struct NpcAct {
    next: Option<Instant>,
    up: Vec<Up>,
    coming: Option<Coming>,
    late: Vec<create::Pending>,
    stream: Stream,
    /// When what a place waits for is to be said next.
    asked: HashMap<String, Instant>,
    /// A place whose one was not made: not before then, how many times.
    failed: HashMap<String, (Instant, u32)>,
    /// The game's outfit functions, looked for once (as the other players' `Dresser` does).
    request: Option<Option<FnOutfitRequest>>,
    bodies: Option<Option<BodyFns>>,
    bodies_seen: std::collections::HashSet<u64>,
    #[cfg(feature = "audit")]
    tried: npcs_tried::Tried,
}

impl Up {
    /// Before they are deleted or forgotten: what the game holds for them is given back.
    unsafe fn let_go(&self, hook: &Hook) {
        if let Dress::Loads(h, _) = self.dress {
            unsafe { outfit_release(hook, h) };
        }
    }

    /// What a line from where the newcomer appears meets before it comes to `up` m over their feet.
    unsafe fn before(&self, hook: &Hook, from: [f32; 3], up: f32, me: Entity) -> Option<(&'static str, f32)> {
        let to = [self.feet[0], self.feet[1], self.feet[2] + up];
        let (p, e) = unsafe { probe_what(hook, [from[0], from[1], from[2] + EYES], to, me) }?;
        if e == self.who {
            return None;
        }
        let is = |id: u64| e.valid() && unsafe { cell(hook, id, &e.cells()) } & 0xFF != 0;
        // Whoever walks by is gone in a moment.
        if is(id::IS_ENTITY_A_PED) {
            return None;
        }
        let what = if is(id::IS_ENTITY_A_VEHICLE) { "a vehicle" } else if e.valid() { "an object" } else { "the map" };
        let m = distance(p, to);
        // Their own body's edge.
        (m > 0.5).then_some((what, m))
    }
}

impl NpcAct {
    /// Everyone is dressed in the look of their place, one at a time: the same for all players.
    unsafe fn dress(&mut self, hook: &Hook, now: Instant) {
        let mut busy = self.up.iter().any(|u| matches!(u.dress, Dress::Loads(..)));
        for u in &mut self.up {
            let [a, b] = u.who.cells();
            match u.dress {
                Dress::At(at) if now >= at && !busy && unsafe { exists(hook, u.who) } => {
                    let request = *self.request.get_or_insert_with(|| unsafe { outfit_request_fn() });
                    let bodies = *self.bodies.get_or_insert_with(|| unsafe { body_fns() });
                    let Some(request) = request else {
                        log_line(hook, "npc: this build's outfit request was not found: the game dresses them, differently each time");
                        u.dress = Dress::Done;
                        continue;
                    };
                    if let Some(fns) = bodies {
                        unsafe { allow_bodies(fns, &u.wear, &mut self.bodies_seen) };
                    }
                    let Some(h) = (unsafe { outfit_create(hook) }) else {
                        u.dress = Dress::At(now + EVERY);
                        continue;
                    };
                    let (done, failed) = ([0u64; 4], [0u64; 4]);
                    let asked = unsafe {
                        call(hook, id::OUTFIT_BODY, &[a, b, u64::from(h)]);
                        for key in &u.wear {
                            if cell(hook, id::OUTFIT_SLOT, &[*key & 0xFFFF_FFFF]) as u32 != 0 {
                                call(hook, id::OUTFIT_ADD, &[u64::from(h), *key]);
                            }
                        }
                        request(h, OUTFIT_OWNER_SCRIPT, done.as_ptr(), failed.as_ptr())
                    };
                    u.dressed += 1;
                    if asked {
                        u.dress = Dress::Loads(h, now);
                        busy = true;
                    } else {
                        unsafe { outfit_release(hook, h) };
                        u.dress = if u.dressed < DRESS_TIMES { Dress::At(now + EVERY) } else { Dress::Done };
                        log_line(hook, &format!("npc: the game would not load the look of {}", u.npc.id));
                    }
                }
                Dress::Loads(h, since) => {
                    let rid = unsafe { outfit_request_id(hook, h) };
                    if unsafe { cell(hook, id::OUTFIT_LOADED, &rid) } & 0xFF != 0 {
                        let put = unsafe { exists(hook, u.who) && cell(hook, id::OUTFIT_APPLY, &[a, b, rid[0], rid[1], 0]) & 0xFF != 0 };
                        unsafe { outfit_release(hook, h) };
                        if !put {
                            log_line(hook, &format!("npc: the game would not put the look of {} on", u.npc.id));
                        }
                        u.dress = Dress::Read(now + DRESS_READ);
                    } else if now.duration_since(since) > DRESS_MOST {
                        unsafe { outfit_release(hook, h) };
                        log_line(hook, &format!("npc: the look of {} did not load in time", u.npc.id));
                        u.dress = if u.dressed < DRESS_TIMES { Dress::At(now + EVERY) } else { Dress::Done };
                    }
                }
                Dress::Read(at) if now >= at => {
                    let Some(have) = (unsafe { worn(hook, u.who) }) else {
                        u.dress = Dress::Done;
                        continue;
                    };
                    let have: Vec<u64> = have.iter().map(|w| w.key).collect();
                    let (miss, more) = (crate::outfit::missing(&u.wear, &have), crate::outfit::missing(&have, &u.wear));
                    let again = miss > 0 && u.dressed < DRESS_TIMES;
                    log_line(
                        hook,
                        &format!(
                            "npc: {} wears the look of their place: {} of {} items, {more} of another{}",
                            u.npc.id, u.wear.len() - miss, u.wear.len(), if again { ": put on again" } else { "" },
                        ),
                    );
                    u.dress = if again { Dress::At(now) } else { Dress::Done };
                }
                _ => {}
            }
            let on = matches!(u.dress, Dress::Read(_) | Dress::Done);
            if u.bare.is_some_and(|b| on || now.duration_since(b) >= BARE) {
                u.bare = None;
                unsafe { show_ped(hook, u.who) };
            }
        }
    }

    /// Whether a newcomer sees their guide from where they appear; said when it changes.
    unsafe fn look(&mut self, hook: &Hook, ped: Entity, me: [f32; 3], now: Instant) {
        for u in self.up.iter_mut().filter(|u| u.proven && now >= u.sight_at) {
            u.sight_at = now + SIGHT_EVERY;
            let Some(from) = u.npc.from.filter(|f| distance(*f, me) < SIGHT_NEAR) else { continue };
            let got = unsafe { npcs::sight(u.before(hook, from, 1.6, ped), u.before(hook, from, 1.1, ped)) };
            if u.sight.as_ref() == Some(&got) {
                continue;
            }
            let line = match &got {
                Ok(()) => format!("npc: {} is in sight from where the newcomer appears", u.npc.id),
                Err(what) => format!("npc: {} is HIDDEN from where the newcomer appears: {what}", u.npc.id),
            };
            log_line(hook, &line);
            u.sight = Some(got);
        }
    }

    /// Who this mod made: for whoever sends the street, sweeps it or lets go of it.
    pub(super) fn made(&self) -> impl Iterator<Item = Entity> + '_ {
        self.up.iter().map(|u| u.who)
    }

    fn fail(&mut self, id: &str, now: Instant) {
        let n = self.failed.get(id).map_or(0, |f| f.1);
        self.failed.insert(id.to_string(), (now + AGAIN * 2u32.pow(n.min(2)), n + 1));
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, in_world: bool, now: Instant) {
        // The creates that took too long: nobody's any more.
        self.late.retain_mut(|p| match spawner.look(p) {
            None => true,
            Some(Ok(who)) => {
                unsafe { delete(hook, who) };
                false
            }
            Some(Err(_)) => false,
        });
        unsafe {
            self.arrive(hook, spawner, now);
            self.dress(hook, now);
        }
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + EVERY);
        let me = if in_world && ped.valid() { Some(unsafe { coords(hook, ped) }) } else { None };
        let ids: Vec<String> = self.up.iter().map(|u| u.npc.id.clone()).collect();
        let wanted = me.map_or(Vec::new(), |m| npcs::wanted(m, &ids));
        #[cfg(feature = "audit")]
        let wanted = self.tried.wanted(hook, me, wanted, now);
        self.asked.retain(|id, _| wanted.iter().any(|n| n.id == *id));
        // Away: too far, not of the list any more, another now; or the game took them.
        let mut taken = Vec::new();
        self.up.retain(|u| {
            let there = unsafe { exists(hook, u.who) };
            if there && wanted.contains(&u.npc) {
                return true;
            }
            crate::places::set_npc(&u.npc.id, None);
            unsafe { u.let_go(hook) };
            if there {
                unsafe { delete(hook, u.who) };
            } else {
                taken.push(u.npc.id.clone());
            }
            false
        });
        for id in taken {
            log_line(hook, &format!("npc: {id} gone: the game took them away"));
            self.fail(&id, now);
        }
        unsafe { self.prove(hook, now) };
        if let Some(me) = me {
            unsafe { self.look(hook, ped, me, now) };
        }
        if self.coming.as_ref().is_some_and(|c| !wanted.contains(&c.npc))
            && let Some(c) = self.coming.take()
        {
            self.late.push(c.pending);
        }
        if let Some(me) = me
            && self.coming.is_none()
            && spawner.room()
        {
            unsafe { self.start(hook, spawner, me, &wanted, now) };
        }
        // What each wears: the looks of `npc_looks.tsv` are of these lines.
        for u in &mut self.up {
            if u.proven && u.worn_at.is_some_and(|at| now >= at) {
                u.worn_at = None;
                if let Some(w) = unsafe { worn(hook, u.who) } {
                    let keys: Vec<String> = w.iter().map(|w| format!("{:X}", w.key)).collect();
                    log_line(hook, &format!("npc: {} ({}) wears {}", u.npc.id, u.npc.model, keys.join(",")));
                    #[cfg(feature = "audit")]
                    self.tried.worn(&u.npc.id);
                }
            }
        }
        // Said again each time: a new list of places forgets it.
        for u in self.up.iter().filter(|u| u.proven) {
            crate::places::set_npc(&u.npc.id, Some(u.feet));
        }
    }

    /// Whether those made are there to be seen; one who is not is shown and put in place again, then
    /// made anew with the same model.
    unsafe fn prove(&mut self, hook: &Hook, now: Instant) {
        let mut out = Vec::new();
        let count = self.up.len();
        self.up.retain_mut(|u| {
            // Still being dressed, out of sight.
            if u.bare.is_some() {
                return true;
            }
            let s = unsafe { seen(hook, u.who) };
            let why = match npcs::stands(&s, u.key, u.at, !u.proven) {
                Ok(()) => {
                    if !u.proven || u.bad.is_some_and(|b| now.duration_since(b) > EVERY * 2) {
                        log_line(
                            hook,
                            &format!(
                                "npc: {} stands ({:.1} {:.1} {:.1}), seen, the ground at {:.2}, model 0x{:016X}, {} ms after it was begun, {count} in all",
                                u.npc.id, u.feet[0], u.feet[1], u.feet[2], s.ground.unwrap_or(f32::NAN), s.model,
                                now.duration_since(u.since).as_millis(),
                            ),
                        );
                    }
                    (u.proven, u.bad) = (true, None);
                    return true;
                }
                Err(why) => why,
            };
            let bad = *u.bad.get_or_insert(now);
            if s.exists && now.duration_since(bad) < PROVE_WAIT {
                unsafe {
                    show_ped(hook, u.who);
                    place(hook, u.who, u.at);
                }
                return true;
            }
            crate::places::set_npc(&u.npc.id, None);
            unsafe { u.let_go(hook) };
            if s.exists {
                unsafe { delete(hook, u.who) };
            }
            log_line(hook, &format!("npc: {} is not to be seen ({why}): made again", u.npc.id));
            out.push((u.npc.id.clone(), u.key));
            false
        });
        for (id, key) in out {
            self.stream.loaded.remove(&key);
            self.fail(&id, now);
        }
    }

    /// Says what a place waits for, once in [`SAY_WAIT`].
    fn waits(&mut self, hook: &Hook, npc: &Npc, what: &str, now: Instant) {
        let at = self.asked.entry(npc.id.clone()).or_insert(now + SAY_WAIT);
        if now >= *at {
            *at = now + SAY_WAIT;
            log_line(hook, &format!("npc: nobody at {} ({}) yet: {what}", npc.id, npc.model));
        }
    }

    /// The nearest one missing, begun.
    unsafe fn start(&mut self, hook: &Hook, spawner: &mut create::Spawner, me: [f32; 3], wanted: &[Npc], now: Instant) {
        for npc in wanted {
            if self.up.iter().any(|u| u.npc.id == npc.id) || self.failed.get(&npc.id).is_some_and(|f| now < f.0) {
                continue;
            }
            let key = crate::model::key(&npc.model);
            if !unsafe { self.stream.ready(hook, key, now) } {
                self.waits(hook, npc, "their model is not in", now);
                continue;
            }
            let level = npc.z.unwrap_or(me[2] - npcs::MIDDLE);
            let found = npcs::stand_at(npc, |[x, y]| unsafe { ground_z(hook, [x, y, level]) });
            let Some(at) = found else {
                self.waits(hook, npc, "no ground known at their point", now);
                continue;
            };
            let h = npc.h.map_or_else(|| npcs::facing_way([at[0], at[1]], unsafe { road_by(hook, at) }, [me[0], me[1]]), f32::to_radians);
            match spawner.start_ped(hook, key, at, h) {
                Ok(pending) => self.coming = Some(Coming { npc: npc.clone(), key, pending, at, h, since: now }),
                Err(why) => {
                    self.stream.loaded.remove(&key);
                    log_line(hook, &format!("npc: nobody at {}: {why}", npc.id));
                    self.fail(&npc.id, now);
                }
            }
            return;
        }
    }

    /// The one being made, looked at once a pass.
    unsafe fn arrive(&mut self, hook: &Hook, spawner: &mut create::Spawner, now: Instant) {
        let Some(mut c) = self.coming.take() else { return };
        match spawner.look(&mut c.pending) {
            None if now.duration_since(c.since) < CREATE_WAIT => self.coming = Some(c),
            None => {
                log_line(hook, &format!("npc: nobody at {} yet: the game is still making them", c.npc.id));
                self.fail(&c.npc.id, now);
                self.late.push(c.pending);
            }
            Some(Err(why)) => {
                self.stream.loaded.remove(&c.key);
                log_line(hook, &format!("npc: nobody at {}: {why}", c.npc.id));
                self.fail(&c.npc.id, now);
            }
            Some(Ok(who)) => {
                let [a, b] = who.cells();
                // Hidden till they wear their place's look: nobody sees them change.
                let wear = npcs::look_of(&c.npc.id, &c.npc.model);
                unsafe {
                    // The game makes a ped invisible (22.12: guides who «stood» and nobody saw).
                    show_ped(hook, who);
                    if !wear.is_empty() {
                        call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 0]);
                    }
                    place(hook, who, c.at);
                    call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(c.h.to_bits())]);
                    call(hook, id::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &[a, b, 1]);
                    call(hook, id::SET_PED_CAN_RAGDOLL, &[a, b, 0]);
                    call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 1]);
                    if let Some(p) = c.npc.pose {
                        call(hook, TASK_START_SCENARIO_IN_PLACE_HASH, &[a, b, u64::from(p.scenario()), (-1i64) as u64, 1, 0, u64::from((-1.0f32).to_bits()), 0]);
                    }
                }
                let feet = [c.at[0], c.at[1], c.at[2] - npcs::MIDDLE];
                self.up.push(Up {
                    bare: (!wear.is_empty()).then_some(now),
                    dress: if wear.is_empty() { Dress::Done } else { Dress::At(now + DRESS_AFTER) },
                    wear,
                    dressed: 0,
                    sight_at: now,
                    sight: None,
                    worn_at: Some(now + WORN_AFTER),
                    npc: c.npc,
                    who,
                    feet,
                    key: c.key,
                    at: c.at,
                    since: c.since,
                    proven: false,
                    bad: None,
                });
            }
        }
    }
}

/// Test builds only: `audit/people.tsv` (`id model`) stands its people round the player, a few at a
/// time, each till what they wear is in the log: how the looks of `npc_looks.tsv` are gathered.
#[cfg(feature = "audit")]
mod npcs_tried {
    use super::*;

    const LONGEST: Duration = Duration::from_secs(25);

    #[derive(Default)]
    pub struct Tried {
        next: Option<Instant>,
        left: Vec<(Npc, Option<Instant>)>,
    }

    impl Tried {
        pub fn worn(&mut self, id: &str) {
            self.left.retain(|(n, _)| n.id != id);
        }

        /// The people of the file instead of the places', while there are any.
        pub fn wanted(&mut self, hook: &Hook, me: Option<[f32; 3]>, places: Vec<Npc>, now: Instant) -> Vec<Npc> {
            let Some(me) = me else { return places };
            if self.left.is_empty() && self.next.is_none_or(|at| now >= at) {
                self.next = Some(now + Duration::from_secs(2));
                let Some(file) = story_debug::DIR.get().map(|d| d.join("audit").join("people.tsv")) else { return places };
                if let Ok(text) = std::fs::read_to_string(&file)
                    && std::fs::rename(&file, file.with_extension("taken")).is_ok()
                {
                    for (i, l) in text.lines().enumerate() {
                        let mut w = l.split_whitespace();
                        let (Some(id), Some(model)) = (w.next(), w.next()) else { continue };
                        let a = (i % 6) as f32 * 0.5 - 1.25;
                        let at = [me[0] + a.sin() * 6.0, me[1] + a.cos() * 6.0];
                        let (id, model) = (id.to_string(), model.to_string());
                        self.left.push((Npc { id, model, h: None, pose: None, spots: vec![at, [me[0], me[1]]], z: Some(me[2] - 1.0), from: None }, None));
                    }
                    log_line(hook, &format!("npc: trying {} people", self.left.len()));
                }
            }
            if self.left.is_empty() {
                return places;
            }
            for (n, since) in self.left.iter_mut().take(4) {
                if now.duration_since(*since.get_or_insert(now)) > LONGEST {
                    log_line(hook, &format!("npc: tried {} ({}): nothing to read in time", n.id, n.model));
                }
            }
            self.left.retain(|(_, since)| since.is_none_or(|s| now.duration_since(s) <= LONGEST));
            if self.left.is_empty() {
                log_line(hook, "npc: all the people were tried");
            }
            self.left.iter().take(4).map(|(n, _)| n.clone()).collect()
        }
    }
}
