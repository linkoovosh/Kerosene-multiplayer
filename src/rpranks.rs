//! LinkoArts: RP ranks seen in the world (`разбор-видео-K3i6OW8iWxA.md`, №8; the contract:
//! `РП-звания-договор-15.12.md` in the coordinator's notes).
//!
//! * Over the head of a member on duty, above «Имя · №паспорт»: «Сержант · VCPD» in the
//!   faction's colour, and the rank as 1–5 bars under it (`game`'s `ranks_act`).
//! * Over the roof of a car a member on duty drives: «Сержант · VCPD · борт 214».
//! * The service car's version and parts (`car_preset`, `car_mods`): put on this player's car
//!   while on duty at its wheel, and the parts on the copies of the others' cars.
//! * The rank's insignia to wear on the duty uniform (`wear`, item keys as `crate::outfit`'s):
//!   [`rank_wear`] and [`wear_of`] for whoever dresses the uniform.
//!
//! In: `char_tags {tags: [{uid, name, passport, faction?, rank?, rank_title?, on_duty?, dept?,
//! dept_title?, unit?, board?, car_preset?, car_mods?, wear?}]}`; this player's own from `char`
//! (the same names) and `faction {id, rank, rank_title, on_duty, online: [{uid, rank, on_duty}]}`
//! (the colleagues' ranks, when the server's tags carry none yet).
//!
//! No natives here.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::Value;

/// The most mod parts or worn items taken from one badge.
const MOST: usize = 16;
/// The longest a title, a department or a unit is drawn.
const TITLE_MOST: usize = 24;
const BOARD_MOST: usize = 8;

/// What a member of a faction shows of their rank.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Badge {
    pub faction: String,
    /// 1–5; 0: none said.
    pub rank: u8,
    pub rank_title: String,
    pub on_duty: bool,
    pub dept: String,
    pub dept_title: String,
    pub unit: String,
    pub board: String,
    /// The car's version (`_APPLY_VEHICLE_PRESET_BY_HASH`); 0: none.
    pub car_preset: u32,
    /// The car's parts (`_ADD_MOD_ITEM_TO_VEHICLE`).
    pub car_mods: Vec<u32>,
    /// The insignia worn on the uniform: item | variant << 32.
    pub wear: Vec<u64>,
}

impl Badge {
    /// «Сержант · VCPD · K9» for a member on duty; `None` off duty or with no rank.
    pub fn line(&self) -> Option<String> {
        if !self.on_duty || self.faction.is_empty() || (self.rank == 0 && self.rank_title.is_empty()) {
            return None;
        }
        let title = if self.rank_title.is_empty() { format!("Ранг {}", self.rank) } else { self.rank_title.clone() };
        let dept = if self.dept_title.is_empty() { faction_short(&self.faction).to_string() } else { self.dept_title.clone() };
        let parts: Vec<&str> = [title.as_str(), dept.as_str(), self.unit.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
        Some(parts.join(" · "))
    }

    /// The line over a service car: the head's line and its board number.
    pub fn car_line(&self) -> Option<String> {
        let line = self.line()?;
        Some(if self.board.is_empty() { line } else { format!("{line} · борт {}", self.board) })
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
        for (key, field, most) in [
            ("rank_title", &mut self.rank_title, TITLE_MOST),
            ("dept", &mut self.dept, TITLE_MOST),
            ("dept_title", &mut self.dept_title, TITLE_MOST),
            ("unit", &mut self.unit, TITLE_MOST),
            ("board", &mut self.board, BOARD_MOST),
        ] {
            if let Some(t) = v.get(key) {
                *field = match t {
                    Value::String(s) => clean(s, most),
                    Value::Number(n) => clean(&n.to_string(), most),
                    _ => String::new(),
                };
            }
        }
        if let Some(d) = v.get("on_duty") {
            self.on_duty = d.as_bool() == Some(true);
        }
        if let Some(p) = v.get("car_preset") {
            self.car_preset = hash32(p).unwrap_or(0);
        }
        if let Some(m) = v.get("car_mods") {
            self.car_mods = m.as_array().into_iter().flatten().filter_map(hash32).filter(|h| *h != 0).take(MOST).collect();
        }
        if let Some(w) = v.get("wear") {
            self.wear = w.as_array().into_iter().flatten().filter_map(hash64).filter(|h| *h != 0).take(MOST).collect();
        }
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
/// this player's own, and the colleagues' (their department: this player's, unless said).
pub fn faction(payload: &Value) {
    state(|s| {
        if let Some(id) = payload.get("id") {
            s.mine.faction = id.as_str().map(|f| clean(f, TITLE_MOST)).unwrap_or_default();
        }
        let mut own = payload.clone();
        if let Some(o) = own.as_object_mut() {
            o.remove("faction");
            o.remove("id");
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

/// The line over the car `uid` drives, its colour, and the parts its copy is given.
pub fn car_of(uid: &str) -> Option<(String, u32, Vec<u32>)> {
    let b = badge_of(uid)?;
    Some((b.car_line()?, b.colour(), b.car_mods.clone()))
}

/// This player's own badge (on an RP server).
pub fn my_badge() -> Option<Badge> {
    crate::rp::is_rp().then(|| state(|s| s.mine.clone()))
}

/// The version and parts this player's service car is given while they drive it on duty.
pub fn my_car() -> Option<(u32, Vec<u32>)> {
    let b = my_badge().filter(|b| b.on_duty && !b.faction.is_empty())?;
    (b.car_preset != 0 || !b.car_mods.is_empty()).then(|| (b.car_preset, b.car_mods))
}

/// The insignia this player wears on the duty uniform (empty off duty).
pub fn rank_wear() -> Vec<u64> {
    my_badge().filter(|b| b.on_duty).map(|b| b.wear).unwrap_or_default()
}

/// The insignia `uid` wears on the duty uniform.
pub fn wear_of(uid: &str) -> Vec<u64> {
    badge_of(uid).filter(|b| b.on_duty).map(|b| b.wear).unwrap_or_default()
}

/// `status.ini`'s keys for F10, in `[rp]`: this player's rank line and board. Called by
/// `crate::rp::status_text` while it holds its own state: so `crate::rp` is not asked here.
pub fn rp_keys() -> String {
    let b = state(|s| s.mine.clone());
    format!("rank_line={}\nrank_board={}\n", b.line().unwrap_or_default(), b.board)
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

        // A tag with no faction: nothing; one with an old server's fields only: nothing either.
        tags(&json!({ "tags": [{ "uid": "u1", "name": "Ann", "passport": "1" }] }));
        assert_eq!(head_of("u1"), None);

        // A sergeant of VCPD on duty, in K9, in board 214 with a version and parts.
        tags(&json!({ "tags": [
            { "uid": "u2", "name": "Bob", "passport": "2", "faction": "police", "rank": 3, "rank_title": "Сержант",
              "on_duty": true, "dept": "vcpd", "dept_title": "VCPD", "unit": "K9", "board": 214,
              "car_preset": "0x25A217E7", "car_mods": [1, "0x10", "x", 0], "wear": ["0x100000002", 7] },
            { "uid": "u3", "name": "Eve", "faction": "ems", "rank": 2, "on_duty": false },
            { "uid": "u4", "name": "Max", "faction": "ems", "rank": 1, "on_duty": true },
        ] }));
        assert_eq!(head_of("u2"), Some(("Сержант · VCPD · K9".into(), 0x5AA0_FF00, 3)));
        assert_eq!(car_of("u2"), Some(("Сержант · VCPD · K9 · борт 214".into(), 0x5AA0_FF00, vec![1, 16])));
        assert_eq!(wear_of("u2"), vec![0x1_0000_0002, 7]);
        assert_eq!(badge_of("u2").unwrap().car_preset, 0x25A2_17E7);
        // Off duty: nothing over the head, nothing worn.
        assert_eq!(head_of("u3"), None);
        assert!(wear_of("u3").is_empty());
        // No title nor department: the number and the faction.
        assert_eq!(head_of("u4"), Some(("Ранг 1 · EMS".into(), 0xFF60_6000, 1)));

        // This player: `char` piece by piece, then the faction's list with the colleagues.
        mine(&json!({ "faction": "police", "rank": 4, "rank_title": "Лейтенант", "on_duty": false }));
        assert_eq!(my_car(), None);
        assert!(rank_wear().is_empty());
        mine(&json!({ "on_duty": true, "board": "07", "car_mods": ["0xF8D9720A"] }));
        assert_eq!(my_car(), Some((0, vec![0xF8D9_720A])));
        assert!(rp_keys().contains("rank_line=Лейтенант · Полиция\nrank_board=07\n"), "{}", rp_keys());
        faction(&json!({ "id": "police", "title": "Полиция", "rank": 4, "rank_title": "Лейтенант", "on_duty": true,
            "online": [{ "uid": "u5", "name": "Kim", "rank": 2, "on_duty": true }, { "uid": "u6", "rank": 5, "on_duty": false }] }));
        assert_eq!(head_of("u5"), Some(("Офицер · Полиция".into(), 0x5AA0_FF00, 2)));
        assert_eq!(head_of("u6"), None);
        // The server's tag wins over the faction's list.
        assert_eq!(head_of("u2").unwrap().0, "Сержант · VCPD · K9");
        // The faction left: nothing of this player's on the car.
        mine(&json!({ "faction": null }));
        assert_eq!(my_car(), None);

        // Off the RP server: nothing at all.
        crate::rp::welcome(None);
        assert_eq!(head_of("u2"), None);
        crate::rp::welcome(Some(&json!({ "mode": "rp" })));
        reset();
        assert_eq!(head_of("u2"), None);
        crate::rp::welcome(None);
    }

    #[test]
    fn hashes_and_titles() {
        assert_eq!(hash32(&json!("0xFFFFFFFF")), Some(u32::MAX));
        assert_eq!(hash32(&json!("0x1FFFFFFFF")), None);
        assert_eq!(hash64(&json!("18446744073709551615")), Some(u64::MAX));
        assert_eq!(hash64(&json!(-1)), None);
        assert_eq!(rank_title("police", 5), "Шеф полиции");
        assert_eq!(rank_title("police", 0), "");
        assert_eq!(rank_title("police", 6), "");
        assert_eq!(faction_short("fire"), "Пожарные");
        let long = Badge { faction: "police".into(), rank: 1, rank_title: "x".repeat(40), on_duty: true, ..Badge::default() };
        assert_eq!(long.line().unwrap(), "x".repeat(40) + " · Полиция", "a title is cut when read, not when drawn");
    }
}
