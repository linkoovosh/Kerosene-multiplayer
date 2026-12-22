//! LinkoArts: one street for everyone (the owner, 22.12: «весь трафик должен быть синхронизирован
//! между игроками, то есть всё одинаково происходить»).
//!
//! It was the lobby host's street, sent to all, 24 cars within 80 m of the host: whoever was
//! farther away saw a street of their own, and a car had no number, so a copy was matched to a
//! packet by its model and the nearest spot.
//!
//! LinkoArts' server now says who leads what (its `src/street.rs`): every game makes the street
//! round its player and says what the cars and pedestrians nearest to that player do (`t` = "e2");
//! the others' are drawn from their packets. Each has a number for life, and the server hands it to
//! another player's game when that one is nearer: the copy there comes alive, the one here becomes a
//! copy, and nothing is made anew. So that a place has one street's worth of cars, not one a player,
//! the server says which part of the place is this game's ([`World::place`]), and takes back what
//! was made on another's side.
//!
//! This file is what does not touch the game: the wire, the numbers, who has what
//! ([`World`]). `game/street_act.rs` does it in the game. A server that never says `street`
//! leaves everything as it was ([`Role::Off`]).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::entities::{PED, Seen, VEHICLE};
use crate::proto::u64hex;

/// The version of this said in `hello`.
pub const VERSION: u64 = 1;
/// The most one owner keeps (the server takes no more).
pub const MOST: usize = 64;
/// All of them are said this often, ms, those that stand too.
const WHOLE_EVERY: u64 = 1000;
/// One that stands is said this many packets more, then only with all of them.
const STANDS: u8 = 3;
/// A number that went is remembered this long, ms, against a late packet that still has it.
const REMEMBER: u64 = 30_000;

/// What this game does about its street.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The server has none of this: the lobby host's street, as before.
    Off,
    /// This game leads the street nearest to its player, and says it to everybody.
    Owner,
    /// This game makes none (its player is indoors, or an old mod is the host): others' are drawn.
    Guest,
}

static ROLE: AtomicU8 = AtomicU8::new(0);

/// This game's part now (for `traffic`, which holds the share of the game's cars).
pub fn role() -> Role {
    match ROLE.load(Ordering::Relaxed) {
        1 => Role::Owner,
        2 => Role::Guest,
        _ => Role::Off,
    }
}

// ---- The wire --------------------------------------------------------------

/// Where one is now: metres and radians here, whole centimetres and milliradians on the wire.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Row {
    pub id: u32,
    pub p: [f32; 3],
    pub h: f32,
    pub v: [f32; 3],
    pub f: u32,
    pub hp: i32,
}

impl Row {
    fn wire(&self) -> Value {
        let c = |x: f32| (x * 100.0).round() as i64;
        let h = (crate::glide::shortest_angle(self.h) * 1000.0).round() as i64;
        json!([self.id, c(self.p[0]), c(self.p[1]), c(self.p[2]), h, c(self.v[0]), c(self.v[1]), c(self.v[2]), self.f, self.hp])
    }

    fn read(v: &Value) -> Option<Row> {
        let a = v.as_array().filter(|a| a.len() >= 8)?;
        let n = |i: usize| a.get(i).and_then(Value::as_i64);
        let c = |i: usize| n(i).map(|x| x as f32 / 100.0);
        Some(Row {
            id: u32::try_from(n(0)?).ok().filter(|id| *id != 0)?,
            p: [c(1)?, c(2)?, c(3)?],
            h: n(4)? as f32 / 1000.0,
            v: [c(5)?, c(6)?, c(7)?],
            f: n(8).and_then(|f| u32::try_from(f).ok()).unwrap_or(0),
            hp: n(9).unwrap_or(0) as i32,
        })
    }

    /// Whether the two would read as standing still.
    fn stands(&self, was: &Row) -> bool {
        let d = |i: usize| (self.p[i] - was.p[i]).abs();
        d(0) < 0.03
            && d(1) < 0.03
            && d(2) < 0.05
            && crate::glide::shortest_angle(self.h - was.h).abs() < 0.01
            && self.f == was.f
            && self.hp == was.hp
    }
}

fn zero8(v: &u8) -> bool {
    *v == 0
}

fn zero32(v: &u32) -> bool {
    *v == 0
}

fn zero64(v: &u64) -> bool {
    *v == 0
}

/// What one is, for as long as it is that. The names are the old packet's ([`Seen`]): the server
/// makes the old packet of them for the mods before this one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Still {
    #[serde(default)]
    pub k: u8,
    #[serde(with = "u64hex")]
    pub m: u64,
    /// A car's version ([`Seen::pr`]).
    #[serde(default, skip_serializing_if = "zero32")]
    pub pr: u32,
    /// The model of who is at the wheel; none: it is parked.
    #[serde(default, skip_serializing_if = "zero64", with = "u64hex")]
    pub d: u64,
    /// What a pedestrian has in hand.
    #[serde(default, skip_serializing_if = "zero32")]
    pub w: u32,
    /// A car's doors open and torn off, its windows broken, its body's and engine's health, a
    /// wreck: as a player's car says them ([`crate::proto::Ride`]).
    #[serde(default, skip_serializing_if = "zero8")]
    pub dr: u8,
    #[serde(default, skip_serializing_if = "zero8")]
    pub db: u8,
    #[serde(default, skip_serializing_if = "zero8")]
    pub wb: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bh: Option<i16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eh: Option<i16>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dd: bool,
    /// The paint in a car's four paint slots: the game's items (0: none, or not known).
    #[serde(default, skip_serializing_if = "zero32")]
    pub c1: u32,
    #[serde(default, skip_serializing_if = "zero32")]
    pub c2: u32,
    #[serde(default, skip_serializing_if = "zero32")]
    pub c3: u32,
    #[serde(default, skip_serializing_if = "zero32")]
    pub c4: u32,
}

/// The time on this PC, ms: beside each place in the logs, so that a game's and a bot's are
/// compared at the same moment (tests only).
pub fn wall_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// [`Row::f`]: a pedestrian who lies (knocked down, thrown, dead).
pub const LYING: u32 = 8;

impl Still {
    /// As the copies' code has it.
    pub fn seen(&self, row: &Row) -> Seen {
        Seen { m: self.m, p: row.p, h: row.h, k: self.k, w: self.w, hp: row.hp, f: (row.f & 0xFF) as u8, d: self.d, pr: self.pr }
    }

    /// The car's state as a player's car's. Health not said is a whole car's: against it a hit on
    /// the copy is seen.
    pub fn ride(&self, row: &Row) -> crate::proto::Ride {
        let sr = row.f & u32::from(crate::entities::SIREN) != 0;
        crate::proto::Ride {
            dr: self.dr,
            db: self.db,
            wb: self.wb,
            bh: self.bh.or(Some(1000)),
            eh: self.eh.or(Some(1000)),
            dd: self.dd,
            sr,
            pr: self.pr,
            ..crate::proto::Ride::at(self.m, row.p, row.h)
        }
    }

    pub fn paint(&self) -> [u32; 4] {
        [self.c1, self.c2, self.c3, self.c4]
    }

    pub fn painted(self, [c1, c2, c3, c4]: [u32; 4]) -> Still {
        Still { c1, c2, c3, c4, ..self }
    }

    fn known(&self) -> bool {
        self.m != 0 && (self.k == PED || self.k == VEHICLE)
    }
}

/// What came from the server, for the game's thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// `street`: this game's part, and what is handed to and from it.
    Part {
        n: u64,
        own: Option<bool>,
        tag: Option<u16>,
        old: bool,
        /// Which part of the place round the player is this game's, hundredths.
        place: Option<u8>,
        take: Vec<(Row, Still)>,
        give: Vec<(u32, String)>,
        gone: Vec<u32>,
        /// Another player drove these off: their cars now. Or this game made them on another's side.
        taken: Vec<u32>,
        /// What another player's shots or wheels left of these: health, an engine's.
        hurt: Vec<(u32, i32, i32)>,
    },
    /// An owner's packet, landed at `at`.
    Street { n: u64, from: String, ts: u32, at: Instant, rows: Vec<Row>, still: Vec<(u32, Still)>, gone: Vec<u32> },
}

fn number_of(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|x| u32::try_from(x).ok())
}

fn ids(v: Option<&Value>) -> Vec<u32> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(number_of).collect()
}

fn still(v: Option<&Value>) -> Option<Still> {
    serde_json::from_value::<Still>(v?.clone()).ok().filter(Still::known)
}

/// The server's `street`.
pub fn read_part(p: &Value) -> Heard {
    let list = |k: &str| p.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    Heard::Part {
        n: p.get("n").and_then(Value::as_u64).unwrap_or(0),
        own: p.get("own").and_then(Value::as_bool),
        tag: p.get("tag").and_then(Value::as_u64).and_then(|t| u16::try_from(t).ok()),
        old: p.get("old").and_then(Value::as_bool).unwrap_or(false),
        place: p.get("place").and_then(Value::as_u64).map(|x| x.min(100) as u8),
        take: list("take").iter().filter_map(|t| Some((Row::read(t.get(1)?)?, still(t.get(2))?))).collect(),
        give: list("give").iter().filter_map(|g| Some((number_of(g.get(0)?)?, g.get(1)?.as_str()?.to_string()))).collect(),
        gone: ids(p.get("gone")),
        taken: ids(p.get("taken")),
        hurt: list("hurt")
            .iter()
            .filter_map(|h| Some((number_of(h.get(0)?)?, h.get(1)?.as_i64()? as i32, h.get(2)?.as_i64()? as i32)))
            .collect(),
    }
}

/// An owner's packet.
pub fn read_street(from: &str, data: &Value, at: Instant) -> Heard {
    let list = |k: &str| data.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    Heard::Street {
        n: data.get("n").and_then(Value::as_u64).unwrap_or(0),
        from: from.to_string(),
        ts: data.get("ts").and_then(Value::as_u64).unwrap_or(0) as u32,
        at,
        rows: list("m").iter().filter_map(Row::read).collect(),
        still: list("s").iter().filter_map(|s| Some((number_of(s.get(0)?)?, still(s.get(1))?))).collect(),
        gone: ids(data.get("x")),
    }
}

// ---- Between the network's thread and the game's ----------------------------

struct Post {
    /// A new session began: what was is over.
    reset: bool,
    heard: Vec<Heard>,
    out: Vec<Value>,
    /// Packets were thrown away unsent: the next one says everything.
    lost: bool,
}

static POST: Mutex<Post> = Mutex::new(Post { reset: false, heard: Vec::new(), out: Vec::new(), lost: false });

fn post<T>(f: impl FnOnce(&mut Post) -> T) -> T {
    f(&mut POST.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The session ended, or a new one begins.
pub fn reset() {
    ROLE.store(0, Ordering::Relaxed);
    post(|p| {
        p.reset = true;
        p.heard.clear();
        p.out.clear();
        p.lost = false;
    });
}

pub fn hear(h: Heard) {
    // At once: the next frame's density is asked for by it.
    if let Heard::Part { own: Some(own), .. } = &h {
        ROLE.store(if *own { 1 } else { 2 }, Ordering::Relaxed);
    }
    post(|p| p.heard.push(h));
}

/// What came since the last call, and whether a new session began before it.
pub fn take_heard() -> (bool, Vec<Heard>) {
    post(|p| (std::mem::take(&mut p.reset), std::mem::take(&mut p.heard)))
}

pub fn say(packet: Value) {
    post(|p| {
        // The link stands still: a queue of old streets is no use.
        if p.out.len() >= 8 {
            p.out.clear();
            p.lost = true;
        }
        p.out.push(packet);
    });
}

/// What the network's thread is to send.
pub fn take_out() -> Vec<Value> {
    post(|p| std::mem::take(&mut p.out))
}

pub fn take_lost() -> bool {
    post(|p| std::mem::take(&mut p.lost))
}

// ---- Who has what -----------------------------------------------------------

/// What is to be done in the game.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A copy to draw.
    Copy(u32),
    /// It was there at the sender's `ts` (0: not said); `anew`: by another sender's clock than before.
    Moved { id: u32, row: Row, ts: u32, at: Instant, anew: bool },
    /// What it is changed.
    Dressed(u32),
    /// This game's own from now on: the copy comes alive, or it is made.
    Took(u32),
    /// Another's from now on: the car here becomes its copy.
    Gave(u32),
    /// Gone from the world.
    Gone(u32),
    /// Another player hurt this game's own: no more than this health is left (a car's, its engine's).
    Hurt { id: u32, hp: i32, eh: i32 },
    /// The server does not have it: the car here has no number any more.
    Unnumbered(u32),
}

/// A copy of another owner's.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    pub from: String,
    pub row: Row,
    pub still: Still,
}

/// One of this game's own.
#[derive(Debug, Clone, PartialEq)]
struct Mine {
    row: Row,
    still: Still,
    /// The server has what it is.
    told: bool,
    /// How many packets it stood still.
    stood: u8,
}

/// The street as this game knows it.
#[derive(Debug, Default)]
pub struct World {
    pub on: bool,
    pub own: bool,
    /// Near an old mod that is the lobby's host: its street is drawn as before.
    pub old: bool,
    /// Which part of the place round the player is this game's, hundredths.
    place: u8,
    /// Whether the player is in a building, as the server was told (`None`: nothing yet).
    indoors: Option<bool>,
    tag: u16,
    count: u16,
    copies: HashMap<u32, Copy>,
    mine: HashMap<u32, Mine>,
    /// The newest frame each number was in, and when that was, ms.
    newest: HashMap<u32, (u64, u64)>,
    gone: Vec<u32>,
    whole_at: Option<u64>,
}

impl World {
    pub fn copy(&self, id: u32) -> Option<&Copy> {
        self.copies.get(&id)
    }

    pub fn copies(&self) -> impl Iterator<Item = (&u32, &Copy)> {
        self.copies.iter()
    }

    pub fn is_mine(&self, id: u32) -> bool {
        self.mine.contains_key(&id)
    }

    pub fn mine_len(&self) -> usize {
        self.mine.len()
    }

    /// Which part of the street round the player this game is to make: of its cars and pedestrians.
    pub fn place(&self) -> f32 {
        match (self.on, self.own) {
            (false, _) => 1.0,
            (true, false) => 0.0,
            (true, true) => f32::from(self.place) / 100.0,
        }
    }

    /// The player went into a building or came out: what the server is to be told, once.
    pub fn indoors(&mut self, inside: bool) -> Option<Value> {
        if !self.on || self.indoors == Some(inside) || (self.indoors.is_none() && !inside) {
            return None;
        }
        self.indoors = Some(inside);
        Some(json!({ "t": "e2", "in": u8::from(inside) }))
    }

    /// The player gets into a copy: it is asked for, to be this game's from now on.
    pub fn want(id: u32) -> Value {
        json!({ "t": "e2", "w": [id] })
    }

    /// The last said of one of this game's own.
    pub fn mine_row(&self, id: u32) -> Option<(Row, Still)> {
        self.mine.get(&id).map(|m| (m.row, m.still))
    }

    /// A new session: every copy goes, this game's own lose their numbers.
    pub fn reset(&mut self) -> Vec<Change> {
        let was = std::mem::take(self);
        let mut out: Vec<Change> = was.copies.into_keys().map(Change::Gone).collect();
        out.extend(was.mine.into_keys().map(Change::Unnumbered));
        out
    }

    /// Whether frame `n` is not older than what is known of `id`; if so it is the newest now.
    fn newer(&mut self, id: u32, n: u64, now: u64) -> bool {
        let last = self.newest.entry(id).or_insert((0, now));
        if n < last.0 {
            return false;
        }
        *last = (n, now);
        true
    }

    /// Takes in what the server sent; `now`: this game's clock, ms.
    pub fn hear(&mut self, heard: Heard, now: u64) -> Vec<Change> {
        let mut out = Vec::new();
        match heard {
            Heard::Part { n, own, tag, old, place, take, give, gone, taken, hurt } => {
                self.on = true;
                if let Some(own) = own {
                    self.own = own;
                    self.old = old;
                    // A server that does not say it has one owner to a place: all of it.
                    self.place = place.unwrap_or(if own { 100 } else { 0 });
                }
                if let Some(tag) = tag.filter(|t| *t != self.tag) {
                    self.tag = tag;
                    self.count = 0;
                }
                for (id, to) in give {
                    if !self.newer(id, n, now) {
                        continue;
                    }
                    if let Some(m) = self.mine.remove(&id) {
                        self.copies.insert(id, Copy { from: to, row: m.row, still: m.still });
                        out.push(Change::Gave(id));
                    }
                }
                for (row, still) in take {
                    if !self.newer(row.id, n, now) || self.mine.contains_key(&row.id) {
                        continue;
                    }
                    self.copies.remove(&row.id);
                    self.mine.insert(row.id, Mine { row, still, told: true, stood: 0 });
                    out.push(Change::Took(row.id));
                }
                for id in taken {
                    self.newer(id, n, now);
                    if self.mine.remove(&id).is_some() || self.copies.remove(&id).is_some() {
                        out.push(Change::Gone(id));
                    }
                }
                for id in gone {
                    self.gone.retain(|g| *g != id);
                    if self.mine.remove(&id).is_some() {
                        out.push(Change::Unnumbered(id));
                    } else if self.copies.remove(&id).is_some() {
                        out.push(Change::Gone(id));
                    }
                }
                out.extend(hurt.into_iter().filter(|h| self.mine.contains_key(&h.0)).map(|(id, hp, eh)| Change::Hurt { id, hp, eh }));
                // Numbered since the server had another own the street: it took none of them, so
                // it handed none on, and nobody else sees them.
                if own == Some(false) {
                    self.gone.clear();
                    out.extend(self.mine.drain().map(|(id, _)| Change::Gone(id)));
                }
            }
            Heard::Street { n, from, ts, at, rows, still, gone } => {
                let still: HashMap<u32, Still> = still.into_iter().collect();
                let mut moved: HashSet<u32> = HashSet::with_capacity(rows.len());
                for row in rows {
                    let id = row.id;
                    // One of this game's own is not another's to move.
                    if self.mine.contains_key(&id) || !self.newer(id, n, now) {
                        continue;
                    }
                    moved.insert(id);
                    let what = still.get(&id).copied();
                    let mut anew = false;
                    match self.copies.get_mut(&id) {
                        Some(c) => {
                            if c.from != from {
                                c.from = from.clone();
                                anew = true;
                            }
                            c.row = row;
                            if let Some(s) = what.filter(|s| *s != c.still) {
                                c.still = s;
                                out.push(Change::Dressed(id));
                            }
                        }
                        None => {
                            let Some(still) = what else { continue };
                            self.copies.insert(id, Copy { from: from.clone(), row, still });
                            out.push(Change::Copy(id));
                        }
                    }
                    // With no time said (a handover) it is only that the clock is another's now.
                    if ts != 0 || anew {
                        out.push(Change::Moved { id, row, ts, at, anew });
                    }
                }
                for (id, s) in still {
                    if !moved.contains(&id)
                        && let Some(c) = self.copies.get_mut(&id).filter(|c| c.from == from && c.still != s)
                    {
                        c.still = s;
                        out.push(Change::Dressed(id));
                    }
                }
                // Those not named stand where they stood: their clocks go on with the rest.
                if ts != 0 {
                    for (id, c) in self.copies.iter().filter(|(id, c)| c.from == from && !moved.contains(id)) {
                        out.push(Change::Moved { id: *id, row: c.row, ts, at, anew: false });
                    }
                }
                for id in gone {
                    if !self.mine.contains_key(&id) && self.newer(id, n, now) && self.copies.remove(&id).is_some() {
                        out.push(Change::Gone(id));
                    }
                }
            }
        }
        if self.newest.len() > 1024 {
            let (copies, mine) = (&self.copies, &self.mine);
            self.newest.retain(|id, (_, at)| copies.contains_key(id) || mine.contains_key(id) || now.saturating_sub(*at) < REMEMBER);
        }
        out
    }

    /// A number for one of this game's own; `None` when this game owns nothing or has enough.
    pub fn number(&mut self, row: Row, still: Still) -> Option<u32> {
        if !self.on || !self.own || self.tag == 0 || self.mine.len() >= MOST || !still.known() {
            return None;
        }
        for _ in 0..=u16::MAX {
            self.count = self.count.wrapping_add(1);
            let id = u32::from(self.tag) << 16 | u32::from(self.count);
            if self.count != 0
                && !self.mine.contains_key(&id)
                && !self.copies.contains_key(&id)
                && !self.newest.contains_key(&id)
                && !self.gone.contains(&id)
            {
                self.mine.insert(id, Mine { row: Row { id, ..row }, still, told: false, stood: 0 });
                return Some(id);
            }
        }
        None
    }

    /// Where one of this game's own is now.
    pub fn at(&mut self, row: Row) {
        if let Some(m) = self.mine.get_mut(&row.id) {
            m.stood = if row.stands(&m.row) { m.stood.saturating_add(1) } else { 0 };
            // One that creeps is said to have moved once it has.
            if m.stood == 0 {
                m.row = row;
            }
        }
    }

    pub fn dress(&mut self, id: u32, still: Still) {
        if let Some(m) = self.mine.get_mut(&id).filter(|m| m.still != still && still.known()) {
            m.still = still;
            m.told = false;
        }
    }

    /// One of this game's own is no more.
    pub fn lost(&mut self, id: u32) {
        if self.mine.remove(&id).is_some() {
            self.gone.push(id);
        }
    }

    /// This player drives a copy off: it is no copy any more, and the server is asked to have it
    /// taken from everybody (`c` on a packet of its own; an owner's or a guest's).
    pub fn claim(&mut self, id: u32, now: u64) -> Option<Value> {
        self.copies.remove(&id)?;
        // Whatever of it is on its way is not to bring it back.
        self.newest.insert(id, (u64::MAX, now));
        Some(json!({ "t": "e2", "c": [id] }))
    }

    /// What this player did to others' (`d` on a packet of its own): the health left of each.
    pub fn hits(list: &[(u32, i32, i32)]) -> Value {
        json!({ "t": "e2", "d": list })
    }

    /// Everything is to be said again: a packet was not sent.
    pub fn say_all(&mut self) {
        self.whole_at = None;
        self.indoors = self.indoors.map(|inside| !inside);
        self.mine.values_mut().for_each(|m| m.told = false);
    }

    /// This game's packet; `ts`: when it was read out of the game (`glide::stamp`).
    pub fn packet(&mut self, ts: u32, now: u64) -> Option<Value> {
        if !self.on || !self.own {
            self.gone.clear();
            return None;
        }
        let whole = self.whole_at.is_none_or(|at| now.saturating_sub(at) >= WHOLE_EVERY);
        if whole {
            self.whole_at = Some(now);
        }
        let mut ids: Vec<u32> = self.mine.keys().copied().collect();
        ids.sort_unstable();
        let (mut rows, mut still) = (Vec::new(), Vec::new());
        for id in ids {
            let m = self.mine.get_mut(&id)?;
            if whole || !m.told || m.stood <= STANDS {
                rows.push(m.row.wire());
            }
            if !m.told {
                m.told = true;
                still.push(json!([id, m.still]));
            }
        }
        let gone = std::mem::take(&mut self.gone);
        if rows.is_empty() && gone.is_empty() && !whole {
            return None;
        }
        let mut data = json!({ "t": "e2", "ts": ts, "m": rows });
        if whole {
            data["all"] = json!(1);
        }
        if !still.is_empty() {
            data["s"] = Value::Array(still);
        }
        if !gone.is_empty() {
            data["x"] = json!(gone);
        }
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u32, x: f32) -> Row {
        Row { id, p: [x, 0.0, 5.0], hp: 0, ..Row::default() }
    }

    fn car() -> Still {
        Still { k: VEHICLE, m: 0xAB, pr: 7, d: 0xCD, ..Still::default() }
    }

    fn owner(tag: u16) -> World {
        let mut w = World::default();
        assert!(w.hear(read_part(&json!({ "v": 1, "n": 1, "own": true, "tag": tag })), 0).is_empty());
        w
    }

    /// The owner's packet as the server passes it on.
    fn passed(n: u64, from: &str, data: &Value) -> Heard {
        let mut d = data.clone();
        d["n"] = json!(n);
        read_street(from, &d, Instant::now())
    }

    #[test]
    fn a_car_goes_over_the_wire_with_its_number_and_what_it_is_is_said_once() {
        let (mut a, mut b) = (owner(3), World::default());
        let id = a.number(row(0, 10.0), car()).unwrap();
        assert_eq!(id, 3 << 16 | 1);
        let p = a.packet(100, 0).unwrap();
        assert_eq!(p["all"], json!(1));
        let changes = b.hear(passed(1, "a", &p), 0);
        assert!(matches!(changes[..], [Change::Copy(x), Change::Moved { ts: 100, anew: false, .. }] if x == id), "{changes:?}");
        assert_eq!((b.copy(id).unwrap().still, b.copy(id).unwrap().row.p), (car(), [10.0, 0.0, 5.0]));
        a.at(row(id, 12.0));
        let p = a.packet(200, 200).unwrap();
        assert!(p.get("s").is_none() && p.get("all").is_none());
        let changes = b.hear(passed(2, "a", &p), 200);
        assert!(matches!(changes[..], [Change::Moved { row: Row { p: [x, _, _], .. }, .. }] if x == 12.0), "{changes:?}");
        // The old packet's names, for the mods before this.
        let s = b.copy(id).unwrap().still.seen(&b.copy(id).unwrap().row);
        assert_eq!((s.k, s.m, s.pr, s.d), (VEHICLE, 0xAB, 7, 0xCD));
    }

    #[test]
    fn one_that_stands_is_left_out_and_its_clock_goes_on() {
        let (mut a, mut b) = (owner(1), World::default());
        let stands = a.number(row(0, 1.0), car()).unwrap();
        let goes = a.number(row(0, 50.0), car()).unwrap();
        let mut left_out = 0;
        for i in 0..8u64 {
            a.at(row(stands, 1.0));
            a.at(row(goes, 50.0 + i as f32));
            let p = a.packet(100 + i as u32 * 100, i * 100).unwrap();
            left_out += usize::from(p["m"].as_array().unwrap().len() == 1);
            let changes = b.hear(passed(i, "a", &p), i * 100);
            let moved = changes.iter().filter(|c| matches!(c, Change::Moved { .. })).count();
            assert_eq!(moved, 2, "both have the packet's time at {i}");
        }
        assert!(left_out >= 3, "{left_out}");
        // And all of them once a second.
        assert_eq!(a.packet(2000, 1100).unwrap()["m"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_car_handed_over_is_the_same_on_all_three() {
        let (mut a, mut b, mut c) = (owner(1), World::default(), World::default());
        let id = a.number(row(0, 10.0), car()).unwrap();
        let p = a.packet(100, 0).unwrap();
        b.hear(passed(1, "a", &p), 0);
        c.hear(passed(1, "a", &p), 0);
        // The server: from a to b.
        let r = row(id, 10.0).wire();
        assert_eq!(a.hear(read_part(&json!({ "n": 2, "own": false, "tag": 1, "give": [[id, "b"]] })), 10), [Change::Gave(id)]);
        assert_eq!(b.hear(read_part(&json!({ "n": 2, "own": true, "tag": 2, "take": [[id, r, car()]] })), 10), [Change::Took(id)]);
        assert!(!a.is_mine(id) && a.copy(id).unwrap().from == "b" && b.is_mine(id) && b.copy(id).is_none());
        b.at(row(id, 11.0));
        let p = b.packet(9000, 20).unwrap();
        // The one who only watches is told that the clock is another's now.
        assert!(matches!(c.hear(passed(3, "b", &p), 20)[..], [Change::Moved { anew: true, .. }]));
        assert!(matches!(a.hear(passed(3, "b", &p), 20)[..], [Change::Moved { .. }]));
        // A handover the server tells of with no time: the clock is another's, and nothing moves by it.
        let quiet = json!({ "t": "e2", "ts": 0, "m": [row(id, 11.0).wire()] });
        assert!(matches!(c.hear(passed(3, "a", &quiet), 25)[..], [Change::Moved { ts: 0, anew: true, .. }]));
        assert!(matches!(c.hear(passed(3, "b", &quiet), 25)[..], [Change::Moved { ts: 0, anew: true, .. }]));
        // A packet of the old owner's on its way still, in the other order: nothing moves back.
        let late = json!({ "t": "e2", "ts": 150, "m": [row(id, 3.0).wire()] });
        assert!(c.hear(passed(1, "a", &late), 30).is_empty());
        assert_eq!((c.copy(id).unwrap().row.p[0], c.copy(id).unwrap().from.as_str()), (11.0, "b"));
        // Nor does it move what is this game's own.
        assert!(b.hear(passed(9, "a", &late), 30).is_empty());
    }

    #[test]
    fn gone_is_gone_and_a_late_packet_does_not_bring_it_back() {
        let (mut a, mut b) = (owner(1), World::default());
        let id = a.number(row(0, 10.0), car()).unwrap();
        let first = a.packet(100, 0).unwrap();
        b.hear(passed(1, "a", &first), 0);
        a.lost(id);
        // Its number is not given again.
        assert_ne!(a.number(row(0, 1.0), car()), Some(id));
        let p = a.packet(200, 100).unwrap();
        assert_eq!(p["x"], json!([id]));
        assert!(b.hear(passed(5, "a", &p), 100).contains(&Change::Gone(id)));
        assert!(b.hear(passed(4, "a", &first), 110).iter().all(|c| !matches!(c, Change::Copy(_))));
        assert!(b.copy(id).is_none());
    }

    #[test]
    fn a_guest_has_no_numbers_to_give_and_an_owner_no_more_than_the_most() {
        let mut w = World::default();
        assert_eq!(w.number(row(0, 1.0), car()), None);
        w.hear(read_part(&json!({ "own": false, "tag": 4 })), 0);
        assert_eq!((w.number(row(0, 1.0), car()), w.packet(1, 0)), (None, None));
        w.hear(read_part(&json!({ "own": true, "tag": 4 })), 0);
        assert_eq!((0..100).filter_map(|i| w.number(row(0, i as f32), car())).count(), MOST);
        // Refused by the server: it loses its number here.
        let id = 4 << 16 | 1;
        assert_eq!(w.hear(read_part(&json!({ "gone": [id] })), 0), [Change::Unnumbered(id)]);
        assert!(w.own, "the part is as it was");
    }

    #[test]
    fn a_car_driven_off_is_the_thiefs_and_nobodys_copy() {
        let (mut a, mut b) = (owner(1), World::default());
        let id = a.number(row(0, 10.0), car()).unwrap();
        let p = a.packet(100, 0).unwrap();
        b.hear(passed(1, "a", &p), 0);
        assert_eq!(b.claim(id, 10), Some(json!({ "t": "e2", "c": [id] })));
        assert_eq!(b.claim(id, 10), None);
        // The owner's packets before it is told do not bring it back.
        assert!(b.hear(passed(2, "a", &p), 20).is_empty());
        assert_eq!(a.hear(read_part(&json!({ "n": 3, "taken": [id] })), 30), [Change::Gone(id)]);
        assert!(!a.is_mine(id));
    }

    #[test]
    fn a_car_numbered_too_late_does_not_stay_with_one_who_owns_nothing() {
        let mut a = owner(1);
        let known = a.number(row(0, 1.0), car()).unwrap();
        a.packet(1, 0);
        // The server has it no owner by now, and has not heard of this one.
        let late = a.number(row(0, 9.0), car()).unwrap();
        let changes = a.hear(read_part(&json!({ "n": 2, "own": false, "tag": 1, "give": [[known, "b"]] })), 10);
        assert_eq!(changes, [Change::Gave(known), Change::Gone(late)]);
        assert_eq!(a.mine_len(), 0);
    }

    #[test]
    fn a_hit_on_a_copy_is_made_good_on_the_real_one() {
        let mut a = owner(1);
        let id = a.number(row(0, 1.0), car()).unwrap();
        assert_eq!(World::hits(&[(id, 40, -4000)]), json!({ "t": "e2", "d": [[id, 40, -4000]] }));
        let changes = a.hear(read_part(&json!({ "n": 1, "hurt": [[id, 40, -4000], [999, 1, 1]] })), 0);
        assert_eq!(changes, [Change::Hurt { id, hp: 40, eh: -4000 }]);
        // What is left of a car goes with it, and little of it when it is whole.
        assert_eq!(json!(car()).as_object().unwrap().len(), 4);
        let bad = Still { bh: Some(300), dd: true, wb: 3, ..car() };
        assert_eq!(serde_json::from_value::<Still>(json!(bad)).unwrap(), bad);
        let r = bad.ride(&Row { f: 2, ..row(id, 1.0) });
        assert_eq!((r.bh, r.dd, r.wb, r.sr, r.pr), (Some(300), true, 3, true, 7));
        assert_eq!(car().ride(&row(id, 1.0)).bh, Some(1000), "a whole car's copy has what to be less than");
    }

    #[test]
    fn a_game_makes_its_part_of_the_street_and_none_indoors() {
        let mut w = World::default();
        assert_eq!((w.place(), w.indoors(true)), (1.0, None), "no such server: the game's own street");
        w.hear(read_part(&json!({ "n": 1, "own": true, "tag": 1, "place": 63 })), 0);
        assert_eq!((w.place(), w.indoors(false)), (0.63, None));
        // Word of a hit or a handover alone changes nothing of it.
        w.hear(read_part(&json!({ "n": 2, "gone": [5] })), 0);
        assert_eq!(w.place(), 0.63);
        assert_eq!((w.indoors(true), w.indoors(true)), (Some(json!({ "t": "e2", "in": 1 })), None));
        w.hear(read_part(&json!({ "n": 3, "own": false, "tag": 1, "place": 0 })), 0);
        assert_eq!(w.place(), 0.0);
        // Nobody knows whether it was sent: once more.
        w.say_all();
        assert_eq!(w.indoors(true), Some(json!({ "t": "e2", "in": 1 })));
        assert_eq!((w.indoors(false), w.indoors(false)), (Some(json!({ "t": "e2", "in": 0 })), None));
    }

    #[test]
    fn a_car_made_on_anothers_side_goes_and_is_not_said_again() {
        let mut a = owner(1);
        let id = a.number(row(0, 90.0), car()).unwrap();
        a.packet(1, 0);
        assert_eq!(a.hear(read_part(&json!({ "n": 2, "taken": [id] })), 10), [Change::Gone(id)]);
        let next = a.packet(2, 2000).unwrap();
        assert_eq!((next["m"].clone(), next.get("x")), (json!([]), None));
        assert_ne!(a.number(row(0, 1.0), car()), Some(id));
    }

    #[test]
    fn a_cars_paint_goes_with_what_it_is() {
        let red = car().painted([0xFFFF_FFFF, 0, 7, 0]);
        assert_eq!(json!(red)["c1"], json!(0xFFFF_FFFFu32));
        assert_eq!((json!(red).get("c2"), json!(car()).get("c1")), (None, None));
        assert_eq!(serde_json::from_value::<Still>(json!(red)).unwrap().paint(), [0xFFFF_FFFF, 0, 7, 0]);
    }

    #[test]
    fn a_new_session_starts_with_nothing() {
        let mut a = owner(1);
        let id = a.number(row(0, 1.0), car()).unwrap();
        a.hear(passed(1, "b", &json!({ "ts": 1, "m": [row(77, 1.0).wire()], "s": [[77, car()]] })), 0);
        let mut changes = a.reset();
        changes.sort_by_key(|c| matches!(c, Change::Gone(_)));
        assert_eq!(changes, [Change::Unnumbered(id), Change::Gone(77)]);
        assert!(!a.on && a.packet(1, 0).is_none());
    }

    #[test]
    fn a_packet_not_sent_is_made_good_by_the_next() {
        let mut a = owner(1);
        let id = a.number(row(0, 1.0), car()).unwrap();
        a.packet(1, 0);
        a.say_all();
        let p = a.packet(2, 100).unwrap();
        assert_eq!((p["all"].clone(), p["s"][0][0].clone()), (json!(1), json!(id)));
    }

    #[test]
    fn nothing_odd_on_the_wire_is_taken() {
        let v = json!({ "m": [[0, 1, 1, 1, 1, 1, 1, 1], [5, 1], "x"], "s": [[5, { "k": 9, "m": "AB" }], [6, {}]], "x": [1, "y"] });
        let h = read_street("a", &v, Instant::now());
        assert!(matches!(h, Heard::Street { rows, still, gone, .. } if rows.is_empty() && still.is_empty() && gone == [1]));
    }
}
