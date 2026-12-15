//! LinkoArts: the police's departments (the contract «РП-департаменты-договор-15.12.md» §8; the
//! server's `departments.rs`). A department is a layer over the faction `police`: the rest of the
//! police (`crate::rpcity`, `crate::police`) is as it was.
//!
//! * F10's orders of the departments go through as they are ([`THROUGH`]): `rp_dept_car_take` →
//!   `dept_car_take {rid, car?}`, … The server answers with `rp_panel`'s parts `zone` and
//!   `department` (written by `crate::rppanel` without this module knowing them; their `zone`
//!   circles and `call` marks too).
//! * `welcome.rp.departments.list[].zones`: this officer's department's polygons are drawn on the
//!   map ([`zone_marks`]) as a dotted edge of small areas (the game's only area blip this mod knows
//!   is a circle, `BLIP_ADD_FOR_RADIUS`); its circles come with the part `department`; `all` is
//!   not drawn.
//! * A department car: `ok {op: "vehicle_spawn", dept_car: {preset, …}}` is made as a garage's car
//!   (`crate::rp::answered`) in the department's version (`dept_car.preset`) and remembered as the
//!   service's ([`service_grant`]); `fleet_car {car: null, despawn: true}` (the shift over, the car
//!   given back, another department) takes it away, the player put out of it first ([`despawn`]).
//!   Its board, the rank on it and its livery at the wheel are `crate::rpranks`'s.
//!
//! The fiber does the game's part (`game::perks_act` makes and takes the car, `game::rp_act` draws
//! the zones).

use std::sync::Mutex;

use serde_json::Value;

use crate::rppanel::Mark;

/// F10's orders of the departments (§8.1): `rp_<op>` → `<op> {rid, …}`.
pub const THROUGH: [&str; 11] = [
    "rp_departments",
    "rp_department",
    "rp_dept_fleet",
    "rp_dept_car_take",
    "rp_dept_car_return",
    "rp_division_use",
    "rp_division_set",
    "rp_dept_call_take",
    "rp_dept_call_close",
    "rp_dept_call_pass",
    "rp_case_handover",
];

/// The most departments, zones of one and corners of one polygon kept.
const MOST_DEPTS: usize = 40;
const MOST_ZONES: usize = 8;
const MOST_CORNERS: usize = 32;
/// The dots of one polygon's edge, and their radius against the gap between them.
const EDGE_DOTS: usize = 36;
const DOT_SHARE: f32 = 0.22;

#[derive(Clone, Debug, PartialEq)]
enum Zone {
    Circle([f32; 3]),
    Poly(Vec<[f32; 2]>),
}

#[derive(Clone, Debug, PartialEq)]
struct Dept {
    id: String,
    title: String,
    zones: Vec<Zone>,
}

#[derive(Default)]
struct State {
    depts: Vec<Dept>,
    /// The garage grant (`garage-<rid>`) of a department car asked for and not made yet.
    service_grant: Option<String>,
    /// The server took the department car back: the fiber takes it away.
    despawn: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn xy(v: &Value) -> Option<[f32; 2]> {
    let a = v.as_array()?;
    let p = [a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32];
    p.iter().all(|x| x.is_finite()).then_some(p)
}

fn zone_of(v: &Value) -> Option<Zone> {
    if let Some(c) = v.get("circle").and_then(Value::as_array) {
        let c = [c.first()?.as_f64()? as f32, c.get(1)?.as_f64()? as f32, c.get(2)?.as_f64()? as f32];
        return (c.iter().all(|x| x.is_finite()) && c[2] > 0.0).then_some(Zone::Circle(c));
    }
    let p: Vec<[f32; 2]> = v.get("poly")?.as_array()?.iter().take(MOST_CORNERS).filter_map(xy).collect();
    (p.len() >= 3).then_some(Zone::Poly(p))
}

/// `welcome.rp` (or none off an RP server): the departments and their zones.
pub fn welcome(rp: Option<&Value>) {
    let list = rp.and_then(|r| r.get("departments")).and_then(|d| d.get("list")).and_then(Value::as_array);
    let depts = list
        .into_iter()
        .flatten()
        .take(MOST_DEPTS)
        .filter_map(|d| {
            let id = d.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() || id.len() > 32 {
                return None;
            }
            let title = d.get("title").and_then(Value::as_str).unwrap_or(id).chars().filter(|c| !c.is_control()).take(80).collect();
            let zones = d.get("zones").and_then(Value::as_array).into_iter().flatten().take(MOST_ZONES).filter_map(zone_of).collect();
            Some(Dept { id: id.to_string(), title, zones })
        })
        .collect();
    state(|s| *s = State { depts, ..State::default() });
}

pub fn reset() {
    state(|s| *s = State::default());
}

/// This officer's department's polygons as dots along their edges (its circles are the part
/// `department`'s own marks). None when the player serves in no department (`[rp]`'s `dept`).
pub fn zone_marks() -> Vec<Mark> {
    let Some(dept) = crate::rppanel::key("dept").filter(|d| !d.is_empty()) else { return Vec::new() };
    state(|s| {
        let Some(d) = s.depts.iter().find(|d| d.id == dept) else { return Vec::new() };
        d.zones
            .iter()
            .filter_map(|z| match z {
                Zone::Poly(p) => Some(edge_dots(p)),
                Zone::Circle(_) => None,
            })
            .flatten()
            .map(|(at, r)| Mark { kind: "zone".into(), name: d.title.clone(), at, radius: Some(r) })
            .collect()
    })
}

/// [`EDGE_DOTS`] points spread evenly along a closed polygon's edge, each with its radius.
fn edge_dots(p: &[[f32; 2]]) -> Vec<([f32; 2], f32)> {
    let edges: Vec<([f32; 2], [f32; 2], f32)> = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            (a, b, ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt())
        })
        .collect();
    let around: f32 = edges.iter().map(|e| e.2).sum();
    if around <= 0.0 || !around.is_finite() {
        return Vec::new();
    }
    let gap = around / EDGE_DOTS as f32;
    let r = (gap * DOT_SHARE).clamp(5.0, 400.0);
    let mut out = Vec::with_capacity(EDGE_DOTS);
    let (mut edge, mut into) = (0, 0.0);
    for i in 0..EDGE_DOTS {
        let mut at = i as f32 * gap - into;
        while edge < edges.len() && at > edges[edge].2 {
            at -= edges[edge].2;
            into += edges[edge].2;
            edge += 1;
        }
        let Some((a, b, len)) = edges.get(edge) else { break };
        let t = if *len > 0.0 { at / len } else { 0.0 };
        out.push(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], r));
    }
    out
}

/// `ok {op: "vehicle_spawn", dept_car}`: the garage's grant made for it is a department car's.
pub fn service_grant(grant: &str) {
    state(|s| s.service_grant = Some(grant.to_string()));
}

/// The fiber, making a car for `grant`: whether it is the department car.
pub fn is_service(grant: &str) -> bool {
    state(|s| {
        let yes = s.service_grant.as_deref() == Some(grant);
        if yes {
            s.service_grant = None;
        }
        yes
    })
}

/// `fleet_car {car, despawn?}`: with `despawn` and no car, the department car is taken away.
pub fn fleet_car(payload: &Value) {
    let gone = payload.get("car").is_none_or(Value::is_null) && payload.get("despawn").and_then(Value::as_bool) == Some(true);
    if gone {
        state(|s| {
            s.despawn = true;
            s.service_grant = None;
        });
    }
}

/// The fiber: whether the department car is to be taken away (once).
pub fn despawn() -> bool {
    state(|s| std::mem::take(&mut s.despawn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn the_officers_departments_polygons_are_dotted_on_the_map() {
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        welcome(Some(&json!({ "departments": { "list": [
            { "id": "vcpd", "title": "Полиция Вайс-Сити", "zones": [{ "poly": [[0.0, 0.0], [900.0, 0.0], [900.0, 900.0], [0.0, 900.0]] }] },
            { "id": "pd_capri", "title": "Полиция Капри", "zones": [{ "circle": [10.0, 20.0, 900.0] }, { "poly": [[1.0, 2.0]] }] },
            { "id": "lhp", "zones": [{ "all": true }] },
            { "id": "" }
        ] } })));
        assert_eq!(state(|s| s.depts.iter().map(|d| (d.id.clone(), d.zones.len())).collect::<Vec<_>>()), [("vcpd".to_string(), 1), ("pd_capri".to_string(), 1), ("lhp".to_string(), 0)]);
        // No department (`[rp]` has no `dept`): nothing drawn.
        crate::rppanel::reset();
        assert!(zone_marks().is_empty());
        crate::rppanel::panel(&json!({ "part": "department", "keys": { "dept": "vcpd" } }));
        let m = zone_marks();
        assert_eq!(m.len(), EDGE_DOTS);
        assert!(m.iter().all(|m| m.kind == "zone" && m.name == "Полиция Вайс-Сити" && m.radius == Some(3600.0 / 36.0 * DOT_SHARE)));
        // Evenly round the square, on its edge, from its first corner.
        assert_eq!(m[0].at, [0.0, 0.0]);
        assert_eq!(m[9].at, [900.0, 0.0]);
        assert_eq!(m[18].at, [900.0, 900.0]);
        assert_eq!(m[27].at, [0.0, 900.0]);
        assert!(m.iter().all(|m| m.at[0] == 0.0 || m.at[0] == 900.0 || m.at[1] == 0.0 || m.at[1] == 900.0));
        // A circle is the part's own mark: none here.
        crate::rppanel::panel(&json!({ "part": "department", "keys": { "dept": "pd_capri" } }));
        assert!(zone_marks().is_empty());
        crate::rppanel::reset();
        reset();
    }

    #[test]
    fn the_department_car_is_marked_when_asked_and_taken_away_when_given_back() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        service_grant("garage-r7");
        assert!(!is_service("garage-r6"));
        assert!(is_service("garage-r7"));
        assert!(!is_service("garage-r7"), "once");
        // Another car of the fleet's taken: nothing to take away.
        fleet_car(&json!({ "car": { "model": "granger" } }));
        assert!(!despawn());
        fleet_car(&json!({ "car": null }));
        assert!(!despawn(), "no despawn: left");
        fleet_car(&json!({ "car": null, "despawn": true, "model": "granger" }));
        assert!(despawn());
        assert!(!despawn(), "once");
        reset();
    }
}
