//! LinkoArts: a player's start on an RP server (the owner, 19.12, «ТЗ: Стартовый цикл игрока»):
//! the slots, the editor's steps, the backstory, the guide and the slums' shacks. What the server
//! says goes to `status.ini` for the build's windows; the build's orders are checked here.
//!
//! `[rp]` keys: `slots`, `slot_need` (1: two characters and none chosen yet; the first is taken
//! by itself after [`PICK_WAIT`], counted from the way into the world: before it nothing here opens,
//! `crate::entry`), `char_slot`, `char_role`, `backstory`, `spawn_need` (1: the
//! character has no backstory yet), `char_step` (`sex|base|tattoo|clothes|save`), `char_sex`,
//! `char_base`, `char_body` (`fat=0,muscle=0,height=0,hips=0`, `crate::editor_body`), `char_try`
//! (the base tried on and its body, not confirmed yet: `id|fat=1,…`), `char_tattoo` (`id,id`),
//! `char_clothes` (`slot:id,slot:id`), `char_refused`,
//! `shack` (one's own), `locks`, `shack_alarm` (the shack whose lock is being broken) and
//! `shack_alarm_left_s`.
//!
//! Sections (one line a row, `id=…|…`):
//! - `[rp_spawn]` `visa=Рабочая виза|Аэропорт…|Госслужащий…|icon=crest`
//! - `[rp_slots]` `1=Иван Петров|crime|used`, `2=|state|free`
//! - `[rp_base]` `mandy=Мэнди|sex=f|preset=1`
//! - `[rp_wardrobe]` `top_tee=Футболка|slot=top`, `[rp_tattoo]` `arm_anchor=Якорь|arm`
//! - `[rp_guide]` `title`, `hello`, `mark`; `[rp_guide_step]` `sleep=Где переночевать|…`;
//!   `[rp_hotel]` `marbelle=Отель «Марбелл»…|stars=3|day=179|week=1253|free=24|dist=850`
//! - `[rp_shack]` (the page of the one at hand) `id`, `name`, `kind`, `state`, `owner`, `asleep`,
//!   `can` (`take,break,…`), `break_left_s`, `blocked`; `[rp_shacks]`
//!   `pg_trailer_1=Трейлер №1…|trailer|free||asleep=0`; `[rp_frozen]` `pg_trailer_1:lockpick=Отмычка|2`
//!
//! Orders: `rp_slot_pick {slot}`, `rp_char_step {step, value}` (back is allowed, ahead is not; the
//! base's value is `id|fat=1|muscle=0|height=2|hips=-1`, with `|try=1` only tried on, the step
//! not passed: «Подтвердить» sends it without), `rp_char_back {step}` (that step and the ones
//! after it chosen again),
//! `rp_char_save {slot, first_name, last_name, born, role}` (the editor's end: the character is
//! made with its look; no name: the look of the character played is saved), `rp_spawn_pick {id}`,
//! `rp_guide`, `rp_shacks`, `rp_shack {do, id, item, n, vehicle}` (`do`: `open`, `take`, `break`,
//! `claim`, `leave`, `alarm_call`, `stash_put`, `stash_take`, `frozen_take`), `rp_lock_buy`,
//! `rp_rent_week {id}`.
//!
//! No natives here.

use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Two characters and no choice: the first one is taken after this.
pub const PICK_WAIT: Duration = Duration::from_secs(45);

pub const STEPS: [&str; 5] = ["sex", "base", "tattoo", "clothes", "save"];

/// The narrow wardrobe a character starts with: id, title, slot. One a slot.
pub const WARDROBE: [(&str, &str, &str); 12] = [
    ("top_tee", "Футболка", "top"),
    ("top_shirt", "Рубашка", "top"),
    ("top_hoodie", "Худи", "top"),
    ("top_tank", "Майка", "top"),
    ("legs_jeans", "Джинсы", "legs"),
    ("legs_shorts", "Шорты", "legs"),
    ("legs_slacks", "Брюки", "legs"),
    ("legs_sweats", "Спортивные штаны", "legs"),
    ("shoes_sneakers", "Кроссовки", "shoes"),
    ("shoes_boots", "Ботинки", "shoes"),
    ("shoes_flops", "Шлёпанцы", "shoes"),
    ("hat_cap", "Кепка", "hat"),
];

/// The starting tattoos: id, title, zone, sex, the wardrobe piece (the game's own tattoos of the
/// heroes' wardrobe, `Kerosene` `wardrobe_catalog.inc`, sold in the parlours: Jason's for a man,
/// Lucia's for a woman; the player wearing a base is still one of them to the game). Put on through
/// Kerosene's `wear_item` (addon API 1.4). The zone is shown under the title, since the clothes
/// hide most of them: from the category the game itself puts the piece in (`tattooleguprltfrt`…).
pub const TATTOOS: [(&str, &str, &str, &str, u32); 16] = [
    ("m_anchor", "Якорь", "", "m", 0x07D2_9494),
    ("m_ship", "Корабль и якорь", "Левое бедро, спереди", "m", 0xDC6C_D1FC),
    ("m_heart", "Крылатое сердце", "", "m", 0x245B_35BB),
    ("m_star", "Морская звезда", "", "m", 0x5632_912E),
    ("m_sun", "Мандала-солнце", "Правая нога", "m", 0x5182_5B06),
    ("m_gator", "Аллигатор", "", "m", 0x964E_87C0),
    ("m_leonida", "Гатор Леониды", "", "m", 0x4567_FE18),
    ("m_skull", "Крылатый череп", "Шея, сзади", "m", 0xDEBC_90AF),
    ("f_palm", "Пальма", "Левая щиколотка", "f", 0x7EF9_C3A4),
    ("f_wings", "Крылья ангела", "Верх спины", "f", 0x4096_EF86),
    ("f_stars", "Звёзды", "", "f", 0x980B_AAFB),
    ("f_sun", "Солнечный узор", "", "f", 0x6271_2D77),
    ("f_script", "Надпись", "", "f", 0xFD63_9D5A),
    ("f_rose", "Колючая роза", "Правое запястье, внутри", "f", 0x5731_21BC),
    ("f_dragon", "Амфиптер", "Торс, спереди", "f", 0x5758_1772),
    ("f_statue", "Древняя статуя", "", "f", 0x63C5_F467),
];

/// The starting hairstyles by sex (the heroes' wardrobe, as the tattoos): «Причёска» 1..5 the
/// first five, -1..-5 the next five, 0 the base's own.
pub const HAIR: [(&str, [u32; 10]); 2] = [
    ("m", [0xB54C_9127, 0x8EFB_448A, 0x3CF0_7332, 0x597B_4E72, 0x6D1E_E72F, 0xB5C4_CB2A, 0x1DB8_7671, 0x4337_6406, 0x2EE7_4408, 0x3F0A_22D4]),
    ("f", [0xFBE0_74E4, 0x935C_3E48, 0xE8CB_50F5, 0x07F3_877B, 0xFA00_B62E, 0x5063_C02A, 0x4C3B_26B0, 0xB82F_E78D, 0xDB36_E947, 0xBD0E_E48C]),
];

/// The hairstyle piece for «Причёска» `v` of a `sex`; `None`: the base's own. A man's 4th is no
/// longer worn (a yellow helmet on most heads): a character kept with it shows the base's own hair,
/// the kept number stays.
pub fn hair_item(sex: &str, v: i8) -> Option<u32> {
    if (sex, v) == ("m", 4) {
        return None;
    }
    let list = HAIR.iter().find(|(x, _)| *x == sex)?.1;
    let at = match v {
        1..=5 => v - 1,
        -5..=-1 => 4 - v,
        _ => return None,
    };
    list.get(at as usize).copied()
}

/// «Причёска» as the editor's row steps onto it: a man's 4th (a bleached slick-back, a yellow helmet
/// on most heads, 22.12) is passed over, the way the row was going. The numbers stay as they are.
fn hair_offered(sex: &str, was: i8, to: i8) -> i8 {
    match (sex, to) {
        ("m", 4) if was > 4 => 3,
        ("m", 4) => 5,
        _ => to,
    }
}

/// The wardrobe pieces a character's tattoo ids and «Причёска» mean, for its sex.
fn items_of(sex: &str, tattoos: &[String], hair: i8) -> Vec<u32> {
    let mut out: Vec<u32> = tattoos.iter().filter_map(|id| TATTOOS.iter().find(|t| t.0 == id && t.3 == sex)).map(|t| t.4).collect();
    out.extend(hair_item(sex, hair));
    out
}

/// The most tattoos a character starts with.
pub const TATTOO_MOST: usize = 4;

#[derive(Debug, Clone, Default, PartialEq)]
struct Base {
    id: String,
    title: String,
    sex: String,
    preset: bool,
    model: String,
    /// How many own looks (whole outfits) the model has (the server's `looks`): the editor's
    /// clothes are one of them. `None`: not said (the old starting wardrobe by name).
    looks: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Slot {
    slot: i64,
    id: i64,
    name: String,
    role: String,
}

/// The editor: what is chosen so far. `None`: the step is not passed yet.
#[derive(Debug, Clone, Default, PartialEq)]
struct Editor {
    sex: Option<String>,
    base: Option<String>,
    /// The base's body, confirmed with it.
    body: crate::editor_body::Body,
    /// A base tried on (and its body) while the step is not passed.
    trying: Option<(String, crate::editor_body::Body)>,
    tattoo: Option<Vec<String>>,
    /// Tattoos ticked on the tattoo's step, not passed yet (tried on).
    tattoo_try: Option<Vec<String>>,
    clothes: Option<Vec<(String, String)>>,
    refused: String,
}

impl Editor {
    fn step(&self) -> &'static str {
        match (&self.sex, &self.base, &self.tattoo, &self.clothes) {
            (None, ..) => "sex",
            (_, None, ..) => "base",
            (_, _, None, _) => "tattoo",
            (_, _, _, None) => "clothes",
            _ => "save",
        }
    }
}

#[derive(Default)]
struct State {
    on: bool,
    /// The line to the server is lost: nobody to choose with until it greets again.
    away: bool,
    /// id, title, place, about, icon.
    stories: Vec<[String; 5]>,
    bases: Vec<Base>,
    slots: i64,
    list: Vec<Slot>,
    /// The character played: its slot, role, backstory.
    played: Option<(i64, String, Option<String>)>,
    /// Two characters and none chosen; the first is taken then, once the player is in the world.
    pick: bool,
    pick_due: Option<Instant>,
    editor: Editor,
    guide: Option<Value>,
    shack: Option<Value>,
    shacks: Option<Value>,
    alarm: Option<(String, Instant)>,
    my_shack: String,
    /// The model to ask Kerosene for (the fiber takes it) and its look: a base's, the played
    /// character's; 0: none.
    model_ask: Option<(u64, i32)>,
    /// The look worn now (with `model_now`).
    look_now: i32,
    /// The wardrobe pieces (tattoos, hairstyle) put on by this mod now, those to put on or take off
    /// (the fiber hands them to Kerosene one at a time), those of the character played (its kept
    /// look), and Kerosene's last answer.
    items_on: Vec<u32>,
    item_ask: std::collections::VecDeque<(u32, bool)>,
    kept_items: Vec<u32>,
    item_answer: String,
    /// The id of the character played: another one (made, picked) has its base asked for again,
    /// the server's move to its arrival having put the game's own lead back (seen 20.12).
    played_id: Option<i64>,
    /// The model asked for last (0: the save's own).
    model_now: u64,
    /// `going`, `ok`, `error:<why>`.
    model_answer: String,
    /// The server has said which characters there are.
    listed: bool,
    /// One more with every `guide` and every `shack` of the server (a window opens on the change).
    guide_seq: u64,
    shack_seq: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn line(v: &str) -> String {
    v.chars().filter(|c| !c.is_control() && *c != '|').take(200).collect()
}

fn text(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(t)) => line(t),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => u8::from(*b).to_string(),
        _ => String::new(),
    }
}

/// `welcome.rp` of an RP server (`None`: not one, all of this is forgotten).
pub fn welcome(rp: Option<&Value>) {
    crate::entry::reset();
    state(|s| {
        *s = State::default();
        let Some(rp) = rp else { return };
        s.on = true;
        let list = |k: &str| rp.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        s.stories = list("backstories")
            .iter()
            .map(|b| [text(b, "id"), text(b, "title"), text(b, "place"), text(b, "about"), text(b, "icon")])
            .filter(|b| !b[0].is_empty())
            .collect();
        s.bases = rp
            .get("editor")
            .and_then(|e| e.get("bases"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|b| Base {
                id: text(b, "id"),
                title: text(b, "title"),
                sex: text(b, "sex"),
                preset: b.get("preset").and_then(Value::as_bool) == Some(true),
                model: text(b, "model"),
                looks: b.get("looks").and_then(Value::as_u64).map(|n| n.min(32) as u32),
            })
            // A base with a count of its looks but none to choose between (one, or none) has no
            // clothes to pick: not offered (the coordinator, 19.12); a preset is (Artem has one
            // look in the game: his clothes are that one, 20.12).
            .filter(|b| !b.id.is_empty() && (b.preset || b.looks.is_none_or(|n| n >= 2)))
            .collect();
    });
}

/// `characters {list, slots}`: the id to play now, if that is plain (the only one). Two and none
/// played: the choice is the player's ([`due`] takes the first after [`PICK_WAIT`]).
pub fn characters(payload: &Value, playing: bool) -> Option<i64> {
    state(|s| {
        s.slots = payload.get("slots").and_then(Value::as_i64).unwrap_or(1).max(1);
        s.list = payload
            .get("list")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|c| {
                let id = c.get("id").and_then(Value::as_i64)?;
                let slot = c.get("slot").and_then(Value::as_i64).unwrap_or(1);
                Some(Slot { slot, id, name: text(c, "name"), role: text(c, "role") })
            })
            .collect();
        s.list.sort_by_key(|c| c.slot);
        s.listed = true;
        if playing {
            (s.pick, s.pick_due) = (false, None);
            return None;
        }
        match s.list.as_slice() {
            [] => None,
            [one] => Some(one.id),
            _ => {
                s.pick = true;
                None
            }
        }
    })
}

/// Nobody chose in time: the first character's id, once.
pub fn due(now: Instant) -> Option<i64> {
    state(|s| {
        // The time to choose runs from when the window can be seen (`crate::entry`).
        if !s.pick || !crate::entry::entered() {
            return None;
        }
        if now >= *s.pick_due.get_or_insert(now + PICK_WAIT) {
            (s.pick, s.pick_due) = (false, None);
            return s.list.first().map(|c| c.id);
        }
        None
    })
}

/// `char {slot, role, backstory, shack, …}` (null: none played).
pub fn character(c: &Value) {
    state(|s| {
        if c.is_null() {
            s.played = None;
            s.played_id = None;
            return;
        }
        (s.pick, s.pick_due) = (false, None);
        let id = c.get("id").and_then(Value::as_i64);
        if id != s.played_id {
            s.played_id = id;
            s.model_now = 0;
            s.look_now = 0;
        }
        let backstory = c.get("backstory").and_then(Value::as_str).map(line);
        // An older server says neither: no menu then.
        let knows = c.get("spawn_need").is_some();
        s.played = Some((
            c.get("slot").and_then(Value::as_i64).unwrap_or(1),
            text(c, "role"),
            if knows { backstory } else { Some(String::new()) },
        ));
        s.my_shack = c.get("shack").map(|h| text(h, "id")).unwrap_or_default();
        // A character is played: the editor starts anew next time.
        s.editor = Editor::default();
    });
}

/// The start is still the player's to choose: which character, its making, where it came from. They
/// stand still and safe meanwhile (`game::settled`, the owner's run of 22.12: the player was swimming
/// at the berth behind the windows).
pub fn choosing() -> bool {
    state(|s| s.on && !s.away && s.played.as_ref().is_none_or(|(_, _, story)| story.is_none()))
}

/// The session with the server ended, however it did. Nobody is kept safe or still for a server that
/// may never come back; its next greeting starts anew.
pub fn lost() {
    state(|s| s.away = true);
}

pub fn away() -> bool {
    state(|s| s.away)
}

/// The model a base or a kept look names is to be worn (Kerosene's model changer does it, on the
/// fiber): asked once per model. `None`: the look names none, nothing is asked.
pub fn want_model(m: Option<&str>) {
    let Some(key) = m.and_then(|m| u64::from_str_radix(m.trim(), 16).ok()) else { return };
    state(|s| wear(s, key, 0));
}

/// A kept character's look (`m`, and its clothes' look `start.clothes.look`, 1-based) put on.
pub fn want_look(character: Option<&Value>) {
    let Some(c) = character else { return };
    let Some(key) = c.get("m").and_then(Value::as_str).and_then(|m| u64::from_str_radix(m.trim(), 16).ok()) else { return };
    let look = look_index(c.get("start").and_then(|s| s.get("clothes")).and_then(|c| c.get("look")));
    let start = c.get("start");
    let base = start.and_then(|s| s.get("base")).and_then(Value::as_str).unwrap_or_default().to_string();
    let tattoos: Vec<String> =
        start.and_then(|s| s.get("tattoo")).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let hair = start.and_then(|s| s.get("body")).and_then(|b| b.get("hair")).and_then(Value::as_i64).unwrap_or(0).clamp(-5, 5) as i8;
    state(|s| {
        wear(s, key, look);
        let sex = s.bases.iter().find(|b| b.id == base).map(|b| b.sex.clone()).unwrap_or_default();
        s.kept_items = items_of(&sex, &tattoos, hair);
        sync_items(s);
    });
}

/// The pieces wanted on the player now: the editor's (its tattoos, tried or passed, and its
/// «Причёска»), else the played character's kept ones.
fn wanted_items(s: &State) -> Vec<u32> {
    let e = &s.editor;
    let Some(sex) = e.sex.as_deref() else { return s.kept_items.clone() };
    let tattoos = e.tattoo_try.clone().or_else(|| e.tattoo.clone()).unwrap_or_default();
    let hair = e.trying.as_ref().map(|t| t.1.hair).unwrap_or(e.body.hair);
    items_of(sex, &tattoos, hair)
}

/// What is on brought to what is wanted: the pieces off first, then the new ones on.
fn sync_items(s: &mut State) {
    let want = wanted_items(s);
    // Back to the base's own hair: a hairstyle takes that off for good, and off itself leaves the
    // head bald (22.12). The look goes on again whole, and the pieces after it (`model_done`).
    let hair = |list: &[u32]| list.iter().any(|x| HAIR.iter().any(|(_, h)| h.contains(x)));
    if hair(&s.items_on) && !hair(&want) && s.model_now != 0 {
        s.model_ask = s.model_ask.or(Some((s.model_now, s.look_now)));
        s.items_on.clear();
        s.item_ask.clear();
        return;
    }
    for item in s.items_on.clone() {
        if !want.contains(&item) {
            s.item_ask.push_back((item, false));
            s.items_on.retain(|x| *x != item);
        }
    }
    for item in want {
        if !s.items_on.contains(&item) {
            s.item_ask.push_back((item, true));
            s.items_on.push(item);
        }
    }
}

/// The fiber's: the next piece to hand Kerosene (on or off), once the base's model is on.
pub fn take_item() -> Option<(u32, bool)> {
    state(|s| if s.model_answer == "going" || s.model_ask.is_some() { None } else { s.item_ask.pop_front() })
}

/// Kerosene's answer to a piece.
pub fn item_done(ok: bool, why: &str) {
    state(|s| s.item_answer = if ok { "ok".into() } else { format!("error:{}", line(why)) });
}

/// A look's number as kept (`"2"` or `2`, 1-based) as Kerosene's index (0-based).
fn look_index(v: Option<&Value>) -> i32 {
    let n = match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(1),
        Some(Value::String(t)) => t.trim().parse().unwrap_or(1),
        _ => 1,
    };
    (n.clamp(1, 32) - 1) as i32
}

fn wear(s: &mut State, key: u64, look: i32) {
    if s.model_now != key || s.look_now != look || s.model_answer.starts_with("error") {
        s.model_ask = Some((key, look));
    }
}

/// The RP character's base: the model its look is saved with (the player's own ped stays a hero of
/// the story, which the server refuses). The one asked for or put on, whatever Kerosene answered:
/// the owner's Kerosene had no model changer (22.12, «нужен новый Kerosene») and the save, waiting
/// for an `ok`, sent nothing. A new character's, a kept one's on a later entry, the same.
pub fn worn_base() -> Option<u64> {
    state(|s| base_of(s.model_ask, s.model_now))
}

fn base_of(ask: Option<(u64, i32)>, now: u64) -> Option<u64> {
    ask.map(|a| a.0).filter(|k| *k != 0).or((now != 0).then_some(now))
}

/// The fiber's: the model to hand Kerosene now, and its look.
pub fn take_model() -> Option<(u64, i32)> {
    state(|s| {
        let (key, look) = s.model_ask.take()?;
        s.model_now = key;
        s.look_now = look;
        s.model_answer = "going".into();
        Some((key, look))
    })
}

/// Whether the base look, or a tattoo or the hair on it, is still to go on (`crate::dressing`).
pub fn look_going() -> bool {
    state(|s| s.model_ask.is_some() || s.model_answer == "going" || !s.item_ask.is_empty())
}

/// Kerosene's answer.
pub fn model_done(ok: bool, why: &str) {
    state(|s| {
        s.model_answer = if ok { "ok".into() } else { format!("error:{}", line(why)) };
        if ok {
            // A look put on whole replaced the pieces this mod had put on: they go on again.
            s.items_on.clear();
            s.item_ask.clear();
            sync_items(s);
        }
    });
}

/// The server's `guide`, `shack`, `shacks`, `shack_alarm`, `backstories`: `true` when it is one.
pub fn message(op: &str, payload: &Value, now: Instant) -> bool {
    state(|s| match op {
        "guide" => {
            s.guide = Some(payload.clone());
            s.guide_seq += 1;
            true
        }
        "shack" => {
            s.shack = Some(payload.clone());
            s.shack_seq += 1;
            true
        }
        "shacks" => {
            s.shacks = Some(payload.clone());
            true
        }
        "shack_alarm" => {
            let left = payload.get("left_s").and_then(Value::as_u64).unwrap_or(90).min(600);
            s.alarm = Some((text(payload, "id"), now + Duration::from_secs(left)));
            true
        }
        "backstories" => true,
        _ => false,
    })
}

/// The `[rp]` section's keys.
pub fn status_keys(now: Instant) -> Vec<(&'static str, String)> {
    state(|s| {
        if !s.on {
            return Vec::new();
        }
        if s.alarm.as_ref().is_some_and(|a| now >= a.1) {
            s.alarm = None;
        }
        // Nothing opens over the loading screen.
        let seen = crate::entry::entered();
        let e = &s.editor;
        let (slot, role, story) = match &s.played {
            Some((slot, role, story)) => (slot.to_string(), role.clone(), story.clone()),
            None => (String::new(), String::new(), Some(String::new())),
        };
        let locks = s.shacks.as_ref().map(|v| text(v, "locks")).unwrap_or_default();
        vec![
            ("slots", s.slots.max(1).to_string()),
            ("slot_need", u8::from(s.pick && seen).to_string()),
            ("char_slot", slot),
            ("char_role", role),
            ("backstory", story.clone().unwrap_or_default()),
            ("spawn_need", u8::from(story.is_none() && seen).to_string()),
            // Empty: no editor to show (a character is there and nobody began a new one).
            ("char_step", if shown(s) { e.step().to_string() } else { String::new() }),
            ("char_sex", e.sex.clone().unwrap_or_default()),
            ("char_base", e.base.clone().unwrap_or_default()),
            ("char_body", e.body.to_line()),
            ("char_try", e.trying.as_ref().map(|(id, b)| format!("{id}|{}", b.to_line())).unwrap_or_default()),
            ("char_model", s.model_answer.clone()),
            ("char_item", s.item_answer.clone()),
            ("guide_seq", if seen { s.guide_seq } else { 0 }.to_string()),
            ("shack_seq", if seen { s.shack_seq } else { 0 }.to_string()),
            ("char_tattoo", e.tattoo.clone().unwrap_or_default().join(",")),
            (
                "char_clothes",
                e.clothes.clone().unwrap_or_default().iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(","),
            ),
            ("char_refused", line(&e.refused)),
            ("shack", s.my_shack.clone()),
            ("locks", locks),
            ("shack_alarm", s.alarm.as_ref().map(|a| a.0.clone()).unwrap_or_default()),
            (
                "shack_alarm_left_s",
                s.alarm.as_ref().map(|a| a.1.saturating_duration_since(now).as_secs().to_string()).unwrap_or_default(),
            ),
        ]
    })
}

/// The sections after `[rp]`.
pub fn status_sections() -> String {
    state(|s| {
        if !s.on {
            return String::new();
        }
        let mut t = String::new();
        if !s.stories.is_empty() {
            t.push_str("[rp_spawn]\n");
            for [id, title, place, about, icon] in &s.stories {
                t.push_str(&format!("{id}={title}|{place}|{about}|icon={icon}\n"));
            }
        }
        t.push_str("[rp_slots]\n");
        let first_role = s.list.first().map(|c| c.role.clone()).unwrap_or_default();
        for n in 1..=s.slots.max(1) {
            match s.list.iter().find(|c| c.slot == n) {
                Some(c) => t.push_str(&format!("{n}={}|{}|used\n", c.name, c.role)),
                None => {
                    // The free one is offered as the other side of the first.
                    let other = match first_role.as_str() {
                        "crime" => "state",
                        "state" => "crime",
                        _ => "",
                    };
                    t.push_str(&format!("{n}=|{other}|free\n"));
                }
            }
        }
        if !s.bases.is_empty() {
            t.push_str("[rp_base]\n");
            for b in &s.bases {
                t.push_str(&format!("{}={}|sex={}|preset={}\n", b.id, b.title, b.sex, u8::from(b.preset)));
            }
            t.push_str("[rp_wardrobe]\n");
            match base_looks(s) {
                // The base's own looks: one is worn (slot `look`).
                Some(n) => {
                    for i in 1..=n {
                        t.push_str(&format!("look:{i}=Образ {i}|slot=look\n"));
                    }
                }
                None => {
                    for (id, title, slot) in WARDROBE {
                        t.push_str(&format!("{id}={title}|slot={slot}\n"));
                    }
                }
            }
            t.push_str("[rp_tattoo]\n");
            let sex = s.editor.sex.clone().unwrap_or_default();
            for (id, title, zone, _, _) in TATTOOS.iter().filter(|t| sex.is_empty() || t.3 == sex) {
                t.push_str(&format!("{id}={title}|{zone}\n"));
            }
        }
        if let Some(g) = s.guide.as_ref().filter(|_| crate::entry::entered()) {
            t.push_str(&format!("[rp_guide]\ntitle={}\nhello={}\nmark={}\n", text(g, "title"), text(g, "hello"), text(g, "mark")));
            t.push_str("[rp_guide_step]\n");
            for st in g.get("steps").and_then(Value::as_array).into_iter().flatten() {
                t.push_str(&format!("{}={}|{}\n", text(st, "id"), text(st, "title"), text(st, "text")));
            }
            t.push_str("[rp_hotel]\n");
            for h in g.get("hotels").and_then(Value::as_array).into_iter().flatten() {
                t.push_str(&format!(
                    "{}={}|stars={}|day={}|week={}|free={}|dist={}\n",
                    text(h, "id"),
                    text(h, "name"),
                    text(h, "stars"),
                    text(h, "price_day"),
                    text(h, "price_week"),
                    text(h, "free"),
                    text(h, "dist_m")
                ));
            }
        }
        if let Some(h) = &s.shack {
            let can: Vec<String> = h.get("can").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(line).collect();
            t.push_str("[rp_shack]\n");
            for k in ["id", "name", "kind", "state", "owner", "asleep", "break_left_s", "blocked", "locks"] {
                t.push_str(&format!("{k}={}\n", text(h, k)));
            }
            t.push_str(&format!("can={}\n", can.join(",")));
        }
        if let Some(all) = &s.shacks {
            t.push_str("[rp_shacks]\n");
            for h in all.get("list").and_then(Value::as_array).into_iter().flatten() {
                t.push_str(&format!(
                    "{}={}|{}|{}|{}|asleep={}\n",
                    text(h, "id"),
                    text(h, "name"),
                    text(h, "kind"),
                    text(h, "state"),
                    text(h, "owner"),
                    text(h, "asleep")
                ));
            }
            t.push_str("[rp_frozen]\n");
            for f in all.get("frozen").and_then(Value::as_array).into_iter().flatten() {
                t.push_str(&format!("{}:{}={}|{}\n", text(f, "shack"), text(f, "item"), text(f, "title"), text(f, "n")));
            }
        }
        t
    })
}

/// What an order of ours does.
#[derive(Debug, PartialEq)]
pub enum Order {
    /// Sent to the server.
    Send(&'static str, Value),
    /// Done here: answered `ok` at once.
    Local,
}

fn refuse(s: &mut State, code: &str, text: &str) -> Result<Order, String> {
    s.editor.refused = text.to_string();
    Err(code.to_string())
}

/// One step of the editor. Back is allowed (what came after is chosen again), ahead is not.
fn step(s: &mut State, step: &str, value: &str) -> Result<Order, String> {
    let Some(at) = STEPS.iter().position(|x| *x == step) else {
        return refuse(s, "bad_step", "Такого шага нет.");
    };
    let now_at = STEPS.iter().position(|x| *x == s.editor.step()).unwrap_or(0);
    if at > now_at {
        return refuse(s, "step_order", "Сначала закончите предыдущий шаг.");
    }
    let value = value.trim().to_ascii_lowercase();
    match step {
        "sex" => {
            if value != "f" && value != "m" {
                return refuse(s, "bad_sex", "Пол: f или m.");
            }
            s.editor = Editor { sex: Some(value), ..Editor::default() };
        }
        "base" => {
            let sex = s.editor.sex.clone().unwrap_or_default();
            let mut parts = value.split('|').map(str::trim);
            let id = parts.next().unwrap_or_default().to_string();
            let rest: Vec<&str> = parts.collect();
            let trying = rest.iter().any(|p| p.replace(' ', "") == "try=1");
            let Some(mut body) = crate::editor_body::Body::parse(rest.iter().copied().filter(|p| !p.starts_with("try"))) else {
                return refuse(s, "bad_body", "Внешность: шаги от -5 до +5.");
            };
            if !s.bases.iter().any(|b| b.id == id && b.sex == sex) {
                return refuse(s, "bad_base", "Такой основы для этого пола нет.");
            }
            let was = s.editor.trying.as_ref().map_or(s.editor.body.hair, |t| t.1.hair);
            body.hair = hair_offered(&sex, was, body.hair);
            // Seen at once: the base is tried on.
            if let Some(key) = s.bases.iter().find(|b| b.id == id).and_then(|b| u64::from_str_radix(&b.model, 16).ok()) {
                wear(s, key, 0);
            }
            if trying {
                // Only tried on: the step stays, nothing after it is chosen again.
                s.editor.trying = Some((id, body));
            } else {
                s.editor.base = Some(id);
                s.editor.body = body;
                s.editor.trying = None;
                s.editor.tattoo = None;
                s.editor.clothes = None;
            }
        }
        "tattoo" => {
            let mut parts = value.split('|');
            let list = parts.next().unwrap_or_default();
            let trying = parts.any(|p| p.replace(' ', "") == "try=1");
            let sex = s.editor.sex.clone().unwrap_or_default();
            let ids: Vec<String> = list.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect();
            if ids.len() > TATTOO_MOST || ids.iter().any(|i| !TATTOOS.iter().any(|t| t.0 == i && t.3 == sex)) {
                return refuse(s, "bad_tattoo", "Тату — из списка, не больше четырёх.");
            }
            if trying {
                s.editor.tattoo_try = Some(ids);
            } else {
                s.editor.tattoo = Some(ids);
                s.editor.tattoo_try = None;
                s.editor.clothes = None;
            }
        }
        "clothes" if base_looks(s).is_some() => {
            // One of the base's own looks (`look:2`, `|try=1`: only tried on).
            let trying = value.split('|').any(|p| p.replace(' ', "") == "try=1");
            // `look:2`; the build's 0.49.9 window sent its slot before the id (`look:look:2`): both.
            let first = value.split('|').next().unwrap_or_default().trim();
            let n = first.strip_prefix("look:").map(|r| r.strip_prefix("look:").unwrap_or(r)).and_then(|n| n.trim().parse::<u32>().ok());
            let most = base_looks(s).unwrap_or(1);
            let Some(n) = n.filter(|n| (1..=most).contains(n)) else {
                return refuse(s, "bad_clothes", "Одежда — один из образов этой основы.");
            };
            let key = base_key(s);
            if let Some(key) = key {
                wear(s, key, n as i32 - 1);
            }
            if trying {
                s.editor.refused.clear();
                return Ok(Order::Local);
            }
            s.editor.clothes = Some(vec![("look".to_string(), n.to_string())]);
        }
        "clothes" => {
            let mut worn: Vec<(String, String)> = Vec::new();
            for part in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                let (slot, id) = part.split_once(':').unwrap_or(("", part));
                let Some(item) = WARDROBE.iter().find(|w| w.0 == id && (slot.is_empty() || w.2 == slot)) else {
                    return refuse(s, "bad_clothes", "Одежда — только из стартового гардероба.");
                };
                if worn.iter().any(|w| w.0 == item.2) {
                    return refuse(s, "bad_clothes", "На одно место — одна вещь.");
                }
                worn.push((item.2.to_string(), item.0.to_string()));
            }
            // Nobody starts undressed.
            if !["top", "legs", "shoes"].iter().all(|need| worn.iter().any(|w| w.0 == *need)) {
                return refuse(s, "bad_clothes", "Нужны верх, низ и обувь.");
            }
            s.editor.clothes = Some(worn);
        }
        _ => return refuse(s, "bad_step", "Сохраняют командой rp_char_save."),
    }
    s.editor.refused.clear();
    sync_items(s);
    Ok(Order::Local)
}

/// The looks of the base worn now (confirmed, else tried), when the server counts them.
fn base_looks(s: &State) -> Option<u32> {
    let id = s.editor.base.clone().or_else(|| s.editor.trying.as_ref().map(|t| t.0.clone()))?;
    s.bases.iter().find(|b| b.id == id)?.looks
}

/// The model key of the base worn now.
fn base_key(s: &State) -> Option<u64> {
    let id = s.editor.base.clone().or_else(|| s.editor.trying.as_ref().map(|t| t.0.clone()))?;
    s.bases.iter().find(|b| b.id == id).and_then(|b| u64::from_str_radix(&b.model, 16).ok())
}

/// «Назад»: `step` and the ones after it are chosen again (what was chosen at it stays tried on).
fn back(s: &mut State, step: &str) -> Result<Order, String> {
    let Some(at) = STEPS.iter().position(|x| *x == step) else {
        return refuse(s, "bad_step", "Такого шага нет.");
    };
    let now_at = STEPS.iter().position(|x| *x == s.editor.step()).unwrap_or(0);
    if at > now_at {
        return refuse(s, "step_order", "Сначала закончите предыдущий шаг.");
    }
    let e = &mut s.editor;
    match step {
        "sex" => *e = Editor::default(),
        "base" => {
            // The base stays on the player while its step is shown again.
            if let Some(base) = e.base.take() {
                e.trying = Some((base, e.body));
            }
            e.tattoo = None;
            e.clothes = None;
        }
        "tattoo" => {
            e.tattoo = None;
            e.clothes = None;
        }
        "clothes" => e.clothes = None,
        _ => {}
    }
    e.refused.clear();
    sync_items(s);
    Ok(Order::Local)
}

/// The look the editor made: what the server keeps (`m`: the model; `start`: what was chosen).
fn look(s: &State) -> Option<Value> {
    let e = &s.editor;
    let base = s.bases.iter().find(|b| Some(&b.id) == e.base.as_ref())?;
    let clothes: serde_json::Map<String, Value> =
        e.clothes.clone()?.into_iter().map(|(slot, id)| (slot, Value::from(id))).collect();
    let body: serde_json::Map<String, Value> =
        crate::editor_body::Body::KEYS.iter().map(|k| (k.to_string(), Value::from(e.body.get(k).unwrap_or(0)))).collect();
    Some(json!({ "m": base.model, "start": { "base": base.id, "body": body, "tattoo": e.tattoo.clone()?, "clothes": clothes } }))
}

/// Whether the editor is shown (`char_step` not empty): the preview camera looks at the player.
pub fn editing() -> bool {
    state(|s| s.on && shown(s))
}

fn shown(s: &State) -> bool {
    crate::entry::entered() && (s.editor.sex.is_some() || (s.listed && s.list.is_empty() && s.played.is_none()))
}

/// The fiber: the body to put on the base worn now (tried or confirmed), while the editor is
/// shown and the base's model is on the player. `None`: nothing of the editor's to put on.
pub fn body_now() -> Option<(u64, crate::editor_body::Body)> {
    state(|s| {
        if !s.on || !shown(s) {
            return None;
        }
        let e = &s.editor;
        let (id, body) = match (&e.trying, &e.base) {
            (Some((id, body)), _) => (id.clone(), *body),
            (None, Some(id)) => (id.clone(), e.body),
            _ => return None,
        };
        let key = s.bases.iter().find(|b| b.id == id).and_then(|b| u64::from_str_radix(&b.model, 16).ok())?;
        (s.model_now == key && s.model_answer == "ok").then_some((key, body))
    })
}

/// An order of the build's: `None` when it is not one of these.
pub fn order(cmd: &str, get: &dyn Fn(&str) -> String, playing: bool) -> Option<Result<Order, String>> {
    let shack_do = |what: &str| -> Option<&'static str> {
        Some(match what {
            "open" => "shack_open",
            "take" => "shack_take",
            "break" => "shack_break",
            "claim" => "shack_claim",
            "leave" => "shack_leave",
            "alarm_call" => "shack_alarm_call",
            "stash_put" => "shack_stash_put",
            "stash_take" => "shack_stash_take",
            "frozen_take" => "shack_frozen_take",
            // Inside (the server of the places audit: `property_enter`).
            "enter" => "property_enter",
            _ => return None,
        })
    };
    Some(state(|s| match cmd {
        "rp_slot_pick" => {
            if playing {
                return Err("switch_locked".into());
            }
            let slot = get("slot").parse::<i64>().unwrap_or(0);
            let Some(c) = s.list.iter().find(|c| c.slot == slot) else { return Err("bad_slot".into()) };
            (s.pick, s.pick_due) = (false, None);
            Ok(Order::Send("character_select", json!({ "id": c.id })))
        }
        "rp_char_step" => step(s, &get("step"), &get("value")),
        "rp_char_back" => back(s, &get("step")),
        "rp_char_save" => {
            if s.editor.step() != "save" {
                return refuse(s, "step_order", "Сначала пройдите все шаги: пол, основа, тату, одежда.");
            }
            let Some(look) = look(s) else { return refuse(s, "bad_base", "Основа не выбрана.") };
            let first = get("first_name");
            if first.is_empty() {
                // The look of the character played.
                if !playing {
                    return refuse(s, "no_char", "Назовите персонажа: имя, фамилия, дата рождения.");
                }
                return Ok(Order::Send("character_save", json!({ "character": look })));
            }
            // Which slots there are is the server's to say (`bad_slot`).
            let slot = get("slot").parse::<i64>().ok().filter(|n| *n >= 1);
            if s.list.iter().any(|c| Some(c.slot) == slot) {
                return refuse(s, "slot_taken", "Этот слот уже занят.");
            }
            let role = get("role").to_ascii_lowercase();
            if !["", "crime", "state"].contains(&role.as_str()) {
                return refuse(s, "bad_role", "Роль: crime, state или пусто.");
            }
            let mut p = json!({
                "first_name": first, "last_name": get("last_name"), "born": get("born"),
                "sex": s.editor.sex.clone().unwrap_or_default(), "role": role, "look": look,
            });
            if let Some(slot) = slot {
                p["slot"] = json!(slot);
            }
            Ok(Order::Send("character_create", p))
        }
        "rp_spawn_pick" => {
            let id = get("id").to_ascii_lowercase();
            if !s.stories.iter().any(|b| b[0] == id) {
                return Err("bad_backstory".into());
            }
            if !matches!(&s.played, Some((_, _, None))) {
                return Err(if playing { "picked" } else { "no_char" }.into());
            }
            Ok(Order::Send("backstory_pick", json!({ "id": id })))
        }
        "rp_guide" => Ok(Order::Send("guide", json!({}))),
        "rp_shacks" => Ok(Order::Send("shacks", json!({}))),
        "rp_lock_buy" => Ok(Order::Send("lock_buy", json!({}))),
        "rp_rent_week" => Ok(Order::Send("rent", json!({ "id": get("id"), "days": 7 }))),
        "rp_shack" => {
            let Some(op) = shack_do(&get("do")) else { return Err("bad_do".into()) };
            let mut p = json!({ "id": get("id") });
            if op.contains("stash") || op.contains("frozen") {
                p["item"] = json!(get("item"));
                p["n"] = json!(get("n").parse::<i64>().unwrap_or(1));
                p["vehicle"] = json!(get("vehicle"));
            }
            Ok(Order::Send(op, p))
        }
        _ => return Err(String::new()),
    }))
    .filter(|r| r != &Err(String::new()))
}

/// The ops of ours the server answers with a list or a `char`, not an `ok`.
pub fn is_list(op: &str) -> bool {
    matches!(op, "character_select" | "guide" | "shacks")
}

#[cfg(test)]
pub fn reset() {
    state(|s| *s = State::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 22.12: the base is known to the save whether Kerosene put it on or could not (an old
    /// Kerosene), asked for and not yet taken (a later entry), or none at all.
    #[test]
    fn the_characters_base_is_known_to_the_save_whatever_kerosene_said() {
        let mandy = 0x9546_0BFD_B390_7738;
        assert_eq!(base_of(None, mandy), Some(mandy), "put on (ok, or Kerosene said it cannot)");
        assert_eq!(base_of(Some((mandy, 0)), 0), Some(mandy), "asked on entry, not taken yet");
        assert_eq!(base_of(Some((0, 0)), 0), None, "a model taken off");
        assert_eq!(base_of(None, 0), None, "no character");
    }

    fn rp() -> Value {
        json!({
            "backstories": [
                { "id": "visa", "title": "Рабочая виза", "place": "Аэропорт", "about": "Госслужащий", "icon": "crest" },
                { "id": "slums", "title": "Бедолага", "place": "Трейлеры", "about": "Из грязи", "icon": "house" },
            ],
            "editor": { "steps": STEPS, "bases": [
                { "id": "mandy", "title": "Мэнди", "sex": "f", "preset": true, "model": "AA" },
                { "id": "artem", "title": "Артём", "sex": "m", "preset": true, "model": "BB" },
            ] },
        })
    }

    fn get<'a>(f: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> String + 'a {
        move |k| f.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()).unwrap_or_default()
    }

    fn key(k: &str, now: Instant) -> String {
        status_keys(now).into_iter().find(|(n, _)| *n == k).map(|(_, v)| v).unwrap_or_default()
    }

    #[test]
    fn the_clothes_are_one_of_the_bases_own_looks_and_a_base_without_any_is_not_offered() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let mut r = rp();
        r["editor"]["bases"][0]["looks"] = json!(3);
        r["editor"]["bases"].as_array_mut().unwrap().push(json!({ "id": "bare", "title": "Голый", "sex": "f", "model": "CC", "looks": 1 }));
        r["editor"]["bases"][1]["looks"] = json!(1);
        welcome(Some(&r));
        let run = |cmd: &str, f: &[(&str, &str)]| order(cmd, &get(f), false).unwrap();
        characters(&json!({ "list": [], "slots": 2 }), false);
        // One look only: nothing to choose, not offered.
        assert!(!status_sections().contains("bare="));
        // A preset with one look is still offered (Artem).
        assert!(status_sections().contains("artem="));
        assert_eq!(run("rp_char_step", &[("step", "sex"), ("value", "f")]), Ok(Order::Local));
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy")]), Ok(Order::Local));
        assert_eq!(take_model(), Some((0xAA, 0)));
        model_done(true, "");
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "")]), Ok(Order::Local));
        // The wardrobe is the base's three looks.
        assert!(status_sections().contains("look:3=Образ 3|slot=look"), "{}", status_sections());
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "look:4")]), Err("bad_clothes".into()));
        // Tried on: look 2 (Kerosene's index 1), the step stays.
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "look:2|try=1")]), Ok(Order::Local));
        assert_eq!((key("char_step", now), take_model()), ("clothes".into(), Some((0xAA, 1))));
        // The build's 0.49.9 window sent the slot before the look's id (21.12): taken as `look:2`.
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "look:look:2")]), Ok(Order::Local));
        assert_eq!(key("char_step", now), "save");
        let made = run("rp_char_save", &[("first_name", "Анна"), ("last_name", "Ли"), ("born", "1999-03-08"), ("slot", "1")]);
        let Ok(Order::Send(_, p)) = made else { panic!("{made:?}") };
        assert_eq!(p["look"]["start"]["clothes"]["look"], "2");
        // Kept and played again: the base in that look.
        reset();
        want_look(Some(&p["look"]));
        assert_eq!(take_model(), Some((0xAA, 1)));
        reset();
    }

    #[test]
    fn a_character_made_or_picked_has_its_base_put_on_again_and_a_money_update_does_not() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&rp()));
        let kept = json!({ "m": "AA", "start": { "clothes": { "look": "1" } } });
        want_look(Some(&kept));
        assert_eq!(take_model(), Some((0xAA, 0)));
        model_done(true, "");
        // The same look again: already on, not asked.
        want_look(Some(&kept));
        assert_eq!(take_model(), None);
        // The character made (the server then moves the player, the game's lead back on).
        character(&json!({ "id": 7, "slot": 1, "role": "" }));
        want_look(Some(&kept));
        assert_eq!(take_model(), Some((0xAA, 0)));
        model_done(true, "");
        // Its money changing: the same character, nothing asked.
        character(&json!({ "id": 7, "slot": 1, "role": "", "cash": 50 }));
        want_look(Some(&kept));
        assert_eq!(take_model(), None);
        reset();
    }

    #[test]
    fn tattoos_and_a_hairstyle_go_on_as_wardrobe_pieces_tried_kept_and_put_back() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&rp()));
        let run = |cmd: &str, f: &[(&str, &str)]| order(cmd, &get(f), false).unwrap();
        characters(&json!({ "list": [], "slots": 2 }), false);
        assert_eq!(run("rp_char_step", &[("step", "sex"), ("value", "f")]), Ok(Order::Local));
        // A hairstyle tried with the base: on once the model is.
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy|hair=2|try=1")]), Ok(Order::Local));
        assert_eq!(take_item(), None, "not before the model is on");
        assert_eq!(take_model(), Some((0xAA, 0)));
        model_done(true, "");
        let hair = hair_item("f", 2).unwrap();
        assert_eq!(take_item(), Some((hair, true)));
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy|hair=2")]), Ok(Order::Local));
        // Tattoos ticked: tried on at once, the step not passed; one taken off again.
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "f_palm,f_rose|try=1")]), Ok(Order::Local));
        assert_eq!(key("char_step", now), "tattoo");
        assert_eq!((take_item(), take_item()), (Some((0x7EF9_C3A4, true)), Some((0x5731_21BC, true))));
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "f_rose|try=1")]), Ok(Order::Local));
        assert_eq!(take_item(), Some((0x7EF9_C3A4, false)));
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "f_rose")]), Ok(Order::Local));
        assert_eq!((key("char_step", now), take_item()), ("clothes".into(), None));
        // The base's look put on again (a new character played): the pieces go on again after it.
        reset();
        welcome(Some(&rp()));
        want_look(Some(&json!({ "m": "AA", "start": { "base": "mandy", "tattoo": ["f_rose"], "body": { "hair": 2 } } })));
        assert_eq!(take_model(), Some((0xAA, 0)));
        assert_eq!(take_item(), None);
        model_done(true, "");
        assert_eq!((take_item(), take_item()), (Some((0x5731_21BC, true)), Some((hair, true))));
        // Back to the base's own hair, the tattoo kept: the look again, never just the hairstyle off
        // (22.12: bald in the game), then the tattoo.
        want_look(Some(&json!({ "m": "AA", "start": { "base": "mandy", "tattoo": ["f_rose"], "body": { "hair": 0 } } })));
        assert_eq!(take_item(), None);
        assert_eq!(take_model(), Some((0xAA, 0)));
        model_done(true, "");
        assert_eq!((take_item(), take_item()), (Some((0x5731_21BC, true)), None));
        // A man's fourth is passed over both ways; a kept character's stays what it was.
        assert_eq!((hair_offered("m", 3, 4), hair_offered("m", 5, 4), hair_offered("f", 3, 4)), (5, 3, 4));
        assert_eq!((hair_item("m", 4), hair_item("f", 4)), (None, Some(HAIR[1].1[3])), "kept with the helmet: the base's own hair");
        // «Причёска» 0: the base's own; -1 the sixth.
        assert_eq!((hair_item("m", 0), hair_item("m", -1)), (None, Some(HAIR[0].1[5])));
        reset();
    }

    #[test]
    fn a_base_is_tried_on_with_its_body_confirmed_apart_and_back_shows_a_step_again() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&rp()));
        let run = |cmd: &str, f: &[(&str, &str)]| order(cmd, &get(f), false).unwrap();
        characters(&json!({ "list": [], "slots": 2 }), false);
        assert!(editing());
        assert_eq!(run("rp_char_step", &[("step", "sex"), ("value", "f")]), Ok(Order::Local));
        // Tried on: the step stays «base», the try is said, the model is asked for.
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy|fat=2|height=-1|try=1")]), Ok(Order::Local));
        assert_eq!((key("char_step", now), key("char_try", now)), ("base".into(), "mandy|fat=2,muscle=0,height=-1,chest=0,hips=0,butt=0,hair=0".into()));
        assert_eq!(take_model(), Some((0xAA, 0)));
        // Its body goes on only once Kerosene said the model is on.
        assert_eq!(body_now(), None);
        model_done(true, "");
        assert_eq!(body_now().map(|(k, b)| (k, b.fat, b.height)), Some((0xAA, 2, -1)));
        // A step out of range is refused.
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy|fat=9|try=1")]), Err("bad_body".into()));
        // «Подтвердить»: the step is passed with its body.
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy|fat=2|muscle=1")]), Ok(Order::Local));
        assert_eq!((key("char_step", now), key("char_body", now), key("char_try", now)), ("tattoo".into(), "fat=2,muscle=1,height=0,chest=0,hips=0,butt=0,hair=0".into(), String::new()));
        // «Назад» from the tattoo: the base's step again, the base kept on as a try.
        assert_eq!(run("rp_char_back", &[("step", "base")]), Ok(Order::Local));
        assert_eq!((key("char_step", now), key("char_try", now)), ("base".into(), "mandy|fat=2,muscle=1,height=0,chest=0,hips=0,butt=0,hair=0".into()));
        assert_eq!(run("rp_char_back", &[("step", "clothes")]), Err("step_order".into()));
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy|fat=2|muscle=1")]), Ok(Order::Local));
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "")]), Ok(Order::Local));
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "top:top_tee,legs:legs_jeans,shoes:shoes_sneakers")]), Ok(Order::Local));
        // The body is kept with the look.
        let made = run("rp_char_save", &[("first_name", "Анна"), ("last_name", "Ли"), ("born", "1999-03-08"), ("slot", "1")]);
        let Ok(Order::Send(_, p)) = made else { panic!("{made:?}") };
        assert_eq!((p["look"]["start"]["body"]["fat"].as_i64(), p["look"]["start"]["body"]["muscle"].as_i64()), (Some(2), Some(1)));
        // Back to the sex: everything chosen again.
        assert_eq!(run("rp_char_back", &[("step", "sex")]), Ok(Order::Local));
        assert_eq!(key("char_step", now), "sex");
        reset();
    }

    #[test]
    fn the_editors_steps_go_in_order_back_is_allowed_and_the_end_makes_the_character_with_its_look() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&rp()));
        let run = |cmd: &str, f: &[(&str, &str)]| order(cmd, &get(f), false).unwrap();
        // Before the server said who there is: no editor. Nobody there: the editor.
        assert_eq!(key("char_step", now), "");
        characters(&json!({ "list": [], "slots": 2 }), false);
        assert_eq!(key("char_step", now), "sex");
        // Ahead of the order: refused, and said.
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "top:top_tee")]), Err("step_order".into()));
        assert!(!key("char_refused", now).is_empty());
        assert_eq!(run("rp_char_save", &[("first_name", "Анна")]), Err("step_order".into()));
        assert_eq!(run("rp_char_step", &[("step", "sex"), ("value", "f")]), Ok(Order::Local));
        assert_eq!((key("char_step", now), key("char_sex", now), key("char_refused", now)), ("base".into(), "f".into(), String::new()));
        // A man's base is not a woman's.
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "artem")]), Err("bad_base".into()));
        assert_eq!(run("rp_char_step", &[("step", "base"), ("value", "mandy")]), Ok(Order::Local));
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "f_palm,dragon")]), Err("bad_tattoo".into()));
        // A man's tattoo is not a woman's.
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "m_anchor")]), Err("bad_tattoo".into()));
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "")]), Ok(Order::Local));
        // Only the starting wardrobe, a thing a slot, nobody undressed.
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "top:fur_coat")]), Err("bad_clothes".into()));
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", "top:top_tee,legs:legs_jeans")]), Err("bad_clothes".into()));
        let worn = "top:top_tee,legs:legs_jeans,shoes:shoes_sneakers";
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", worn)]), Ok(Order::Local));
        assert_eq!((key("char_step", now), key("char_clothes", now)), ("save".into(), worn.into()));
        // Back to the tattoo: the clothes are chosen again.
        assert_eq!(run("rp_char_step", &[("step", "tattoo"), ("value", "f_palm")]), Ok(Order::Local));
        assert_eq!(key("char_step", now), "clothes");
        assert_eq!(run("rp_char_step", &[("step", "clothes"), ("value", worn)]), Ok(Order::Local));

        let made = run("rp_char_save", &[("first_name", "Анна"), ("last_name", "Ли"), ("born", "1999-03-08"), ("slot", "2"), ("role", "state")]);
        let Ok(Order::Send(op, p)) = made else { panic!("{made:?}") };
        assert_eq!((op, p["sex"].as_str(), p["slot"].as_i64(), p["role"].as_str()), ("character_create", Some("f"), Some(2), Some("state")));
        assert_eq!((p["look"]["m"].as_str(), p["look"]["start"]["tattoo"][0].as_str()), (Some("AA"), Some("f_palm")));
        assert_eq!(p["look"]["start"]["clothes"]["shoes"], "shoes_sneakers");
        // No name and nobody played: nothing to save the look to.
        assert_eq!(run("rp_char_save", &[]), Err("no_char".into()));
        assert!(matches!(order("rp_char_save", &get(&[]), true), Some(Ok(Order::Send("character_save", _)))));
        assert_eq!(order("rp_unknown", &get(&[]), false), None);
        reset();
    }

    #[test]
    fn two_characters_wait_for_a_choice_and_a_character_without_a_backstory_needs_one() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&rp()));
        let one = json!({ "list": [{ "id": 7, "slot": 1, "name": "Анна Ли", "role": "crime" }], "slots": 2 });
        assert_eq!(characters(&one, false), Some(7));
        assert!(status_sections().contains("[rp_slots]\n1=Анна Ли|crime|used\n2=|state|free\n"));
        let two = json!({ "list": [
            { "id": 9, "slot": 2, "name": "Олег Ким", "role": "state" }, { "id": 7, "slot": 1, "name": "Анна Ли", "role": "crime" },
        ], "slots": 2 });
        assert_eq!(characters(&two, false), None);
        assert_eq!(key("slot_need", now), "1");
        assert_eq!(due(now + Duration::from_secs(10)), None);
        assert_eq!(order("rp_slot_pick", &get(&[("slot", "3")]), false), Some(Err("bad_slot".into())));
        assert_eq!(order("rp_slot_pick", &get(&[("slot", "2")]), false), Some(Ok(Order::Send("character_select", json!({ "id": 9 })))));
        assert_eq!(key("slot_need", now), "0");
        // Nobody chose: the first, once.
        assert_eq!(characters(&two, false), None);
        assert_eq!(due(now), None);
        assert_eq!(due(now + PICK_WAIT), Some(7));
        assert_eq!(due(now + PICK_WAIT), None);
        // No swap while one is played.
        assert_eq!(order("rp_slot_pick", &get(&[("slot", "1")]), true), Some(Err("switch_locked".into())));

        // The backstory: needed once.
        assert_eq!(order("rp_spawn_pick", &get(&[("id", "visa")]), false), Some(Err("no_char".into())));
        character(&json!({ "slot": 2, "role": "state", "backstory": null, "spawn_need": true, "shack": null }));
        assert_eq!((key("spawn_need", now), key("char_slot", now), key("char_role", now)), ("1".into(), "2".into(), "state".into()));
        assert!(status_sections().contains("[rp_spawn]\nvisa=Рабочая виза|Аэропорт|Госслужащий|icon=crest\n"));
        assert_eq!(order("rp_spawn_pick", &get(&[("id", "moon")]), true), Some(Err("bad_backstory".into())));
        assert_eq!(order("rp_spawn_pick", &get(&[("id", "slums")]), true), Some(Ok(Order::Send("backstory_pick", json!({ "id": "slums" })))));
        character(&json!({ "slot": 2, "role": "state", "backstory": "slums", "spawn_need": false, "shack": { "id": "pg_trailer_1" } }));
        assert_eq!((key("spawn_need", now), key("backstory", now), key("shack", now)), ("0".into(), "slums".into(), "pg_trailer_1".into()));
        assert_eq!(order("rp_spawn_pick", &get(&[("id", "visa")]), true), Some(Err("picked".into())));
        // An older server says nothing of it: no menu.
        character(&json!({ "first_name": "Анна" }));
        assert_eq!(key("spawn_need", now), "0");
        reset();
    }

    /// 22.12: «почему начинает показывать когда даже в игру не загрузился?»
    #[test]
    fn nothing_of_the_start_opens_before_the_world_and_the_choice_is_timed_from_there() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let min = |n: u64| now + Duration::from_secs(n * 60);
        let two = json!({ "list": [{ "id": 7, "slot": 1, "name": "Анна Ли" }, { "id": 9, "slot": 2, "name": "Олег Ким" }], "slots": 2 });
        // The server first, the world ten minutes later.
        crate::entry::set(false);
        welcome(Some(&rp()));
        assert_eq!(characters(&two, false), None);
        for m in 0..10 {
            assert_eq!((key("slot_need", min(m)), due(min(m))), ("0".into(), None), "minute {m}");
        }
        crate::entry::set(true);
        assert_eq!(key("slot_need", min(10)), "1");
        assert_eq!(due(min(10)), None, "not at once: the time to choose begins here");
        assert_eq!(due(min(10) + PICK_WAIT - Duration::from_secs(1)), None);
        assert_eq!(due(min(10) + PICK_WAIT), Some(7));
        // «Откуда ты прибыл», the guide.
        crate::entry::set(false);
        character(&json!({ "id": 7, "slot": 1, "backstory": null, "spawn_need": true }));
        message("guide", &json!({ "title": "Гид" }), now);
        assert_eq!((key("spawn_need", now), key("guide_seq", now)), ("0".into(), "0".into()));
        assert!(!status_sections().contains("[rp_guide]"));
        crate::entry::set(true);
        assert_eq!((key("spawn_need", now), key("guide_seq", now)), ("1".into(), "1".into()));
        assert!(status_sections().contains("[rp_guide]\ntitle=Гид"));
        // The world first (a server gone and back): at once.
        welcome(Some(&rp()));
        assert_eq!((characters(&two, false), key("slot_need", now)), (None, "1".into()));
        // Nobody made yet: the editor waits too.
        for on in [false, true] {
            crate::entry::set(on);
            welcome(Some(&rp()));
            assert_eq!(characters(&json!({ "list": [], "slots": 1 }), false), None);
            assert_eq!((editing(), key("char_step", now).is_empty()), (on, !on));
        }
        reset();
    }

    #[test]
    fn the_player_is_kept_safe_until_the_last_choice_is_made() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        assert!(!choosing(), "no RP server");
        welcome(Some(&rp()));
        assert!(choosing(), "no character yet");
        characters(&json!({ "list": [{ "id": 7, "slot": 1 }, { "id": 9, "slot": 2 }], "slots": 2 }), false);
        assert!(choosing(), "two to choose between");
        character(&json!({ "id": 7, "slot": 1, "backstory": null, "spawn_need": true }));
        assert!(choosing(), "where it came from");
        character(&json!({ "id": 7, "slot": 1, "backstory": "visa", "spawn_need": false }));
        assert!(!choosing());
        character(&json!({ "id": 7, "slot": 1 }));
        assert!(!choosing(), "a server that knows no backstories asks for none");
        // The line lost before the choice; the server back.
        welcome(Some(&rp()));
        assert!(choosing());
        lost();
        assert!(!choosing() && away());
        welcome(Some(&rp()));
        assert!(choosing() && !away());
        reset();
    }

    #[test]
    fn the_guide_and_a_shack_go_to_the_status_and_the_shacks_orders_to_the_server() {
        let _one = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        welcome(Some(&rp()));
        let guide = json!({ "title": "Гид штата Леонида", "hello": "Добро пожаловать", "mark": "marbelle",
            "steps": [{ "id": "sleep", "title": "Где переночевать", "text": "Отели ниже" }],
            "hotels": [{ "id": "marbelle", "name": "Отель «Марбелл»", "stars": 3, "price_day": 179, "price_week": 1253, "free": 24, "dist_m": 850.0 }] });
        assert!(message("guide", &guide, now) && !message("homes", &json!({}), now));
        let t = status_sections();
        assert!(t.contains("[rp_guide]\ntitle=Гид штата Леонида\nhello=Добро пожаловать\nmark=marbelle\n"), "{t}");
        assert!(t.contains("[rp_hotel]\nmarbelle=Отель «Марбелл»|stars=3|day=179|week=1253|free=24|dist=850"), "{t}");
        message("shack", &json!({ "id": "pg_trailer_1", "name": "Трейлер №1", "kind": "trailer", "state": "taken", "owner": "Анна Ли",
            "asleep": true, "can": ["break"], "break_left_s": null, "blocked": false, "locks": 1 }), now);
        let t = status_sections();
        assert!(t.contains("[rp_shack]\nid=pg_trailer_1\nname=Трейлер №1\nkind=trailer\nstate=taken\nowner=Анна Ли\nasleep=1\n"), "{t}");
        assert!(t.contains("can=break\n"));
        message("shack_alarm", &json!({ "id": "pg_trailer_1", "left_s": 90 }), now);
        assert_eq!((key("shack_alarm", now), key("shack_alarm_left_s", now)), ("pg_trailer_1".into(), "90".into()));
        assert_eq!(key("shack_alarm", now + Duration::from_secs(91)), "");
        let o = order("rp_shack", &get(&[("do", "frozen_take"), ("id", "pg_trailer_1"), ("item", "lockpick"), ("n", "2"), ("vehicle", "burrito")]), true);
        assert_eq!(o, Some(Ok(Order::Send("shack_frozen_take", json!({ "id": "pg_trailer_1", "item": "lockpick", "n": 2, "vehicle": "burrito" })))));
        assert_eq!(order("rp_shack", &get(&[("do", "burn")]), true), Some(Err("bad_do".into())));
        assert_eq!(order("rp_rent_week", &get(&[("id", "marbelle")]), true), Some(Ok(Order::Send("rent", json!({ "id": "marbelle", "days": 7 })))));
        // Off an RP server: nothing.
        welcome(None);
        assert!(status_sections().is_empty() && status_keys(now).is_empty());
        reset();
    }
}
