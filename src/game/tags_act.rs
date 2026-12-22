//! LinkoArts, 22.12 (the owner: «переделай отображение ников, сделай получше»): the players' names
//! over their heads, in the look of the places' marks (`places_act`).
//!
//! * One clean line: the name white and semi-bold with a soft shadow, no plate; on an RP server the
//!   passport's number beside it, smaller and grey. A member on duty has their service's round badge
//!   at the left and the rank small under the name.
//! * It goes by the head's bone ([`HEAD_WAYS`]), eased ([`EASE`]): standing, sitting and lying. Those
//!   in one car are a column over its roof, the driver on top.
//! * How far ([`look`]): on an RP server whole to 15 m, gone at 25; off it, and for those of this
//!   player's own service while both are on duty, to 60 m. A wall, a car, this player's own body and
//!   car hide it: the marks' ray (`places_act::seen`), each name's every [`SIGHT_EVERY`], at most
//!   [`SIGHTS_A_PASS`] a pass, the longest not looked at first (a ray is 21 us: 12 names of 29 near
//!   took 0.24 ms a pass with four); hidden after two in a row (a passer-by does not make it blink).
//! * The wanted stars on an RP server are for the police on duty only; off it for all, small.
//! * Knocked out: grey, with the help badge. (Typing in the chat is not in the packets: not shown.)
//! * [`TAGS_MOST`] at once, the nearest first; one that would lie over a nearer one or a place's
//!   plate (`places_act::plates`) is moved up.
//!
//! What a pass costs is said in the log once a minute (`tags: a pass takes …`).

use super::badge_act::Art;
use super::places_act::{OWN_BODY, OWN_CAR, OWN_EYES, Own, View, faded, overlap, seen};
use super::*;

/// The most names drawn at once.
const TAGS_MOST: usize = 12;
/// Whole to the first, gone at the second, metres: on an RP server; off it and for the own service.
const NEAR: (f32, f32) = (15.0, 25.0);
const FAR: (f32, f32) = (45.0, 60.0);
/// How often each name's line of sight is probed, and at most how many probes a pass.
const SIGHT_EVERY: Duration = Duration::from_millis(250);
const SIGHTS_A_PASS: usize = 2;
/// How often a player's words (name, rank, stars, knocked out) are read again.
const WORDS_EVERY: Duration = Duration::from_millis(250);
/// How fast the head's place and the moving apart are followed, a second.
const EASE: f32 = 10.0;
/// The name's foot over the head's bone, and a column's over the highest head in the car, metres.
const OVER_HEAD: f32 = 0.27;
const OVER_ROOF: f32 = 0.60;
/// Without the bone: the head over the body's middle, standing and lying.
const HEAD_UP: f32 = 0.65;
const HEAD_DOWN: f32 = 0.10;
/// A row's height, the small text's size and a star's, in the name's sizes.
const ROW: f32 = 1.30;
const SMALL: f32 = 0.70;
const STAR: f32 = 0.72;
/// How many times a name is moved up before it is left out instead.
const PUSHES: usize = 4;
const NAME_MOST: usize = 28;
/// The stars' colour (the marks' yellow).
const GOLD: u32 = 0xFFD2_3F00;

/// `PED::GET_PED_BONE_COORDS` (ped, bone, offset), `ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME` (entity,
/// name), `ENTITY::GET_WORLD_POSITION_OF_ENTITY_BONE` (entity, index): the runner's native table.
const GET_PED_BONE_COORDS: u64 = 0xBF17_94B1_E83F_8039;
const GET_ENTITY_BONE_INDEX_BY_NAME: u64 = 0x3893_EDB1_4535_7016;
const GET_WORLD_POSITION_OF_ENTITY_BONE: u64 = 0xCB97_E35A_7D30_5AF1;
/// The ways to ask for the head, tried in turn until one gives a point where a head can be: which
/// numbers this game's `GET_PED_BONE_COORDS` takes is in no table (the name's hash, as everywhere
/// in VI, or the old games' tag).
const HEAD_WAYS: [&str; 3] = ["the bone's name", "the old tag", "the bone's index"];
/// After every way failed: asked again so much later.
const HEAD_AGAIN: Duration = Duration::from_secs(10);

/// A player as a pass sees them: the double, the car it sits in and whether that is this player's.
pub(super) struct Who<'a> {
    pub uid: &'a str,
    pub peer: &'a crate::share::Peer,
    pub ped: Entity,
    pub car: Option<(Entity, bool)>,
    /// -1 at the wheel.
    pub seat: i32,
}

/// What is written over a player.
#[derive(Clone, Debug, Default, PartialEq)]
struct Words {
    name: String,
    passport: String,
    rank: String,
    /// The service's badge (a picture's name) and colour, on duty.
    service: Option<(&'static str, u32)>,
    /// The rank's line is drawn over their car (`ranks_act::car_lines`).
    on_car: bool,
    down: bool,
    stars: u8,
    mate: bool,
    /// The second line is a sentence's, in this colour («Заключённый», «В бегах»).
    law: Option<u32>,
    /// Heard talking now (`crate::talking`): a microphone after the row, which does not move for it.
    talks: bool,
}

/// The style guide's grey and paper.
const ASH: u32 = 0x9C96_8C00;
const PAPER: u32 = 0xF5F2_EC00;

/// `rgb` (`0xRRGGBB00`) at that opacity.
fn with(rgb: u32, alpha: f32) -> u32 {
    (rgb & 0xFFFF_FF00) | (alpha.clamp(0.0, 1.0) * 255.0) as u32
}

/// The colours of «Заключённый» and of «В бегах».
const INSIDE: u32 = 0xFFA0_4000;
const ESCAPED: u32 = 0xFF6A_5A00;

/// This player, as far as others' names ask.
#[derive(Clone, Debug, Default)]
struct Me {
    rp: bool,
    faction: String,
    on_duty: bool,
}

#[derive(Default)]
struct Tag {
    words: Words,
    read: Option<Instant>,
    alpha: f32,
    /// Seen by the last ray; how many in a row did not reach it; when the next is.
    clear: bool,
    blocked: u8,
    sight: Option<Instant>,
    /// The head from the body's middle: as last asked for, as drawn.
    head: Option<[f32; 3]>,
    lift: Option<[f32; 3]>,
    bone: Option<Instant>,
    /// How far up the screen it is moved off another.
    push: f32,
}

/// One name, or those of one car: drawn in a column from `at` (the foot's middle) up.
struct Block {
    d: f32,
    /// Indices of `whos`, the lowest first.
    of: Vec<usize>,
    point: [f32; 3],
    at: Option<(f32, f32)>,
    size: f32,
    depth: f32,
    in_mine: bool,
    /// The highest that may be drawn over: a car's own line there.
    line: Option<[f32; 3]>,
}

#[derive(Default)]
struct Cost {
    since: Option<Instant>,
    passes: u32,
    sum: Duration,
    most: Duration,
    drawn: usize,
    near: usize,
    rays: u32,
    rays_took: Duration,
}

#[derive(Default)]
pub(super) struct TagsAct {
    tags: HashMap<String, Tag>,
    art: Art,
    aspect: Option<(f32, Instant)>,
    last: Option<Instant>,
    /// Which of [`HEAD_WAYS`] works, once one did; when to try again after none did.
    way: Option<usize>,
    no_way: Option<Instant>,
    misses: u32,
    cost: Cost,
}

impl TagsAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, peers: &[(String, crate::share::Peer)], puppets: &HashMap<String, Puppet>, now: Instant) {
        if !NAMES.load(Ordering::Relaxed) || peers.is_empty() {
            self.tags.clear();
            return;
        }
        let started = Instant::now();
        let ped = unsafe { entity_of(hook, id::PLAYER_PED_ID, &[]) };
        if !ped.valid() {
            return;
        }
        let mine = unsafe { vehicle_in(hook, ped) };
        let whos: Vec<Who> = peers
            .iter()
            .filter_map(|(uid, peer)| {
                let puppet = puppets.get(uid)?;
                if !puppet.entity.valid() {
                    return None;
                }
                let (car, seat) = match &peer.seat {
                    // A passenger: in the car of the player they name, else in this player's.
                    Some(s) => {
                        let theirs = peers.iter().find(|(u, p)| p.name == s.o && u != uid).map(|(u, _)| puppets.get(u).and_then(|p| p.ride));
                        (theirs.unwrap_or(mine).map(|c| (c, Some(c) == mine)), s.s)
                    }
                    None => (puppet.ride.filter(|_| peer.vehicle.is_some()).map(|c| (c, false)), -1),
                };
                Some(Who { uid, peer, ped: puppet.entity, car: car.filter(|c| c.0.valid()), seat })
            })
            .collect();
        let (faction, on_duty) = crate::rpcity::service();
        let me = Me { rp: crate::rp::is_rp(), faction, on_duty };
        unsafe { self.pass(hook, &whos, ped, mine, &me, now) };
        self.count(hook, started.elapsed(), now);
    }

    unsafe fn pass(&mut self, hook: &Hook, whos: &[Who], ped: Entity, mine: Option<Entity>, me: &Me, now: Instant) {
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(0.25);
        self.last = Some(now);
        self.tags.retain(|uid, _| whos.iter().any(|w| w.uid == uid));
        let at = unsafe { coords(hook, ped) };
        if at == [0.0; 3] {
            return;
        }
        let Some((view, _)) = (unsafe { View::read(hook, at) }) else { return };
        if self.aspect.is_none_or(|(_, t)| now >= t) {
            let was = self.aspect.map_or(16.0 / 9.0, |a| a.0);
            self.aspect = Some((unsafe { view.aspect(hook) }.unwrap_or(was), now + Duration::from_secs(1)));
        }
        let aspect = self.aspect.map_or(16.0 / 9.0, |a| a.0);

        let talking = crate::talking::now_talking(now);
        let mut blocks: Vec<Block> = Vec::with_capacity(whos.len());
        // Which car each block is of.
        let mut cars: Vec<Option<Entity>> = Vec::with_capacity(whos.len());
        for (i, w) in whos.iter().enumerate() {
            let tag = self.tags.entry(w.uid.to_string()).or_default();
            if tag.read.is_none_or(|t| now >= t) {
                tag.read = Some(now + WORDS_EVERY);
                tag.words = words(w.uid, w.peer, me);
            }
            // (Every pass, unlike the rest: a word is shorter than `WORDS_EVERY`.)
            tag.words.talks = talking.iter().any(|uid| uid == w.uid);
            let p = unsafe { coords(hook, w.ped) };
            let d = distance(at, p);
            if p == [0.0; 3] || tag.words.name.is_empty() || look(d, me.rp, tag.words.mate) <= 0.0 {
                (tag.alpha, tag.lift, tag.push, tag.clear) = (0.0, None, 0.0, false);
                continue;
            }
            // The head: often near, seldom far; followed smoothly in between.
            if tag.bone.is_none_or(|t| now >= t) {
                tag.bone = Some(now + Duration::from_millis(if d < 8.0 { 0 } else if d < 25.0 { 50 } else { 150 }));
                tag.head = unsafe { head(hook, w.ped, p, &mut self.way, &mut self.no_way, &mut self.misses, now) };
            }
            let want = tag.head.unwrap_or([0.0, 0.0, if tag.words.down { HEAD_DOWN } else { HEAD_UP }]);
            let lift = ease3(tag.lift, want, dt);
            tag.lift = Some(lift);
            let head = [p[0] + lift[0], p[1] + lift[1], p[2] + lift[2]];
            let Some((car, in_mine)) = w.car else {
                cars.push(None);
                blocks.push(Block { d, of: vec![i], point: [head[0], head[1], head[2] + OVER_HEAD], at: None, size: 0.0, depth: 0.0, in_mine: false, line: None });
                continue;
            };
            let k = cars.iter().position(|c| *c == Some(car)).unwrap_or_else(|| {
                cars.push(Some(car));
                let c = unsafe { coords(hook, car) };
                blocks.push(Block { d, of: Vec::new(), point: [c[0], c[1], c[2] + 1.2 + OVER_ROOF], at: None, size: 0.0, depth: 0.0, in_mine, line: None });
                blocks.len() - 1
            });
            let b = &mut blocks[k];
            b.d = b.d.min(d);
            b.of.push(i);
            b.point[2] = b.point[2].max((head[2] + OVER_ROOF).min(b.point[2] + 2.0));
            if tag.words.on_car && w.seat == -1 && !in_mine {
                // (`ranks_act::car_lines`' own point.)
                let c = unsafe { coords(hook, car) };
                b.line = Some([c[0], c[1], c[2] + 2.1 + d * 0.004]);
            }
        }
        // The driver on top, the others under them by their seats.
        for b in &mut blocks {
            b.of.sort_by_key(|i| std::cmp::Reverse(whos[*i].seat));
        }
        // The nearest first; one already moved off another keeps being the one moved.
        let key = |b: &Block, tags: &HashMap<String, Tag>| b.d + if tags[whos[b.of[0]].uid].push > 0.001 { 0.5 } else { 0.0 };
        blocks.sort_by(|a, b| key(a, &self.tags).total_cmp(&key(b, &self.tags)));

        let own = match mine {
            Some(car) => unsafe { Own::read(hook, &view, coords(hook, car), forward(hook, car), OWN_CAR) },
            None => unsafe { Own::read(hook, &view, at, view.ahead, OWN_BODY) },
        };
        let ignore = mine.filter(|_| distance(view.at, at) < OWN_EYES).unwrap_or(ped);
        let mut shown = 0;
        let mut taken: Vec<[f32; 4]> = Vec::with_capacity(TAGS_MOST + 4);
        taken.extend(super::places_act::plates());
        for b in &mut blocks {
            b.size = size_of(b.d);
            b.depth = view.depth(b.point);
            b.at = unsafe { view.screen(hook, b.point) };
            if let (Some(at), Some(line)) = (&mut b.at, b.line)
                && let Some((_, y)) = unsafe { view.screen(hook, line) }
            {
                at.1 = at.1.min(y - 0.003);
            }
        }
        // Whose turn it is to be looked at.
        let mut due: Vec<(Option<Instant>, usize)> = blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.at.is_some())
            .map(|(k, b)| (self.tags[whos[b.of[0]].uid].sight, k))
            .filter(|(t, _)| t.is_none_or(|t| now >= t))
            .collect();
        due.sort();
        due.truncate(SIGHTS_A_PASS);
        for (k, b) in blocks.iter_mut().enumerate() {
            let first = whos[b.of[0]].uid;
            if due.iter().any(|d| d.1 == k) {
                let t = Instant::now();
                let clear = unsafe { seen(hook, &view, b.point, ignore) };
                self.cost.rays += 1;
                self.cost.rays_took += t.elapsed();
                for i in &b.of {
                    let Some(tag) = self.tags.get_mut(whos[*i].uid) else { continue };
                    tag.sight = Some(now + SIGHT_EVERY);
                    tag.blocked = if clear { 0 } else { tag.blocked.saturating_add(1) };
                    // (One not yet seen stays hidden by the first ray that does not reach it.)
                    tag.clear = clear || (tag.clear && tag.blocked < 2);
                }
            }
            // Where it lies, and how far up it must go to be off the nearer ones.
            let mut push = 0.0;
            let mut fits = false;
            if let Some(at) = b.at
                && self.tags[first].clear
                && shown + b.of.len() <= TAGS_MOST
            {
                let all: Vec<&Words> = b.of.iter().map(|i| &self.tags[whos[*i].uid].words).collect();
                let lies = block_box(at, b.size, &all, b.line.is_some(), aspect);
                if b.in_mine || !own.is_some_and(|o| o.covers(lies, b.depth)) {
                    if let Some(up) = room(lies, &taken) {
                        push = up;
                        fits = true;
                        taken.push([lies[0], lies[1] - up, lies[2], lies[3]]);
                        shown += b.of.len();
                    }
                }
            }
            for i in &b.of {
                let Some(tag) = self.tags.get_mut(whos[*i].uid) else { continue };
                let target = if fits { look(b.d, me.rp, tag.words.mate) } else { 0.0 };
                if fits {
                    // (Coming up from nothing it starts where it belongs.)
                    tag.push = if tag.alpha <= 0.02 { push } else { tag.push + (push - tag.push) * step(dt) };
                    if (tag.push - push).abs() < 0.0005 {
                        tag.push = push;
                    }
                }
                tag.alpha = if b.at.is_none() { 0.0 } else { faded(tag.alpha, target, dt) };
            }
        }
        self.cost.drawn = self.cost.drawn.max(shown);
        self.cost.near = self.cost.near.max(blocks.len());

        // One picture a pass is loaded, till all that are needed are.
        let mut wanted: Vec<&'static str> = Vec::new();
        for t in self.tags.values().filter(|t| t.alpha > 0.02) {
            wanted.extend(t.words.badge());
            wanted.extend((t.words.stars > 0).then_some("tag_star"));
            wanted.extend(t.words.talks.then_some("tag_talk"));
        }
        self.art.load_one(hook, wanted.into_iter());
        // The far ones first: the near drawn over them.
        for b in blocks.iter().rev() {
            let Some((x, y)) = b.at else { continue };
            let mut foot = y;
            for i in &b.of {
                let tag = &self.tags[whos[*i].uid];
                let rank = tag.words.rank_shown(b.line.is_some());
                foot -= tag.words.height(b.size, b.line.is_some());
                if tag.alpha > 0.02 {
                    unsafe { self.write(hook, &tag.words, rank, x, foot - tag.push, b.size, tag.alpha, aspect, b.d) };
                }
            }
        }
    }

    /// One player's rows from `top` down, about `x`: the stars, the name with its badge and the
    /// passport's number, the rank.
    #[allow(clippy::too_many_arguments)]
    unsafe fn write(&self, hook: &Hook, w: &Words, rank: bool, x: f32, mut top: f32, size: f32, alpha: f32, aspect: f32, d: f32) {
        if w.stars > 0 {
            let s = size * STAR;
            let step = s * 1.05 / aspect;
            let left = x - step * f32::from(w.stars) * 0.5;
            for i in 0..w.stars {
                unsafe { self.picture(hook, "tag_star", GOLD, left + step * f32::from(i), top, s, aspect, alpha) };
            }
            top += s * 1.1;
        }
        let row = Row::of(w, size, aspect);
        let left = x - row.whole * 0.5;
        if let Some(name) = w.badge() {
            let colour = w.service.map_or(PAPER, |s| s.1);
            // (The text's row is higher than its letters: the badge is by their middle.)
            unsafe { self.picture(hook, name, colour, left, top + size * 0.12, size * 1.08, aspect, alpha) };
        }
        // The name ends where the number begins, whatever the overlay's letters really take.
        let split = left + row.badge + row.name;
        let ink = if w.down { ASH } else { 0xFFFF_FF00 };
        unsafe { bold(hook, &w.name, split, top, size, ink, alpha, aspect, d) };
        if !w.passport.is_empty() {
            let (s, y) = (size * SMALL, top + size * (1.0 - SMALL) * 1.05);
            unsafe { soft(hook, &w.passport, split + size * 0.30 / aspect, y, s, ASH, alpha * 0.95, aspect, 0) };
        }
        if w.talks {
            unsafe { self.picture(hook, "tag_talk", PAPER, left + row.whole + size * 0.25 / aspect, top + size * 0.12, size * 1.08, aspect, alpha) };
        }
        if rank {
            let ink = if w.down { ASH } else { w.law.or(w.service.map(|s| s.1)).unwrap_or(PAPER) };
            unsafe { soft(hook, &w.rank, x, top + size * ROW * 0.97, size * SMALL, ink, alpha, aspect, 1) };
        }
    }

    /// A round badge or a star `h` high; a square of its colour until (unless) its picture is there.
    #[allow(clippy::too_many_arguments)]
    unsafe fn picture(&self, hook: &Hook, name: &'static str, colour: u32, x: f32, y: f32, h: f32, aspect: f32, alpha: f32) {
        if self.art.has(name) {
            unsafe { self.art.icon(hook, name, x, y, h / aspect, h, alpha) };
        } else {
            unsafe { rect(hook, x + h * 0.25 / aspect, y + h * 0.25, h * 0.5 / aspect, h * 0.5, with(colour, alpha)) };
        }
    }

    fn count(&mut self, hook: &Hook, took: Duration, now: Instant) {
        let c = &mut self.cost;
        let since = *c.since.get_or_insert(now);
        c.passes += 1;
        c.sum += took;
        c.most = c.most.max(took);
        if now.duration_since(since) >= Duration::from_secs(60) {
            let mean = c.sum.as_secs_f64() * 1000.0 / f64::from(c.passes);
            let way = self.way.map_or("not found", |w| HEAD_WAYS[w]);
            log_line(
                hook,
                &format!(
                    "tags: a pass takes {mean:.3} ms, {:.2} ms at most ({} passes, up to {} names drawn of {} near); {:.1} rays a pass, {:.1} us each; the head by {way}",
                    c.most.as_secs_f64() * 1000.0,
                    c.passes,
                    c.drawn,
                    c.near,
                    f64::from(c.rays) / f64::from(c.passes),
                    c.rays_took.as_secs_f64() * 1e6 / f64::from(c.rays.max(1))
                ),
            );
            *c = Cost::default();
        }
    }
}

/// How high a ped's head is over its body's middle; nothing when the game does not say.
pub(super) unsafe fn head_height(hook: &Hook, ped: Entity) -> Option<f32> {
    let p = unsafe { coords(hook, ped) };
    let [a, b] = ped.cells();
    let ret = unsafe { call(hook, GET_PED_BONE_COORDS, &[a, b, u64::from(crate::model::joaat("skel_head")), 0, 0]) };
    if ret.is_null() || p == [0.0; 3] {
        return None;
    }
    let at = unsafe { unpack([*ret, *ret.add(1)]) };
    (at.iter().all(|v| v.is_finite()) && (0.05..2.5).contains(&distance(p, at))).then_some(at[2] - p[2])
}

/// The head of `ped` from its middle `p`: by the way known, else by each until one answers with a
/// point where a head can be (a bone not there gives the body's middle or nothing).
unsafe fn head(hook: &Hook, ped: Entity, p: [f32; 3], way: &mut Option<usize>, no_way: &mut Option<Instant>, misses: &mut u32, now: Instant) -> Option<[f32; 3]> {
    if way.is_none() && no_way.is_some_and(|t| now < t) {
        return None;
    }
    let [a, b] = ped.cells();
    let name = u64::from(crate::model::joaat("skel_head"));
    let vector = |native: u64, cells: &[u64]| {
        let ret = unsafe { call(hook, native, cells) };
        (!ret.is_null()).then(|| unsafe { unpack([*ret, *ret.add(1)]) })
    };
    let ask = |w: usize| {
        let at = match w {
            0 => vector(GET_PED_BONE_COORDS, &[a, b, name, 0, 0]),
            1 => vector(GET_PED_BONE_COORDS, &[a, b, 0x796E, 0, 0]),
            _ => {
                let i = unsafe { cell(hook, GET_ENTITY_BONE_INDEX_BY_NAME, &[a, b, name]) } as u32 as i32;
                (i > 0).then(|| vector(GET_WORLD_POSITION_OF_ENTITY_BONE, &[a, b, i as u32 as u64])).flatten()
            }
        }?;
        let off = [at[0] - p[0], at[1] - p[1], at[2] - p[2]];
        let far = distance([0.0; 3], off);
        (off.iter().all(|v| v.is_finite()) && (0.25..1.6).contains(&far)).then_some(off)
    };
    if let Some(w) = *way {
        return ask(w);
    }
    for w in 0..HEAD_WAYS.len() {
        if let Some(off) = ask(w) {
            *way = Some(w);
            log_line(hook, &format!("tags: the head is found by {} ({:.2} m over the body's middle)", HEAD_WAYS[w], off[2]));
            return Some(off);
        }
    }
    // (A double just made has no pose yet: a few passes are given before giving up for a while.)
    *misses += 1;
    if *misses % 60 == 0 {
        *no_way = Some(now + HEAD_AGAIN);
        log_line(hook, "tags: no way gives the head's place: the names go by the body's middle");
    }
    None
}

/// What is written over `uid`, as this player may see it.
fn words(uid: &str, peer: &crate::share::Peer, me: &Me) -> Words {
    let badge = if me.rp { crate::rpranks::badge_of(uid) } else { None };
    let w = words_of(crate::rp::tag_of(uid), badge, me.rp && crate::rp::is_peer_down(uid), peer, me);
    sentenced(w, if me.rp { crate::rp::prisoner_of(uid) } else { None })
}

/// A prisoner's second line in place of a rank's (who is to see it the server decides).
fn sentenced(w: Words, prisoner: Option<bool>) -> Words {
    let Some(escaped) = prisoner else { return w };
    let (rank, colour) = if escaped { ("В бегах", ESCAPED) } else { ("Заключённый", INSIDE) };
    Words { rank: rank.into(), law: Some(colour), service: None, on_car: false, mate: false, ..w }
}

fn words_of(tag: Option<String>, badge: Option<crate::rpranks::Badge>, down: bool, peer: &crate::share::Peer, me: &Me) -> Words {
    let (name, passport) = match tag {
        Some(t) => split_tag(&t),
        None => (cut_name(&peer.name), String::new()),
    };
    let rank = badge.as_ref().and_then(|b| b.line());
    let police = me.on_duty && me.faction == "police";
    Words {
        name,
        passport,
        service: badge.as_ref().filter(|_| rank.is_some()).map(|b| (badge_name(&b.faction), b.colour())),
        on_car: badge.as_ref().is_some_and(|b| b.car_line().is_some()),
        // (One in plain clothes is a mate of nobody's eyes: `line` says nothing of them.)
        mate: me.rp && me.on_duty && rank.is_some() && badge.as_ref().is_some_and(|b| b.faction == me.faction),
        rank: rank.unwrap_or_default(),
        down: down || !peer.alive,
        stars: if !me.rp || police { peer.gun.wl.min(5) } else { 0 },
        law: None,
        talks: false,
    }
}

fn badge_name(faction: &str) -> &'static str {
    match faction {
        "police" => "tag_police",
        "ems" => "tag_ems",
        "fire" => "tag_fire",
        "rangers" | "ranger" => "tag_rangers",
        _ => "tag_other",
    }
}

/// «Имя · №паспорт» (`rp::tag_of`) in two.
fn split_tag(tag: &str) -> (String, String) {
    match tag.rsplit_once(" · №") {
        Some((name, number)) => (cut_name(name), format!("№{number}")),
        None => (cut_name(tag), String::new()),
    }
}

/// A name in any letters, without what cannot be drawn, cut to what fits a line.
fn cut_name(name: &str) -> String {
    let clean: String = name.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.chars().count() <= NAME_MOST {
        return clean.to_string();
    }
    format!("{}…", clean.chars().take(NAME_MOST - 1).collect::<String>().trim_end())
}

/// The opacity `d` metres away.
fn look(d: f32, rp: bool, mate: bool) -> f32 {
    let (whole, gone) = if rp && !mate { NEAR } else { FAR };
    ((gone - d) / (gone - whole)).clamp(0.0, 1.0)
}

/// The name's size: smaller the farther.
fn size_of(d: f32) -> f32 {
    (0.0190 - d * 0.00012).clamp(0.0125, 0.0190)
}

fn step(dt: f32) -> f32 {
    1.0 - (-EASE * dt).exp()
}

/// `from` one step on toward `to`; at once when there was none, or it is too far to be the same pose.
fn ease3(from: Option<[f32; 3]>, to: [f32; 3], dt: f32) -> [f32; 3] {
    match from {
        Some(f) if distance(f, to) < 1.5 => [0, 1, 2].map(|i| f[i] + (to[i] - f[i]) * step(dt)),
        _ => to,
    }
}

impl Words {
    /// The badge at the left: help for one knocked out, else the service's on duty.
    fn badge(&self) -> Option<&'static str> {
        if self.down { Some("tag_help") } else { self.service.map(|s| s.0) }
    }

    /// Whether the rank is under the name: not where their car's own line says it.
    fn rank_shown(&self, car_line: bool) -> bool {
        !self.rank.is_empty() && !(car_line && self.on_car)
    }

    fn height(&self, size: f32, car_line: bool) -> f32 {
        let stars = if self.stars > 0 { size * STAR * 1.1 } else { 0.0 };
        stars + size * ROW + if self.rank_shown(car_line) { size * SMALL * ROW } else { 0.0 }
    }
}

/// The name's row: the badge with its gap, the name, all of it, in widths of the screen.
struct Row {
    badge: f32,
    name: f32,
    whole: f32,
}

impl Row {
    fn of(w: &Words, size: f32, aspect: f32) -> Row {
        let badge = if w.badge().is_some() { size * 1.35 / aspect } else { 0.0 };
        let name = ems(&w.name) * size * 1.03 / aspect;
        let number = if w.passport.is_empty() { 0.0 } else { (0.30 + ems(&w.passport) * SMALL) * size / aspect };
        Row { badge, name, whole: badge + name + number }
    }
}

/// Where a block lies: left, top, width, height.
fn block_box(at: (f32, f32), size: f32, all: &[&Words], car_line: bool, aspect: f32) -> [f32; 4] {
    let (mut w, mut h) = (0.0f32, 0.0);
    for one in all {
        w = w.max(Row::of(one, size, aspect).whole);
        if one.rank_shown(car_line) {
            w = w.max(ems(&one.rank) * size * SMALL / aspect);
        }
        h += one.height(size, car_line);
    }
    [at.0 - w * 0.5, at.1 - h, w, h]
}

/// How far up `b` must go to lie over none of `taken`; `None` when it would go too far.
fn room(b: [f32; 4], taken: &[[f32; 4]]) -> Option<f32> {
    let mut up = 0.0;
    for _ in 0..=PUSHES {
        let here = [b[0], b[1] - up, b[2], b[3]];
        let Some(other) = taken.iter().find(|t| overlap(here, **t)) else {
            return (here[1] > 0.0).then_some(up);
        };
        // (Its foot a hair over the other's top.)
        up = b[1] + b[3] - other[1] + 0.002;
    }
    None
}

/// A text's width in its sizes: Segoe UI's letters (the overlay's font), hundredths.
fn ems(text: &str) -> f32 {
    const ASCII: [u8; 95] = [
        27, 28, 39, 59, 54, 82, 80, 23, 30, 30, 42, 68, 22, 40, 22, 39, 54, 54, 54, 54, 54, 54, 54, 54, 54, 54, 22, 22, 68, 68, 68, 45, 96, 64, 57, 62, 70, 51, 49, 69, 71, 27, 36,
        58, 47, 90, 75, 75, 56, 75, 60, 53, 52, 69, 62, 93, 59, 55, 57, 30, 38, 30, 68, 42, 27, 51, 59, 46, 59, 52, 31, 59, 57, 24, 24, 50, 24, 86, 57, 59, 59, 59, 35, 42, 34, 57,
        48, 72, 46, 48, 45, 30, 24, 30, 68,
    ];
    /// А…Я, а…я.
    const CYRILLIC: [u8; 64] = [
        64, 57, 57, 47, 69, 51, 87, 54, 75, 75, 58, 67, 90, 71, 75, 71, 56, 62, 52, 57, 73, 59, 74, 66, 95, 98, 71, 78, 58, 62, 102, 59, 51, 58, 53, 38, 55, 52, 75, 45, 58, 58, 50,
        53, 70, 58, 59, 58, 59, 46, 41, 48, 69, 46, 60, 56, 80, 82, 59, 71, 50, 46, 81, 50,
    ];
    let sum: u32 = text
        .chars()
        .map(|c| {
            u32::from(match c {
                ' '..='~' => ASCII[c as usize - 32],
                'А'..='я' => CYRILLIC[c as usize - 0x410],
                'Ё' | 'ё' => 52,
                '·' => 22,
                '№' => 112,
                '…' => 73,
                _ => 60,
            })
        })
        .sum();
    sum as f32 / 100.0
}

/// A text with its soft shadow; `align` as the overlay's.
#[allow(clippy::too_many_arguments)]
unsafe fn soft(hook: &Hook, line: &str, x: f32, y: f32, size: f32, ink: u32, alpha: f32, aspect: f32, align: i32) {
    unsafe {
        text(hook, line, x + size * 0.05 / aspect, y + size * 0.08, size, with(0, alpha * 0.60), align);
        text(hook, line, x, y, size, with(ink, alpha), align);
    }
}

/// The name, ending at `x`: semi-bold (twice, a hair apart: the overlay has one weight), its shadow
/// soft (wider and fainter under a close dark one). Far off, small: one shadow, one weight.
#[allow(clippy::too_many_arguments)]
unsafe fn bold(hook: &Hook, line: &str, x: f32, y: f32, size: f32, ink: u32, alpha: f32, aspect: f32, d: f32) {
    let (px, py) = (size / aspect, size);
    if d > 30.0 {
        return unsafe { soft(hook, line, x, y, size, ink, alpha, aspect, 2) };
    }
    unsafe {
        text(hook, line, x - px * 0.05, y + py * 0.10, size, with(0, alpha * 0.28), 2);
        text(hook, line, x + px * 0.09, y + py * 0.10, size, with(0, alpha * 0.28), 2);
        text(hook, line, x + px * 0.03, y + py * 0.05, size, with(0, alpha * 0.60), 2);
        text(hook, line, x + px * 0.03, y, size, with(ink, alpha), 2);
        text(hook, line, x, y, size, with(ink, alpha), 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpranks::Badge;
    use crate::share::Peer;

    /// ViceHook in small: one buffer for every answer, as the real one; a camera at [`CAM`] looking
    /// north, bodies where `BODIES` says, their heads 0.7 m over them, and walls.
    mod fake {
        use super::*;
        use std::cell::{Cell, RefCell};
        pub const CAM: [f32; 3] = [0.0, -4.0, 11.5];
        pub struct Text {
            pub t: String,
            pub y: f32,
            pub size: f32,
            pub ink: u32,
        }
        thread_local! {
            static ID: Cell<u64> = const { Cell::new(0) };
            static ARGS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
            static BUFFER: RefCell<Box<[u64; 16]>> = RefCell::new(Box::new([0; 16]));
            static HIT: Cell<Option<[f32; 3]>> = const { Cell::new(None) };
            pub static BODIES: RefCell<HashMap<u64, [f32; 3]>> = RefCell::new(HashMap::new());
            /// The head from the body's middle; `None`: this game knows no bone.
            pub static HEAD: Cell<Option<[f32; 3]>> = const { Cell::new(Some([0.0, 0.0, 0.7])) };
            pub static WALLS: RefCell<Vec<[[f32; 3]; 2]>> = const { RefCell::new(Vec::new()) };
            pub static TEXTS: RefCell<Vec<Text>> = const { RefCell::new(Vec::new()) };
            pub static CALLS: Cell<usize> = const { Cell::new(0) };
            pub static RAYS: Cell<usize> = const { Cell::new(0) };
        }
        unsafe extern "system" fn init(id: u64) {
            ID.set(id);
            ARGS.with_borrow_mut(Vec::clear);
        }
        unsafe extern "system" fn push(cell: u64) {
            ARGS.with_borrow_mut(|a| a.push(cell));
        }
        unsafe extern "system" fn call_it() -> *mut u64 {
            CALLS.set(CALLS.get() + 1);
            let args = ARGS.with_borrow(Clone::clone);
            let body = |a: u64| BODIES.with_borrow(|b| b.get(&a).copied().unwrap_or_default());
            let answer = match ID.get() {
                id::GET_ENTITY_COORDS => pack(body(args[0])),
                id::GET_ENTITY_FORWARD_VECTOR => pack([0.0, 1.0, 0.0]),
                GET_PED_BONE_COORDS => {
                    let p = body(args[0]);
                    // (An unknown bone: the body's middle, as the old games answer.)
                    let h = HEAD.get().filter(|_| args[2] == u64::from(crate::model::joaat("skel_head"))).unwrap_or_default();
                    pack([p[0] + h[0], p[1] + h[1], p[2] + h[2]])
                }
                // The rendered camera's place; its rotation is all noughts: north.
                0x13D4_BE90_ACAD_1FDA => pack(CAM),
                id::GET_SCREEN_COORD_FROM_WORLD_COORD => {
                    let w = unpack([args[0], args[1]]);
                    let (dx, dy, dz) = (w[0] - CAM[0], w[1] - CAM[1], w[2] - CAM[2]);
                    let (x, y) = (0.5 + dx / dy.max(0.01) * 0.5, 0.5 - dz / dy.max(0.01) * 0.5 * 16.0 / 9.0);
                    unsafe {
                        *(args[2] as *mut f32) = x.clamp(0.0, 1.0);
                        *(args[3] as *mut f32) = y.clamp(0.0, 1.0);
                    }
                    [1, 0]
                }
                id::START_SHAPE_TEST_LOS => {
                    RAYS.set(RAYS.get() + 1);
                    let (from, to) = (unpack([args[0], args[1]]), unpack([args[2], args[3]]));
                    let point = |k: f32| [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * k);
                    HIT.set(WALLS.with_borrow(|l| {
                        if l.is_empty() {
                            return None;
                        }
                        (0..=1000).map(|k| point(k as f32 / 1000.0)).find(|p| l.iter().any(|[a, b]| (0..3).all(|i| (a[i]..=b[i]).contains(&p[i]))))
                    }));
                    [1, 0]
                }
                id::GET_SHAPE_TEST_RESULT => {
                    let hit = HIT.get();
                    unsafe {
                        *(args[1] as *mut u64) = u64::from(hit.is_some());
                        *(args[2] as *mut [u64; 2]) = pack(hit.unwrap_or_default());
                    }
                    [2, 0]
                }
                _ => [0, 0],
            };
            BUFFER.with_borrow_mut(|b| {
                b[..2].copy_from_slice(&answer);
                b.as_mut_ptr()
            })
        }
        unsafe extern "system" fn register(_: Module, _: ScriptMain) {}
        unsafe extern "system" fn wait(_: u32) {}
        unsafe extern "system" fn spawn(_: u64, _: Vec3, _: f32, _: *mut Entity) -> i32 {
            0
        }
        unsafe extern "system" fn text(t: *const u8, _: f32, y: f32, size: f32, ink: u32, _: i32) {
            let t = unsafe { std::ffi::CStr::from_ptr(t as *const _) }.to_string_lossy().into_owned();
            TEXTS.with_borrow_mut(|l| l.push(Text { t, y, size, ink }));
        }
        unsafe extern "system" fn drawn(_: f32, _: f32, _: f32, _: f32, _: u32) {}
        pub fn hook() -> Hook {
            Hook {
                script_register: register,
                script_unregister: None,
                script_wait: wait,
                native_init: init,
                native_push: push,
                native_call: call_it,
                spawn_ped: spawn,
                draw_text: text,
                draw_rect: Some(drawn),
                create_texture: None,
                draw_image: None,
                notify: None,
                log: None,
                keyboard_register: None,
            }
        }
    }

    const MINE: Entity = Entity { a: 1, b: 7 };
    const ME: [f32; 3] = [0.0, 0.0, 10.0];

    fn peer(name: &str) -> Peer {
        Peer { name: name.into(), p: ME, h: 0.0, hp: 100, alive: true, seen: Instant::now(), vehicle: None, gun: Default::default(), model: 0, seat: None }
    }

    fn badge(faction: &str) -> Badge {
        Badge { faction: faction.into(), rank: 3, rank_title: "Сержант".into(), on_duty: true, dept_short: "VCPD".into(), ..Default::default() }
    }

    #[test]
    fn a_prisoner_is_named_so_in_place_of_a_rank() {
        let p = peer("x");
        let w = || words_of(Some("Анна Ли · №12".into()), Some(badge("police")), false, &p, &citizen());
        assert_eq!(sentenced(w(), None), w());
        let inside = sentenced(w(), Some(false));
        assert_eq!((inside.rank.as_str(), inside.badge(), inside.law), ("Заключённый", None, Some(INSIDE)));
        assert!(inside.rank_shown(true), "over a car too");
        let out = sentenced(w(), Some(true));
        assert_eq!((out.name.as_str(), out.rank.as_str(), out.law), ("Анна Ли", "В бегах", Some(ESCAPED)));
    }

    fn off_rp() -> Me {
        Me::default()
    }
    fn citizen() -> Me {
        Me { rp: true, ..Me::default() }
    }

    /// `n` passes 50 ms apart over players standing at `at` (their car's entity number, if in one,
    /// and seat); what the last pass wrote in white or grey, each once, as (text, y).
    fn passes(act: &mut TagsAct, me: &Me, at: &[(&str, [f32; 3], Option<(u64, i32)>)], n: usize) -> Vec<(String, f32)> {
        let hook = fake::hook();
        let peers: Vec<Peer> = at.iter().map(|a| peer(a.0)).collect();
        fake::BODIES.with_borrow_mut(|b| {
            b.insert(1, ME);
            for (i, a) in at.iter().enumerate() {
                b.insert(10 + i as u64, a.1);
                if let Some((car, _)) = a.2 {
                    b.insert(car, [a.1[0], a.1[1], a.1[2] - 1.0]);
                }
            }
        });
        let whos: Vec<Who> = at
            .iter()
            .zip(&peers)
            .enumerate()
            .map(|(i, (a, peer))| Who {
                uid: a.0,
                peer,
                ped: Entity { a: 10 + i as u64, b: 7 },
                car: a.2.map(|(car, _)| (Entity { a: car, b: 7 }, false)),
                seat: a.2.map_or(-1, |c| c.1),
            })
            .collect();
        let from = act.last.unwrap_or_else(Instant::now);
        for i in 1..=n {
            fake::TEXTS.with_borrow_mut(Vec::clear);
            unsafe { act.pass(&hook, &whos, MINE, None, me, from + Duration::from_millis(50 * i as u64)) };
        }
        let mut out: Vec<(String, f32)> = Vec::new();
        fake::TEXTS.with_borrow(|l| {
            for t in l.iter().filter(|t| t.ink >> 8 != 0 && t.ink & 0xFF > 8) {
                assert!(t.size > 0.005);
                if !out.iter().any(|o| o.0 == t.t) {
                    out.push((t.t.clone(), t.y));
                }
            }
        });
        out
    }

    fn y_of(l: &[(String, f32)], name: &str) -> Option<f32> {
        l.iter().find(|o| o.0 == name).map(|o| o.1)
    }

    #[test]
    fn a_name_is_drawn_in_any_letters() {
        assert_eq!(cut_name("  Иван\u{0} Петров\n"), "Иван Петров");
        assert_eq!(cut_name("Linko_Arts-1"), "Linko_Arts-1");
        assert_eq!(cut_name(&"Ж".repeat(60)).chars().count(), NAME_MOST);
        assert_eq!(split_tag("Анна Ли · №503365"), ("Анна Ли".into(), "№503365".into()));
        assert_eq!(split_tag("Боб"), ("Боб".into(), String::new()));
        let l = passes(&mut TagsAct::default(), &off_rp(), &[("Иван Щукин", [0.0, 5.0, 10.0], None)], 10);
        assert!(y_of(&l, "Иван Щукин").is_some(), "{l:?}");
        // The letters' widths: «Иван» as the font has it, not a guess by the count.
        assert!((ems("Иван") - (0.75 + 0.48 + 0.51 + 0.58)).abs() < 0.11, "{}", ems("Иван"));
        assert!(ems("Щ") > ems("г") * 2.0);
    }

    #[test]
    fn how_far_a_name_is_seen() {
        for d in [0.0, 14.9, 15.0] {
            assert_eq!(look(d, true, false), 1.0);
        }
        assert!((look(20.0, true, false) - 0.5).abs() < 1e-4);
        assert_eq!(look(25.0, true, false), 0.0);
        // Off an RP server, and those of the own service on duty: to 60 m.
        assert_eq!((look(45.0, false, false), look(60.0, false, false)), (1.0, 0.0));
        assert_eq!((look(40.0, true, true), look(61.0, true, true)), (1.0, 0.0));
        assert!(size_of(3.0) > size_of(30.0) && size_of(60.0) >= 0.0118);
        let far = [("Дальний", [0.0, 30.0, 10.0], None)];
        assert!(passes(&mut TagsAct::default(), &citizen(), &far, 10).is_empty());
        assert_eq!(passes(&mut TagsAct::default(), &off_rp(), &far, 10).len(), 1);
    }

    #[test]
    fn a_wall_and_the_own_body_hide_a_name_and_a_passer_by_does_not() {
        let one = [("Сосед", [1.5, 8.0, 10.0], None)];
        let mut act = TagsAct::default();
        assert_eq!(passes(&mut act, &off_rp(), &one, 10).len(), 1);
        // One ray that does not reach it (somebody walked by): it stays.
        fake::WALLS.with_borrow_mut(|w| w.push([[-9.0, 4.0, 0.0], [9.0, 4.5, 30.0]]));
        assert_eq!(passes(&mut act, &off_rp(), &one, 5).len(), 1);
        fake::WALLS.with_borrow_mut(Vec::clear);
        assert_eq!(passes(&mut act, &off_rp(), &one, 10).len(), 1);
        // A wall: it goes, and comes back when the wall is gone.
        fake::WALLS.with_borrow_mut(|w| w.push([[-9.0, 4.0, 0.0], [9.0, 4.5, 30.0]]));
        assert!(passes(&mut act, &off_rp(), &one, 20).is_empty());
        // And never flashes for one first met behind it.
        let mut other = TagsAct::default();
        for _ in 0..8 {
            assert!(passes(&mut other, &off_rp(), &one, 1).is_empty());
        }
        fake::WALLS.with_borrow_mut(Vec::clear);
        assert_eq!(passes(&mut act, &off_rp(), &one, 20).len(), 1);
        // Right behind this player's own body, from the camera: not drawn over their back.
        let behind = [("Сзади", [0.0, 3.0, 8.9], None)];
        assert!(passes(&mut TagsAct::default(), &off_rp(), &behind, 10).is_empty());
    }

    #[test]
    fn names_that_would_lie_on_each_other_are_moved_apart() {
        let two = [("Первый Игрок", [1.0, 8.0, 10.0], None), ("Второй Игрок", [1.05, 8.6, 10.0], None)];
        let l = passes(&mut TagsAct::default(), &off_rp(), &two, 30);
        let (a, b) = (y_of(&l, "Первый Игрок").unwrap(), y_of(&l, "Второй Игрок").unwrap());
        assert!(a - b >= size_of(8.0) * ROW * 0.98, "the farther one is over the nearer: {a} {b}");
        // Apart they are left where they are.
        let apart = [("Первый Игрок", [-4.0, 8.0, 10.0], None), ("Второй Игрок", [4.0, 8.0, 10.0], None)];
        let l = passes(&mut TagsAct::default(), &off_rp(), &apart, 30);
        assert!((l[0].1 - l[1].1).abs() < 1e-4);
        let b = [0.4, 0.4, 0.1, 0.02];
        assert_eq!(room(b, &[]), Some(0.0));
        assert!(room(b, &[[0.4, 0.41, 0.1, 0.02]]).is_some_and(|up| (up - 0.012).abs() < 1e-5));
        let tower: Vec<[f32; 4]> = (0..9).map(|i| [0.4, 0.41 - 0.021 * i as f32, 0.1, 0.02]).collect();
        assert_eq!(room(b, &tower), None);
    }

    #[test]
    fn those_in_one_car_are_a_column_with_the_driver_on_top() {
        let car = |s| Some((90, s));
        let all = [("Пассажир", [1.0, 8.0, 10.0], car(0)), ("Водитель", [1.6, 8.0, 10.0], car(-1)), ("Сзади", [1.3, 9.0, 10.0], car(1))];
        let l = passes(&mut TagsAct::default(), &off_rp(), &all, 30);
        let y = |n| y_of(&l, n).unwrap();
        let row = size_of(8.0) * ROW;
        assert!((y("Пассажир") - y("Водитель") - row).abs() < 1e-4 && (y("Сзади") - y("Пассажир") - row).abs() < 1e-4, "{l:?}");
    }

    #[test]
    fn the_name_follows_the_head_smoothly() {
        let one = [("Лежит", [1.0, 8.0, 10.0], None)];
        let mut act = TagsAct::default();
        let up = passes(&mut act, &off_rp(), &one, 10)[0].1;
        fake::HEAD.set(Some([0.6, 0.0, -0.6]));
        let next = passes(&mut act, &off_rp(), &one, 1)[0].1;
        let down = passes(&mut act, &off_rp(), &one, 40)[0].1;
        assert!(up < next && next < down && next - up < (down - up) * 0.5, "{up} {next} {down}");
        // No bone in this game: by the body's middle, and it is not asked for every pass.
        fake::HEAD.set(None);
        let mut act = TagsAct::default();
        assert!((passes(&mut act, &off_rp(), &one, 70)[0].1 - up).abs() < 0.01);
        assert!(act.way.is_none() && act.no_way.is_some());
    }

    #[test]
    fn the_stars_on_an_rp_server_are_for_the_police_on_duty() {
        let mut p = peer("x");
        p.gun.wl = 3;
        let stars = |me: &Me| words_of(None, None, false, &p, me).stars;
        assert_eq!(stars(&citizen()), 0);
        let cop = Me { rp: true, faction: "police".into(), on_duty: true };
        assert_eq!(stars(&cop), 3);
        assert_eq!(stars(&Me { on_duty: false, ..cop.clone() }), 0);
        assert_eq!(stars(&Me { faction: "ems".into(), ..cop }), 0);
        assert_eq!(stars(&off_rp()), 3);
    }

    #[test]
    fn a_member_on_duty_has_the_badge_and_the_rank_and_one_knocked_out_the_help() {
        let p = peer("x");
        let cop = Me { rp: true, faction: "police".into(), on_duty: true };
        let w = |b: Badge, down: bool, me: &Me| words_of(Some("Анна Ли · №12".into()), Some(b), down, &p, me);
        let on = w(badge("police"), false, &cop);
        assert_eq!((on.badge(), on.rank.as_str(), on.mate), (Some("tag_police"), "Сержант · VCPD", true));
        assert!(!w(badge("ems"), false, &cop).mate && !w(badge("police"), false, &citizen()).mate);
        // Off duty and in plain clothes: a name as anybody's.
        for b in [Badge { on_duty: false, ..badge("police") }, Badge { ghost: true, ..badge("police") }] {
            let one = w(b, false, &cop);
            assert_eq!((one.badge(), one.rank.as_str(), one.mate), (None, "", false));
        }
        assert_eq!(w(badge("police"), true, &cop).badge(), Some("tag_help"));
        for f in ["police", "ems", "fire", "rangers", "lawyer"] {
            assert!(badge_act::there(badge_name(f)), "{f}");
        }
        assert!(badge_act::there("tag_help") && badge_act::there("tag_star") && badge_act::there("tag_talk"));
    }

    #[test]
    fn a_pass_among_thirty_players_is_bounded() {
        let names: Vec<String> = (0..30).map(|i| format!("Игрок Номер {i}")).collect();
        let at: Vec<(&str, [f32; 3], Option<(u64, i32)>)> =
            names.iter().enumerate().map(|(i, n)| (n.as_str(), [(i % 6) as f32 * 2.0 - 5.0, 5.0 + (i / 6) as f32 * 3.0, 10.0], None)).collect();
        let mut act = TagsAct::default();
        let l = passes(&mut act, &off_rp(), &at, 40);
        assert!(l.len() <= TAGS_MOST && l.len() >= 8, "{} drawn", l.len());
        assert!(y_of(&l, "Игрок Номер 2").is_some(), "the nearest are among them: {l:?}");
        fake::CALLS.set(0);
        fake::RAYS.set(0);
        let t = Instant::now();
        passes(&mut act, &off_rp(), &at, 100);
        let (each, calls, rays) = (t.elapsed().as_secs_f64() * 10.0, fake::CALLS.get() / 100, fake::RAYS.get() / 100);
        println!("30 players: {each:.3} ms a pass (this build, the fake's own time in it), {calls} natives, {rays} rays, {} texts", fake::TEXTS.with_borrow(Vec::len));
        assert!(calls <= 30 * 3 + 2 * SIGHTS_A_PASS + 12 && rays <= SIGHTS_A_PASS, "{calls} natives, {rays} rays");
    }
}
