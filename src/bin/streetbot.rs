//! `streetbot`: players without a game who keep and draw everybody's street (`crate::street`) over
//! real sockets, to see that it is one street: every car a bot draws is compared, by its number,
//! with where its owner's bot has it at that moment.
//!
//! The numbers, the packets, the handovers and the playback are the mod's own code; only the
//! "game" is made up: an owner's cars drive about and stand now and then, and one handed over
//! drives on from where it was drawn. For a local test server only.
//!
//! `streetbot --server 127.0.0.7:7801 --code LINKO [--bots 20] [--secs 60] [--area 1500]
//! [--at x,y,z] [--speed 15] [--cars 12] [--link delay ms,jitter ms,stalls a second] [--leave 0.2]
//! [--still] [--group 2,60] [--login] [--say file]`
//!
//! `--group N,M`: the players stand N to a place, M metres between two, the places far apart:
//! what is round each is counted (cars within 100 m, cars on the far side, how many come up before
//! their eyes), to set beside `--group 1,0`.
//!
//! `--warm S`: that many seconds go by before anything is measured. `--leave S`: that share of the bots drops off and comes again every so often. `--still`: the
//! players stand. `--login`: they sign in with the local MurCHAT stand-in's passes. `--say file`:
//! what the first bot draws and owns, ten times a second (`<ms> copy|own <number> x y z`), to set
//! beside the `street-check` lines of a game in the same lobby.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kerosene_multi::glide::{CarAt, Move, Playback, stamp};
use kerosene_multi::model;
use kerosene_multi::netio::Url;
use kerosene_multi::proto::{self, Message, State};
use kerosene_multi::street::{self, Change, Row, Still, World};
use kerosene_multi::ws::{Event, Ws};
use serde_json::{Value, json};

const TRAFFIC: [&str; 8] = ["sugoi", "sultan", "lowline", "bison3800", "zion2", "hellion", "toros", "akane"];
const DRIVER: &str = "a_m_y_skater_01";
/// The mod's own rate.
const STREET_EVERY: Duration = Duration::from_millis(166);
const STATE_EVERY: Duration = Duration::from_millis(50);
/// A car this near a player is one that player would look at.
const LOOKED_AT: f32 = 60.0;

#[derive(Clone)]
struct Opts {
    server: String,
    code: String,
    bots: usize,
    secs: u64,
    warm: u64,
    area: f32,
    at: [f32; 3],
    speed: f32,
    cars: usize,
    link: [f32; 3],
    leave: f32,
    still: bool,
    group: Option<(usize, f32)>,
    login: bool,
    say: String,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// From -1 to 1.
    fn both(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

/// A car of the made-up game.
struct Car {
    p: [f32; 3],
    h: f32,
    v: f32,
    /// Till when it goes on as it does.
    till: Instant,
    turn: f32,
}

impl Car {
    fn new(p: [f32; 3], h: f32, now: Instant) -> Car {
        Car { p, h, v: 9.0, till: now, turn: 0.0 }
    }

    fn drive(&mut self, dt: f32, now: Instant, rng: &mut Rng) {
        if now >= self.till {
            self.till = now + Duration::from_secs_f32(2.0 + rng.unit() * 4.0);
            self.v = if rng.unit() < 0.25 { 0.0 } else { 6.0 + rng.unit() * 9.0 };
            self.turn = if self.v > 0.0 && rng.unit() < 0.4 { rng.both() * 0.4 } else { 0.0 };
        }
        self.h += self.turn * dt;
        self.p[0] -= self.h.sin() * self.v * dt;
        self.p[1] += self.h.cos() * self.v * dt;
    }
}

/// Where each car really is: its owner's bot, the place, when; and when it was made.
type Truth = Arc<Mutex<HashMap<u32, (usize, [f32; 3], Instant, Instant)>>>;

#[derive(Default)]
struct Sums {
    /// Metres between a drawn car and its owner's, those looked at.
    off: Vec<f32>,
    missing: u64,
    looked: u64,
    /// Two bots had one car as their own.
    twice: u64,
    /// The furthest a drawn car went in a frame beyond its speed, and how often over 2 m.
    leaps: u64,
    frames: u64,
    frames_drawn: u64,
    handed: u64,
    owners: Vec<usize>,
    /// Looks at what is round a player, the cars within 100 m of them, those 60 to 150 m off on the
    /// side away from the first of the group, and cars first seen nearer than 80 m.
    round: u64,
    near: u64,
    beyond: u64,
    popped: u64,
}

struct Shared {
    opts: Opts,
    stop: AtomicBool,
    measuring: AtomicBool,
    truth: Truth,
    sums: Mutex<Sums>,
    bytes_in: Vec<AtomicU64>,
    bytes_out: Vec<AtomicU64>,
    street_in: Vec<AtomicU64>,
    street_out: Vec<AtomicU64>,
    dropped: AtomicU64,
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// A way that keeps its order and holds everything behind a lost piece.
struct Way<T> {
    link: [f32; 3],
    line: VecDeque<(Instant, T)>,
    stalled: Instant,
}

impl<T> Way<T> {
    fn new(link: [f32; 3]) -> Way<T> {
        Way { link, line: VecDeque::new(), stalled: Instant::now() }
    }

    fn put(&mut self, now: Instant, dt: f32, rng: &mut Rng, what: T) {
        if rng.unit() < self.link[2] * dt {
            self.stalled = now + Duration::from_secs_f32(0.2 + rng.unit() * 0.3);
        }
        let at = (now + Duration::from_secs_f32((self.link[0] + rng.unit() * self.link[1]) / 1000.0)).max(self.stalled);
        let at = self.line.back().map_or(at, |(last, _)| at.max(*last));
        self.line.push_back((at, what));
    }

    fn take(&mut self, now: Instant) -> Option<T> {
        if self.line.front().is_some_and(|(at, _)| *at <= now) { self.line.pop_front().map(|x| x.1) } else { None }
    }
}

fn wait_for(ws: &mut Ws, op: &str) -> Result<Message, String> {
    let till = Instant::now() + Duration::from_secs(15);
    while Instant::now() < till {
        if let Some(Event::Text(text)) = ws.next(Duration::from_millis(50))? {
            let m = Message::parse(&text)?;
            if m.op == op {
                return Ok(m);
            }
            if let Some((code, why)) = m.error() {
                return Err(format!("{code}: {why}"));
            }
        }
    }
    Err(format!("no {op}"))
}

fn run(i: usize, sh: &Shared) -> Result<(), String> {
    let o = &sh.opts;
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ ((i as u64 + 1) * 0x0123_4567_89AB));
    (0..8).for_each(|_| { rng.next(); });
    let mut me = [o.at[0] + rng.both() * o.area / 2.0, o.at[1] + rng.both() * o.area / 2.0, o.at[2]];
    if let Some((n, gap)) = o.group {
        let place = i / n;
        me = [o.at[0] + (place % 10) as f32 * 1200.0 + (i % n) as f32 * gap, o.at[1] + (place / 10) as f32 * 1200.0, o.at[2]];
    }
    let mut goal = me;
    // The numbers this player has seen, and where from: one new and near came up before their eyes.
    let mut knew: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let mut say = (i == 0 && !o.say.is_empty()).then(|| std::fs::File::create(&o.say)).transpose().map_err(|e| e.to_string())?;
    let models: Vec<u64> = TRAFFIC.iter().filter_map(|m| model::key_of(m).ok()).collect();
    let driver = model::key_of(DRIVER).unwrap_or(1);
    while !sh.stop.load(Ordering::Relaxed) {
        let mut ws = Ws::connect(&Url::parse(&format!("ws://{}/ws", o.server))?)?;
        ws.send_text(&proto::envelope(
            "hello",
            json!({ "version": proto::PROTOCOL, "game_id": "america", "client_kind": "modded", "linkoarts": 999, "street": street::VERSION }),
        ))?;
        wait_for(&mut ws, "hello_ack")?;
        if o.login {
            wait_for(&mut ws, "welcome")?;
            ws.send_text(&proto::envelope("login", json!({ "mur_token": format!("kit:s{i}:Street {i}") })))?;
            let account = wait_for(&mut ws, "auth_ok")?;
            // An RP server lets in a character only.
            if account.payload.get("new").and_then(Value::as_bool) == Some(true) {
                let last: String = i.to_string().bytes().map(|d| (d - b'0' + b'a') as char).collect();
                let make = json!({ "rid": "c", "first_name": "Street", "last_name": format!("Bot{last}"), "born": "1995-05-17", "sex": "m" });
                ws.send_text(&proto::envelope("character_create", make))?;
                wait_for(&mut ws, "ok")?;
            } else {
                // The one it has is taken by the server, a moment later.
                std::thread::sleep(Duration::from_millis(1500));
            }
        }
        ws.send_text(&proto::envelope("join", json!({ "code": o.code, "username": format!("bot{i}"), "game_id": "america" })))?;
        let lobby = wait_for(&mut ws, "lobby_info")?.text("lobby_id");
        let mut town = World::default();
        let mut cars: HashMap<u32, Car> = HashMap::new();
        let mut drawn: HashMap<u32, (Playback, [f32; 3])> = HashMap::new();
        let (mut up, mut down) = (Way::new(o.link), Way::new(o.link));
        let (mut last, mut next_state, mut next_street, mut next_say) = (Instant::now(), Instant::now(), Instant::now(), Instant::now());
        let mut next_line = Instant::now();
        let (mut next_car, mut made) = (Instant::now(), 0usize);
        // Drops off after a while, as a player whose game closed: no word of it.
        let till = (rng.unit() < o.leave).then(|| Instant::now() + Duration::from_secs_f32(15.0 + rng.unit() * 20.0));
        while !sh.stop.load(Ordering::Relaxed) {
            if let Some(event) = ws.next(Duration::from_millis(8))? {
                let now = Instant::now();
                match event {
                    Event::Closed => return Err("closed".into()),
                    Event::Text(text) => {
                        if sh.measuring.load(Ordering::Relaxed) {
                            sh.bytes_in[i].fetch_add(text.len() as u64, Ordering::Relaxed);
                            if text.contains(r#""t":"e2""#) || text.contains(r#""op":"street""#) {
                                sh.street_in[i].fetch_add(text.len() as u64, Ordering::Relaxed);
                            }
                        }
                        down.put(now, 0.002, &mut rng, text);
                    }
                }
            }
            let now = Instant::now();
            let ms = u64::from(stamp(now));
            while let Some(text) = down.take(now) {
                let m = Message::parse(&text)?;
                let heard = match m.op.as_str() {
                    "street" => street::read_part(&m.payload),
                    "data_relay" => {
                        let data = m.payload.get("data").cloned().unwrap_or(Value::Null);
                        if data.get("t").and_then(Value::as_str) != Some("e2") {
                            continue;
                        }
                        street::read_street(&m.text("from"), &data, now)
                    }
                    _ => continue,
                };
                for change in town.hear(heard, ms) {
                    match change {
                        Change::Copy(id) => {
                            let p = town.copy(id).map_or(me, |c| c.row.p);
                            drawn.insert(id, (Playback::new(now), p));
                        }
                        Change::Moved { id, row, ts, at, anew } => {
                            let e = drawn.entry(id).or_insert_with(|| (Playback::new(now), row.p));
                            if anew {
                                e.0 = Playback::new(now);
                            }
                            let car = Some(CarAt { m: 1, p: row.p, h: row.h, tilt: None });
                            if ts != 0 {
                                e.0.heard(&Move { ts: Some(ts), at, p: row.p, h: row.h, car });
                            }
                        }
                        Change::Took(id) => {
                            let Some((row, _)) = town.mine_row(id) else { continue };
                            let p = drawn.remove(&id).map_or(row.p, |d| d.1);
                            cars.insert(id, Car::new(p, row.h, now));
                            sh.sums.lock().unwrap().handed += 1;
                        }
                        Change::Gave(id) => {
                            if let Some(c) = cars.remove(&id) {
                                drawn.insert(id, (Playback::new(now), c.p));
                            }
                        }
                        Change::Gone(id) | Change::Unnumbered(id) => {
                            cars.remove(&id);
                            drawn.remove(&id);
                        }
                        Change::Dressed(_) | Change::Hurt { .. } => {}
                    }
                }
            }
            let dt = (now - last).as_secs_f32();
            if dt < 0.012 {
                continue;
            }
            last = now;
            if !o.still {
                let way = flat(me, goal);
                if way < 3.0 {
                    goal = [o.at[0] + rng.both() * o.area / 2.0, o.at[1] + rng.both() * o.area / 2.0, o.at[2]];
                } else {
                    let step = (o.speed * dt).min(way);
                    me[0] += (goal[0] - me[0]) / way * step;
                    me[1] += (goal[1] - me[1]) / way * step;
                }
            }
            for c in cars.values_mut() {
                c.drive(dt, now, &mut rng);
            }
            if town.own {
                // As the game: its part of the traffic, made where its player does not see it come,
                // and taken away far off.
                let far: Vec<u32> = cars.iter().filter(|(_, c)| flat(c.p, me) > 190.0).map(|(id, _)| *id).collect();
                for id in far {
                    cars.remove(&id);
                    town.lost(id);
                }
                while (cars.len() as f32) < o.cars as f32 * town.place() && now >= next_car {
                    made += 1;
                    let first = made <= o.cars;
                    next_car = now + Duration::from_millis(if first { 0 } else { 150 });
                    let away = if first { 170.0 * rng.unit().sqrt() } else { 120.0 + 50.0 * rng.unit() };
                    let way = rng.both() * std::f32::consts::PI;
                    let p = [me[0] + way.cos() * away, me[1] + way.sin() * away, me[2]];
                    let row = Row { p, h: rng.both() * 3.0, ..Row::default() };
                    let still = Still { k: 1, m: models[rng.next() as usize % models.len().max(1)], d: driver, ..Still::default() };
                    let Some(id) = town.number(row, still) else { break };
                    cars.insert(id, Car::new(p, row.h, now));
                }
            }
            {
                let mut truth = sh.truth.lock().unwrap();
                let mut twice = 0;
                for (id, c) in &cars {
                    let born = truth.get(id).map_or(now, |t| t.3);
                    if let Some((who, _, when, _)) = truth.insert(*id, (i, c.p, now, born))
                        && who != i
                        && now.saturating_duration_since(when) < Duration::from_millis(40)
                    {
                        twice += 1;
                    }
                }
                let mut leaps = 0;
                for (play, p) in drawn.values_mut() {
                    play.frame(now);
                    if let Some(d) = play.car() {
                        // As the mod: led onto its line by its speed when it is near, else put there.
                        let off = flat(*p, d.p);
                        let next = if off > 8.0 {
                            leaps += 1;
                            d.p
                        } else {
                            let pull = (off * 5.0).min(15.0) * dt / off.max(0.001);
                            let k = |n: usize| p[n] + d.v[n] * dt + (d.p[n] - p[n]) * pull.min(1.0);
                            [k(0), k(1), k(2)]
                        };
                        *p = next;
                    }
                }
                if sh.measuring.load(Ordering::Relaxed) {
                    let mut s = sh.sums.lock().unwrap();
                    s.twice += twice;
                    s.leaps += leaps;
                    s.frames += 1;
                    s.frames_drawn += drawn.len() as u64;
                    for (id, (_, p, when, born)) in truth.iter().filter(|(_, (_, p, ..))| flat(*p, me) < LOOKED_AT) {
                        // Nor one just made: the server may take it from its maker before anybody hears of it.
                        let young = now.saturating_duration_since(*born) < Duration::from_millis(1000);
                        if young || cars.contains_key(id) || now.saturating_duration_since(*when) > Duration::from_millis(100) {
                            continue;
                        }
                        s.looked += 1;
                        match drawn.get(id) {
                            Some((_, mine)) => {
                                if rng.next().is_multiple_of(8) {
                                    s.off.push(flat(*mine, *p));
                                }
                            }
                            None => s.missing += 1,
                        }
                    }
                }
            }
            if now >= next_state {
                next_state = now + STATE_EVERY;
                let mut state = State::alive(&format!("bot{i}"), me, 0.0, 200, true).owned_by("client");
                state.ts = stamp(now);
                up.put(now, 0.02, &mut rng, json!({ "lobby_id": lobby, "data": state.value() }));
            }
            if town.own && now >= next_street {
                next_street = now + STREET_EVERY;
                for (id, c) in &cars {
                    town.at(Row { id: *id, p: c.p, h: c.h, ..Row::default() });
                }
                if let Some(data) = town.packet(stamp(now), ms) {
                    up.put(now, 0.02, &mut rng, json!({ "lobby_id": lobby, "data": data }));
                }
            }
            while let Some(v) = up.take(now) {
                let text = proto::envelope("relay", v);
                if sh.measuring.load(Ordering::Relaxed) {
                    sh.bytes_out[i].fetch_add(text.len() as u64, Ordering::Relaxed);
                    if text.contains(r#""t":"e2""#) {
                        sh.street_out[i].fetch_add(text.len() as u64, Ordering::Relaxed);
                    }
                }
                ws.send_text(&text)?;
            }
            {
                let on = sh.measuring.load(Ordering::Relaxed);
                let all = drawn.iter().map(|(id, d)| (*id, d.1)).chain(cars.iter().map(|(id, c)| (*id, c.p)));
                let mut popped = 0;
                for (id, p) in all {
                    popped += u64::from(knew.insert(id) && flat(p, me) < 80.0);
                }
                if on && popped > 0 {
                    sh.sums.lock().unwrap().popped += popped;
                }
            }
            if now >= next_say {
                next_say = now + Duration::from_secs(1);
                if sh.measuring.load(Ordering::Relaxed) {
                    let mut s = sh.sums.lock().unwrap();
                    s.round += 1;
                    for p in drawn.values().map(|d| d.1).chain(cars.values().map(|c| c.p)) {
                        let d = flat(p, me);
                        s.near += u64::from(d < 100.0);
                        s.beyond += u64::from((60.0..150.0).contains(&d) && p[0] - me[0] > d * 0.7);
                    }
                }
                if town.own && sh.measuring.load(Ordering::Relaxed) {
                    sh.sums.lock().unwrap().owners.push(i);
                }
            }
            if now >= next_line {
                next_line = now + Duration::from_millis(100);
                if let Some(file) = &mut say {
                    let ms = street::wall_ms();
                    let all = drawn.iter().map(|(id, d)| (id, d.1, "copy")).chain(cars.iter().map(|(id, c)| (id, c.p, "own")));
                    for (id, p, what) in all {
                        let _ = writeln!(file, "{ms} {what} {id} {:.2} {:.2} {:.2}", p[0], p[1], p[2]);
                    }
                }
            }
            if till.is_some_and(|t| now >= t) {
                break;
            }
        }
        drop(ws);
        if till.is_some() && !sh.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(3));
        }
    }
    Ok(())
}

fn parse() -> Result<Opts, String> {
    let mut o = Opts {
        server: String::new(),
        code: "LINKO".into(),
        bots: 20,
        secs: 60,
        warm: 5,
        area: 1500.0,
        at: [-2860.0, -273.0, 4.0],
        speed: 15.0,
        cars: 12,
        link: [0.0; 3],
        leave: 0.0,
        still: false,
        group: None,
        login: false,
        say: String::new(),
    };
    let mut args = std::env::args().skip(1);
    let three = |t: &str| -> Result<[f32; 3], String> {
        let v: Vec<f32> = t.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        v.try_into().map_err(|_| format!("three numbers with commas, not {t}"))
    };
    while let Some(a) = args.next() {
        if a == "--still" {
            o.still = true;
            continue;
        }
        if a == "--login" {
            o.login = true;
            continue;
        }
        let v = args.next().ok_or_else(|| format!("{a} needs a value"))?;
        let bad = |_| format!("{a}: {v}?");
        match a.as_str() {
            "--server" => o.server = v,
            "--code" => o.code = v,
            "--bots" => o.bots = v.parse().map_err(|e: std::num::ParseIntError| bad(e.to_string()))?,
            "--secs" => o.secs = v.parse().map_err(|e: std::num::ParseIntError| bad(e.to_string()))?,
            "--warm" => o.warm = v.parse().map_err(|e: std::num::ParseIntError| bad(e.to_string()))?,
            "--area" => o.area = v.parse().map_err(|e: std::num::ParseFloatError| bad(e.to_string()))?,
            "--speed" => o.speed = v.parse().map_err(|e: std::num::ParseFloatError| bad(e.to_string()))?,
            "--cars" => o.cars = v.parse().map_err(|e: std::num::ParseIntError| bad(e.to_string()))?,
            "--leave" => o.leave = v.parse().map_err(|e: std::num::ParseFloatError| bad(e.to_string()))?,
            "--at" => o.at = three(&v)?,
            "--link" => o.link = three(&v)?,
            "--say" => o.say = v,
            "--group" => {
                let (n, gap) = v.split_once(',').ok_or("--group players,metres")?;
                o.group = Some((n.parse().map_err(|_| "--group players,metres")?, gap.parse().map_err(|_| "--group players,metres")?));
                o.still = true;
            }
            _ => return Err(format!("{a}?")),
        }
    }
    // The player's own servers are never tested on.
    if !o.server.starts_with("127.") {
        return Err("--server 127.x.x.x:port: a local test server only".into());
    }
    Ok(o)
}

fn main() {
    let opts = match parse() {
        Ok(o) => o,
        Err(why) => {
            eprintln!("streetbot: {why}");
            std::process::exit(2);
        }
    };
    let n = opts.bots;
    let counters = || (0..n).map(|_| AtomicU64::new(0)).collect::<Vec<_>>();
    let sh = Arc::new(Shared {
        opts: opts.clone(),
        stop: AtomicBool::new(false),
        measuring: AtomicBool::new(false),
        truth: Truth::default(),
        sums: Mutex::new(Sums::default()),
        bytes_in: counters(),
        bytes_out: counters(),
        street_in: counters(),
        street_out: counters(),
        dropped: AtomicU64::new(0),
    });
    let threads: Vec<_> = (0..n)
        .map(|i| {
            let sh = sh.clone();
            std::thread::sleep(Duration::from_millis(15));
            std::thread::spawn(move || {
                if let Err(why) = run(i, &sh) {
                    sh.dropped.fetch_add(1, Ordering::Relaxed);
                    eprintln!("bot{i}: {why}");
                }
            })
        })
        .collect();
    std::thread::sleep(Duration::from_secs(opts.warm));
    sh.measuring.store(true, Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(opts.secs));
    sh.measuring.store(false, Ordering::Relaxed);
    sh.stop.store(true, Ordering::Relaxed);
    threads.into_iter().for_each(|t| drop(t.join()));
    let mut s = sh.sums.lock().unwrap();
    s.off.sort_by(f32::total_cmp);
    let nth = |share: f32| s.off.get(((s.off.len().max(1) - 1) as f32 * share) as usize).copied().unwrap_or(0.0);
    let secs = opts.secs as f64;
    let per = |v: &[AtomicU64]| {
        let all: Vec<f64> = v.iter().map(|b| b.load(Ordering::Relaxed) as f64 / secs / 1024.0).collect();
        (all.iter().sum::<f64>() / n.max(1) as f64, all.iter().copied().fold(0.0, f64::max))
    };
    println!("bots {n}, owners {:.1} on average, dropped {}", s.owners.len() as f64 / secs, sh.dropped.load(Ordering::Relaxed));
    println!(
        "a car drawn against its owner's, by number, within {LOOKED_AT} m of a player: median {:.2} m, 95 % {:.2} m, 99 % {:.2} m, worst {:.2} m ({} compared)",
        nth(0.5),
        nth(0.95),
        nth(0.99),
        nth(1.0),
        s.off.len()
    );
    println!(
        "not drawn {:.2} % of {}, one car with two owners at once {} times, put elsewhere at once (over 8 m) {} times in {} frames of {:.0} copies, handed over {}",
        s.missing as f64 * 100.0 / s.looked.max(1) as f64,
        s.looked,
        s.twice,
        s.leaps,
        s.frames,
        s.frames_drawn as f64 / s.frames.max(1) as f64,
        s.handed
    );
    let looks = s.round.max(1) as f64;
    println!(
        "round a player: {:.1} cars within 100 m, {:.1} on the side of x 60 to 150 m off; {:.2} a minute come up nearer than 80 m",
        s.near as f64 / looks,
        s.beyond as f64 / looks,
        s.popped as f64 * 60.0 / secs / n.max(1) as f64
    );
    for (what, v) in [("in", &sh.bytes_in), ("in, the street", &sh.street_in), ("out", &sh.bytes_out), ("out, the street", &sh.street_out)] {
        let (mean, most) = per(v);
        println!("{what}: {mean:.1} KiB/s a player, {most:.1} the most");
    }
}
