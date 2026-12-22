//! LinkoArts: the RP's public buildings in the game's own rooms (the server's `halls.rs`; the
//! coordinator's «помещения-РП-что-есть-22.12.md»): `halls {list: [{id, walk, room, content, p,
//! radius, doors: [{p, open}]}]}` ([`set_list`]). The fiber (`game::halls_act`) takes each
//! building's place off the game's list of places kept from the player (`content`) while the
//! player is near it, unlocks its doors (`walk`), and keeps its service doors locked unless `open`.
//! Gone into by the key (`room`): the server's `teleport` with `hold` and `inside`, as a home.
//! No game calls here.

use std::sync::Mutex;

use serde_json::Value;

/// A service door.
#[derive(Debug, Clone, PartialEq)]
pub struct Door {
    pub p: [f32; 3],
    pub open: bool,
}

/// A building, or rooms gone into by the key.
#[derive(Debug, Clone, PartialEq)]
pub struct Hall {
    pub id: String,
    /// Its own rooms, walked into: its doors are unlocked.
    pub walk: bool,
    pub content: Option<u32>,
    pub p: [f32; 3],
    pub radius: f32,
    pub doors: Vec<Door>,
}

#[derive(Default)]
struct State {
    list: Vec<Hall>,
    rev: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

fn point(v: Option<&Value>) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    let f = |i: usize| a.get(i).and_then(Value::as_f64).map(|x| x as f32);
    Some([f(0)?, f(1)?, f(2).unwrap_or(0.0)])
}

fn hash(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::String(s) => u32::from_str_radix(s.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok(),
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        _ => None,
    }
    .filter(|h| *h != 0)
}

/// `halls {list}`.
pub fn set_list(payload: &Value) {
    // Turned off by the server (`[parts] halls = false`): no place opened, no door touched.
    if !crate::rp::part_on("halls") {
        reset();
        return;
    }
    let list: Vec<Hall> = payload
        .get("list")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|h| {
                    Some(Hall {
                        id: h.get("id")?.as_str()?.to_string(),
                        walk: h.get("walk").and_then(Value::as_bool) == Some(true),
                        content: hash(h.get("content")),
                        p: point(h.get("p"))?,
                        radius: h.get("radius").and_then(Value::as_f64).unwrap_or(40.0).clamp(5.0, 150.0) as f32,
                        doors: h
                            .get("doors")
                            .and_then(Value::as_array)
                            .map(|d| {
                                d.iter()
                                    .filter_map(|x| Some(Door { p: point(x.get("p"))?, open: x.get("open").and_then(Value::as_bool) == Some(true) }))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    state(|s| {
        if s.list != list {
            s.list = list;
            s.rev += 1;
        }
    });
}

/// The list and a number that grows with each change.
pub fn list() -> (u64, Vec<Hall>) {
    state(|s| (s.rev, s.list.clone()))
}

/// Off the RP server.
pub fn reset() {
    state(|s| *s = State::default());
}

/// A door at `p` of the building `h`: a service door that stays locked (`Some(false)`), one that
/// opens to this player (`Some(true)`), or a public one (`None`).
pub fn service_door(h: &Hall, p: [f32; 3]) -> Option<bool> {
    h.doors
        .iter()
        .find(|d| ((d.p[0] - p[0]).powi(2) + (d.p[1] - p[1]).powi(2)).sqrt() <= 1.5 && (d.p[2] - p[2]).abs() <= 3.0)
        .map(|d| d.open)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `[parts] halls = false`: no place opened, no door touched.
    #[test]
    fn turned_off_the_halls_are_none() {
        // The parts off are one for all the tests: the garage's lock keeps them apart.
        let _g = crate::garage::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rp::set_parts_off(&["halls"]);
        set_list(&json!({ "list": [{ "id": "x", "walk": true, "content": "0x1", "p": [0.0, 0.0, 0.0] }] }));
        assert!(list().1.is_empty());
        crate::rp::set_parts_off(&[]);
    }

    #[test]
    fn the_list_and_its_service_doors() {
        let _g = crate::garage::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        set_list(&json!({ "list": [
            { "id": "hospital_0", "walk": true, "content": "0xBCDA90EC", "p": [-1046.0, 906.6, 11.5], "radius": 60, "doors": [{ "p": [-1040.0, 900.0, 11.0], "open": false }] },
            { "id": "court_offices", "walk": false, "room": true, "content": null, "p": [-706.2, 786.4, 4.4], "radius": 40 }
        ] }));
        let (rev, l) = list();
        assert_eq!((l.len(), l[0].content, l[0].walk, l[1].content), (2, Some(0xBCDA_90EC), true, None));
        assert_eq!(service_door(&l[0], [-1040.5, 900.2, 11.5]), Some(false));
        assert_eq!(service_door(&l[0], [-1030.0, 900.0, 11.0]), None, "a public door");
        set_list(&json!({ "list": [
            { "id": "hospital_0", "walk": true, "content": "0xBCDA90EC", "p": [-1046.0, 906.6, 11.5], "radius": 60, "doors": [{ "p": [-1040.0, 900.0, 11.0], "open": false }] },
            { "id": "court_offices", "walk": false, "room": true, "content": null, "p": [-706.2, 786.4, 4.4], "radius": 40 }
        ] }));
        assert_eq!(list().0, rev, "the same: no change");
    }
}
