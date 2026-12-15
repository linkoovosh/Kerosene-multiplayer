//! LinkoArts: RP ranks seen in the world (`разбор-видео-K3i6OW8iWxA.md`, №8; the contract:
//! `РП-звания-договор-15.12.md` in the coordinator's notes).
//!
//! * Over the head of a member on duty, above «Имя · №паспорт»: «Сержант · VCPD · K9» in the
//!   faction's colour, and the rank as 1–5 bars over it (`game`'s `ranks_act`). A detective in
//!   plain clothes (`uniform.ghost`) shows none.
//! * Over the roof of a car a member on duty drives: «Сержант · VCPD · борт VCPD-214» (the
//!   department's fleet car, `fleet_car`); an unmarked one (`ghost`) shows none.
//! * The fleet car's version (its department's livery, `preset`) and parts (`car_mods`): put on
//!   this player's car while on duty at its wheel, and on the copies of the others' cars.
//! * The rank's insignia to wear on the duty uniform (`wear`, item keys as `crate::outfit`'s):
//!   [`rank_wear`] and [`wear_of`] for whoever dresses the uniform. The uniform itself is the
//!   server's Modmee text for the rank (`crate::uniform`).
//!
//! In: this player's own from `char` (`faction`, `rank`, `rank_title`, `on_duty`, `dept`,
//! `dept_short`, `dept_title`, `division`, `uniform: {ghost} | null`; the departments' server
//! `departments.rs`), `fleet_car {car: {id, model, plate, dept, short, preset, ghost, rank_title} |
//! null}` and `faction {id, rank, rank_title, on_duty, online: [{uid, rank, on_duty}]}` (the
//! colleagues' ranks); the others' from `char_tags {tags: [{uid, name, passport, faction, rank,
//! rank_title, on_duty, dept, dept_title (short: VCPD), unit (FOOT, K9, …), board (3 digits)}]}`
//! (the departments' server `dept_tag`; a detective of CIU on duty gets none: a civilian's tag).
//!
//! No natives here.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::Value;

/// The most mod parts or worn items taken from one badge.
const MOST: usize = 16;
/// The longest a title, a department or a unit is drawn.
const TITLE_MOST: usize = 24;
/// The longest a department's name over a head: a longer title gives way to the faction's.
const SHORT_MOST: usize = 12;
const PLATE_MOST: usize = 12;

/// A department's car out (`fleet_car`'s `car`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fleet {
    pub model: String,
    pub plate: String,
    /// The department's short name.
    pub short: String,
    /// Its version, the department's livery (`_APPLY_VEHICLE_PRESET_BY_HASH`); 0: none.
    pub preset: u32,
    /// Unmarked: nothing drawn over it, no livery.
    pub ghost: bool,
    /// The rank on its rear window.
    pub rank_title: String,
}

impl Fleet {
    fn from(v: &Value) -> Option<Fleet> {
        v.is_object().then(|| Fleet {
            model: text(v, "model", TITLE_MOST),
            plate: text(v, "plate", PLATE_MOST),
            short: text(v, "short", TITLE_MOST),
            preset: v.get("preset").and_then(hash32).unwrap_or(0),
            ghost: v.get("ghost").and_then(Value::as_bool) == Some(true),
            rank_title: text(v, "rank_title", TITLE_MOST),
        })
    }
}

/// What a member of a faction shows of their rank.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Badge {
    pub faction: String,
    /// 1–5; 0: none said.
    pub rank: u8,
    pub rank_title: String,
    pub on_duty: bool,
    pub dept: String,
    pub dept_short: String,
    pub dept_title: String,
    /// The unit served in this shift, as drawn («K9»); none for the patrol.
    pub unit: String,
    /// The board of the department car out (`char_tags`' `board`: its 3 digits).
    pub board: String,
    /// In plain clothes (a detective's shift): no rank over the head.
    pub ghost: bool,
    /// The department's car out.
    pub fleet: Option<Fleet>,
    /// The car's parts (`_ADD_MOD_ITEM_TO_VEHICLE`).
    pub car_mods: Vec<u32>,
    /// The insignia worn on the uniform: item | variant << 32.
    pub wear: Vec<u64>,
}

impl Badge {
    /// The department's name to draw: its short one, else its title when short, else the faction's.
    fn dept_name(&self) -> String {
        if !self.dept_short.is_empty() {
            self.dept_short.clone()
        } else if !self.dept_title.is_empty() && self.dept_title.chars().count() <= SHORT_MOST {
            self.dept_title.clone()
        } else {
            faction_short(&self.faction).to_string()
        }
    }

    fn title(&self) -> String {
        if self.rank_title.is_empty() { format!("Ранг {}", self.rank) } else { self.rank_title.clone() }
    }

    /// «Сержант · VCPD · K9» for a member on duty in uniform; `None` off duty, in plain clothes
    /// or with no rank.
    pub fn line(&self) -> Option<String> {
        if !self.on_duty || self.ghost || self.faction.is_empty() || (self.rank == 0 && self.rank_title.is_empty()) {
            return None;
        }
        let (title, dept) = (self.title(), self.dept_name());
        let parts: Vec<&str> = [title.as_str(), dept.as_str(), self.unit.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
        Some(parts.join(" · "))
    }

    /// The line over the car they drive: the rank on its window, the department, its board; none
    /// over an unmarked car or in plain clothes.
    pub fn car_line(&self) -> Option<String> {
        self.line()?;
        let Some(f) = &self.fleet else {
            let line = format!("{} · {}", self.title(), self.dept_name());
            return Some(if self.board.is_empty() { line } else { format!("{line} · борт {}", self.board) });
        };
        if f.ghost {
            return None;
        }
        let title = if f.rank_title.is_empty() { self.title() } else { f.rank_title.clone() };
        let dept = if f.short.is_empty() { self.dept_name() } else { f.short.clone() };
        Some(if f.plate.is_empty() { format!("{title} · {dept}") } else { format!("{title} · {dept} · борт {}", f.plate) })
    }

    /// The faction's colour, `0xRRGGBB00` (the alpha is the caller's).
    pub fn colour(&self) -> u32 {
        colour(&self.faction)
    }

    /// Takes what `v` says, keeping what it does not (a `char` carries only what changed).
    fn read(&mut self, v: &Value) {
        if let Some(f) = v.get("faction") {
            self.faction = f.as_str().map(|f| clean(f, TITLE_MOST)).unwrap_or_default();
        }
        if let Some(r) = v.get("rank") {
            self.rank = r.as_u64().map_or(0, |r| r.min(255) as u8);
        }
        if v.get("rank_title").is_some() {
            self.rank_title = text(v, "rank_title", TITLE_MOST);
        }
        if let Some(d) = v.get("dept") {
            self.dept = d.as_str().map(|d| clean(d, TITLE_MOST)).unwrap_or_default();
            if self.dept.is_empty() {
                self.board.clear();
                self.dept_short.clear();
                self.dept_title.clear();
                self.unit.clear();
            }
        }
        if v.get("dept_short").is_some() {
            self.dept_short = text(v, "dept_short", SHORT_MOST);
        }
        if v.get("dept_title").is_some() {
            self.dept_title = text(v, "dept_title", TITLE_MOST);
        }
        if v.get("division").is_some() {
            self.unit = unit_short(&text(v, "division", TITLE_MOST));
        }
        // `char_tags`' own (FOOT, K9, …: as drawn), after `division` when both are there.
        if v.get("unit").is_some() {
            self.unit = text(v, "unit", SHORT_MOST);
        }
        if v.get("board").is_some() {
            self.board = text(v, "board", PLATE_MOST);
        }
        if let Some(d) = v.get("on_duty") {
            self.on_duty = d.as_bool() == Some(true);
        }
        if let Some(u) = v.get("uniform") {
            self.ghost = u.get("ghost").and_then(Value::as_bool) == Some(true);
        }
        if let Some(g) = v.get("ghost") {
            self.ghost = g.as_bool() == Some(true);
        }
        if let Some(f) = v.get("fleet") {
            self.fleet = Fleet::from(f);
        }
        if let Some(m) = v.get("car_mods") {
            self.car_mods = m.as_array().into_iter().flatten().filter_map(hash32).filter(|h| *h != 0).take(MOST).collect();
        }
        if let Some(w) = v.get("wear") {
            self.wear = w.as_array().into_iter().flatten().filter_map(hash64).filter(|h| *h != 0).take(MOST).collect();
        }
    }
}

/// A unit (the departments' server's `DIVISIONS`) as drawn; the patrol is everyone's: none.
pub fn unit_short(id: &str) -> String {
    match id {
        "" | "patrol" => String::new(),
        "foot" => "Пеший".into(),
        "k9" => "K9".into(),
        "marine" => "Морской".into(),
        "ciu" => "CIU".into(),
        "swat" => "SWAT".into(),
        other => clean(other, SHORT_MOST),
    }
}

/// A text field of `v`: a string or a number, cut to `most`.
fn text(v: &Value, key: &str, most: usize) -> String {
    match v.get(key) {
        Some(Value::String(s)) => clean(s, most),
        Some(Value::Number(n)) => clean(&n.to_string(), most),
        _ => String::new(),
    }
}

/// A faction's name when the server gives no department.
pub fn faction_short(faction: &str) -> &str {
    match faction {
        "police" => "Полиция",
        "ems" => "EMS",
        "fire" => "Пожарные",
        "rangers" | "ranger" => "Рейнджеры",
        "lawyer" => "Адвокат",
        other => other,
    }
}

/// `0xRRGGBB00`: the police blue, EMS red, the fire service orange, rangers green, others gold.
pub fn colour(faction: &str) -> u32 {
    match faction {
        "police" => 0x5AA0_FF00,
        "ems" => 0xFF60_6000,
        "fire" => 0xFF8C_2800,
        "rangers" | "ranger" => 0x6CC4_6C00,
        _ => 0xE6C3_5A00,
    }
}

/// Printable text, at most `most` characters.
fn clean(s: &str, most: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim().to_string()
}

/// A 32-bit hash: a number, or a string in decimal or `0x` hex.
fn hash32(v: &Value) -> Option<u32> {
    hash64(v).and_then(|h| u32::try_from(h).ok())
}

/// A 64-bit key: a number, or a string in decimal or `0x` hex (a JSON number past 2^53 is
/// sent as a string).
fn hash64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => {
            let s = s.trim();
            match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok(),
                None => s.parse().ok(),
            }
        }
        _ => None,
    }
}

#[derive(Default)]
struct State {
    /// This player's own.
    mine: Badge,
    /// Each player's, by uid, from `char_tags`.
    tags: HashMap<String, Badge>,
    /// The colleagues' ranks from `faction {online}`: their faction is this player's.
    colleagues: HashMap<String, Badge>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// Off a server, or on to another: nothing kept.
pub fn reset() {
    state(|s| *s = State::default());
}

/// `char_tags`: the badges of the whole lobby (an entry with no faction has none).
pub fn tags(payload: &Value) {
    let mut tags = HashMap::new();
    for t in payload.get("tags").and_then(Value::as_array).into_iter().flatten() {
        let uid = t.get("uid").and_then(Value::as_str).unwrap_or_default();
        if uid.is_empty() {
            continue;
        }
        let mut b = Badge::default();
        b.read(t);
        if !b.faction.is_empty() {
            tags.insert(uid.to_string(), b);
        }
    }
    state(|s| s.tags = tags);
}

/// `char`: this player's own, the fields it has.
pub fn mine(c: &Value) {
    state(|s| s.mine.read(c));
}

/// `faction {id, title, rank, rank_title, on_duty, online: [{uid, rank, rank_title?, on_duty}]}`:
/// this player's own, and the colleagues' (with no department said: the faction's name).
pub fn faction(payload: &Value) {
    state(|s| {
        if let Some(id) = payload.get("id") {
            s.mine.faction = id.as_str().map(|f| clean(f, TITLE_MOST)).unwrap_or_default();
        }
        let mut own = payload.clone();
        if let Some(o) = own.as_object_mut() {
            o.remove("faction");
            o.remove("id");
            // A department's own title for the rank (`char`'s: a sheriff's «Помощник шерифа»)
            // is not taken back by the faction's.
            if !s.mine.dept.is_empty() {
                o.remove("rank_title");
            }
        }
        s.mine.read(&own);
        let faction = s.mine.faction.clone();
        s.colleagues = payload
            .get("online")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let uid = m.get("uid").and_then(Value::as_str).filter(|u| !u.is_empty())?;
                let mut b = Badge { faction: faction.clone(), ..Badge::default() };
                b.read(m);
                if b.rank_title.is_empty() && b.rank > 0 {
                    b.rank_title = rank_title(&b.faction, b.rank).to_string();
                }
                Some((uid.to_string(), b))
            })
            .collect();
    });
}

/// The rank titles the server's `factions.rs` gives, for a colleague the list names by number.
pub fn rank_title(faction: &str, rank: u8) -> &'static str {
    const TITLES: [(&str, [&str; 5]); 3] = [
        ("police", ["Кадет", "Офицер", "Сержант", "Лейтенант", "Шеф полиции"]),
        ("ems", ["Стажёр", "Парамедик", "Врач", "Старший врач", "Главврач"]),
        ("lawyer", ["Стажёр", "Адвокат", "Старший адвокат", "Партнёр", "Глава коллегии"]),
    ];
    TITLES
        .iter()
        .find(|t| t.0 == faction)
        .and_then(|t| t.1.get(usize::from(rank).wrapping_sub(1)))
        .copied()
        .unwrap_or("")
}

/// `fleet_car {car: {…} | null}`: this player's department car out, or given back.
pub fn fleet_car(payload: &Value) {
    let car = payload.get("car").and_then(Fleet::from);
    state(|s| s.mine.fleet = car);
}

/// `uid`'s badge on an RP server: the server's tag, else the colleague's from the faction's list.
pub fn badge_of(uid: &str) -> Option<Badge> {
    if !crate::rp::is_rp() {
        return None;
    }
    state(|s| s.tags.get(uid).or_else(|| s.colleagues.get(uid)).cloned())
}

/// The line over `uid`'s head, its colour (`0xRRGGBB00`) and rank, while they are on duty.
pub fn head_of(uid: &str) -> Option<(String, u32, u8)> {
    let b = badge_of(uid)?;
    Some((b.line()?, b.colour(), b.rank))
}

/// The line over the car `uid` drives, and its colour.
pub fn car_of(uid: &str) -> Option<(String, u32)> {
    let b = badge_of(uid)?;
    Some((b.car_line()?, b.colour()))
}

/// What a department car is given: its model (the car must be of it), version and parts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CarLook {
    pub model: String,
    pub preset: u32,
    pub mods: Vec<u32>,
}

impl Badge {
    /// The look of the department car this member has out, on duty; none for an unmarked one
    /// or with nothing to give.
    fn car_look(&self) -> Option<CarLook> {
        let f = self.fleet.as_ref().filter(|f| self.on_duty && !f.ghost && !f.model.is_empty())?;
        (f.preset != 0 || !self.car_mods.is_empty()).then(|| CarLook { model: f.model.clone(), preset: f.preset, mods: self.car_mods.clone() })
    }
}

/// This player's own badge (on an RP server).
pub fn my_badge() -> Option<Badge> {
    crate::rp::is_rp().then(|| state(|s| s.mine.clone()))
}

/// The look of this player's department car, while on duty.
pub fn my_car() -> Option<CarLook> {
    my_badge()?.car_look()
}

/// The look of `uid`'s department car, while on duty.
pub fn car_look_of(uid: &str) -> Option<CarLook> {
    badge_of(uid)?.car_look()
}

/// The insignia this player wears on the duty uniform (empty off duty).
pub fn rank_wear() -> Vec<u64> {
    my_badge().filter(|b| b.on_duty).map(|b| b.wear).unwrap_or_default()
}

/// The insignia `uid` wears on the duty uniform.
pub fn wear_of(uid: &str) -> Vec<u64> {
    badge_of(uid).filter(|b| b.on_duty).map(|b| b.wear).unwrap_or_default()
}

/// `status.ini`'s keys for F10, in `[rp]`: this player's rank line and car's board. Called by
/// `crate::rp::status_text` while it holds its own state: so `crate::rp` is not asked here.
pub fn rp_keys() -> String {
    let b = state(|s| s.mine.clone());
    let board = b.fleet.as_ref().map_or_else(|| b.board.clone(), |f| f.plate.clone());
    format!("rank_line={}\nrank_board={board}\n", b.line().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // The state is the process's: one test drives it from start to end.
    #[test]
    fn badges_from_the_server_and_what_is_drawn() {
        // `crate::rp`'s state (on an RP server or not) is shared with its tests.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rp::welcome(Some(&json!({ "mode": "rp" })));
        reset();

        // A tag with no faction: nothing.
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann", "passport": "1" }] }));
        assert_eq!(head_of("u1"), None);

        // A sergeant of VCPD on duty in K9 with the department's Lowline out; a detective in
        // plain clothes; an EMS off duty; one with no title nor department.
        let lowline = json!({ "id": "vc_lowline", "model": "lowline", "plate": "VCPD-214", "dept": "vcpd", "short": "VCPD",
            "preset": 4_026_066_449u32, "ghost": false, "class": "sedan", "rank_title": "Сержант" });
        tags(&json!({ "tags": [
            { "uid": "u2", "name": "Bob", "passport": "2", "faction": "police", "rank": 3, "rank_title": "Сержант",
              "on_duty": true, "dept": "vcpd", "dept_short": "VCPD", "dept_title": "Vice City Police Department",
              "division": "k9", "fleet": lowline, "car_mods": [1, "0x10", "x", 0], "wear": ["0x100000002", 7] },
            { "uid": "u7", "faction": "police", "rank": 3, "rank_title": "Детектив", "on_duty": true, "dept_short": "VCPD",
              "division": "ciu", "uniform": { "ghost": true }, "fleet": { "model": "stanierg2", "plate": "VCPD-007", "ghost": true } },
            { "uid": "u3", "name": "Eve", "faction": "ems", "rank": 2, "on_duty": false },
            // The departments' server's own form (`dept_tag`): a sheriff's deputy on foot, board 031.
            { "uid": "u8", "name": "Ray", "passport": "8", "faction": "police", "rank": 2, "rank_title": "Помощник шерифа",
              "on_duty": true, "dept": "lc_sheriff", "dept_title": "LCSO", "unit": "FOOT", "board": "031" },
            // A detective of CIU on duty: the server sends a civilian's tag.
            { "uid": "u9", "name": "Dee", "passport": "9" },
            { "uid": "u4", "name": "Max", "faction": "ems", "rank": 1, "on_duty": true },
        ] }));
        assert_eq!(head_of("u2"), Some(("Сержант · VCPD · K9".into(), 0x5AA0_FF00, 3)));
        assert_eq!(car_of("u2"), Some(("Сержант · VCPD · борт VCPD-214".into(), 0x5AA0_FF00)));
        assert_eq!(car_look_of("u2"), Some(CarLook { model: "lowline".into(), preset: 4_026_066_449, mods: vec![1, 16] }));
        assert_eq!(wear_of("u2"), vec![0x1_0000_0002, 7]);
        // Plain clothes and an unmarked car: nothing over either, no livery.
        assert_eq!((head_of("u7"), car_of("u7"), car_look_of("u7")), (None, None, None));
        assert_eq!(head_of("u8"), Some(("Помощник шерифа · LCSO · FOOT".into(), 0x5AA0_FF00, 2)));
        assert_eq!(car_of("u8"), Some(("Помощник шерифа · LCSO · борт 031".into(), 0x5AA0_FF00)));
        assert_eq!(car_look_of("u8"), None, "no preset in a tag: the car's version comes with it");
        assert_eq!((head_of("u9"), car_of("u9")), (None, None));
        // Off duty: nothing over the head, nothing worn.
        assert_eq!(head_of("u3"), None);
        assert!(wear_of("u3").is_empty());
        // No title nor department: the number and the faction; any car they drive: the line.
        assert_eq!(head_of("u4"), Some(("Ранг 1 · EMS".into(), 0xFF60_6000, 1)));
        assert_eq!(car_of("u4"), Some(("Ранг 1 · EMS".into(), 0xFF60_6000)));
        assert_eq!(car_look_of("u4"), None);

        // This player: `char` piece by piece (as the departments' server sends it), `fleet_car`,
        // then the faction's list with the colleagues.
        mine(&json!({ "faction": "police", "rank": 4, "rank_title": "Лейтенант шерифа", "on_duty": false,
            "dept": "lc_sheriff", "dept_short": "LCSO", "division": "patrol", "uniform": null }));
        fleet_car(&json!({ "car": { "model": "granger", "plate": "LCSO-031", "short": "LCSO", "preset": "0xF6263CCA", "rank_title": "Лейтенант шерифа" } }));
        assert_eq!(my_car(), None, "off duty");
        assert!(rank_wear().is_empty());
        mine(&json!({ "on_duty": true, "uniform": { "dept": "lc_sheriff", "rank": 4, "ghost": false }, "car_mods": ["0xF8D9720A"] }));
        assert_eq!(my_car(), Some(CarLook { model: "granger".into(), preset: 0xF626_3CCA, mods: vec![0xF8D9_720A] }));
        assert!(rp_keys().contains("rank_line=Лейтенант шерифа · LCSO\nrank_board=LCSO-031\n"), "{}", rp_keys());
        faction(&json!({ "id": "police", "title": "Полиция", "rank": 4, "rank_title": "Лейтенант", "on_duty": true,
            "online": [{ "uid": "u5", "name": "Kim", "rank": 2, "on_duty": true }, { "uid": "u6", "rank": 5, "on_duty": false }] }));
        let me = my_badge().unwrap();
        assert_eq!((me.dept_short.as_str(), me.rank_title.as_str()), ("LCSO", "Лейтенант шерифа"), "the faction's list keeps the department's");
        assert_eq!(head_of("u5"), Some(("Офицер · Полиция".into(), 0x5AA0_FF00, 2)));
        assert_eq!(head_of("u6"), None);
        // The server's tag wins over the faction's list.
        assert_eq!(head_of("u2").unwrap().0, "Сержант · VCPD · K9");
        // The car given back, then the department left.
        fleet_car(&json!({ "car": null, "despawn": true }));
        assert_eq!(my_car(), None);
        mine(&json!({ "dept": null }));
        assert_eq!(my_badge().unwrap().line().unwrap(), "Лейтенант шерифа · Полиция");

        // Off the RP server: nothing at all.
        crate::rp::welcome(None);
        assert_eq!(head_of("u2"), None);
        crate::rp::welcome(Some(&json!({ "mode": "rp" })));
        reset();
        assert_eq!(head_of("u2"), None);
        crate::rp::welcome(None);
    }

    #[test]
    fn hashes_titles_and_units() {
        assert_eq!(hash32(&json!("0xFFFFFFFF")), Some(u32::MAX));
        assert_eq!(hash32(&json!("0x1FFFFFFFF")), None);
        assert_eq!(hash64(&json!("18446744073709551615")), Some(u64::MAX));
        assert_eq!(hash64(&json!(-1)), None);
        assert_eq!(rank_title("police", 5), "Шеф полиции");
        assert_eq!(rank_title("police", 0), "");
        assert_eq!(rank_title("police", 6), "");
        assert_eq!(faction_short("fire"), "Пожарные");
        assert_eq!((unit_short("patrol"), unit_short("swat"), unit_short("new")), (String::new(), "SWAT".into(), "new".into()));
        // A long title with no short name: the faction's.
        let long = Badge { faction: "police".into(), rank: 1, on_duty: true, dept_title: "Leonida Highway Patrol".into(), ..Badge::default() };
        assert_eq!(long.line().unwrap(), "Ранг 1 · Полиция");
    }
}
