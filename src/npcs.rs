//! LinkoArts: who stands at an RP server's places (the owner, 22.12: a guide at each arrival,
//! someone alive where a job is taken, a wound treated, a thing sold).
//!
//! A place of the server's list may carry `npc: {model, h?, pose?, at?}` (server-core `npcs.rs`): a
//! street model of the game's, the way it faces (degrees, 0 north, counter-clockwise; none: towards
//! the player), what it does (`clipboard`) and where, when not at the place itself. An older server
//! names nobody: its `guide` places have the guide all the same. Here is the list and who of it is
//! made; the fiber (`game::npc_act`) makes them and says where their feet are
//! (`crate::places::set_npc`), for the sign over the head and the light under them.

use serde_json::Value;
#[cfg(not(test))]
use std::sync::Mutex;

/// How near the player one is made, and how far taken away again, m.
pub const NEAR: f32 = 70.0;
pub const FAR: f32 = 90.0;
/// The most at once; two nearer to each other than this are one (a station and its desks), m.
pub const MOST: usize = 6;
pub const APART: f32 = 2.5;
/// How much nearer one who stands already counts: two at the same distance do not take turns.
const KEPT: f32 = 10.0;
/// The guide of a server that names no model.
pub const MODEL: &str = "a_f_m_aa_corporate_formal_mixed_high_00";
/// A ped's middle over its feet: where the game has a ped is where its middle is (the player is put
/// at the ground and this, `progress_act`, `enter_act`).
pub const MIDDLE: f32 = 1.0;
/// The top of a standing person's head over their feet, m.
pub const HEAD: f32 = 1.8;
/// Ground this far from the place's own height is another floor's, m.
const FLOOR: f32 = 1.2;
/// When no spot has such ground: this far under the place's height is still its ground (a height
/// taken at a player's middle, a kerb), m.
const UNDER: f32 = 2.5;
/// One who stands is this near their point, and their feet this near the ground under them, m.
pub const STANDS: f32 = 1.0;
const ON_GROUND: f32 = 0.6;

/// The looks of the people at places, `model<TAB>key,key,…`: left to itself the game dresses a model
/// anew each time it is made, so everyone met another person there, and another one after coming back.
const LOOKS: &str = include_str!("npc_looks.tsv");

fn look_in(table: &str, id: &str, model: &str) -> Vec<u64> {
    let rows: Vec<&str> =
        table.lines().filter_map(|l| l.trim().split_once('\t')).filter(|(m, _)| *m == model).map(|(_, keys)| keys).collect();
    let n = id.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)) >> 32;
    let Some(row) = rows.get(n as usize % rows.len().max(1)) else { return Vec::new() };
    crate::outfit::from_wire(&row.split(',').map(str::to_owned).collect::<Vec<_>>())
}

/// What the one at the place `id` wears, the same for every player and every time; empty: this
/// model's looks are not known yet, the game dresses them.
pub fn look_of(id: &str, model: &str) -> Vec<u64> {
    look_in(LOOKS, id, model)
}

/// How the sight from where a newcomer appears to their guide is told in the log: `head` and `chest`
/// are what a line to each met first (what it is, m before the guide). One of the two free is enough.
pub fn sight(head: Option<(&str, f32)>, chest: Option<(&str, f32)>) -> Result<(), String> {
    match (head, chest) {
        (Some((what, m)), Some(_)) => Err(format!("{what} {m:.1} m before them")),
        _ => Ok(()),
    }
}

/// What the game says of one who was made.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub exists: bool,
    pub model: u64,
    pub visible: bool,
    /// Their middle.
    pub at: [f32; 3],
    /// The ground under them, when the game knows it.
    pub ground: Option<f32>,
}

/// Whether one made as `model` at `at` (their middle) is there to be seen; else why not. `new`:
/// not found so before, so the ground under them must be known (it goes out of memory later, when
/// the player walks away, and they are frozen).
pub fn stands(s: &Seen, model: u64, at: [f32; 3], new: bool) -> Result<(), String> {
    if !s.exists {
        return Err("the game took them away".into());
    }
    if s.model != model {
        return Err(format!("the game made another model, 0x{:016X} for 0x{model:016X}", s.model));
    }
    let off = ((s.at[0] - at[0]).powi(2) + (s.at[1] - at[1]).powi(2) + (s.at[2] - at[2]).powi(2)).sqrt();
    if off.is_nan() || off > STANDS {
        return Err(format!("{off:.1} m off their point, at ({:.1} {:.1} {:.1})", s.at[0], s.at[1], s.at[2]));
    }
    match s.ground.map(|g| s.at[2] - MIDDLE - g) {
        None if new => return Err("no ground known under them".into()),
        Some(up) if up.abs() > ON_GROUND => return Err(format!("their feet are {up:.1} m over the ground")),
        _ => {}
    }
    if !s.visible {
        return Err("invisible".into());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Npc {
    /// The place's id.
    pub id: String,
    pub model: String,
    /// Degrees; `None`: towards the nearest road, the same for every player (the player where the
    /// game knows no road there).
    pub h: Option<f32>,
    pub pose: Option<Pose>,
    /// Where to stand, the best first (beside the door, the place itself); the ground's height.
    pub spots: Vec<[f32; 2]>,
    pub z: Option<f32>,
    /// Where the newcomer who is to see them appears (a guide's), the ground's height.
    pub from: Option<[f32; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Clipboard,
}

impl Pose {
    /// The game's in-place scenario («Stand Clipboard Inventory (Male)», `crate::jobs::scenario_of`).
    pub fn scenario(self) -> u32 {
        match self {
            Pose::Clipboard => 0xD5BA_327D,
        }
    }
}

#[derive(Default)]
struct State {
    list: Vec<Npc>,
}

#[cfg(not(test))]
static STATE: Mutex<State> = Mutex::new(State { list: Vec::new() });

#[cfg(test)]
thread_local! {
    /// Each test its own list: others beside it (`rp`, `net`) set and forget the process's.
    static MINE: std::cell::RefCell<State> = const { std::cell::RefCell::new(State { list: Vec::new() }) };
}

#[cfg(test)]
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    MINE.with(|s| f(&mut s.borrow_mut()))
}

#[cfg(not(test))]
fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A street, service or gang model's name; the story's (`cs_`, `ig_`, `player_`) are nobody's guide.
fn model_ok(m: &str) -> bool {
    m.len() <= 80
        && ["a_", "s_", "g_"].iter().any(|p| m.starts_with(p))
        && m.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn parse(place: &Value) -> Option<Npc> {
    let id = place.get("id")?.as_str().filter(|i| !i.is_empty())?;
    let (at, z) = crate::places::at_of(place.get("pos"))?;
    let npc = place.get("npc").filter(|n| n.is_object());
    let guide = place.get("kind").and_then(Value::as_str) == Some("guide");
    let model = match npc.and_then(|n| n.get("model")).and_then(Value::as_str) {
        Some(m) if model_ok(m) => m,
        _ if guide => MODEL,
        _ => return None,
    };
    let own = npc.and_then(|n| crate::places::at_of(n.get("at")));
    let mut spots: Vec<[f32; 2]> = own.iter().map(|o| o.0).collect();
    spots.push(at);
    Some(Npc {
        id: id.to_string(),
        model: model.to_string(),
        h: npc.and_then(|n| n.get("h")).and_then(Value::as_f64).map(|h| h as f32).filter(|h| h.is_finite()),
        pose: match npc.and_then(|n| n.get("pose")).and_then(Value::as_str) {
            Some("clipboard") => Some(Pose::Clipboard),
            _ => None,
        },
        spots,
        z: own.and_then(|o| o.1).or(z),
        from: npc.and_then(|n| crate::places::at_of(n.get("from"))).and_then(|([x, y], z)| Some([x, y, z?])),
    })
}

/// The server's whole list of places, as `crate::places::set_list` has it.
pub fn set_list(list: Option<&Value>) {
    let npcs = list.and_then(Value::as_array).map_or(Vec::new(), |l| l.iter().filter_map(parse).collect());
    state(|s| s.list = npcs);
}

pub fn reset() {
    state(|s| s.list.clear());
}

/// Whether someone stands at the place `id` by the server's list, made here already or not: its sign
/// is over their head, not on the ground.
pub fn at_place(id: &str) -> bool {
    state(|s| s.list.iter().any(|n| n.id == id))
}

/// The top of the head of the one at the place `id`, while they stand in this game.
pub fn head(id: &str) -> Option<[f32; 3]> {
    crate::places::npc_of(id).map(|[x, y, z]| [x, y, z + HEAD])
}

fn flat(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Who is to stand round the player at `me`: the nearest [`MOST`] within [`NEAR`] ([`FAR`] for one
/// who stands already: `up`), one of those too near each other.
pub fn wanted(me: [f32; 3], up: &[String]) -> Vec<Npc> {
    state(|s| {
        let mut near: Vec<(f32, &Npc)> = s
            .list
            .iter()
            .filter_map(|n| {
                let d = flat(n.spots[0], me);
                let stands = up.contains(&n.id);
                (d <= if stands { FAR } else { NEAR }).then_some((if stands { d - KEPT } else { d }, n))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut out: Vec<Npc> = Vec::new();
        for (_, n) in near {
            let [x, y] = n.spots[0];
            if out.len() < MOST && !out.iter().any(|o| o.id == n.id || flat(o.spots[0], [x, y, 0.0]) < APART) {
                out.push(n.clone());
            }
        }
        out
    })
}

/// The game's heading (radians, 0 north, counter-clockwise) from `from` towards `to`.
pub fn facing(from: [f32; 2], to: [f32; 2]) -> f32 {
    (-(to[0] - from[0])).atan2(to[1] - from[1])
}

/// The way one with no heading of the server's faces: the road's nearest point, when it is far
/// enough to say a way and near enough to be this place's; else the player.
pub fn facing_way(at: [f32; 2], road: Option<[f32; 2]>, me: [f32; 2]) -> f32 {
    let road = road.filter(|r| (0.5..60.0).contains(&flat(at, [r[0], r[1], 0.0])));
    facing(at, road.unwrap_or(me))
}

/// Where the ped's middle goes, given the ground found at each spot ([`Npc::spots`]): the first on
/// the place's own floor, else the first a little under it. `None`: no such ground, not loaded yet
/// or a wall's.
pub fn stand_at(npc: &Npc, ground: impl Fn([f32; 2]) -> Option<f32>) -> Option<[f32; 3]> {
    let within = |under: f32| {
        npc.spots.iter().find_map(|&[x, y]| {
            let g = ground([x, y])?;
            npc.z.is_none_or(|z| (-under..=FLOOR).contains(&(g - z))).then_some([x, y, g + MIDDLE])
        })
    };
    within(FLOOR).or_else(|| within(UNDER))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(me: [f32; 3], up: &[&str]) -> Vec<String> {
        let up: Vec<String> = up.iter().map(|s| s.to_string()).collect();
        wanted(me, &up).into_iter().map(|n| n.id).collect()
    }

    #[test]
    fn everyones_npc_faces_the_same_road_and_the_player_only_without_one() {
        let at = [10.0, 10.0];
        assert_eq!(facing_way(at, Some([10.0, 20.0]), [0.0, 0.0]), facing_way(at, Some([10.0, 20.0]), [99.0, 0.0]));
        assert_eq!(facing_way(at, Some([10.0, 20.0]), [0.0, 0.0]), 0.0);
        assert_eq!(facing_way(at, None, [10.0, 20.0]), 0.0);
        assert_eq!(facing_way(at, Some([500.0, 10.0]), [10.0, 20.0]), 0.0, "another place's road");
    }

    #[test]
    fn the_sign_knows_of_the_person_before_they_are_made_and_the_head_after() {
        set_list(Some(&json!([
            { "id": "head_seller", "kind": "pawn", "pos": [1.0, 2.0, 3.0], "npc": { "model": "a_f_x" } },
            { "id": "head_none", "kind": "atm", "pos": [1.0, 2.0, 3.0] },
        ])));
        assert!(at_place("head_seller") && !at_place("head_none"));
        assert_eq!(head("head_seller"), None);
        crate::places::set_npc("head_seller", Some([1.0, 2.0, 3.0]));
        assert_eq!(head("head_seller"), Some([1.0, 2.0, 3.0 + HEAD]));
        crate::places::set_npc("head_seller", None);
        reset();
    }

    #[test]
    fn an_npc_is_what_the_server_says_and_an_older_servers_guide_stands_all_the_same() {
        set_list(Some(&json!([
            { "id": "bank", "kind": "bank", "pos": [10.0, 0.0, 2.0],
              "npc": { "model": "s_f_x_aa_banktellermid_00", "h": 90, "pose": "clipboard", "at": [11.0, 0.0, 2.1], "from": [20.0, 0.0, 2.0] } },
            { "id": "guide_visa", "kind": "guide", "pos": [30.0, 0.0, null] },
            { "id": "flat", "kind": "property", "pos": [1.0, 0.0, 2.0] },
            { "id": "hero", "kind": "bank", "pos": [2.0, 0.0, 2.0], "npc": { "model": "cs_jason" } },
        ])));
        let got = wanted([0.0; 3], &[]);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0],
            Npc { id: "bank".into(), model: "s_f_x_aa_banktellermid_00".into(), h: Some(90.0), pose: Some(Pose::Clipboard),
                  spots: vec![[11.0, 0.0], [10.0, 0.0]], z: Some(2.1), from: Some([20.0, 0.0, 2.0]) }
        );
        assert_eq!((got[1].id.as_str(), got[1].model.as_str(), got[1].z), ("guide_visa", MODEL, None));
        reset();
        assert!(wanted([0.0; 3], &[]).is_empty());
    }

    #[test]
    fn several_stand_at_once_the_nearest_no_more_than_the_limit_and_do_not_flicker() {
        let at = |id: &str, x: f32| json!({ "id": id, "kind": "guide", "pos": [x, 0.0, 0.0] });
        set_list(Some(&json!([at("a", 60.0), at("b", 5.0), at("b2", 6.0), at("c", 80.0), at("d", 200.0)])));
        // `b2` is a step from `b`: one of the two. `c` is between NEAR and FAR: only when it stands.
        assert_eq!(ids([0.0; 3], &[]), ["b", "a"]);
        assert_eq!(ids([0.0; 3], &["c"]), ["b", "a", "c"]);
        assert_eq!(ids([0.0; 3], &["b2"]), ["b2", "a"]);
        // The same list sent again (`places`) with nobody twice.
        set_list(Some(&json!([at("a", 60.0), at("a", 40.0)])));
        assert_eq!(ids([0.0; 3], &["a"]), ["a"]);
        set_list(Some(&Value::Array((0..20).map(|i| at(&format!("n{i}"), i as f32 * 3.0)).collect())));
        assert_eq!(ids([0.0; 3], &[]).len(), MOST);
        reset();
    }

    /// 22.12: the tourists' guide was another person each time the game made them.
    #[test]
    fn the_one_at_a_place_wears_the_same_each_time() {
        let t = "# a comment\nm_a\t1A,2B\r\nm_a\t3C\nm_a\t4D,5E,6F\nm_b\t7\n";
        assert_eq!(look_in(t, "x", "m_b"), [7]);
        assert_eq!(look_in(t, "x", "m_c"), [0u64; 0]);
        let ids: Vec<String> = (0..40).map(|i| format!("place_{i}")).collect();
        let looks: std::collections::HashSet<Vec<u64>> = ids.iter().map(|i| look_in(t, i, "m_a")).collect();
        assert_eq!(looks.len(), 3, "different places have different people");
        assert!(ids.iter().all(|i| look_in(t, i, "m_a") == look_in(t, i, "m_a")));
        // The table itself: whole looks only.
        for l in LOOKS.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let (m, keys) = l.trim().split_once('\t').unwrap();
            let n = keys.split(',').count();
            assert!(model_ok(m) && n >= 10 && n <= crate::outfit::MAX_ITEMS, "{m}: {n}");
            assert_eq!(crate::outfit::from_wire(&keys.split(',').map(str::to_owned).collect::<Vec<_>>()).len(), n, "{m}");
        }
        for g in [MODEL, "a_m_x_ca_boatowner_casual_mixed_mid_00", "a_f_x_aa_camperrvpark_casual_mixed_mid_00"] {
            assert!(!look_of("guide", g).is_empty(), "{g}");
        }
    }

    /// 22.12: the slums' guide stood behind a van and the log said they were seen.
    #[test]
    fn a_guide_behind_a_van_is_said_to_be_hidden() {
        assert_eq!(sight(None, None), Ok(()));
        assert_eq!(sight(None, Some(("a vehicle", 2.0))), Ok(()), "over a bonnet");
        assert_eq!(sight(Some(("a vehicle", 2.04)), Some(("a vehicle", 2.0))), Err("a vehicle 2.0 m before them".into()));
    }

    /// 22.12: the log had the guides standing and the pictures had nobody: the game makes a ped
    /// invisible and nothing had shown them.
    #[test]
    fn one_stands_only_when_seen_on_the_ground_at_their_point() {
        let at = [10.0, 20.0, 3.0];
        let ok = Seen { exists: true, model: 7, visible: true, at, ground: Some(2.0) };
        assert_eq!(stands(&ok, 7, at, true), Ok(()));
        let why = |s: Seen, new| stands(&s, 7, at, new).unwrap_err();
        assert_eq!(why(Seen { visible: false, ..ok }, true), "invisible");
        assert_eq!(why(Seen { visible: false, ..ok }, false), "invisible");
        assert!(why(Seen { exists: false, ..ok }, false).contains("took"));
        assert!(why(Seen { model: 8, ..ok }, true).contains("another model"));
        assert!(why(Seen { at: [10.0, 21.5, 3.0], ..ok }, true).contains("1.5 m off"));
        assert!(why(Seen { at: [f32::NAN; 3], ..ok }, true).contains("off their point"));
        assert!(why(Seen { ground: Some(0.9), ..ok }, true).contains("1.1 m over"));
        assert!(why(Seen { ground: Some(3.0), ..ok }, true).contains("-1.0 m over"), "waist deep");
        assert!(why(Seen { ground: None, ..ok }, true).contains("no ground"));
        assert_eq!(stands(&Seen { ground: None, ..ok }, 7, at, false), Ok(()), "the player is far by now");
    }

    #[test]
    fn a_guide_faces_the_player_in_the_units_of_the_game() {
        // 0.49: degrees were given where the game takes radians: the guide looked anywhere.
        use std::f32::consts::{FRAC_PI_2, PI};
        assert!(facing([0.0, 0.0], [0.0, 5.0]).abs() < 0.001);
        assert!((facing([0.0, 0.0], [-5.0, 0.0]) - FRAC_PI_2).abs() < 0.001);
        assert!((facing([0.0, 0.0], [0.0, -5.0]).abs() - PI).abs() < 0.001);
        assert!((facing([0.0, 0.0], [5.0, 0.0]) + FRAC_PI_2).abs() < 0.001);
    }

    #[test]
    fn an_npc_stands_on_the_ground_not_waist_deep_in_it_nor_on_a_roof() {
        let n = Npc { id: "x".into(), model: MODEL.into(), h: None, pose: None, spots: vec![[1.0, 0.0], [0.0, 0.0]], z: Some(3.2), from: None };
        // 0.49: the middle was put at the ground's own height.
        assert_eq!(stand_at(&n, |_| Some(3.0)), Some([1.0, 0.0, 4.0]));
        // Beside the door is a step of another floor: at the place itself.
        assert_eq!(stand_at(&n, |p| Some(if p[0] > 0.5 { 6.0 } else { 3.2 })), Some([0.0, 0.0, 4.2]));
        // The server's height is a player's middle (the airport, 22.12): on the ground all the same.
        assert_eq!(stand_at(&n, |_| Some(1.4)), Some([1.0, 0.0, 2.4]));
        // A pit is nobody's floor.
        assert_eq!(stand_at(&n, |_| Some(-3.0)), None);
        // Nothing loaded yet: wait.
        assert_eq!(stand_at(&n, |_| None), None);
    }
}
