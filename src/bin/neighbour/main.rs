//! `neighbour`: a second player for the owner's own checks, on one PC (the local RP test kit).
//!
//! It is the mod without the game: the same network half (`kerosene_multi::net`), so on the wire it
//! is a player like any other, seen in the owner's game as one. It stays on the server and does what
//! the control file says, one order a line (`HELP`): walks, drives a circle, a line or a recorded
//! road, falls and slides, calls 911, stands to be arrested, and itself treats and arrests the owner.
//! Its traffic goes through a relay of its own ([`badnet`]), so its network can be made bad while it
//! drives. For the local test server only: it gives itself roles with an admin's commands.
//!
//! `neighbour --server 127.0.0.2:7795 --dir <its folder> [--relay 127.0.0.6:7796] [--owner NAME]
//! [--net-dir DIR] [--pass TOKEN] [--do ORDER]… [--seconds N]`
//! In its folder: `orders.txt` (read, then removed), `status.txt`, `places.tsv`, `roads\`.

mod badnet;
mod street;
mod track;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kerosene_multi::config::Config;
use kerosene_multi::entities::Seen;
use kerosene_multi::live::Live;
use kerosene_multi::proto::{Gun, Ride, Seat};
use kerosene_multi::share::{AccountAsk, Command, Local, Peer, Shared};
use kerosene_multi::{emotes, model, net, places, rp};
use serde_json::json;
use track::{Mark, Pose, Track, distance, forward, on_road, towards};

const HELP: &str = "come [м] · stay · walk [м/с] · run · circle [радиус] [м/с] · line [длина] [м/с] · park [м] · \
follow [с] · rec · save <имя> · road <имя> · net <профиль> · down [м] · up · hit [урон] · call [police|ems|fire] · \
street [машин] · street at <x y z градусы> [машин] · street off · suspect [звёзды] · medic · ems <приказ> · cop [jail|car] · off · say <текст> · emote <эмоция>|join|stop · car <модель> · quit";

/// The street's cars: a model each, for the mod tells a host's cars apart by it.
const TRAFFIC: [&str; 12] = ["sugoi", "sultan", "lowline", "bison3800", "zion2", "hellion", "impaler6", "toros", "akane", "furia", "infernus2", "montagnepu"];

/// Ordinary people and the services, as Kerosene's list names them.
/// In the game's own list (`Kerosene\peds.txt`) and seen in the game, 22.12: a double of a model the game
/// has not never shows.
/// `NEIGHBOUR_MODEL`: another one, so that a crowd of bots is not one man many times.
fn civilian() -> String {
    std::env::var("NEIGHBOUR_MODEL").unwrap_or_else(|_| "cs_donnie".into())
}
/// Who left the game may come back within this.
const LEFT: Duration = Duration::from_secs(120);
/// Close enough for handcuffs, metres (the server begins them within 1.3).
const CUFFS: f32 = 0.9;
const COP: &str = "s_m_x_kc_policeambient_00";
const COP_CAR_VERSION: u32 = 0x5542_604E;

#[derive(Clone, Debug)]
enum Mode {
    /// Where it is.
    Stay,
    /// Towards the owner until `gap` metres, then facing them.
    Near { gap: f32, speed: f32 },
    /// Laps on foot round a point.
    Walk { round: Pose, radius: f32, speed: f32, since: Instant },
    /// Straight ahead on foot (leading an arrested one).
    Ahead { speed: f32 },
    Drive { track: Track, s: f32, v: f32 },
    /// In a car that stands.
    Parked,
    /// The owner's own way, this many seconds later.
    Follow { behind: f32 },
    Road { road: Arc<Vec<Mark>>, since: Instant },
    /// Knocked out, sliding.
    Slide { h: f32, left: f32 },
}

struct Me {
    pose: Pose,
    mode: Mode,
    car: Option<(u64, [f32; 3], f32)>,
    /// What it drives when it takes a car itself.
    drives: u64,
    model: u64,
    stars: u8,
    siren: bool,
}

struct Bot {
    shared: Arc<Shared>,
    me: Mutex<Me>,
    net: Arc<badnet::Net>,
    dir: PathBuf,
    net_dir: PathBuf,
    owner_name: String,
    /// Whose neighbour it is when nobody was named, and when they were last here.
    kept: Mutex<Option<(String, Instant)>>,
    /// The scenario now: a new order ends the one before.
    turn: AtomicU64,
    order: AtomicU64,
    trail: Mutex<VecDeque<Mark>>,
    record: Mutex<Option<Vec<Mark>>>,
    /// How much a car's own origin is under its driver's, seen on the owner's car.
    under: Mutex<f32>,
    /// The other player as they arrived here in the last [`SEEN`]: when, the silence before, the step.
    seen: Mutex<VecDeque<(Instant, u32, f32)>>,
    /// The street this one gives the lobby as its host, and since when.
    street: Mutex<Option<(street::Street, Instant)>>,
    /// The host's street as it comes here: the last list and when, then as `seen`.
    traffic: Mutex<(Vec<Seen>, Option<Instant>, VecDeque<(Instant, u32, f32)>)>,
    doing: Mutex<String>,
    /// A scenario of several steps is under way: nothing else takes the bot off the server.
    busy: std::sync::atomic::AtomicBool,
    /// Told where to stand (`--at`): the server's spawn point does not move it.
    placed: bool,
}

/// How far back the other player's silences and steps are told of (`status.txt`).
const SEEN: Duration = Duration::from_secs(8);

/// Where it is till the server or an order puts it somewhere.
const START: Pose = ([-469.4, -242.3, 10.0], 0.0);

type Step = Result<(), String>;

fn say(text: &str) {
    println!("сосед: {text}");
}

/// Whose neighbour it is, of the players here (uid, name): the one named; with nobody named the first one
/// met, and the same one while others come and go (22.12: a crowd of bots drew it away). Gone for
/// [`LEFT`], another may be met.
fn whose(kept: &mut Option<(String, Instant)>, peers: &[(&str, &str)], named: &str, now: Instant) -> Option<usize> {
    if !named.is_empty() {
        return peers.iter().position(|(_, n)| *n == named);
    }
    if let Some((uid, seen)) = kept.as_mut() {
        if let Some(i) = peers.iter().position(|(u, _)| u == uid) {
            *seen = now;
            return Some(i);
        }
        if now.duration_since(*seen) < LEFT {
            return None;
        }
    }
    let first = peers.first()?;
    *kept = Some((first.0.to_string(), now));
    Some(0)
}

impl Bot {
    /// The owner: the player named, else the first other one met ([`whose`]).
    fn owner(&self) -> Option<(String, Peer)> {
        let peers = self.shared.peers();
        let mut kept = self.kept.lock().ok()?;
        let i = whose(&mut kept, &peers.iter().map(|(uid, p)| (uid.as_str(), p.name.as_str())).collect::<Vec<_>>(), &self.owner_name, Instant::now())?;
        peers.into_iter().nth(i)
    }

    fn uid(&self) -> Result<String, String> {
        self.owner().map(|(uid, _)| uid).ok_or_else(|| "вас нет на сервере".into())
    }

    /// The owner's place, waited for: a teleport or a loading screen hides them for a moment.
    fn see(&self, turn: u64) -> Result<Pose, String> {
        let start = Instant::now();
        loop {
            if let Some((_, o)) = self.owner() {
                return Ok((o.p, o.h));
            }
            if start.elapsed() > Duration::from_secs(8) {
                return Err("вас нет на сервере".into());
            }
            self.pause(turn, 0.2)?;
        }
    }

    /// [`Bot::ask`] of something done beside the owner: once more after a step closer when the
    /// server still has one of the two where they were.
    fn beside(&self, turn: u64, cmd: &str, fields: &[(&str, &str)]) -> Step {
        for _ in 0..3 {
            match self.ask(turn, cmd, fields) {
                Err(e) if e.starts_with("too_far") => {
                    self.come(turn, 1.2)?;
                    self.pause(turn, 0.8)?;
                }
                r => return r,
            }
        }
        self.ask(turn, cmd, fields)
    }

    fn set(&self, mode: Mode) {
        if let Ok(mut me) = self.me.lock() {
            me.mode = mode;
        }
    }

    fn pose(&self) -> Pose {
        self.me.lock().map(|m| m.pose).unwrap_or(([0.0; 3], 0.0))
    }

    fn put(&self, pose: Pose) {
        if let Ok(mut me) = self.me.lock() {
            me.pose = pose;
            me.car = None;
            me.mode = Mode::Stay;
        }
    }

    fn alive(&self, turn: u64) -> Step {
        if self.turn.load(Ordering::Relaxed) == turn { Ok(()) } else { Err("остановлено".into()) }
    }

    fn pause(&self, turn: u64, seconds: f32) -> Step {
        let end = Instant::now() + Duration::from_secs_f32(seconds);
        while Instant::now() < end {
            self.alive(turn)?;
            std::thread::sleep(Duration::from_millis(50));
        }
        self.alive(turn)
    }

    /// An RP order as F10 sends it, and the server's answer.
    fn ask(&self, turn: u64, cmd: &str, fields: &[(&str, &str)]) -> Step {
        let id = format!("n{}", self.order.fetch_add(1, Ordering::Relaxed));
        let fields: Vec<(String, String)> = fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let start = Instant::now();
        // The mod lets one order of a kind wait at a time.
        while let Err(code) = rp::order(cmd, &fields, &id, Instant::now()) {
            if code != "busy" || start.elapsed() > Duration::from_secs(12) {
                return Err(code);
            }
            self.pause(turn, 0.3)?;
        }
        while start.elapsed() < Duration::from_secs(20) {
            self.pause(turn, 0.1)?;
            let text = rp::status_text(Instant::now());
            let answer = text.lines().find_map(|l| l.strip_prefix(&format!("answer={id}:{cmd}:")));
            if let Some(answer) = answer {
                let words = text.lines().find_map(|l| l.strip_prefix("answer_text=")).unwrap_or_default();
                return match answer.strip_prefix("error:") {
                    None => Ok(()),
                    Some(code) => Err(if words.is_empty() { code.to_string() } else { format!("{code} — {words}") }),
                };
            }
        }
        Err("сервер не ответил".into())
    }

    /// `emote dance_techno_med` (or a name as `/e` takes it), `emote join`: in step with the owner,
    /// `emote stop`. Said done once the server told everyone of it.
    fn emote(&self, turn: u64, what: &str) -> Step {
        let me = self.shared.self_uid();
        let was = emotes::of(&me);
        match what {
            "stop" => {
                rp::send_soon("emote_stop", json!({}));
                return Ok(());
            }
            "join" => rp::send_soon("dance_join", json!({ "uid": self.uid()? })),
            _ if emotes::find(what).is_some() => rp::send_soon("emote", json!({ "id": what })),
            _ => {
                let Some((op, payload)) = emotes::chat(what)? else { return Err("emote join — вместе с вами".into()) };
                rp::send_soon(op, payload);
            }
        }
        for _ in 0..30 {
            self.pause(turn, 0.1)?;
            if let Some(e) = emotes::of(&me).filter(|e| Some(e) != was.as_ref()) {
                say(&format!("эмоция {}{}", e.id, e.lead.map_or(String::new(), |l| format!(", ведёт {l}"))));
                return Ok(());
            }
        }
        Err("сервер эмоцию не принял".into())
    }

    /// An admin's command (the test server's `--admin` names this account).
    fn admin(&self, turn: u64, cmd: &str, args: &[&str]) -> Step {
        let id = format!("a{}", self.order.fetch_add(1, Ordering::Relaxed));
        self.shared.ask_account(AccountAsk::AdminDo { id, payload: json!({ "cmd": cmd, "args": args }) });
        self.pause(turn, 0.7)
    }

    fn passport(&self) -> Result<String, String> {
        key("rp", "passport").filter(|p| !p.is_empty()).ok_or_else(|| "у бота ещё нет персонажа".into())
    }

    /// Beside the owner: a walk, or straight there from far off.
    fn come(&self, turn: u64, gap: f32) -> Step {
        let start = Instant::now();
        self.leave_car();
        loop {
            let owner = self.see(turn)?;
            let far = distance(self.pose().0, owner.0);
            if far > 40.0 {
                let f = forward(owner.1);
                let p = [owner.0[0] + f[0] * 7.0, owner.0[1] + f[1] * 7.0, owner.0[2]];
                self.put((p, towards(p, owner.0)));
            }
            self.set(Mode::Near { gap, speed: 1.6 });
            if far <= gap + 0.4 {
                // The server hears of it a packet later.
                return self.pause(turn, 0.6);
            }
            if start.elapsed() > Duration::from_secs(40) {
                return Err("не дошёл до вас за 40 с".into());
            }
            self.pause(turn, 0.2)?;
        }
    }

    fn leave_car(&self) {
        if let Ok(mut me) = self.me.lock() {
            me.car = None;
            me.siren = false;
        }
    }

    /// In the service `faction`, on duty at its station, then back where it was.
    fn duty(&self, turn: u64, faction: &str, station: &str) -> Step {
        if key("rp", "on_duty").or_else(|| key("rp", "duty")).is_some_and(|d| d == "1") && key("rp", "faction").is_some_and(|f| f == faction) {
            return Ok(());
        }
        let passport = self.passport()?;
        self.admin(turn, "faction", &[&passport, faction, "5"])?;
        self.admin(turn, "license", &[&passport, "give", faction])?;
        let back = self.pose();
        let mut why = format!("на сервере нет мест вида «{station}»");
        self.leave_car();
        for place in places::all().into_iter().filter(|p| p.kind == station) {
            self.put(([place.at[0], place.at[1], place.z.unwrap_or(back.0[2])], 0.0));
            self.pause(turn, 0.5)?;
            match self.ask(turn, "rp_duty", &[("on", "1")]) {
                Ok(()) => {
                    say(&format!("на службе: {}", place.name));
                    self.put(back);
                    return Ok(());
                }
                Err(e) => why = e,
            }
        }
        self.put(back);
        Err(format!("на службу не заступить: {why}"))
    }

    fn off_duty(&self, turn: u64) -> Step {
        let _ = self.ask(turn, "rp_duty", &[("on", "0")]);
        let passport = self.passport()?;
        self.admin(turn, "faction", &[&passport, "none"])
    }

    /// Treats the owner: the exam, what stops the blood, the revival when down, the rest.
    fn medic(&self, turn: u64) -> Step {
        self.duty(turn, "ems", "hospital")?;
        self.come(turn, 1.4)?;
        let uid = self.uid()?;
        let _ = self.ask(turn, "rp_ems_status", &[("status", "onscene")]);
        self.beside(turn, "rp_ems_exam", &[("uid", &uid)])?;
        say("осмотр сделан");
        self.pause(turn, 2.0)?;
        let mut used = 0;
        for (item, title, seconds) in [("tourniquet", "жгут", 3.5), ("bandage", "бинт", 4.5), ("bandage", "бинт", 4.5), ("bandage", "бинт", 4.5)] {
            used += u32::from(self.treat(turn, &uid, item, title, seconds)?);
        }
        if rp::is_peer_down(&uid) {
            self.treat(turn, &uid, "defib", "дефибриллятор", 6.5)?;
            say("поднимаю вас: около 10 с, лежите");
            self.beside(turn, "rp_revive", &[("uid", &uid)])?;
            let start = Instant::now();
            while rp::is_peer_down(&uid) && start.elapsed() < Duration::from_secs(20) {
                self.pause(turn, 0.3)?;
            }
            say(if rp::is_peer_down(&uid) { "вы всё ещё лежите" } else { "вы подняты" });
        }
        for (item, title, seconds) in [("splint", "шина", 8.5), ("iv", "капельница", 5.5), ("painkiller", "обезболивающее", 2.5)] {
            used += u32::from(self.treat(turn, &uid, item, title, seconds)?);
        }
        let _ = self.ask(turn, "rp_ems_status", &[("status", "free")]);
        say(&format!("лечение окончено, средств потрачено: {used}"));
        Ok(())
    }

    fn treat(&self, turn: u64, uid: &str, item: &str, title: &str, seconds: f32) -> Result<bool, String> {
        match self.beside(turn, "rp_ems_treat", &[("uid", uid), ("item", item)]) {
            Ok(()) => {
                say(&format!("{title}: ставлю"));
                self.pause(turn, seconds)?;
                Ok(true)
            }
            Err(e) if e == "остановлено" => Err(e),
            Err(e) => {
                say(&format!("{title}: {e}"));
                Ok(false)
            }
        }
    }

    /// Arrests the owner: the cuffs, led away, let go; `car`: into the car and out again; `jail`:
    /// booked at a police station and out of the cell a minute later.
    fn cop(&self, turn: u64, how: &str) -> Step {
        self.duty(turn, "police", "police")?;
        self.wear(COP);
        // The cuffs go on by hand (`police/cuffs.rs`): within 1.3 m, facing, held for 2 s, off in 3 s.
        self.come(turn, CUFFS)?;
        let uid = self.uid()?;
        self.beside(turn, "rp_cuff", &[("uid", &uid)])?;
        say("наручники надеты");
        self.pause(turn, 5.0)?;
        self.beside(turn, "rp_escort", &[("uid", &uid), ("on", "1")])?;
        say("веду вас за собой");
        self.set(Mode::Ahead { speed: 1.4 });
        self.pause(turn, 10.0)?;
        self.set(Mode::Stay);
        self.pause(turn, 2.0)?;
        if how == "car" {
            self.sit(true);
            self.pause(turn, 2.0)?;
            self.beside(turn, "rp_seat", &[("uid", &uid)])?;
            say("вы в моей машине; через 10 с высажу");
            self.pause(turn, 10.0)?;
            self.beside(turn, "rp_unseat", &[("uid", &uid)])?;
            self.leave_car();
            self.set(Mode::Stay);
            self.pause(turn, 2.0)?;
        } else {
            self.beside(turn, "rp_escort", &[("uid", &uid), ("on", "0")])?;
        }
        if how == "jail" {
            let station = places::all().into_iter().find(|p| p.kind == "police" && p.z.is_some()).ok_or("нет участка с известной высотой")?;
            let (x, y, z) = (station.at[0], station.at[1], station.z.unwrap_or(0.0));
            say(&format!("оформляю в участке «{}»", station.name));
            self.admin(turn, "tp", &[&uid, &x.to_string(), &y.to_string(), &z.to_string()])?;
            self.put(([x + 1.5, y, z], 0.0));
            self.pause(turn, 4.0)?;
            self.ask(turn, "rp_case_book", &[("uid", &uid), ("charges", "resist")])?;
            say("вы в камере; через минуту выпущу");
            self.pause(turn, 60.0)?;
            self.admin(turn, "unjail", &[&uid])?;
        } else {
            self.come(turn, CUFFS)?;
            self.beside(turn, "rp_uncuff", &[("uid", &uid)])?;
        }
        say("задержание окончено, вы свободны");
        self.wear(&civilian());
        Ok(())
    }

    fn wear(&self, name: &str) {
        if let Ok(mut me) = self.me.lock() {
            me.model = model::key(name);
        }
    }

    /// Into a car that stands where the bot is.
    fn sit(&self, siren: bool) {
        let under = self.under.lock().map(|u| *u).unwrap_or(0.5);
        if let Ok(mut me) = self.me.lock() {
            let (p, h) = me.pose;
            me.car = Some((me.drives, [p[0], p[1], p[2] - under], h));
            me.siren = siren;
            me.mode = Mode::Parked;
        }
    }

    /// One order; long ones run on until the next.
    fn run(&self, turn: u64, line: &str) -> Step {
        let words: Vec<&str> = line.split_whitespace().collect();
        let word = words.first().copied().unwrap_or_default();
        let number = |i: usize, or: f32, from: f32, to: f32| words.get(i).and_then(|w| w.replace(',', ".").parse::<f32>().ok()).unwrap_or(or).clamp(from, to);
        let text = |i: usize| words.get(i).copied().unwrap_or_default();
        let owner = || self.see(turn);
        match word {
            "come" => self.come(turn, number(1, 2.0, 0.8, 30.0)),
            "stay" => {
                self.leave_car();
                self.set(Mode::Stay);
                Ok(())
            }
            "walk" | "run" => {
                let speed = number(1, if word == "run" { 4.5 } else { 1.5 }, 0.3, 7.0);
                let radius = if word == "run" { 9.0 } else { 5.0 };
                self.come(turn, radius)?;
                let round = owner()?;
                self.set(Mode::Walk { round, radius, speed, since: Instant::now() });
                Ok(())
            }
            "circle" | "line" => {
                let at = owner()?;
                let track = if word == "circle" {
                    Track::circle(at, number(1, 20.0, 6.0, 150.0), number(2, 11.0, 2.0, 60.0), 8.0)
                } else {
                    Track::line(at, number(1, 160.0, 20.0, 1_500.0), number(2, 20.0, 2.0, 80.0), 6.0)
                };
                self.set(Mode::Drive { track, s: 0.0, v: 0.0 });
                Ok(())
            }
            // Sat in a car that stands, side on, so many metres before the owner.
            "park" => {
                let pose = parked(owner()?, number(1, 5.0, 3.0, 30.0));
                if let Ok(mut me) = self.me.lock() {
                    me.pose = pose;
                }
                self.sit(false);
                Ok(())
            }
            "follow" => {
                owner()?;
                self.set(Mode::Follow { behind: number(1, 4.0, 0.5, 60.0) });
                Ok(())
            }
            "rec" => {
                *self.record.lock().map_err(|e| e.to_string())? = Some(Vec::new());
                say("записываю ваш путь; сохранить: save <имя>");
                Ok(())
            }
            "save" => {
                let mut road = self.record.lock().map_err(|e| e.to_string())?.take().filter(|r| r.len() > 10).ok_or("записи нет: сначала rec")?;
                // The times from the record's start.
                let from = road[0].t;
                road.iter_mut().for_each(|m| m.t -= from);
                std::fs::create_dir_all(self.dir.join("roads")).map_err(|e| e.to_string())?;
                let name = file_name(text(1));
                std::fs::write(self.dir.join("roads").join(format!("{name}.txt")), track::road_text(&road)).map_err(|e| e.to_string())?;
                say(&format!("путь «{name}» сохранён: {:.0} с", road.last().map_or(0.0, |m| m.t)));
                Ok(())
            }
            "road" => {
                let name = file_name(text(1));
                let road = std::fs::read_to_string(self.dir.join("roads").join(format!("{name}.txt"))).map(|t| track::road_of(&t)).unwrap_or_default();
                if road.len() < 2 {
                    return Err(format!("пути «{name}» нет"));
                }
                self.set(Mode::Road { road: Arc::new(road), since: Instant::now() });
                Ok(())
            }
            "net" => {
                self.net.set(if text(1).is_empty() { "off" } else { text(1) }, &self.net_dir)?;
                say(&format!("сеть: {}", self.net.name()));
                Ok(())
            }
            "down" => {
                if !rp::fell(Instant::now()) {
                    return Err("не упал: нет персонажа или уже лежит".into());
                }
                // Away and to the side: it faces the owner, and is not to slide onto them.
                let h = self.pose().1 + 2.2;
                self.leave_car();
                self.set(Mode::Slide { h, left: number(1, 3.0, 0.0, 30.0) });
                Ok(())
            }
            "up" => {
                let me = self.shared.self_uid();
                self.admin(turn, "revive", &[&me])
            }
            "hit" => {
                self.shared.hit(&self.uid()?, number(1, 30.0, 1.0, 400.0) as i32, model::joaat("weapon_pistol"));
                Ok(())
            }
            "call" => {
                let service = if text(1).is_empty() { "police" } else { text(1) };
                let what = match service {
                    "ems" => "Человеку плохо, нужна скорая",
                    "fire" => "Горит машина",
                    _ => "На меня напали, помогите",
                };
                self.ask(turn, "rp_call", &[("service", service), ("text", what)])
            }
            "suspect" => {
                let stars = number(1, 2.0, 0.0, 5.0) as u8;
                self.come(turn, 2.0)?;
                if let Ok(mut me) = self.me.lock() {
                    me.stars = stars;
                    me.mode = Mode::Stay;
                }
                rp::stars_changed(i32::from(stars));
                say("стою и жду задержания");
                Ok(())
            }
            "street" => {
                if text(1) == "off" {
                    *self.street.lock().map_err(|e| e.to_string())? = None;
                    // An empty street once: the others' copies go.
                    self.shared.set_local_remotes(Some(Vec::new()));
                    return Ok(());
                }
                let (point, cars) = if text(1) == "at" {
                    let n: Vec<f32> = words[2..].iter().filter_map(|w| w.replace(',', ".").parse().ok()).collect();
                    let [x, y, z, h, ..] = n[..] else { return Err("street at <x> <y> <z> <градусы> [машин]".into()) };
                    (([x, y, z], h.to_radians()), n.get(4).copied().unwrap_or(11.0))
                } else {
                    (owner()?, number(1, 11.0, 1.0, 24.0))
                };
                let status = self.shared.status();
                if status.role != "host" && !self.shared.promoted() {
                    return Err("я не хозяин мира: сосед должен войти раньше вас (bot street до play)".into());
                }
                if self.pose().0 == START.0 {
                    self.put(([point.0[0] + 3.0, point.0[1] + 3.0, point.0[2]], point.1));
                }
                let models: Vec<u64> = TRAFFIC.iter().map(|m| model::key(m)).collect();
                let street = street::Street::round(point, cars.clamp(1.0, 24.0) as usize, &models);
                say(&format!("поток машин: {}, дороги: прямая 20 м/с, с остановкой, широкий поворот, крутой поворот", street.at(0.0).len()));
                *self.street.lock().map_err(|e| e.to_string())? = Some((street, Instant::now()));
                Ok(())
            }
            "medic" => self.medic(turn),
            // One order of the medics' to the owner: `ems duty`, `ems carry on=1`, `ems admit`, `ems aid`;
            // `ems walk 1.4`: straight ahead, whoever is on the stretcher after it.
            "ems" => match text(1) {
                "duty" => self.duty(turn, "ems", "hospital"),
                "walk" => {
                    self.set(Mode::Ahead { speed: number(2, 1.4, 0.3, 6.0) });
                    Ok(())
                }
                what => {
                    let uid = self.uid()?;
                    let cmd = if matches!(what, "aid" | "first_aid" | "revive") { format!("rp_{what}") } else { format!("rp_ems_{what}") };
                    let mut fields = vec![("uid", uid.as_str())];
                    fields.extend(words[2..].iter().filter_map(|w| w.split_once('=')));
                    self.ask(turn, &cmd, &fields)?;
                    say(&format!("{cmd}: принято"));
                    Ok(())
                }
            },
            "cop" => self.cop(turn, text(1)),
            "off" => {
                self.wear(&civilian());
                self.off_duty(turn)
            }
            "say" => kerosene_multi::chat::send("say", &words[1..].join(" ")).map_err(|e| format!("{e:?}")),
            "emote" => self.emote(turn, &words[1..].join(" ")),
            "car" => {
                if let Ok(mut me) = self.me.lock() {
                    me.drives = model::key(text(1));
                }
                Ok(())
            }
            _ => Err(format!("нет такой команды; есть: {HELP}")),
        }
    }

    /// `dt` seconds of the game this player has not got.
    fn step(&self, dt: f32) {
        let owner = self.owner();
        self.watch(owner.as_ref().map(|(_, p)| p));
        self.watch_street();
        if let Ok(street) = self.street.lock()
            && let Some((street, since)) = street.as_ref()
        {
            let under = self.under.lock().map(|u| *u).unwrap_or(0.5);
            // As the host's game reads its street: where every car is at this moment.
            let list = street.at(since.elapsed().as_secs_f32()).into_iter().map(|(m, (p, h))| Seen::vehicle(m, [p[0], p[1], p[2] - under], h)).collect();
            self.shared.set_local_remotes(Some(list));
        }
        // What the server does with this player.
        if let Some(p) = self.shared.take_teleport() {
            self.put((p, self.pose().1));
        }
        if let Some(hold) = kerosene_multi::indoors::take_hold() {
            say(&format!("сервер перенёс в помещение: {hold:?}"));
        }
        if let Some(p) = rp::take_hospital() {
            self.put((p, 0.0));
        }
        if rp::take_raise() {
            say("поднят");
            self.set(Mode::Stay);
        }
        let _ = rp::take_heal();
        let under = self.under.lock().map(|u| *u).unwrap_or(0.5);
        let convoy = rp::convoy();
        let Ok(mut me) = self.me.lock() else { return };
        let me = &mut *me;
        // Led or seated by a policeman: that is where this player is.
        let peers = self.shared.peers();
        let by = |uid: &str| peers.iter().find(|(u, _)| u == uid).map(|(_, p)| p.clone());
        if let Some((uid, seat)) = &convoy.1
            && let Some(cop) = by(uid)
        {
            me.car = None;
            me.pose = (cop.p, cop.h);
            self.send(me, Some(Seat { o: cop.name, s: *seat }));
            return;
        }
        if let Some(cop) = convoy.0.as_deref().and_then(by) {
            me.car = None;
            me.mode = Mode::Stay;
            me.pose = walk(me.pose, cop.p, 1.2, 3.0 * dt);
            self.send(me, None);
            return;
        }
        let driven = |m: u64, pose: Pose| Some((m, [pose.0[0], pose.0[1], pose.0[2] - under], pose.1));
        match &mut me.mode {
            Mode::Stay | Mode::Parked => {}
            Mode::Near { gap, speed } => {
                if let Some((_, o)) = &owner {
                    me.pose = walk(me.pose, o.p, *gap, *speed * if distance(me.pose.0, o.p) > 12.0 { 3.0 } else { 1.0 } * dt);
                }
            }
            Mode::Ahead { speed } => {
                let f = forward(me.pose.1);
                me.pose.0[0] += f[0] * *speed * dt;
                me.pose.0[1] += f[1] * *speed * dt;
            }
            Mode::Walk { round, radius, speed, since } => {
                let a = since.elapsed().as_secs_f32() * *speed / *radius;
                let p = [round.0[0] + *radius * a.cos(), round.0[1] + *radius * a.sin(), round.0[2]];
                // From where it stood to the lap at a run, then along it.
                me.pose = if distance(me.pose.0, p) > *speed * dt * 3.0 { walk(me.pose, p, 0.0, (*speed + 3.0) * dt) } else { (p, a.rem_euclid(std::f32::consts::TAU)) };
            }
            Mode::Drive { track, s, v } => {
                (*s, *v) = track.step(*s, *v, dt);
                me.pose = track.at(*s);
                me.car = driven(me.drives, me.pose);
            }
            Mode::Follow { behind } => {
                let at = self.trail.lock().ok().and_then(|t| {
                    let last = t.back()?.t;
                    let road: Vec<Mark> = t.iter().skip(t.partition_point(|m| m.t < last - *behind - 3.0)).copied().collect();
                    on_road(&road, self.clock() - *behind)
                });
                if let Some(m) = at {
                    (me.pose, me.car) = ((m.p, m.h), m.car);
                }
            }
            Mode::Road { road, since } => {
                let length = road.last().map_or(1.0, |m| m.t) + 3.0;
                if let Some(m) = on_road(road, since.elapsed().as_secs_f32() % length) {
                    (me.pose, me.car) = ((m.p, m.h), m.car);
                }
            }
            Mode::Slide { h, left } => {
                let d = (0.9 * dt).min(*left);
                *left -= d;
                let f = forward(*h);
                me.pose.0[0] += f[0] * d;
                me.pose.0[1] += f[1] * d;
            }
        }
        self.send(me, None);
    }

    fn send(&self, me: &Me, seat: Option<Seat>) {
        let cop = me.model == model::key(COP);
        self.shared.set_local(Some(Local {
            p: me.pose.0,
            h: me.pose.1,
            hp: 200,
            alive: true,
            at: Instant::now(),
            vehicle: me.car.filter(|_| seat.is_none()).map(|(m, p, h)| Ride { m, p, h, sr: me.siren, pr: if cop { COP_CAR_VERSION } else { 0 }, ..Ride::default() }),
            gun: Gun { wl: me.stars, ..Gun::default() },
            model: me.model,
            seat,
        }));
    }

    fn clock(&self) -> f32 {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs_f32()
    }

    /// The owner's way, kept for `follow` and `rec`.
    fn watch(&self, owner: Option<&Peer>) {
        let Some(o) = owner else { return };
        let Ok(mut trail) = self.trail.lock() else { return };
        let car = o.vehicle.map(|r| (r.m, r.p, r.h));
        if trail.back().is_some_and(|m| m.p == o.p && m.h == o.h && m.car == car) && trail.back().is_some_and(|m| self.clock() - m.t < 0.5) {
            return;
        }
        if let Some((_, p, _)) = car
            && let Ok(mut under) = self.under.lock()
            && (0.0..2.0).contains(&(o.p[2] - p[2]))
        {
            *under = o.p[2] - p[2];
        }
        let mark = Mark { t: self.clock(), p: o.p, h: o.h, car };
        if let (Some(last), Ok(mut seen)) = (trail.back(), self.seen.lock()) {
            // Since they last moved: a mark is kept twice a second for one who stands, too.
            let since = trail.iter().rev().take_while(|m| m.p == last.p).last().map_or(last.t, |m| m.t);
            let step = distance(mark.p, last.p);
            if step > 0.0 {
                seen.push_back((Instant::now(), ((mark.t - since) * 1000.0) as u32, step));
            }
            while seen.front().is_some_and(|x| x.0.elapsed() > SEEN) {
                seen.pop_front();
            }
        }
        trail.push_back(mark);
        while trail.front().is_some_and(|m| m.t < mark.t - 90.0) {
            trail.pop_front();
        }
        if let Ok(mut record) = self.record.lock()
            && let Some(road) = record.as_mut()
        {
            // Half an hour of driving at most.
            if road.len() < 40_000 {
                road.push(mark);
            }
        }
    }

    /// The host's street here: how long between two of its packets, how far a car went in between.
    fn watch_street(&self) {
        let Some(list) = self.shared.remotes() else { return };
        let Ok(mut t) = self.traffic.lock() else { return };
        if list == t.0 {
            return;
        }
        let now = Instant::now();
        if let Some(last) = t.1.replace(now) {
            let step = list
                .iter()
                .filter_map(|c| t.0.iter().filter(|o| o.m == c.m).map(|o| distance(o.p, c.p)).min_by(f32::total_cmp))
                .fold(0.0, f32::max);
            t.2.push_back((now, now.duration_since(last).as_millis() as u32, step));
        }
        while t.2.front().is_some_and(|x| x.0.elapsed() > SEEN) {
            t.2.pop_front();
        }
        t.0 = list;
    }

    fn status(&self) -> String {
        let s = self.shared.status();
        let owner = self.owner();
        let (p, _) = self.pose();
        format!(
            "role={}\nstreet_gives={}\nstreet_cars={}\nstreet_gap_ms={}\nstreet_step_m={:.2}\nstreet_packets={}\nstreet_with_ts={}\nconnected={}\npeer_down={}\npeer_gap_ms={}\npeer_step_m={:.2}\nserver_error={}\npassport={}\nowner={}\nowner_uid={}\nowner_pos={}\npos={:.1} {:.1} {:.1}\ndistance={}\ndown={}\nnet={}\ndoing={}\nping={}\nplayers={}\n",
            if self.shared.promoted() { "host" } else { s.role.as_str() },
            self.street.lock().map(|x| x.as_ref().map_or(0, |x| x.0.at(0.0).len())).unwrap_or(0),
            self.shared.remotes().map_or(0, |l| l.len()),
            self.traffic.lock().ok().and_then(|t| t.2.iter().map(|x| x.1).max()).unwrap_or(0),
            self.traffic.lock().ok().map_or(0.0, |t| t.2.iter().map(|x| x.2).fold(0.0, f32::max)),
            self.net.streets.load(Ordering::Relaxed),
            self.net.stamped.load(Ordering::Relaxed),
            u8::from(s.connected),
            u8::from(owner.as_ref().is_some_and(|(uid, _)| rp::is_peer_down(uid))),
            self.seen.lock().ok().and_then(|x| x.iter().map(|x| x.1).max()).unwrap_or(0),
            self.seen.lock().ok().map_or(0.0, |x| x.iter().map(|x| x.2).fold(0.0, f32::max)),
            s.error,
            key("rp", "passport").unwrap_or_default(),
            owner.as_ref().map(|(_, o)| o.name.as_str()).unwrap_or_default(),
            owner.as_ref().map(|(u, _)| u.as_str()).unwrap_or_default(),
            owner.as_ref().map(|(_, o)| format!("{:.2} {:.2} {:.2}", o.p[0], o.p[1], o.p[2])).unwrap_or_default(),
            p[0],
            p[1],
            p[2],
            owner.as_ref().map(|(_, o)| format!("{:.1}", distance(o.p, p))).unwrap_or_default(),
            u8::from(rp::is_down()),
            self.net.name(),
            self.doing.lock().map(|d| d.clone()).unwrap_or_default(),
            s.ping_ms,
            s.players.join(",")
        )
    }
}

/// `from` walked towards `to`, `step` metres at most, not nearer than `gap`; facing it.
fn walk(from: Pose, to: [f32; 3], gap: f32, step: f32) -> Pose {
    let far = distance(from.0, to);
    if far < 0.01 {
        return from;
    }
    let k = ((far - gap).clamp(0.0, step)) / far;
    let p = [from.0[0] + (to[0] - from.0[0]) * k, from.0[1] + (to[1] - from.0[1]) * k, from.0[2] + (to[2] - from.0[2]) * (k * 1.0).min(1.0)];
    // Beside them on a slope the heights meet too.
    let z = if far <= gap + step { to[2] } else { p[2] };
    ([p[0], p[1], z], towards(from.0, to))
}

fn file_name(word: &str) -> String {
    let name: String = word.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
    if name.is_empty() { "road".into() } else { name }
}

/// A key of `[section]` in the mod's RP status.
fn key(section: &str, name: &str) -> Option<String> {
    let text = rp::status_text(Instant::now());
    let block = text.split(&format!("[{section}]\n")).nth(1)?;
    block.split("\n[").next()?.lines().find_map(|l| l.strip_prefix(&format!("{name}="))).map(str::to_string)
}

/// The orders waiting in the file. It is taken away under another name first: an order written
/// between a reading and a removal would be lost.
fn take_orders(file: &std::path::Path) -> Vec<String> {
    let taken = file.with_extension("taken");
    if std::fs::rename(file, &taken).is_err() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&taken).unwrap_or_default();
    let _ = std::fs::remove_file(&taken);
    text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

fn write(path: PathBuf, text: &str) {
    let new = path.with_extension("new");
    if std::fs::write(&new, text).is_ok() {
        let _ = std::fs::rename(&new, &path);
    }
}

/// `gap` metres before `owner`, side on to them.
fn parked(owner: Pose, gap: f32) -> Pose {
    let f = forward(owner.1);
    ([owner.0[0] + f[0] * gap, owner.0[1] + f[1] * gap, owner.0[2]], owner.1 + std::f32::consts::FRAC_PI_2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let (Some(server), Some(dir)) = (get("--server"), get("--dir").map(PathBuf::from)) else {
        eprintln!("neighbour --server 127.0.0.2:7795 --dir <папка> …; команды: {HELP}");
        for (name, what) in badnet::BUILT_IN {
            eprintln!("  net {name}: {what}");
        }
        std::process::exit(2);
    };
    if !server.starts_with("127.0.0.") {
        eprintln!("neighbour: только для тестового сервера на этом ПК (127.0.0.x), не {server}");
        std::process::exit(2);
    }
    let relay = get("--relay").unwrap_or_else(|| "127.0.0.6:7796".into());
    let seconds = get("--seconds").and_then(|s| s.parse::<u64>().ok());
    let net_dir = get("--net-dir").map(PathBuf::from).unwrap_or_else(|| dir.join("net"));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("neighbour: {}: {e}", dir.display());
        std::process::exit(1);
    }
    let bad = Arc::new(badnet::Net::new());
    if let Err(e) = badnet::relay(&relay, &server, Arc::clone(&bad)) {
        eprintln!("neighbour: {relay}: {e}");
        std::process::exit(1);
    }
    // `--relay-only 1`: the bad network alone, for the owner's own game (`net <profile>` in orders.txt).
    if get("--relay-only").is_some() {
        let orders = dir.join("orders.txt");
        say(&format!("посредник {relay} -> {server}"));
        loop {
            std::thread::sleep(Duration::from_millis(100));
            for line in take_orders(&orders).iter().map(String::as_str) {
                match line.strip_prefix("net") {
                    Some(name) => match bad.set(if name.trim().is_empty() { "off" } else { name.trim() }, &net_dir) {
                        Ok(()) => say(&format!("ваша сеть: {}", bad.name())),
                        Err(e) => say(&e),
                    },
                    None if line == "quit" => return,
                    None => {}
                }
            }
        }
    }
    kerosene_multi::modules::stand_in(vec!["ViceHook.dll".into(), "Kerosene.asi".into(), "Multi.asi".into()]);
    // Its settings: kept, so the token the server gave signs it in the next time.
    let settings = dir.join("settings.ini");
    let mut cfg = std::fs::read_to_string(&settings).map(|t| Config::parse(&t)).unwrap_or_default();
    cfg.enabled = true;
    cfg.name = get("--name").unwrap_or_else(|| "Sosed".into());
    cfg.nodes_url = format!("http://{relay}/nodes.json");
    cfg.lobby_code = "ONLINE".into();
    cfg.sync_hz = 20;
    // On: a host's street is sent only then; without one there is nothing to send.
    cfg.entities = true;
    if let Some(pass) = get("--pass") {
        cfg.mur_token = pass;
        cfg.mur_token_server = relay.clone();
    }
    kerosene_multi::pack::set_dir(&dir);
    let live = Arc::new(Live::new(settings.clone(), dir.join("mod-status.ini"), cfg.clone()));
    live.save(&cfg);
    // `--at x,y,z`: where it stands from the start.
    let at = get("--at").and_then(|a| {
        let n: Vec<f32> = a.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let [x, y, z] = n[..] { Some(([x, y, z], 0.0)) } else { None }
    });
    let shared = Arc::new(Shared::new());
    let bot = Arc::new(Bot {
        shared: Arc::clone(&shared),
        me: Mutex::new(Me { pose: at.unwrap_or(START), mode: Mode::Stay, car: None, drives: model::key("banshee"), model: model::key(&civilian()), stars: 0, siren: false }),
        net: bad,
        dir: dir.clone(),
        net_dir,
        owner_name: get("--owner").unwrap_or_default(),
        kept: Mutex::new(None),
        turn: AtomicU64::new(0),
        order: AtomicU64::new(1),
        trail: Mutex::new(VecDeque::new()),
        record: Mutex::new(None),
        under: Mutex::new(0.5),
        seen: Mutex::new(VecDeque::new()),
        street: Mutex::new(None),
        traffic: Mutex::new((Vec::new(), None, VecDeque::new())),
        doing: Mutex::new(String::new()),
        busy: std::sync::atomic::AtomicBool::new(false),
        placed: at.is_some(),
    });
    // `--stand-in 1`: it plays the owner's part in the kit's self-check, so the world stays its own.
    let stand_in = get("--stand-in").is_some();
    let log: net::Log = Arc::new(|line: &str| println!("{line}"));
    {
        let (shared, live) = (Arc::clone(&shared), Arc::clone(&live));
        std::thread::spawn(move || net::run(shared, live, log));
    }
    {
        let bot = Arc::clone(&bot);
        std::thread::spawn(move || {
            let mut last = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(33));
                let dt = last.elapsed().as_secs_f32().min(0.25);
                last = Instant::now();
                bot.step(dt);
            }
        });
    }
    let started = Instant::now();
    let mut queue: VecDeque<String> = args.windows(2).filter(|w| w[0] == "--do").map(|w| w[1].clone()).collect();
    let char = get("--char").unwrap_or_else(|| "Пётр:Соседов:1994-05-12:m".into());
    let mut made: Option<Instant> = None;
    let (mut host_since, mut tables) = (None::<Instant>, false);
    let mut next_status = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if seconds.is_some_and(|s| started.elapsed() > Duration::from_secs(s)) {
            break;
        }
        game_stand_in(&bot);
        if rp::needs_char() && made.is_none_or(|at| at.elapsed() > Duration::from_secs(10)) {
            made = Some(Instant::now());
            let p: Vec<&str> = char.split(':').collect();
            let f = |i: usize| p.get(i).copied().unwrap_or_default().to_string();
            let fields = vec![("first_name".into(), f(0)), ("last_name".into(), f(1)), ("born".into(), f(2)), ("sex".into(), f(3))];
            say(&format!("создаю персонажа: {:?}", rp::order("rp_char_create", &fields, "char", Instant::now())));
        }
        // The world (its clock, its street) is the owner's to give, not this player's: first in the
        // lobby, it goes out and in again once the owner is there.
        let status = shared.status();
        let giving = bot.street.lock().is_ok_and(|s| s.is_some());
        let host = !stand_in && !giving && !bot.busy.load(Ordering::Relaxed) && status.connected && (status.role == "host" || shared.promoted()) && !shared.peers().is_empty();
        match (host, host_since) {
            (false, _) => host_since = None,
            (true, None) => host_since = Some(Instant::now()),
            (true, Some(at)) if at.elapsed() > Duration::from_secs(3) => {
                say("вы пришли: отдаю вам роль хозяина мира (перезахожу)");
                shared.ask(Command::JoinCode("ONLINE".into()));
                host_since = Some(Instant::now() + Duration::from_secs(20));
            }
            _ => {}
        }
        if !tables && !places::all().is_empty() {
            tables = true;
            let mut t = String::from("id\tkind\tname\tx\ty\tz\tradius\n");
            for p in places::all() {
                t.push_str(&format!("{}\t{}\t{}\t{:.2}\t{:.2}\t{}\t{:.1}\n", p.id, p.kind, p.name.replace('\t', " "), p.at[0], p.at[1], p.z.map(|z| format!("{z:.2}")).unwrap_or_default(), p.radius));
            }
            write(dir.join("places.tsv"), &t);
            say(&format!("мест на сервере: {}", places::all().len()));
        }
        let orders = dir.join("orders.txt");
        queue.extend(take_orders(&orders));
        let ready = status.connected && rp::has_char();
        if let Some(line) = queue.pop_front_if(|l| ready || l == "quit" || l.starts_with("net")) {
            if line == "quit" {
                break;
            }
            // Whatever moves it ends its emote, as a step ends the player's own in the game.
            if !["net", "rec", "save", "say", "street", "emote", "stay", "quit"].contains(&line.split_whitespace().next().unwrap_or_default())
                && emotes::of(&bot.shared.self_uid()).is_some()
            {
                rp::send_soon("emote_stop", json!({}));
            }
            let instant = ["net", "rec", "save", "say", "car", "hit", "up", "street", "emote"].contains(&line.split_whitespace().next().unwrap_or_default());
            let turn = if instant { bot.turn.load(Ordering::Relaxed) } else { bot.turn.fetch_add(1, Ordering::Relaxed) + 1 };
            say(&format!("> {line}"));
            if !instant && let Ok(mut d) = bot.doing.lock() {
                *d = line.clone();
            }
            let bot = Arc::clone(&bot);
            std::thread::spawn(move || {
                let long = !instant;
                if long {
                    bot.busy.store(true, Ordering::Relaxed);
                }
                let result = bot.run(turn, &line);
                if long && bot.turn.load(Ordering::Relaxed) == turn {
                    bot.busy.store(false, Ordering::Relaxed);
                }
                match result {
                    Ok(()) => say(&format!("готово: {line}")),
                    Err(e) => say(&format!("НЕ ВЫШЛО: {line}: {e}")),
                }
            });
        }
        if Instant::now() >= next_status {
            next_status = Instant::now() + Duration::from_millis(500);
            write(dir.join("status.txt"), &bot.status());
        }
    }
    shared.ask(Command::Leave);
    std::thread::sleep(Duration::from_millis(800));
    write(dir.join("status.txt"), "connected=0\n");
    say("вышел");
}

/// What the game's fiber would take from the mod and say done: the entry, the money.
fn game_stand_in(bot: &Bot) {
    use kerosene_multi::progress;
    // In the world: with no game to say so, no position would be sent on an RP server (`crate::entry`).
    kerosene_multi::entry::frame(true, Instant::now());
    if let Some(kept) = progress::take_restore() {
        if let Some(p) = kept.pos {
            bot.put((p, kept.heading.unwrap_or(0.0)));
        }
        progress::restored();
    }
    let _ = progress::take_strip();
    if progress::take_want_spawn() {
        progress::ask_spawn();
    }
    if let Some(at) = progress::take_spawn_to() {
        if !bot.placed {
            bot.put(([at.x, at.y, at.z.unwrap_or(10.0)], 0.0));
        }
        progress::restored();
    }
    if let Some(target) = kerosene_multi::money::take_apply(Instant::now()) {
        kerosene_multi::money::applied(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_met_stays_the_owner_in_a_crowd() {
        let (t, mut kept) = (Instant::now(), None);
        assert_eq!(whose(&mut kept, &[], "", t), None);
        assert_eq!(whose(&mut kept, &[("p_own", "Иван Петров")], "", t), Some(0));
        // A crowd comes, in any order.
        let crowd = [("p_b1", "Рабочий Первый"), ("p_b2", "Рабочий Второй"), ("p_own", "Иван Петров")];
        assert_eq!(whose(&mut kept, &crowd, "", t), Some(2));
        // Out for a moment (a loading screen): nobody else instead; gone for good: the next one.
        assert_eq!(whose(&mut kept, &crowd[..2], "", t + Duration::from_secs(60)), None);
        assert_eq!(whose(&mut kept, &crowd[..2], "", t + LEFT), Some(0));
        // The one named, and nobody but them.
        assert_eq!(whose(&mut kept, &crowd, "Иван Петров", t), Some(2));
        assert_eq!(whose(&mut kept, &crowd[..2], "Иван Петров", t), None);
    }

    #[test]
    fn it_walks_up_to_the_owner_and_stops_beside_them() {
        let owner = [10.0, 20.0, 31.0];
        let mut pose = ([0.0, 0.0, 30.0], 0.0);
        for _ in 0..1_000 {
            pose = walk(pose, owner, 2.0, 0.05);
        }
        assert!((distance(pose.0, owner) - 2.0).abs() < 0.05, "{pose:?}");
        assert!((pose.0[2] - 31.0).abs() < 0.3, "{pose:?}");
        assert!((pose.1 - towards(pose.0, owner)).abs() < 0.01);
    }

    #[test]
    fn no_order_is_lost_while_the_file_is_read() {
        use std::io::Write;
        let file = std::env::temp_dir().join(format!("neighbour-orders-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let from = file.clone();
        // As the kit's scripts write: opened, one line added, closed; tried again when it is held.
        let writer = std::thread::spawn(move || {
            for i in 0..400 {
                while std::fs::OpenOptions::new().append(true).create(true).open(&from).and_then(|mut f| f.write_all(format!("walk {i}\n").as_bytes())).is_err() {
                    std::thread::yield_now();
                }
            }
        });
        let (mut got, end) = (Vec::new(), Instant::now() + Duration::from_secs(20));
        while got.len() < 400 && Instant::now() < end {
            got.extend(take_orders(&file));
        }
        writer.join().unwrap();
        got.extend(take_orders(&file));
        assert_eq!(got, (0..400).map(|i| format!("walk {i}")).collect::<Vec<_>>());
    }

    #[test]
    fn a_parked_car_is_before_the_owner_and_side_on() {
        let owner = ([10.0, 20.0, 3.0], 0.0);
        let (p, h) = parked(owner, 15.0);
        assert!((distance(p, owner.0) - 15.0).abs() < 1e-3 && (p[2] - 3.0).abs() < 1e-3);
        let (f, g) = (forward(owner.1), forward(h));
        assert!((f[0] * g[0] + f[1] * g[1]).abs() < 1e-3);
        assert!(((p[0] - 10.0) * f[0] + (p[1] - 20.0) * f[1] - 15.0).abs() < 1e-3);
    }

    #[test]
    fn a_file_name_stays_in_its_folder() {
        assert_eq!(file_name("..\\..\\x/y"), "xy");
        assert_eq!(file_name("дорога-1"), "дорога-1");
        assert_eq!(file_name(""), "road");
    }
}
