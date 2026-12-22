//! LinkoArts: the RP's emotes (the owner, 22.12: the emote wheel «встраиваем в рп», dances others see
//! and dance along to). Server-core's `emotes.rs` says who plays what since when; this keeps it and
//! decides what is played: the game's own scenarios (Kerosene's list, `emote_list.inc`), as the
//! knockout's lying down and the jobs' moves are played. The fiber's side is `game/emote_act.rs`.
//!
//! - `welcome.rp.emotes {v, list}`: the server plays them; an older one says nothing and the wheel stays
//!   shut.
//! - Sent: `emote {id}` (the wheel, `/e <name>`), `emote_stop`, `dance_join {uid}` (the key by a
//!   dancer), `emote_offer {uid, id}` / `emote_answer {offer, yes}` (the two-person ones).
//! - Heard: `emote {uid, id, name?, fallback?, ago_ms, lead?, with?, surrender?}`, `emotes {list}` at the
//!   way in, `emote_stop {uid}`, `emote_offer {offer, id, from}`, `emote_answer {offer, yes, by}`.
//! - One's own set of dances (`id = "mine"`): only the name goes round, with a dance of the game's
//!   (`fallback`) that whoever has not the set sees, in the same time.
//!
//! This build plays no clip on its own (the README's «animations»): a scenario has no place in time
//! to start from, so those joining a dance start it when they join (the moment is the server's).

use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What a move is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Solo,
    /// Hands up (`TASK_HANDS_UP`): the police read it as giving up.
    HandsUp,
    /// One others may join.
    Dance,
    /// Two people, by consent.
    Pair,
}

/// One emote of the wheel.
#[derive(Debug, PartialEq)]
pub struct Emote {
    pub id: &'static str,
    pub name: &'static str,
    pub section: &'static str,
    pub kind: Kind,
    /// The game's scenario that plays it; `None`: not found in the game yet (gestures, pairs).
    pub scenario: Option<u32>,
    /// `"m"` or `"f"`: the game has it only for that one; `""`: both.
    pub sex: &'static str,
}

include!("emote_list.inc");

/// Slots on a page of the wheel.
pub const SLOTS: usize = 8;
/// How near a dancer one joins (server-core's `JOIN_M`), metres; the hint shows a little nearer.
pub const JOIN_M: f32 = 8.0;
pub const HINT_M: f32 = 6.0;
/// How near the other of a pair stands (server-core's `PAIR_M`).
pub const PAIR_M: f32 = 3.0;
/// Moved this far from where it began: the emote is over.
pub const MOVED_M: f32 = 0.8;
/// An offer of a pair, shown this long.
pub const OFFER_FOR: Duration = Duration::from_secs(20);

/// What another (or this) player plays, as the server said it.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub id: String,
    pub name: Option<String>,
    pub fallback: Option<String>,
    /// When it began here: now less how long it had played.
    pub since: Instant,
    pub lead: Option<String>,
    pub with: Option<String>,
    pub surrender: bool,
}

/// A pair offered to this player.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub offer: u64,
    pub id: String,
    pub from: String,
    pub name: String,
    pub at: Instant,
}

#[derive(Default)]
struct State {
    /// The server plays emotes: the ids it lets.
    allowed: Option<Vec<String>>,
    seen: HashMap<String, Seen>,
    offered: Option<Offered>,
    /// This player's uid, and the players near now (uid, metres), for `/e`.
    me: String,
    near: Vec<(String, f32)>,
    /// What was said last (a refusal, a no): for the screen.
    note: Option<(String, Instant)>,
    /// `/e probe`: a clip of the game's tried on this player (`emote_act`), asked.
    probe: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Default::default))
}

pub fn find(id: &str) -> Option<&'static Emote> {
    LIST.iter().find(|e| e.id == id)
}

/// The server's word at the way in.
pub fn welcome(payload: Option<&Value>) {
    // `[parts] emotes = false` on the server (`welcome.rp.parts_off`): off, whatever else it says.
    let off = payload
        .and_then(|p| p.pointer("/rp/parts_off"))
        .and_then(Value::as_array)
        .is_some_and(|l| l.iter().any(|v| v.as_str() == Some("emotes")));
    let list = payload.and_then(|p| p.pointer("/rp/emotes/list")).and_then(Value::as_array).filter(|_| !off).map(|l| {
        l.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()
    });
    state(|s| {
        s.allowed = list;
        s.seen.clear();
        s.offered = None;
    });
}

/// Whether the server plays emotes.
pub fn on() -> bool {
    state(|s| s.allowed.is_some())
}

fn allowed(s: &State, id: &str) -> bool {
    s.allowed.as_ref().is_some_and(|l| l.iter().any(|i| i == id))
}

pub fn clear() {
    state(|s| *s = State::default());
}

/// A player gone: what they played goes too.
pub fn left(uid: &str) {
    state(|s| {
        s.seen.remove(uid);
    });
}

fn seen_of(v: &Value, now: Instant) -> Option<(String, Seen)> {
    let uid = v.get("uid")?.as_str()?.to_string();
    let id = v.get("id")?.as_str()?.to_string();
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    // Below zero: it starts that much later (a group starting a dance again together).
    let ago = v.get("ago_ms").and_then(Value::as_i64).unwrap_or(0).clamp(-60_000, 3_600_000);
    let since = if ago >= 0 {
        now.checked_sub(Duration::from_millis(ago as u64)).unwrap_or(now)
    } else {
        now + Duration::from_millis(ago.unsigned_abs())
    };
    let surrender = v.get("surrender").and_then(Value::as_bool).unwrap_or(false);
    Some((uid, Seen { id, name: text("name"), fallback: text("fallback"), since, lead: text("lead"), with: text("with"), surrender }))
}

/// A server message about emotes; `false`: not one.
pub fn told(op: &str, payload: &Value, now: Instant) -> bool {
    match op {
        // Off: none kept (a double is let go, nothing begins).
        "emote" | "emotes" | "emote_offer" if !on() => {}
        "emote" => {
            if let Some((uid, seen)) = seen_of(payload, now) {
                state(|s| s.seen.insert(uid, seen));
            }
        }
        "emotes" => {
            let list = payload.get("list").and_then(Value::as_array).cloned().unwrap_or_default();
            state(|s| {
                for v in &list {
                    if let Some((uid, seen)) = seen_of(v, now) {
                        s.seen.insert(uid, seen);
                    }
                }
            });
        }
        "emote_stop" => {
            if let Some(uid) = payload.get("uid").and_then(Value::as_str) {
                left(uid);
            }
        }
        "emote_offer" => {
            let offer = payload.get("offer").and_then(Value::as_u64);
            let id = payload.get("id").and_then(Value::as_str);
            let from = payload.pointer("/from/uid").and_then(Value::as_str);
            if let (Some(offer), Some(id), Some(from)) = (offer, id, from) {
                let name = payload.pointer("/from/name").and_then(Value::as_str).unwrap_or_default().to_string();
                let o = Offered { offer, id: id.to_string(), from: from.to_string(), name, at: now };
                state(|s| s.offered = Some(o));
            }
        }
        "emote_answer" => {
            if payload.get("yes").and_then(Value::as_bool) == Some(false) {
                let who = payload.pointer("/by/name").and_then(Value::as_str).unwrap_or("Он");
                note(&format!("{who} отказался"), now);
            }
        }
        _ => return false,
    }
    true
}

pub fn of(uid: &str) -> Option<Seen> {
    state(|s| s.seen.get(uid).cloned())
}

/// The pair offered to this player, while it stands.
pub fn offered(now: Instant) -> Option<Offered> {
    state(|s| {
        if s.offered.as_ref().is_some_and(|o| now >= o.at + OFFER_FOR) {
            s.offered = None;
        }
        s.offered.clone()
    })
}

pub fn note(text: &str, now: Instant) {
    state(|s| s.note = Some((text.to_string(), now)));
}

/// What was said, for 3 s.
pub fn noted(now: Instant) -> Option<String> {
    state(|s| s.note.as_ref().filter(|(_, at)| now < *at + Duration::from_secs(3)).map(|(t, _)| t.clone()))
}

/// The fiber, each frame: this player's uid and who is near.
pub fn set_near(me: &str, near: Vec<(String, f32)>) {
    state(|s| {
        s.me = me.to_string();
        s.near = near;
    });
}

/// What `seen` plays on a body of `sex`: the emote itself, or for one's own dance without the set its
/// game's dance. `None`: nothing this game can play.
pub fn shown(seen: &Seen) -> Option<&'static Emote> {
    let id = if seen.id == "mine" { seen.fallback.as_deref()? } else { seen.id.as_str() };
    find(id)
}

/// Whether this body can play it: a scenario of the game's (for its sex), or hands up.
pub fn playable(e: &Emote, sex: &str) -> bool {
    (e.scenario.is_some() || e.kind == Kind::HandsUp) && (e.sex.is_empty() || sex.is_empty() || e.sex == sex)
}

/// A dance's levels, from the quietest.
const LEVELS: [&str; 4] = ["low", "med", "high", "max"];
/// The dances' pages by their music (the coordinator, 22.12), the rest last.
const MUSIC: [(&str, &str); 5] =
    [("techno", "Танцы: техно"), ("hiphop", "Танцы: хип-хоп"), ("latin", "Танцы: латина"), ("rock", "Танцы: рок"), ("", "Танцы: другие")];

/// A dance's group (its id less its level and number: one button of the wheel) and its rank in it.
pub fn dance_of(id: &str) -> Option<(String, usize)> {
    if find(id)?.kind != Kind::Dance {
        return None;
    }
    // The favourites' dance is the techno one, its middle level.
    if id == "dance" {
        return Some(("dance_techno".into(), 10));
    }
    let mut words: Vec<&str> = id.split('_').collect();
    let n = words.last().and_then(|w| w.parse::<usize>().ok());
    if n.is_some() {
        words.pop();
    }
    let level = words.iter().position(|w| LEVELS.contains(w));
    let rank = level.map_or(10, |i| LEVELS.iter().position(|l| *l == words[i]).unwrap_or(1) * 10) + n.unwrap_or(0);
    if let Some(i) = level {
        words.remove(i);
    }
    Some((words.join("_"), rank))
}

/// The levels of a dance this body can play, from the quietest.
pub fn levels(group: &str, sex: &str) -> Vec<&'static Emote> {
    let mut l: Vec<(usize, &'static Emote)> = LIST
        .iter()
        .filter(|e| e.id != "dance" && playable(e, sex))
        .filter_map(|e| dance_of(e.id).filter(|(g, _)| g == group).map(|(_, r)| (r, e)))
        .collect();
    l.sort_by_key(|(r, _)| *r);
    l.into_iter().map(|(_, e)| e).collect()
}

/// What a dance's button plays: its middle level, or the next one up (round again) when this player
/// dances it already (the coordinator, 22.12: «повторное нажатие делает живее»). Not a dance: itself.
pub fn next_level(e: &'static Emote, mine: Option<&Seen>, sex: &str) -> &'static Emote {
    let Some((group, _)) = dance_of(e.id) else { return e };
    let all = levels(&group, sex);
    if all.is_empty() {
        return e;
    }
    let now = mine.and_then(|m| dance_of(&m.id)).filter(|(g, _)| *g == group).and_then(|(_, r)| {
        all.iter().position(|x| dance_of(x.id).is_some_and(|(_, xr)| xr == r))
    });
    match now {
        Some(i) => all[(i + 1) % all.len()],
        None if e.id == "dance" => e,
        None => all.iter().copied().find(|x| dance_of(x.id).is_some_and(|(_, r)| r / 10 == 1)).unwrap_or(all[0]),
    }
}

/// The name on a button: a dance's without its level and number.
pub fn label(e: &Emote) -> String {
    if e.kind != Kind::Dance || e.id == "dance" {
        return e.name.to_string();
    }
    let words: Vec<&str> = e
        .name
        .split(' ')
        .filter(|w| !matches!(*w, "спокойно" | "бодро" | "вовсю") && w.parse::<u32>().is_err())
        .collect();
    words.join(" ")
}

/// Which wall a lean needs, behind or on a side (the coordinator: «прислониться предлагать только у
/// стены»).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Walls {
    pub back: bool,
    pub left: bool,
    pub right: bool,
}

fn wall_ok(e: &Emote, w: Walls) -> bool {
    match e.id {
        "lean_left" => w.left,
        "lean_right" => w.right,
        id if id.starts_with("lean") => w.back,
        _ => true,
    }
}

/// The wheel's pages: each section's playable ones, [`SLOTS`] a page, the favourites first; the dances
/// one button a dance, on pages by their music; the leans only by a wall; nothing the game cannot play.
pub fn pages(sex: &str, walls: Walls) -> Vec<(String, Vec<&'static Emote>)> {
    let allowed = state(|s| s.allowed.clone()).unwrap_or_default();
    let ok = |e: &Emote| allowed.iter().any(|a| a == e.id) && playable(e, sex) && wall_ok(e, walls);
    let mut out = Vec::new();
    for (sec, title) in SECTIONS {
        if *sec == "dance" {
            // One button a dance: its middle level (or the first this body has).
            let mut groups: Vec<(String, &'static Emote)> = Vec::new();
            for e in LIST.iter().filter(|e| e.section == "dance" && ok(e)) {
                let Some((g, _)) = dance_of(e.id) else { continue };
                if !groups.iter().any(|(x, _)| *x == g) {
                    groups.push((g.clone(), next_level(e, None, sex)));
                }
            }
            for (music, title) in MUSIC {
                let on_page: Vec<&'static Emote> = groups
                    .iter()
                    .filter(|(g, _)| {
                        let m = g.split('_').nth(1).unwrap_or_default();
                        if music.is_empty() { !MUSIC.iter().any(|(x, _)| !x.is_empty() && *x == m) } else { m == music }
                    })
                    .map(|(_, e)| *e)
                    .collect();
                for chunk in on_page.chunks(SLOTS) {
                    out.push((title.to_string(), chunk.to_vec()));
                }
            }
            continue;
        }
        let all: Vec<&'static Emote> = LIST.iter().filter(|e| e.section == *sec && ok(e)).collect();
        for chunk in all.chunks(SLOTS) {
            out.push((title.to_string(), chunk.to_vec()));
        }
    }
    out
}

/// The slot a push of the mouse or the right stick points to: 0 up, then clockwise; none in the middle.
pub fn slot_at(dx: f32, dy: f32, n: usize) -> Option<usize> {
    if n == 0 || dx.hypot(dy) < 0.35 {
        return None;
    }
    // Up is 0, right a quarter, down a half.
    let a = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
    let step = std::f32::consts::TAU / n as f32;
    Some(((a + step / 2.0) / step) as usize % n)
}

/// The words of `/e`: an id, or a name (any case), or the start of only one name.
pub fn by_words(words: &str) -> Option<&'static Emote> {
    let w = words.trim().to_lowercase();
    if w.is_empty() {
        return None;
    }
    if let Some(e) = LIST.iter().find(|e| e.id == w || e.name.to_lowercase() == w) {
        return Some(e);
    }
    // A dance by its button's name, with or without «танец:».
    let button = |e: &Emote| {
        let l = label(e).to_lowercase();
        l == w || l.strip_prefix("танец: ") == Some(w.as_str())
    };
    if let Some(e) = LIST.iter().find(|e| e.kind == Kind::Dance && e.id != "dance" && button(e)) {
        return Some(next_level(e, None, ""));
    }
    let mut starts = LIST.iter().filter(|e| e.name.to_lowercase().starts_with(&w) || e.id.starts_with(&w));
    match (starts.next(), starts.next()) {
        (Some(e), None) => Some(e),
        _ => None,
    }
}

/// The op that plays `e`: alone, or offered to the nearest within [`PAIR_M`] for two.
pub fn order(e: &Emote) -> Result<(&'static str, Value), String> {
    if !state(|s| allowed(s, e.id)) {
        return Err("Сервер не знает этой эмоции.".into());
    }
    if e.kind == Kind::Pair {
        let to = state(|s| s.near.iter().filter(|(_, d)| *d <= PAIR_M).min_by(|a, b| a.1.total_cmp(&b.1)).map(|n| n.0.clone()));
        return match to {
            Some(uid) => Ok(("emote_offer", json!({ "uid": uid, "id": e.id }))),
            None => Err("Рядом никого нет.".into()),
        };
    }
    Ok(("emote", json!({ "id": e.id })))
}

/// `/e <name>`, `/e stop`, `/e join`, `/e` alone (the list's sections).
pub fn chat(arg: &str) -> Result<Option<(&'static str, Value)>, String> {
    if !on() {
        return Err("На этом сервере эмоций нет.".into());
    }
    let w = arg.trim().to_lowercase();
    match w.as_str() {
        "" | "?" | "help" | "список" => {
            let names: Vec<&str> = SECTIONS.iter().map(|(_, t)| *t).collect();
            Err(format!("/e <название>, /e stop, /e join. Разделы: {}", names.join(", ")))
        }
        "stop" | "стоп" | "x" => Ok(Some(("emote_stop", json!({})))),
        "join" | "вместе" => Ok(None),
        // The second step's question, asked in game once: does a clip of the game's play on this player
        // from a place in it (`emote_act`'s probe; the log says).
        "probe" | "проба" => {
            state(|s| s.probe = true);
            Err("Проба клипа: 10 секунд, итог в логе (строки «emotes: probe»).".into())
        }
        _ => {
            let sex = crate::rp::my_sex();
            match by_words(&w) {
                // Nothing that plays nothing (the coordinator: no button without a move).
                Some(e) if !playable(e, &sex) => Err(format!("«{}» пока нет в игре.", e.name)),
                Some(e) => order(next_level(e, state(|s| s.seen.get(&s.me).cloned()).as_ref(), &sex)).map(Some),
                None => Err(format!("Нет эмоции «{}».", arg.trim())),
            }
        }
    }
}

/// `/e probe` asked: taken once.
pub fn take_probe() -> bool {
    state(|s| std::mem::take(&mut s.probe))
}

/// The dancer to join: the nearest within [`HINT_M`] who dances, when this one does not dance with
/// them already.
pub fn join_target(me: &str, mine: Option<&Seen>, others: &[(String, f32)]) -> Option<String> {
    let dancing = |s: &Seen| shown(s).is_some_and(|e| e.kind == Kind::Dance);
    others
        .iter()
        .filter(|(uid, d)| *d <= HINT_M && uid != me)
        .filter_map(|(uid, d)| of(uid).filter(|s| dancing(s)).map(|s| (uid, *d, s)))
        .filter(|(uid, _, s)| {
            let lead = s.lead.as_deref().unwrap_or(uid.as_str());
            mine.is_none_or(|m| !dancing(m) || (m.lead.as_deref() != Some(lead) && lead != me))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(uid, _, _)| uid.clone())
}

/// What keeps the emotes' keys (the wheel's, «dance along») from the player now: a window over the
/// game (larp's menu, Home, F10, the chat and the RP windows, the interaction menu (Y) among them,
/// whose 1–9 pick its acts: 5 is «cuffs on»), the game's map or pause menu, the phone, lying knocked
/// out, cuffs, a car (at the wheel or not).
#[derive(Clone, Copy, Default, Debug)]
pub struct Busy {
    pub window: bool,
    pub map: bool,
    pub phone: bool,
    pub down: bool,
    pub cuffed: bool,
    pub in_car: bool,
}

impl Busy {
    pub fn any(&self) -> bool {
        self.window || self.map || self.phone || self.down || self.cuffed || self.in_car
    }
}

/// One of the emotes' keys: it counts only from a press begun while nothing kept it, so a 5 or an O
/// pressed in a window does nothing when the window shuts with it still held.
#[derive(Clone, Copy, Default, Debug)]
pub struct Key {
    was: bool,
    armed: bool,
}

impl Key {
    /// `down`: the key (or its pad action) now; `busy`: [`Busy::any`]. (Just pressed, held.)
    pub fn step(&mut self, down: bool, busy: bool) -> (bool, bool) {
        let went = down && !self.was;
        self.was = down;
        if busy || !down {
            self.armed = false;
        } else if went {
            self.armed = true;
            return (true, true);
        }
        (false, self.armed)
    }
}

/// Why this player's emote is over by what the game says: moved off its spot, hurt, in a car or the
/// water, knocked over; `None`: it plays on.
pub fn over(from: [f32; 3], at: [f32; 3], hp_was: i32, hp: i32, in_car: bool, in_water: bool, ragdoll: bool) -> Option<&'static str> {
    if in_car {
        return Some("in a car");
    }
    if in_water {
        return Some("in the water");
    }
    if ragdoll {
        return Some("knocked over");
    }
    if hp < hp_was {
        return Some("hurt");
    }
    if ((from[0] - at[0]).powi(2) + (from[1] - at[1]).powi(2)).sqrt() > MOVED_M {
        return Some("moved");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() {
        clear();
        welcome(Some(&json!({ "rp": { "emotes": { "v": 1, "list": LIST.iter().map(|e| e.id).collect::<Vec<_>>() } } })));
    }

    // The state is one for the process: the tests that use it run one at a time.
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn the_list_has_over_sixty_of_the_games_moves_each_with_a_name_and_a_section() {
        let played = LIST.iter().filter(|e| e.scenario.is_some()).count();
        assert!(played >= 60 + 60, "{played}");
        for e in LIST {
            assert!(!e.name.is_empty() && SECTIONS.iter().any(|(s, _)| *s == e.section), "{e:?}");
            assert!(e.sex.is_empty() || e.sex == "m" || e.sex == "f");
        }
        let mut ids: Vec<&str> = LIST.iter().map(|e| e.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), LIST.len());
        // The jobs' moves (`crate::jobs::scenario_of`) are of the same list.
        assert_eq!(find("hammer").unwrap().scenario, Some(0x9315_BEAD), "the job's «build»");
        assert_eq!(find("fish").unwrap().scenario, Some(0x9BD4_50A8), "the job's «fish»");
        assert_eq!(find("hands_up").unwrap().kind, Kind::HandsUp);
        assert_eq!(find("dance").unwrap().kind, Kind::Dance);
    }

    #[test]
    fn the_wheel_starts_with_the_favourites_and_keeps_to_the_bodys_sex() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let p = pages("m", Walls::default());
        assert_eq!(p[0].0, "Избранное");
        // «Lean» stands among them only by a wall at the back.
        assert_eq!(p[0].1.len(), SLOTS - 1);
        assert!(!p[0].1.iter().any(|e| e.id == "lean"));
        let by_wall = pages("m", Walls { back: true, ..Walls::default() });
        assert_eq!(by_wall[0].1.len(), SLOTS);
        assert!(by_wall[0].1.iter().any(|e| e.id == "lean"));
        assert_eq!(p[0].1[0].id, "hands_up");
        assert!(p.iter().all(|(_, l)| l.len() <= SLOTS && !l.is_empty()));
        let all_m: Vec<&str> = p.iter().flat_map(|(_, l)| l.iter().map(|e| e.id)).collect();
        assert!(!all_m.contains(&"flirt"), "a woman's only");
        assert!(!all_m.contains(&"wave"), "not found in the game yet");
        assert!(all_m.contains(&"burpee"));
        let all_f: Vec<&str> = pages("f", Walls::default()).iter().flat_map(|(_, l)| l.iter().map(|e| e.id)).collect();
        assert!(all_f.contains(&"flirt") && !all_f.contains(&"burpee"));
        // An older server: no wheel.
        clear();
        assert!(pages("m", Walls::default()).is_empty() && !on());
    }

    #[test]
    fn the_dances_are_one_button_a_dance_on_pages_by_their_music() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let p = pages("m", Walls::default());
        let titles: Vec<&str> = p.iter().map(|(t, _)| t.as_str()).filter(|t| t.starts_with("Танцы")).collect();
        assert_eq!(titles.first().copied(), Some("Танцы: техно"));
        for music in ["Танцы: хип-хоп", "Танцы: латина", "Танцы: рок"] {
            assert!(titles.contains(&music), "{music}");
        }
        // No two buttons of one dance.
        let buttons: Vec<String> = p.iter().filter(|(t, _)| t.starts_with("Танцы")).flat_map(|(_, l)| l.iter().map(|e| dance_of(e.id).unwrap().0)).collect();
        let mut one = buttons.clone();
        one.sort();
        one.dedup();
        assert_eq!(one.len(), buttons.len());
        // Every one of the 63 is behind some button, for one body or the other.
        let both: Vec<_> = pages("f", Walls::default()).into_iter().chain(pages("m", Walls::default())).collect();
        let groups: Vec<String> = both.iter().flat_map(|(_, l)| l.iter().filter_map(|e| dance_of(e.id).map(|d| d.0))).collect();
        let behind = LIST.iter().filter(|e| e.section == "dance").filter(|e| groups.contains(&dance_of(e.id).unwrap().0)).count();
        assert_eq!(behind, LIST.iter().filter(|e| e.section == "dance").count());
        // A button's name has no level.
        assert_eq!(label(find("dance_techno_hands_high_1").unwrap()), "Танец: техно руки вверх");
        assert_eq!(label(find("sit").unwrap()), "Сесть на землю");
    }

    #[test]
    fn pressed_again_a_dance_goes_up_a_level_and_round() {
        let now = Instant::now();
        let seen = |id: &str| Seen { id: id.into(), name: None, fallback: None, since: now, lead: None, with: None, surrender: false };
        let rock = find("dance_rock_low").unwrap();
        let ids = |e: &Emote| e.id;
        assert_eq!(levels("dance_rock", "m").into_iter().map(ids).collect::<Vec<_>>(), ["dance_rock_low", "dance_rock_med", "dance_rock_high", "dance_rock_max"]);
        assert_eq!(next_level(rock, None, "m").id, "dance_rock_med", "first press: the middle");
        assert_eq!(next_level(rock, Some(&seen("dance_rock_med")), "m").id, "dance_rock_high");
        assert_eq!(next_level(rock, Some(&seen("dance_rock_max")), "m").id, "dance_rock_low", "round again");
        assert_eq!(next_level(rock, Some(&seen("dance_techno_max")), "m").id, "dance_rock_med", "another dance: the middle");
        // Two of one level: one after the other.
        let t = find("dance_techno_high_1").unwrap();
        assert_eq!(next_level(t, Some(&seen("dance_techno_high_1")), "m").id, "dance_techno_high_2");
        // The favourites' techno: itself first, then up from the middle.
        let fav = find("dance").unwrap();
        assert_eq!(next_level(fav, None, "m").id, "dance");
        assert_eq!(next_level(fav, Some(&seen("dance")), "m").id, "dance_techno_high_1");
        assert_eq!(next_level(find("sit").unwrap(), None, "m").id, "sit");
    }

    #[test]
    fn a_lean_is_offered_only_by_a_wall_on_its_side() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let ids = |w: Walls| -> Vec<&str> { pages("m", w).iter().flat_map(|(_, l)| l.iter().map(|e| e.id)).collect() };
        let open = ids(Walls::default());
        assert!(!open.contains(&"lean") && !open.contains(&"lean_left") && !open.contains(&"lean_smoke"));
        let back = ids(Walls { back: true, ..Walls::default() });
        assert!(back.contains(&"lean") && back.contains(&"lean_smoke") && !back.contains(&"lean_left"));
        let left = ids(Walls { left: true, ..Walls::default() });
        assert!(left.contains(&"lean_left") && !left.contains(&"lean") && !left.contains(&"lean_right"));
    }

    #[test]
    fn a_push_points_to_a_slot_from_the_top_clockwise() {
        assert_eq!(slot_at(0.0, -1.0, 8), Some(0));
        assert_eq!(slot_at(1.0, 0.0, 8), Some(2));
        assert_eq!(slot_at(0.0, 1.0, 8), Some(4));
        assert_eq!(slot_at(-1.0, 0.0, 8), Some(6));
        assert_eq!(slot_at(0.7, -0.7, 8), Some(1));
        assert_eq!(slot_at(-0.2, -0.95, 8), Some(0), "a little off up is still up");
        assert_eq!(slot_at(0.1, 0.1, 8), None, "the middle");
        assert_eq!(slot_at(1.0, 0.0, 0), None);
    }

    #[test]
    fn slash_e_finds_by_id_name_or_a_names_start() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert_eq!(by_words("sit").unwrap().id, "sit");
        assert_eq!(by_words("Курить").unwrap().id, "smoke");
        assert_eq!(by_words("селф").unwrap().id, "selfie");
        assert!(by_words("танец").is_none(), "many begin so");
        assert_eq!(by_words("техно").unwrap().id, "dance_techno_med", "a dance's button");
        assert_eq!(by_words("Танец: рок с бокалом").unwrap().id, "dance_rock_drink_med");
        assert_eq!(chat("sit"), Ok(Some(("emote", json!({ "id": "sit" })))));
        assert_eq!(chat("стоп"), Ok(Some(("emote_stop", json!({})))));
        assert_eq!(chat("join"), Ok(None));
        assert!(chat("floss").unwrap_err().contains("floss"));
        // Pressed again, a dance goes up a level.
        set_near("me", vec![]);
        assert_eq!(chat("рок"), Ok(Some(("emote", json!({ "id": "dance_rock_med" })))));
        told("emote", &json!({ "uid": "me", "id": "dance_rock_med", "ago_ms": 0 }), Instant::now());
        assert_eq!(chat("рок"), Ok(Some(("emote", json!({ "id": "dance_rock_high" })))));
        // Not in the game yet (a gesture, a pair): refused, nothing sent.
        assert!(chat("помахать").unwrap_err().contains("пока нет"));
        assert!(chat("обнять").unwrap_err().contains("пока нет"));
        // Two (once found in the game): to the nearest within reach.
        set_near("me", vec![("u9".into(), 5.0), ("u7".into(), 1.5)]);
        assert_eq!(order(find("hug").unwrap()), Ok(("emote_offer", json!({ "uid": "u7", "id": "hug" }))));
        set_near("me", vec![("u9".into(), 5.0)]);
        assert!(order(find("hug").unwrap()).is_err());
        // A server that does not let it.
        welcome(Some(&json!({ "rp": { "emotes": { "v": 1, "list": ["sit"] } } })));
        assert!(chat("smoke").is_err());
        clear();
        assert!(chat("sit").is_err(), "no emotes on an older server");
    }

    /// `[parts] emotes = false` (the release's switch, `welcome.rp.parts_off`): no wheel, no `/e`, none
    /// kept of the others'; what played goes (the game's side lets this player and the doubles go).
    #[test]
    fn the_servers_switch_off_shows_and_plays_nothing() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        told("emote", &json!({ "uid": "u2", "id": "sit", "ago_ms": 0 }), now);
        assert!(of("u2").is_some() && on());
        let list: Vec<&str> = LIST.iter().map(|e| e.id).collect();
        welcome(Some(&json!({ "rp": { "emotes": { "v": 1, "list": list }, "parts_off": ["voice", "emotes"] } })));
        assert!(!on() && of("u2").is_none(), "off: what played goes");
        assert!(pages("m", Walls { back: true, left: true, right: true }).is_empty());
        assert!(chat("sit").is_err() && chat("stop").is_err());
        assert!(order(find("sit").unwrap()).is_err());
        told("emote", &json!({ "uid": "u3", "id": "sit", "ago_ms": 0 }), now);
        told("emotes", &json!({ "list": [{ "uid": "u4", "id": "sit", "ago_ms": 0 }] }), now);
        told("emote_offer", &json!({ "offer": 1, "uid": "u3", "id": "hug" }), now);
        assert!(of("u3").is_none() && of("u4").is_none() && offered(now).is_none());
        // Another part off only: on.
        welcome(Some(&json!({ "rp": { "emotes": { "v": 1, "list": list }, "parts_off": ["voice"] } })));
        assert!(on());
    }

    #[test]
    fn what_the_server_says_is_kept_from_where_it_was() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now() + Duration::from_secs(60);
        assert!(told("emote", &json!({ "uid": "u2", "id": "dance_techno_med", "ago_ms": 4000, "lead": "u1" }), now));
        let s = of("u2").unwrap();
        assert_eq!((s.id.as_str(), s.since, s.lead.as_deref()), ("dance_techno_med", now - Duration::from_secs(4), Some("u1")));
        told("emotes", &json!({ "list": [{ "uid": "u3", "id": "hands_up", "ago_ms": 0, "surrender": true }] }), now);
        assert!(of("u3").unwrap().surrender);
        // Below zero: a group starting again together, a second from now.
        told("emote", &json!({ "uid": "u5", "id": "dance_rock_med", "ago_ms": -1000 }), now);
        assert_eq!(of("u5").unwrap().since, now + Duration::from_secs(1));
        told("emote_stop", &json!({ "uid": "u2" }), now);
        assert!(of("u2").is_none());
        // One's own dance: the game's dance shown for it here.
        told("emote", &json!({ "uid": "u4", "id": "mine", "name": "Ночной слайд", "fallback": "dance_hiphop_med", "ago_ms": 0 }), now);
        assert_eq!(shown(&of("u4").unwrap()).unwrap().id, "dance_hiphop_med");
        left("u4");
        assert!(of("u4").is_none());
        assert!(!told("chat", &json!({}), now));
    }

    #[test]
    fn a_pair_offered_stands_twenty_seconds_and_a_no_is_said() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        told("emote_offer", &json!({ "offer": 7, "id": "hug", "from": { "uid": "u2", "name": "Анна Ли" } }), now);
        let o = offered(now).unwrap();
        assert_eq!((o.offer, o.id.as_str(), o.name.as_str()), (7, "hug", "Анна Ли"));
        assert!(offered(now + OFFER_FOR).is_none());
        told("emote_answer", &json!({ "offer": 7, "yes": false, "by": { "uid": "u2", "name": "Анна Ли" } }), now);
        assert_eq!(noted(now).as_deref(), Some("Анна Ли отказался"));
        assert!(noted(now + Duration::from_secs(4)).is_none());
    }

    #[test]
    fn the_hint_is_the_nearest_dancer_not_already_danced_with() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let now = Instant::now();
        told("emote", &json!({ "uid": "u1", "id": "dance_techno_med", "ago_ms": 0 }), now);
        told("emote", &json!({ "uid": "u2", "id": "sit", "ago_ms": 0 }), now);
        told("emote", &json!({ "uid": "u3", "id": "dance_rock_med", "ago_ms": 0 }), now);
        let near = vec![("u1".to_string(), 4.0), ("u2".to_string(), 1.0), ("u3".to_string(), 7.0)];
        assert_eq!(join_target("me", None, &near).as_deref(), Some("u1"), "u2 sits, u3 is past the hint");
        // Dancing with u1 (joined): no hint for u1 or one who follows u1.
        told("emote", &json!({ "uid": "me", "id": "dance_techno_med", "ago_ms": 0, "lead": "u1" }), now);
        told("emote", &json!({ "uid": "u5", "id": "dance_techno_med", "ago_ms": 0, "lead": "u1" }), now);
        let mine = of("me");
        let near = vec![("u1".to_string(), 2.0), ("u5".to_string(), 1.0)];
        assert_eq!(join_target("me", mine.as_ref(), &near), None);
        // Sitting: the dancer is offered again.
        told("emote", &json!({ "uid": "me", "id": "sit", "ago_ms": 0 }), now);
        assert_eq!(join_target("me", of("me").as_ref(), &near).as_deref(), Some("u5"));
    }

    #[test]
    fn the_keys_do_nothing_under_a_window_a_menu_the_phone_or_held() {
        let free = Busy::default();
        assert!(!free.any());
        for busy in [
            Busy { window: true, ..free },
            Busy { map: true, ..free },
            Busy { phone: true, ..free },
            Busy { down: true, ..free },
            Busy { cuffed: true, ..free },
            Busy { in_car: true, ..free },
        ] {
            assert!(busy.any(), "{busy:?}");
            // Pressed and held under it: nothing.
            let mut k = Key::default();
            assert_eq!(k.step(true, busy.any()), (false, false), "{busy:?}");
            assert_eq!(k.step(true, busy.any()), (false, false), "{busy:?}");
            // The window shuts (the interaction menu's 5, «cuffs on», still held): still nothing.
            assert_eq!(k.step(true, false), (false, false), "{busy:?}");
            // Let go and pressed again: now.
            assert_eq!(k.step(false, false), (false, false));
            assert_eq!(k.step(true, false), (true, true));
        }
        // Held open, then a window over it: shut, and not again when it goes with the key held.
        let mut k = Key::default();
        assert_eq!(k.step(true, false), (true, true));
        assert_eq!(k.step(true, false), (false, true));
        assert_eq!(k.step(true, true), (false, false));
        assert_eq!(k.step(true, false), (false, false));
    }

    #[test]
    fn moving_a_blow_a_car_or_the_water_ends_it() {
        let o = [0.0, 0.0, 0.0];
        assert_eq!(over(o, [0.3, 0.2, 0.0], 200, 200, false, false, false), None);
        assert_eq!(over(o, [1.0, 0.0, 0.0], 200, 200, false, false, false), Some("moved"));
        assert_eq!(over(o, o, 200, 180, false, false, false), Some("hurt"));
        assert_eq!(over(o, o, 200, 200, true, false, false), Some("in a car"));
        assert_eq!(over(o, o, 200, 200, false, true, false), Some("in the water"));
        assert_eq!(over(o, o, 200, 200, false, false, true), Some("knocked over"));
        assert_eq!(over(o, [0.0, 0.0, 3.0], 200, 200, false, false, false), None, "up or down the same spot");
    }
}
