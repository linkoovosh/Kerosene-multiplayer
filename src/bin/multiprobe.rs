//! The mod's network half without the game: connect, create or join a lobby,
//! relay a fake ped, and print what arrives.
//!
//! ```text
//! multiprobe --create --seconds 30
//! multiprobe --create --public       # a listed lobby, no code
//! multiprobe --join ABC123 --seconds 30
//! multiprobe --room public::... --seconds 30   # a lobby from the list
//! multiprobe --join ABC123 --bot     # a virtual player walking round you
//! multiprobe --create --bot --drive  # a fake host that is in a car
//! multiprobe --room public::... --bot --drive --car infernus   # in that car
//! multiprobe --room public::... --bot --drive --away 25   # a lap 25 m out
//! multiprobe --join ABC123 --bot --drive --siren --wanted 3 --police   # a chase
//! ```
//!
//! LinkoArts: `--wanted N` gives the bot N stars, `--siren` puts its car in a police car's state
//! (siren on, driver's door open, a broken window, a dented body), and `--police` sends a police
//! car and an officer beside it on the packet of the bot's spawns, as a wanted player's game does.
//!
//! `--bot` is the one that spares a second game: it joins the lobby the game
//! created, watches where the game's player is in the relay, and walks a ped in
//! a circle around them. One game, one tiny command, a moving remote player.
//!
//! With `--drive` the ped is reported sitting in a car.  Without `--car` the
//! car's model is the one the game's own player was last seen in, so the model
//! is one this build certainly has -- a name invented here may not exist and
//! the game would then have no car to draw.
//!
//! It is what the integration test drives, and it runs both natively (OpenSSL)
//! and under Wine (the SChannel path the game will use).

use std::sync::Arc;
use std::time::{Duration, Instant};

use kerosene_multi::config::Config;
use kerosene_multi::entities;
use kerosene_multi::live::Live;
use kerosene_multi::model;
use kerosene_multi::net;
use kerosene_multi::proto::{Gun, Ride};
use kerosene_multi::share::{Local, Shared};

/// Where the virtual player walks: a slow circle round `centre`, always facing
/// it, so the ped is in plain sight from wherever the game's player looks.
/// A lap around `centre` at `radius` metres.  The radius is the caller's: at
/// three metres the ped walks through the player's own capsule, which reads as
/// the double stuttering inside them, so a test that watches from a distance
/// asks for more.
/// Radians per second of the bot's lap: one lap in about ten seconds.
const TURN: f32 = 0.6;

/// A lap at a given angular speed, so the ped crosses at the pace the caller
/// wants: a walk, a run or a sprint, for the mod's `gait`.
fn orbit_at(centre: [f32; 3], t: f32, radius: f32, turn: f32) -> ([f32; 3], f32) {
    let angle = t * turn;
    let (cos, sin) = (angle.cos(), angle.sin());
    (
        [centre[0] + cos * radius, centre[1] + sin * radius, centre[2]],
        // The engine's heading, in radians, with forward `(-sin h, cos h)`:
        // Kerosene's own `headingTo` is `atan2(-dx, dy)`, and `animals.cpp`
        // pushes a pounce along `(-sin h, cos h)`.  This lap's velocity is
        // `(-sin, cos)` times the radius, so the heading is the angle itself --
        // getting the sign wrong is what made the ped turn on the spot.
        angle.rem_euclid(std::f32::consts::TAU),
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // LinkoArts: what the probe says is loaded (a server wants Multi.asi among them): `--modules
    // a,b,c`, else the launcher's plain set.
    let stand_in = args
        .windows(2)
        .find(|w| w[0] == "--modules")
        .map(|w| w[1].split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_else(|| vec!["ViceHook.dll".to_string(), "Kerosene.asi".to_string(), "Multi.asi".to_string()]);
    kerosene_multi::modules::stand_in(stand_in);
    println!("probe: modules {}", kerosene_multi::modules::now().to_json());
    let mut cfg = Config::default();
    let mut seconds = 25u64;
    let mut code: Option<String> = None;
    let mut name = String::new();
    let mut bot = false;
    let mut drive = false;
    let mut car: Option<String> = None;
    // How far the bot keeps from the game's player: three metres is the default
    // and walks through them; more is for watching without being walked into.
    let mut away = 3.0f32;
    // Metres per second along the lap; the default is the old angular speed.
    let mut speed = 0.0f32;
    // LinkoArts: a settings file read again every second, as the game's mod does, to see what
    // an edit of it does to a session (`--settings path`).
    let mut settings: Option<std::path::PathBuf> = None;
    // LinkoArts: a passenger of another player's car (`--seat <driver's name>:<seat>`).
    let mut seat: Option<kerosene_multi::proto::Seat> = None;
    // LinkoArts: the bot's stars, its car's state and the police around it.
    let mut wanted = 0u8;
    let mut siren = false;
    let mut police = false;
    // LinkoArts: the car stands where it first stopped and drives its lap only while the game's
    // player sits in it, so they can walk up and get in (`--park`).
    let mut park = false;
    // LinkoArts: a line of the lobby chat, sent once connected and once more two seconds later
    // (the second is refused as a repeat), and the channel (`--say TEXT`, `--near`).
    // LinkoArts: the progress kept on the server: the probe stands in for the game (what the server
    // kept is printed and taken as put back; snapshots of the bot go out), and leaves the lobby 3 s
    // before the end, so the last one goes out on leaving (`--progress`).
    let mut keep_progress = false;
    let mut home_spawn = false;
    // LinkoArts: the game's money follows the server's (`crate::money`): the probe holds what it is
    // set to and spends this much 3 s later (`--spend N`, with --progress).
    let mut spend: i64 = 0;
    // LinkoArts: an RP server (`crate::rp`): `[rp]` of status.ini, the names over heads and the
    // jail are printed as they change; `--down` stands in for the game's death 4 s after joining
    // (the server is told `downed {}`), and a revive or a hospital is taken as done.
    let mut down = false;
    let still = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // `--rp CMD[:k=v,k=v]` (again for more): the build's RP orders in turn, 3 s apart from 4 s after
    // joining; `down` (the game's death) and `wait` are steps too; `@peer` is the first other
    // player's uid, `@offer` the offer waiting.
    let mut rp_steps: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut rp_next: Option<Instant> = None;
    let mut rp_n = 0u32;
    let mut rp_since: Option<Instant> = None;
    // What was printed last: the character, the life, the jail, the offer, the knockout's end.
    let mut rp_said: (String, String, Option<bool>, String, String) = Default::default();
    let mut chat_seen = 0u64;
    let mut rp_last = String::new();
    let mut tags_last = String::new();
    // LinkoArts: purchases of the Home menu, in turn once signed in (`--buy ITEM[:ARG]`, again
    // for more), checked as F10's order is; the probe stands in for the game: each grant is taken
    // once and said done. Lines: `probe: buy ok item=… arg=… grant=…`, `probe: buy error <code>`.
    let mut buys: Vec<(String, String)> = Vec::new();
    // LinkoArts: an admin's panel (`--admin`): once signed in as an admin the lists are asked for
    // and the panel's section of `status.ini` is printed as it comes; `--admin-do CMD:UID[:ARG]`
    // sends one of its actions after that (`probe: admin …` lines).
    let mut admin = false;
    let mut admin_do: Option<(String, String, String)> = None;
    let mut say: Option<String> = None;
    let mut near = false;
    // LinkoArts: `--say-ch CH`: the channel of `--say` (an RP server's say, shout, whisper, me, do,
    // try, ooc); lines heard are printed `probe: chat ch=… name=… line=… ok=…`.
    let mut say_ch: Option<String> = None;
    // LinkoArts: an RP server's steps by name (server-scale's prerelease -Rp): `--rp-char
    // First:Last:YYYY-MM-DD:m|f` (made when the account has none), `--give-cash UID:N`,
    // `--transfer PASSPORT:N`, `--revive UID`, `--hospital`, `--medic-call` (as `--rp` steps;
    // UID may be `@peer`), `--accept-offers`. Lines: `probe: char …`, `probe: life …`,
    // `probe: jail …`, `probe: offer …`.
    let mut accept_offers = false;
    let mut watch = false;
    let mut rp_char: Option<String> = None;
    // LinkoArts: `--load`: the RP's share of the game's fiber without the game, on the server's
    // data as it comes: a thread does the RP's calls of a fiber's pass 60 times a second (the
    // places, the fires, the marks every 500 ms, the ranks over the others, …) and `status.ini`'s
    // `[rp]` four times a second (the network thread's, holding the RP's locks the fiber waits on);
    // every 5 s a line `probe: load: …` as the game's `load:`.
    let mut load = false;
    let mut at: Option<[f32; 3]> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let mut value = || {
            i += 1;
            args.get(i).cloned().unwrap_or_default()
        };
        match arg {
            "--create" => code = None,
            "--public" => cfg.lobby_public = true,
            "--join" => {
                let c = value();
                cfg.lobby_code = c.to_ascii_uppercase();
                code = Some(cfg.lobby_code.clone());
            }
            // A listed lobby, by the id the list shows (its node, if you know
            // it, is `--node`).
            "--room" => {
                let room = value();
                cfg.lobby_room = room.clone();
                code = Some(room);
            }
            "--bot" | "--dummy" => bot = true,
            // Report a car around the ped, so the sync check sees a player in
            // one without a game driving anything.
            "--drive" => drive = true,
            // Which car the bot is in, by model name (or 0x.. key): the car's
            // model must be one the game has, so the default mirrors the game.
            "--car" => {
                drive = true;
                car = Some(value());
            }
            "--away" => away = value().parse().unwrap_or(away).clamp(1.0, 500.0),
            // How fast the ped crosses: 1.5 walks, 4.5 runs, 7 sprints.
            "--speed" => speed = value().parse::<f32>().unwrap_or(0.0).clamp(0.0, 30.0),
            "--name" => name = value(),
            "--seconds" => seconds = value().parse().unwrap_or(seconds),
            "--nodes" => cfg.nodes_url = value(),
            "--node" => cfg.node_id = value(),
            "--hz" => cfg.sync_hz = value().parse().unwrap_or(cfg.sync_hz).clamp(1, 30),
            "--settings" => settings = Some(value().into()),
            "--seat" => {
                let v = value();
                let (o, n) = v.rsplit_once(':').unwrap_or((v.as_str(), "0"));
                seat = Some(kerosene_multi::proto::Seat { o: o.to_owned(), s: n.parse().unwrap_or(0) });
            }
            "--wanted" => wanted = value().parse::<u8>().unwrap_or(0).min(5),
            "--siren" => siren = true,
            "--police" => police = true,
            "--park" => park = true,
            "--say" => say = Some(value()),
            "--progress" => keep_progress = true,
            // Home's «Точка появления», asked once 4 s after joining (with --progress).
            "--spawn-point" => home_spawn = true,
            "--spend" => spend = value().parse().unwrap_or(0),
            "--down" => down = true,
            "--modules" => {
                let _ = value();
            }
            "--still" => still.store(true, std::sync::atomic::Ordering::Relaxed),
            // LinkoArts: `--at x,y[,z]`: where the probe stands (`--still`) or circles, instead of
            // (100, 200) — in the water there (21.12: a mechanic's call from it could not be served).
            "--at" => at = at_of(&value()).or(at),
            "--rp" => rp_steps.push_back(value()),
            "--admin" => admin = true,
            "--admin-do" => {
                admin = true;
                let v = value();
                let mut parts = v.splitn(3, ':');
                let (cmd, uid, arg) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                admin_do = Some((cmd.to_string(), uid.to_string(), arg.to_string()));
            }
            "--buy" => {
                let v = value();
                let (item, arg) = v.split_once(':').unwrap_or((v.as_str(), ""));
                buys.push((item.to_string(), arg.to_string()));
            }
            "--near" => near = true,
            // LinkoArts: the others drawn as the game would (`crate::glide`, 60 frames a second),
            // and at the end how smoothly: `probe: watch NAME …`.
            "--watch" => watch = true,
            "--say-ch" => say_ch = Some(value()),
            "--rp-char" => rp_char = Some(value()),
            "--accept-offers" => accept_offers = true,
            "--load" => load = true,
            "--give-cash" => {
                let v = value();
                let (to, n) = v.rsplit_once(':').unwrap_or((v.as_str(), "0"));
                rp_steps.push_back(format!("rp_give_cash:to={to},amount={n}"));
            }
            "--transfer" => {
                let v = value();
                let (to, n) = v.split_once(':').unwrap_or((v.as_str(), "0"));
                rp_steps.push_back(format!("rp_transfer:to_passport={to},amount={n}"));
            }
            "--revive" => rp_steps.push_back(format!("rp_revive:uid={}", value())),
            "--hospital" => rp_steps.push_back("rp_hospital".into()),
            "--medic-call" => rp_steps.push_back("rp_medic".into()),
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    if bot && name.is_empty() {
        name = "bot".into();
    }
    cfg.name = name;
    // The mod ships off and waits for its switch; a probe asked for on the
    // command line is that switch.
    cfg.enabled = true;

    println!(
        "probe: starting game={} nodes={} lobby_code={} sync_hz={} bot={}",
        cfg.game_id,
        cfg.nodes_url,
        if !cfg.lobby_room.is_empty() {
            cfg.lobby_room.as_str()
        } else if code.is_some() {
            cfg.lobby_code.as_str()
        } else if cfg.lobby_public {
            "(create, public)"
        } else {
            "(create)"
        },
        cfg.sync_hz,
        if bot { 1 } else { 0 }
    );
    if drive {
        match &car {
            Some(name) => println!("probe: in a car ({})", model::hex(model::key(name))),
            None => println!("probe: in the game player's own car, once one is seen"),
        }
    }
    if bot {
        println!(
            "probe: bot mode: walking {away} m around the game's player; ctrl-c to stop"
        );
    }
    // A lap asked for at a speed turns at that speed over its own radius.
    let turn = if speed > 0.0 { speed / away } else { TURN };

    let shared = Arc::new(Shared::new());
    let started = Instant::now();
    if watch {
        let shared = Arc::clone(&shared);
        // (Its own figures a little before the probe ends.)
        let until = started + Duration::from_secs((seconds as u64).saturating_sub(2));
        std::thread::spawn(move || watch_others(&shared, until));
    }

    // A stand-in for the script fiber.  In bot mode the ped circles the first
    // other player the relay reports, which in the one-game setup is the game's
    // own player; while none has spoken it sends nothing at all, so the ped
    // appears beside you instead of flying there from an invented position.
    // The car model to report: the one given, else the last one the game's own
    // player was seen in (`--drive` without `--car`).
    let fixed = car.as_deref().map(model::key).filter(|key| *key != 0);
    let mirrored = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let fiber = Arc::clone(&shared);
    let seen_car = Arc::clone(&mirrored);
    let car_state = if siren {
        Ride { dr: 0b1, wb: 0b100, bh: Some(640), eh: Some(900), sr: true, pr: 0x5542_604E, ..Ride::default() }
    } else {
        Ride::default()
    };
    // Where the probe stands or circles (`--at`), else (100, 200, 30).
    let centre = at.unwrap_or([100.0, 200.0, 30.0]);
    // LinkoArts: where a parked bot stands and how far along its lap it has driven.
    let mut anchor: Option<[f32; 3]> = None;
    let mut ridden = 0.0f32;
    let mut tick = Instant::now();
    std::thread::spawn(move || loop {
        let mut t = started.elapsed().as_secs_f32();
        let step = tick.elapsed().as_secs_f32();
        tick = Instant::now();
        if drive
            && fixed.is_none()
            && let Some((_, peer)) = fiber.peers().first()
            && let Some(ride) = peer.vehicle
            && ride.m != 0
            && seen_car.swap(ride.m, std::sync::atomic::Ordering::Relaxed) != ride.m
        {
            println!("probe: the game's player is in 0x{:016X}, driving one", ride.m);
        }
        let first = fiber.peers().first().map(|(_, peer)| (peer.p, peer.seat.is_some()));
        if park && let Some((p, seated)) = first {
            if anchor.is_none() {
                anchor = Some(p);
                println!("probe: parked {away} m from the game's player; press F at the car to get in");
            }
            if seated {
                ridden += step;
            }
            t = ridden;
        }
        let pose = match (bot, first.map(|(p, _)| anchor.filter(|_| park).unwrap_or(p))) {
            (true, Some(centre)) => Some(orbit_at(centre, t, away, turn)),
            (true, None) => None,
            // LinkoArts: `--still`: standing at the circle's middle (two probes side by side, for
            // the RP's «within 3 m»).
            (false, _) if still.load(std::sync::atomic::Ordering::Relaxed) => Some((centre, 0.0)),
            (false, _) => Some((
                [centre[0] + 5.0 * t.cos(), centre[1] + 5.0 * t.sin(), centre[2]],
                t % std::f32::consts::TAU,
            )),
        };
        let mirrored_car = mirrored.load(std::sync::atomic::Ordering::Relaxed);
        let vehicle = pose.filter(|_| drive).map(|(p, h)| Ride {
            m: fixed.unwrap_or(if mirrored_car != 0 {
                mirrored_car
            } else {
                model::key("banshee")
            }),
            // Four metres ahead of the ped, along the engine's forward
            // `(-sin h, cos h)`, pointing the way it faces.
            p: [p[0] - 4.0 * h.sin(), p[1] + 4.0 * h.cos(), p[2]],
            h,
            ..car_state
        });
        // LinkoArts: the police a wanted player's game sends: a car with its siren on and an
        // officer, a few metres behind the bot.
        fiber.set_local_spawns(pose.filter(|_| police).map(|(p, h)| {
            let mut car = entities::Seen::vehicle(model::key("banshee"), [p[0] + 8.0 * h.sin(), p[1] - 8.0 * h.cos(), p[2]], h);
            car.f = entities::POLICE | entities::SIREN;
            car.d = model::key("s_m_x_kc_policeambient_00");
            car.pr = 0x5542_604E;
            let mut officer = entities::Seen::ped(model::key("s_m_x_kc_policeambient_00"), [p[0] + 6.0, p[1], p[2]], h);
            officer.f = entities::POLICE;
            officer.hp = 200;
            vec![car, officer]
        }));
        fiber.set_local(pose.map(|(p, h)| Local {
            p,
            h,
            hp: 200,
            alive: true,
            at: Instant::now(),
            vehicle: if seat.is_some() { None } else { vehicle },
            gun: Gun { wl: wanted, ..Gun::default() },
            model: 0,
            seat: seat.clone(),
        }));
        std::thread::sleep(Duration::from_millis(50));
    });

    let log: net::Log = Arc::new(|line: &str| println!("{line}"));
    let netted = Arc::clone(&shared);
    // No files: the probe keeps the settings it was started with (the mod's own
    // ones belong to the game, not to this process).
    let live = Arc::new(match &settings {
        Some(path) => {
            let status = path.with_file_name("status.ini");
            Live::new(path.clone(), status, cfg.clone())
        }
        None => Live::new(std::path::PathBuf::new(), std::path::PathBuf::new(), cfg.clone()),
    });
    if let Some(dir) = settings.as_ref().and_then(|p| p.parent()) {
        // LinkoArts: the RP pack beside the settings, as the game's mod reads it from mods\Multi.
        kerosene_multi::pack::set_dir(dir);
    }
    if settings.is_some() {
        live.reload();
        // `--join` wins over the file's `lobby_code` (empty in a fresh probe folder).
        if let Some(code) = code.clone() {
            shared.ask(kerosene_multi::share::Command::JoinCode(code));
        }
        let watched = Arc::clone(&live);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(1000));
            if watched.reload() {
                println!("probe: settings.ini changed (version {})", watched.version());
            }
        });
    }
    std::thread::spawn(move || net::run(netted, live, log));
    if load {
        let watched = Arc::clone(&shared);
        std::thread::spawn(move || rp_load(&watched));
    }

    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut last = String::new();
    let mut world_line = String::new();
    let mut seen_peer = false;
    // LinkoArts: what a LinkoArts server said of the account, as `status.ini` has it.
    let mut account_last = String::new();
    // LinkoArts: the chat and the notices, as `status.ini` has them.
    let mut chat_last = String::new();
    let mut said: Vec<Instant> = Vec::new();
    let mut left_lobby = false;
    let mut joined_at: Option<Instant> = None;
    let mut money_have: Option<(i64, Instant)> = None;
    let mut next_buy = Instant::now();
    let mut grants_seen: Vec<String> = Vec::new();
    let mut tried_no_mark = false;
    let mut buy_answer = String::new();
    let buying = !buys.is_empty();
    let mut admin_asked = false;
    let mut admin_seen = String::new();
    while Instant::now() < deadline {
        let status = shared.status();
        if admin && status.connected && status.account.signed.as_ref().is_some_and(|s| s.role == "admin") {
            if !admin_asked {
                admin_asked = true;
                println!("probe: admin: asking for the players and the reports");
                shared.ask_account(kerosene_multi::share::AccountAsk::AdminRefresh);
            }
            let text = kerosene_multi::admin::status_text(true);
            if text != admin_seen {
                admin_seen = text.clone();
                for line in text.lines() {
                    println!("probe: admin {line}");
                }
                if let Some((cmd, uid, arg)) = admin_do.take_if(|_| !text.contains("players_at=\n")) {
                    let warn = if cmd == "warn" { "Проверка multiprobe" } else { "" };
                    match kerosene_multi::admin::payload(&cmd, &uid, &arg, warn) {
                        Ok(payload) => {
                            println!("probe: admin do {cmd} {uid} {arg}");
                            shared.ask_account(kerosene_multi::share::AccountAsk::AdminDo { id: "501".into(), payload });
                        }
                        Err(code) => println!("probe: admin do refused here: {code}"),
                    }
                }
            }
        }
        if buying {
            use kerosene_multi::perks;
            // The game's half: in the world; the map's mark as the next purchase needs it.
            let mark = buys.first().is_some_and(|(item, _)| item == perks::TELEPORT_WAYPOINT) && tried_no_mark;
            perks::set_world(true, mark.then_some([10.0, 20.0, 0.0]));
            while let Some(grant) = perks::take() {
                let again = grants_seen.contains(&grant.grant);
                println!(
                    "probe: buy ok item={} arg={} grant={} act={:?}{}",
                    grant.item,
                    grant.arg,
                    grant.grant,
                    grant.act,
                    if again { " (AGAIN!)" } else { "" }
                );
                grants_seen.push(grant.grant.clone());
                perks::finished(&grant, Ok(()));
            }
            // The server's refusals of a purchase (`<id>:buy:error:<code>`).
            if status.account.answer != buy_answer {
                buy_answer = status.account.answer.clone();
                if let Some(code) = buy_answer.split(":buy:error:").nth(1) {
                    println!("probe: buy error {code}");
                }
            }
            if status.connected
                && status.account.signed.is_some()
                && Instant::now() >= next_buy
                && !status.account.waiting.iter().any(|(_, op)| op == "buy")
                && let Some((item, arg)) = buys.first().cloned()
            {
                if item == perks::TELEPORT_WAYPOINT && !tried_no_mark {
                    // First without a mark: refused here, nothing paid; then with one.
                    tried_no_mark = true;
                    perks::set_world(true, None);
                } else {
                    buys.remove(0);
                }
                match kerosene_multi::shop::check_buy(&status.account, true, &item, &arg) {
                    Ok(()) => {
                        let id = format!("{}", 100 + grants_seen.len() + buys.len());
                        shared.ask_account(kerosene_multi::share::AccountAsk::Buy { id, item, arg, save: false });
                    }
                    Err(code) => println!("probe: buy error {code}"),
                }
                next_buy = Instant::now() + Duration::from_millis(3500);
            }
        }
        if keep_progress {
            use kerosene_multi::progress;
            if let Some(kept) = progress::take_restore() {
                println!("probe: progress put back: {}", kept.value());
                progress::restored();
            }
            if progress::take_strip() {
                println!("probe: first entry: single player's weapons taken off");
            }
            if let Some(target) = kerosene_multi::money::take_apply(Instant::now()) {
                println!("probe: money set to the server's ${target}");
                kerosene_multi::money::applied(target);
                money_have = Some((target, Instant::now()));
            }
            if spend > 0
                && let Some((have, at)) = money_have
                && at.elapsed() > Duration::from_secs(3)
            {
                println!("probe: spent ${spend} in the game: {:?}", kerosene_multi::money::observe(have - spend));
                spend = 0;
            }
            if progress::take_want_spawn() {
                println!("probe: nothing kept: asking for the spawn point ({:?})", progress::spawn().map(|s| s.name));
                progress::ask_spawn();
            }
            if let Some(at) = progress::take_spawn_to() {
                println!("probe: spawn teleport x={:.1} y={:.1} z={:?}", at.x, at.y, at.z);
                progress::restored();
            }
            if status.connected && joined_at.is_none() {
                joined_at = Some(Instant::now());
            }
            if home_spawn && joined_at.is_some_and(|at| at.elapsed() > Duration::from_secs(4)) {
                home_spawn = false;
                println!("probe: Home's «Точка появления»: {:?}", progress::ask_spawn_home(Instant::now()));
            }
            if status.connected && let Some(local) = shared.local() {
                let snapshot = progress::Progress {
                    pos: Some(local.p),
                    heading: Some(local.h),
                    health: Some(local.hp),
                    armor: Some(25),
                    weapons: vec![progress::Weapon { id: 0x7D03_1916, ammo: 48 }],
                    current: 0x7D03_1916,
                    lead: None,
                };
                progress::set_snapshot(snapshot, Instant::now());
            }
            if !left_lobby && deadline.saturating_duration_since(Instant::now()) < Duration::from_secs(3) {
                left_lobby = true;
                println!("probe: leaving the lobby (the progress goes out first)");
                shared.ask(kerosene_multi::share::Command::Leave);
            }
        }
        if let Some(text) = &say
            && status.connected
            && said.len() < 2
            && said.last().is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            let ch = say_ch.as_deref().unwrap_or(if near { "near" } else { "all" });
            println!("probe: chat send {ch} {text:?}: {:?}", kerosene_multi::chat::send(ch, text));
            said.push(Instant::now());
        }
        let chat = kerosene_multi::chat::status_text(status.connected);
        for block in chat.split("[chat_line]\n").skip(1) {
            let block = block.split("\n[").next().unwrap_or_default();
            let get = |k: &str| block.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or_default();
            let n = get("n").parse::<u64>().unwrap_or(0);
            if n > chat_seen {
                chat_seen = n;
                // The server's shown line («* Имя кивает») when it sends one, else the text.
                let shown = if get("line").is_empty() { get("text") } else { get("line") };
                println!("probe: chat ch={} name={} line={} ok={}", get("ch"), get("name"), shown, get("ok"));
            }
        }
        if chat != chat_last {
            for line in chat.lines().filter(|l| !chat_last.lines().any(|old| old == *l) || l.starts_with('[')) {
                println!("probe: chat {line}");
            }
            chat_last = chat;
        }
        // LinkoArts: an RP server.
        {
            use kerosene_multi::rp;
            if status.connected && joined_at.is_none() {
                joined_at = Some(Instant::now());
            }
            if down && joined_at.is_some_and(|at| at.elapsed() > Duration::from_secs(4)) {
                down = false;
                println!("probe: rp: health 0: knockout {}", rp::fell(Instant::now()));
            }
            // Signed in on an RP server: the steps start 4 s on (a character is made before a lobby).
            if rp::is_rp() && rp_since.is_none() {
                rp_since = Some(Instant::now());
            }
            if rp::is_rp() && !rp_steps.is_empty() && rp_since.is_some_and(|at| at.elapsed() > Duration::from_secs(4)) && rp_next.is_none_or(|at| Instant::now() >= at) {
                rp_next = Some(Instant::now() + Duration::from_secs(3));
                let step = rp_steps.pop_front().unwrap_or_default();
                let (cmd, args) = step.split_once(':').unwrap_or((step.as_str(), ""));
                let text = rp::status_text(Instant::now());
                let offer = text.split("[rp_offer]\nid=").nth(1).and_then(|t| t.lines().next()).unwrap_or_default().to_string();
                let peer = shared.peers().first().map(|(uid, _)| uid.clone()).unwrap_or_default();
                let fields: Vec<(String, String)> = args
                    .split(',')
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, v)| (k.to_string(), match v { "@peer" => peer.clone(), "@offer" => offer.clone(), v => v.to_string() }))
                    .collect();
                match cmd {
                    "wait" => {}
                    "down" => println!("probe: rp: health 0: knockout {}", rp::fell(Instant::now())),
                    _ => {
                        rp_n += 1;
                        let id = format!("p{rp_n}");
                        println!("probe: rp order {id} {cmd} {fields:?}: {:?}", rp::order(cmd, &fields, &id, Instant::now()));
                    }
                }
            }
            // `--rp-char`: the account's character, made when it has none.
            if rp::needs_char()
                && let Some(c) = rp_char.take()
            {
                let parts: Vec<&str> = c.split(':').collect();
                let get = |i: usize| parts.get(i).copied().unwrap_or_default().to_string();
                let fields = vec![("first_name".into(), get(0)), ("last_name".into(), get(1)), ("born".into(), get(2)), ("sex".into(), get(3))];
                println!("probe: char create: {:?}", rp::order("rp_char_create", &fields, "char", Instant::now()));
            }
            let text = rp::status_text(Instant::now());
            let key = |section: &str, k: &str| {
                text.split(&format!("[{section}]\n")).nth(1).and_then(|b| b.split("\n[").next()).and_then(|b| b.lines().find_map(|l| l.strip_prefix(&format!("{k}=")))).unwrap_or_default().to_string()
            };
            if !text.is_empty() {
                let char_line = format!("passport={} cash={} bank={}", key("rp", "passport"), key("rp", "cash"), key("rp", "bank"));
                if !key("rp", "passport").is_empty() && char_line != rp_said.0 {
                    println!("probe: char {char_line}");
                    rp_said.0 = char_line;
                }
                let end = key("rp", "life_end");
                let mut e = end.splitn(3, ':').skip(1);
                let life_line = format!("state={} end={} charged={}", key("rp", "life"), e.next().unwrap_or_default(), e.next().unwrap_or_default());
                if life_line != rp_said.1 || end != rp_said.4 {
                    println!("probe: life {life_line} left_s={} can_hospital={}", key("rp", "life_left_s"), key("rp", "can_hospital"));
                    rp_said.1 = life_line;
                    rp_said.4 = end;
                }
                let active = key("rp", "jail_left_s").parse::<u64>().unwrap_or(0) > 0;
                if Some(active) != rp_said.2 {
                    println!("probe: jail active={} left_s={} kind={} reason={}", u8::from(active), key("rp", "jail_left_s"), key("rp", "jail_kind"), key("rp", "jail_reason"));
                    rp_said.2 = Some(active);
                }
                let offer = key("rp_offer", "id");
                if !offer.is_empty() && offer != rp_said.3 {
                    rp_said.3 = offer.clone();
                    println!("probe: offer id={offer} kind={} from={} amount={}", key("rp_offer", "kind"), key("rp_offer", "from"), key("rp_offer", "amount"));
                    if accept_offers {
                        let fields = vec![("offer".to_string(), offer.clone()), ("yes".to_string(), "1".to_string())];
                        println!("probe: offer {offer} accepted: {:?}", rp::order("rp_offer_answer", &fields, &format!("offer{offer}"), Instant::now()));
                    }
                }
            }
            if rp::take_raise() {
                println!("probe: rp: raised");
            }
            if let Some(p) = rp::take_hospital() {
                println!("probe: rp: hospital at x={:.1} y={:.1} z={:.1}", p[0], p[1], p[2]);
            }
            let text = rp::status_text(Instant::now());
            // The seconds left tick every second: a line when anything else changes.
            let shape: String = text.lines().map(|l| if l.contains("left_s=") { l.split('=').next().unwrap_or_default().to_string() } else { l.to_string() }).collect::<Vec<_>>().join(";");
            if shape != rp_last {
                for line in text.lines() {
                    println!("probe: rp {line}");
                }
                rp_last = shape;
            }
            let tags = shared.peers().iter().filter_map(|(uid, _)| rp::tag_of(uid).map(|t| format!("{} -> {t}", &uid[..uid.len().min(8)]))).collect::<Vec<_>>().join(", ");
            if tags != tags_last {
                println!("probe: rp tags: {tags}");
                tags_last = tags;
            }
        }
        let peers = shared.peers();
        let account = kerosene_multi::account::status_text(&status.account);
        if account != account_last {
            for line in account.lines() {
                println!("probe: account {line}");
            }
            account_last = account;
        }
        let line = format!(
            "probe: connected={} node={} code={} room={} ping={} peers={} players={}",
            status.connected,
            status.node,
            if status.code.is_empty() { "-" } else { status.code.as_str() },
            if status.room.is_empty() { "-" } else { status.room.as_str() },
            status.ping_ms,
            peers.len(),
            status.players.join(",")
        );
        if line != last || !peers.is_empty() {
            println!("{line}");
            last = line.clone();
        }
        for (uid, peer) in &peers {
            seen_peer = true;
            println!(
                "probe: peer uid={uid} name={} p=({:.1},{:.1},{:.1}) h={:.2} hp={} alive={} stars={} ride={}",
                peer.name,
                peer.p[0],
                peer.p[1],
                peer.p[2],
                peer.h,
                peer.hp,
                peer.alive,
                peer.gun.wl,
                peer.vehicle
                    .map(|ride| format!(
                        "0x{:016X}@({:.1},{:.1},{:.1}) doors={:06b} torn={:06b} windows={:08b} body={:?} engine={:?} siren={} wreck={} version=0x{:08X}",
                        ride.m, ride.p[0], ride.p[1], ride.p[2], ride.dr, ride.db, ride.wb, ride.bh, ride.eh, ride.sr, ride.dd, ride.pr
                    ))
                    .or_else(|| peer.seat.as_ref().map(|s| format!("passenger of {} seat {}", s.o, s.s)))
                    .unwrap_or_else(|| "-".into())
            );
        }
        // The host's own street, as its packets describe it: the model keys it
        // reads with GET_ENTITY_MODEL, which are the ones this client is asked
        // to stream in.
        if let Some(list) = shared.remotes() {
            let mut line = String::new();
            for seen in &list {
                let kind = if seen.k == entities::VEHICLE { "car" } else { "ped" };
                line.push_str(&format!(" {kind}:0x{:016X}", seen.m));
            }
            if line != world_line {
                world_line = line.clone();
                println!("probe: the host's world ({}):{line}", list.len());
            }
        }
        // LinkoArts: what the other players' games send of their spawns and their police.
        for (uid, kerosene_multi::share::Street { list, .. }) in shared.peer_spawns() {
            let police = list.iter().filter(|s| s.police()).count();
            let sirens = list.iter().filter(|s| s.f & entities::SIREN != 0).count();
            println!("probe: spawns of {uid}: {} ({police} police, {sirens} sirens on)", list.len());
        }
        std::thread::sleep(Duration::from_millis(500));
    }

    let status = shared.status();
    println!(
        "probe: done connected={} code={} room={} peers={} seen_peer={}",
        status.connected,
        status.code,
        status.room,
        shared.peers().len(),
        seen_peer
    );
}

/// LinkoArts: `--load`: the RP's calls of the game fiber's pass (`game::places_act`, `rp_act`,
/// `fire_act`, `ranks_act`, `ems_act`, `police_act`), 60 times a second, and `[rp]` of `status.ini`
/// four times a second; a line every 5 s. The game's own calls are not here: this is the mod's
/// share of a pass on the server's data, and how long the RP's locks are held for `status.ini`.
fn rp_load(shared: &Shared) {
    use kerosene_multi::{depts, fire, places, rp, rpcity, rpems, rppanel, rpranks};
    const EVERY: Duration = Duration::from_secs(5);
    let mut since = Instant::now();
    let (mut passes, mut total, mut worst) = (0u32, Duration::ZERO, Duration::ZERO);
    let (mut writes, mut w_total, mut w_worst, mut bytes) = (0u32, Duration::ZERO, Duration::ZERO, 0usize);
    let (mut next_marks, mut next_write, mut next_list) = (Instant::now(), Instant::now(), Instant::now());
    let mut marks = 0usize;
    let mut near: Vec<places::Place> = Vec::new();
    loop {
        std::thread::sleep(Duration::from_millis(16));
        let now = Instant::now();
        if rp::is_rp() {
            let started = Instant::now();
            // As `places_act`: the list read every 250 ms, the prompt of the one place in reach.
            places::set_me([100.0, 200.0, 30.0]);
            if now >= next_list {
                next_list = now + Duration::from_millis(250);
                near = places::all();
            }
            let prompts = near.iter().find_map(|p| p.use_.as_ref()).map_or(0, |u| places::prompt_line(u, "").len());
            let (_, fires) = fire::list();
            for f in &fires {
                let _ = fire::flame_points(f.at, f.radius, 6);
            }
            let _ = (rp::is_down(), rp::jail_now(now), rpcity::is_cuffed(), rpcity::service_on_duty(), rpems::effects(), rpranks::my_car());
            for (uid, _) in shared.peers() {
                let _ = (rpranks::head_of(&uid), rpranks::car_of(&uid));
            }
            if now >= next_marks {
                next_marks = now + Duration::from_millis(500);
                marks = rp::marks(now).len() + rppanel::marks().len() + depts::zone_marks().len();
            }
            let spent = started.elapsed();
            std::hint::black_box(prompts);
            passes += 1;
            total += spent;
            worst = worst.max(spent);
            if now >= next_write {
                next_write = now + Duration::from_millis(250);
                let started = Instant::now();
                let text = rp::status_text(now);
                let spent = started.elapsed();
                writes += 1;
                w_total += spent;
                w_worst = w_worst.max(spent);
                bytes = text.len();
            }
        }
        if now.duration_since(since) >= EVERY {
            if passes > 0 {
                println!(
                    "probe: load: {:.0} passes a second, {:.3} ms each, the longest {:.2} ms; places {}, marks {}; [rp] {:.3} ms each, the longest {:.2} ms, {} bytes",
                    passes as f32 / now.duration_since(since).as_secs_f32(),
                    total.as_secs_f32() * 1000.0 / passes as f32,
                    worst.as_secs_f32() * 1000.0,
                    places::all().len(),
                    marks,
                    w_total.as_secs_f32() * 1000.0 / writes.max(1) as f32,
                    w_worst.as_secs_f32() * 1000.0,
                    bytes,
                );
            }
            since = now;
            (passes, total, worst, writes, w_total, w_worst) = (0, Duration::ZERO, Duration::ZERO, 0, Duration::ZERO, Duration::ZERO);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bot_keeps_its_distance_and_faces_the_way_it_walks() {
        let centre = [10.0, -20.0, 30.0];
        for t in [0.0, 1.0, 2.5, 7.75] {
            let (p, h) = orbit_at(centre, t, 3.0, TURN);
            // Out from the centre, and along the lap's tangent: a lap goes
            // (-sin, cos) where the radial is (cos, sin), so the tangent of a
            // radial (rx, ry) is (-ry, rx).
            let (rx, ry) = (p[0] - centre[0], p[1] - centre[1]);
            let len = (rx * rx + ry * ry).sqrt();
            assert!((len - 3.0).abs() < 1e-4);
            assert!((p[2] - centre[2]).abs() < f32::EPSILON);
            // A heading of `h` looks along `(-sin h, cos h)`: that must be the
            // lap's tangent, `(-ry, rx)` over the radius.
            assert!((-h.sin() - -ry / len).abs() < 1e-4, "t={t} forward x");
            assert!((h.cos() - rx / len).abs() < 1e-4, "t={t} forward y");
        }
    }

    #[test]
    fn the_bot_is_never_in_the_same_place_twice_in_a_lap() {
        assert_ne!(
            orbit_at([0.0; 3], 0.0, 3.0, TURN).0,
            orbit_at([0.0; 3], 1.0, 3.0, TURN).0
        );
    }

    #[test]
    fn the_bot_keeps_the_distance_it_is_given() {
        let centre = [4.0, 5.0, 6.0];
        for t in [0.0, 1.3, 9.0] {
            let (p, _) = orbit_at(centre, t, 25.0, TURN);
            let (dx, dy) = (p[0] - centre[0], p[1] - centre[1]);
            assert!(((dx * dx + dy * dy).sqrt() - 25.0).abs() < 1e-3);
        }
    }

    #[test]
    fn a_lap_asked_for_at_a_speed_crosses_at_that_speed() {
        // `--speed` turns at the speed over the lap's own radius.
        let centre = [0.0; 3];
        let (radius, speed) = (25.0f32, 1.6f32);
        let step = 0.25;
        let (a, _) = orbit_at(centre, 0.0, radius, speed / radius);
        let (b, _) = orbit_at(centre, step, radius, speed / radius);
        let crossed = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() / step;
        assert!((crossed - speed).abs() < 0.05, "crossed {crossed}");
    }
}

/// `--at`'s value: `x,y` or `x,y,z` (z 30 when not given: the game finds the ground).
fn at_of(v: &str) -> Option<[f32; 3]> {
    let n: Vec<f32> = v.split(',').map(|p| p.trim().parse::<f32>()).collect::<Result<_, _>>().ok()?;
    match n.as_slice() {
        [x, y] => Some([*x, *y, 30.0]),
        [x, y, z] => Some([*x, *y, *z]),
        _ => None,
    }
}

/// Draws the other players for [`--watch`] until `until`, then says how smoothly.
fn watch_others(shared: &Shared, until: Instant) {
    use kerosene_multi::glide::Playback;
    #[derive(Default)]
    struct Seen {
        name: String,
        play: Option<Playback>,
        from: Option<Instant>,
        was: Option<([f32; 3], Instant)>,
        landed: Option<([f32; 3], Instant)>,
        steps: Vec<f32>,
        back: f32,
        packets: usize,
        /// The speeds read off the packets by when they landed.
        by_arrival: f32,
        behind: Vec<f32>,
    }
    let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    let mut all: std::collections::HashMap<String, Seen> = Default::default();
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(16));
        let now = Instant::now();
        for (uid, peer) in shared.peers() {
            let s = all.entry(uid.clone()).or_default();
            s.name = peer.name;
            let from = *s.from.get_or_insert(now);
            let play = s.play.get_or_insert_with(|| Playback::new(now));
            for m in shared.take_moves(&uid) {
                s.packets += 1;
                let at = m.car.map_or(m.p, |c| c.p);
                if let Some((p, t)) = s.landed.replace((at, m.at))
                    && now > from + Duration::from_secs(4)
                {
                    s.by_arrival = s.by_arrival.max(gap(at, p) / m.at.duration_since(t).as_secs_f32().max(1e-3));
                }
                play.heard(&m);
            }
            play.frame(now);
            let Some(d) = play.car().or(play.foot()) else { continue };
            // The first seconds: the link is being learnt.
            if let Some((p, t)) = s.was.replace((d.p, now))
                && now > from + Duration::from_secs(4)
            {
                let dt = now.duration_since(t).as_secs_f32().max(1e-3);
                s.steps.push(gap(d.p, p) / dt);
                let v = gap(d.v, [0.0; 3]);
                if v > 0.3 {
                    let along: f32 = (0..3).map(|i| (d.p[i] - p[i]) * d.v[i] / v).sum();
                    s.back = s.back.max(-along);
                }
                s.behind.push(play.behind());
            }
        }
    }
    for s in all.values_mut().filter(|s| !s.steps.is_empty()) {
        let nth = |v: &mut Vec<f32>, share: f32| {
            v.sort_by(f32::total_cmp);
            v[((v.len() - 1) as f32 * share) as usize]
        };
        println!(
            "probe: watch {}: {} packets, speed drawn {:.1} m/s (least {:.1}, most {:.1}), back {:.2} m, {:.0} ms behind; by arrivals up to {:.0} m/s",
            s.name, s.packets, nth(&mut s.steps, 0.5), nth(&mut s.steps, 0.01), nth(&mut s.steps, 1.0), s.back, nth(&mut s.behind, 0.5) * 1000.0, s.by_arrival
        );
    }
}
