//! LinkoArts: handcuffs by hand (`crate::cuffs`): the prompt over a player close by and in front, seen
//! by whom the server gave the right alone; the key held; the officer turned to them; the bar on both
//! screens; the hands of the cuffed behind their back on the others' screens too.
//!
//! No clip of putting cuffs on is played: this build starts no clip on its own (the README's
//! «animations»), and none of the game's 1 424 scenarios is one of an arrest. `cuff_task=1` tries the
//! game's own arrest task on the officer instead (off: not seen in the game yet). There is no sound: no
//! native that plays one is known.

use super::*;
use crate::cuffs::Near;

/// The game's own cuffs (`rp_act`): the flag and the pose.
const CUFF_PED: u64 = 0x6918_2E8B_867E_FC85;
const UNCUFF_PED: u64 = 0x7078_03B0_98BF_90D3;
const SET_ENABLE_HANDCUFFS: u64 = 0x2A9A_BD05_20E5_074A;
const TASK_ARREST_PED: u64 = 0xE87A_8D4E_0C46_5875;
/// The wall between is looked for this often.
const WALL_EVERY: Duration = Duration::from_millis(200);
/// The chest, over the ped's own point, metres.
const CHEST: f32 = 0.3;
/// The officer turns to them this fast, radians a second.
const TURN: f32 = 6.0;
/// The prompt stands over the places' one.
const TOP: f32 = 0.665;

#[derive(Default)]
pub(super) struct CuffsAct {
    /// The doubles cuffed here, by uid.
    hands: HashMap<String, Entity>,
    /// Whom the wall was looked for, whether there is one, and when it is looked for next.
    wall: Option<(String, bool, Instant)>,
    last: Option<Instant>,
    task: bool,
}

impl CuffsAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, ped: Entity, puppets: &HashMap<String, Puppet>, mine: &str, now: Instant) {
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.last = Some(now);
        if !crate::rp::is_rp() || !ped.valid() {
            self.hands.clear();
            return;
        }
        unsafe { self.hands(hook, puppets) };
        let work = crate::cuffs::work(now);
        let covered = crate::cover::covered();
        let me = unsafe { coords(hook, ped) };
        let free = !covered && !crate::rp::is_down() && !crate::rpcity::is_cuffed() && unsafe { vehicle_in(hook, ped) }.is_none();
        let target = match crate::cuffs::my_right().filter(|_| free) {
            Some(r) => {
                let near: Vec<Near> = puppets
                    .iter()
                    .filter(|(_, p)| p.entity.valid())
                    .map(|(uid, p)| Near {
                        uid: uid.clone(),
                        at: unsafe { coords(hook, p.entity) },
                        on_foot: p.ride.is_none() && p.passenger_of.is_none(),
                    })
                    .collect();
                let turned = unsafe { heading(hook, ped) };
                crate::cuffs::pick(me, turned, r.start_m, &near).map(|n| (n.uid.clone(), n.at))
            }
            None => None,
        };
        let target = target.filter(|(uid, at)| !unsafe { self.walled(hook, ped, me, uid, *at, now) });
        let key = crate::config::key_code(&cfg.cuff_key);
        let down = free && key != 0 && (unsafe { GetAsyncKeyState(key as i32) } as u16) & 0x8000 != 0;
        if let Some((op, payload)) = crate::cuffs::key(down, target.as_ref().map(|t| t.0.as_str()), now) {
            log_line(hook, &format!("cuffs: {op} asked by the key"));
            crate::rp::send_soon(op, payload);
        }
        let doing = work.as_ref().filter(|w| w.by == mine);
        // Turned to whose hands are held.
        if let Some(p) = doing.and_then(|w| puppets.get(&w.uid)).filter(|p| p.entity.valid()) {
            let at = unsafe { coords(hook, p.entity) };
            let (was, to) = (unsafe { heading(hook, ped) }, convoy_act::facing(me, at));
            unsafe { set_heading(hook, ped, turn(was, to, TURN * dt)) };
            if cfg.cuff_task && !self.task {
                self.task = true;
                let ([a, b], [c, d]) = (ped.cells(), p.entity.cells());
                unsafe { call(hook, TASK_ARREST_PED, &[a, b, c, d]) };
                log_line(hook, "cuffs: the game's own arrest task begun (cuff_task)");
            }
        } else if self.task {
            self.task = false;
            let [a, b] = ped.cells();
            unsafe { call(hook, id::CLEAR_PED_TASKS, &[a, b, 0, 0]) };
        }
        if covered {
            return;
        }
        if let Some(w) = &work {
            let line = match (w.by == mine, w.on) {
                (true, true) => format!("Надеваете наручники: {}", w.name),
                (true, false) => format!("Снимаете наручники: {}", w.name),
                (false, true) => format!("{} надевает на вас наручники", w.by_name),
                (false, false) => format!("{} снимает с вас наручники", w.by_name),
            };
            let cap = if w.by == mine { cfg.cuff_key.to_uppercase() } else { "!".to_string() };
            unsafe { places_act::prompt_at(hook, places_act::shape(), TOP, &cap, &line, w.progress(now), false) };
        } else if let Some((uid, _)) = &target {
            let name = crate::rp::tag_of(uid).map(|t| t.split(" · ").next().unwrap_or_default().to_string()).unwrap_or_default();
            let gives_up = crate::emotes::of(uid).is_some_and(|e| e.surrender);
            let line = crate::cuffs::prompt(crate::cuffs::is_held(uid), &name, gives_up);
            unsafe { places_act::prompt_at(hook, places_act::shape(), TOP, &cfg.cuff_key.to_uppercase(), &line, 0.0, false) };
        }
    }

    /// The others' doubles: cuffed as the server says; a double made again is cuffed again.
    unsafe fn hands(&mut self, hook: &Hook, puppets: &HashMap<String, Puppet>) {
        self.hands.retain(|uid, was| puppets.get(uid).is_some_and(|p| p.entity == *was));
        for (uid, p) in puppets.iter().filter(|(_, p)| p.entity.valid()) {
            let on = crate::cuffs::is_held(uid);
            if on == self.hands.contains_key(uid) || !unsafe { exists(hook, p.entity) } {
                continue;
            }
            let [a, b] = p.entity.cells();
            unsafe {
                call(hook, if on { CUFF_PED } else { UNCUFF_PED }, &[a, b]);
                call(hook, SET_ENABLE_HANDCUFFS, &[a, b, u64::from(on), 0]);
            }
            log_line(hook, &format!("cuffs: a double's hands {}", if on { "behind the back" } else { "free" }));
            if on {
                self.hands.insert(uid.clone(), p.entity);
            } else {
                self.hands.remove(uid);
            }
        }
    }

    /// Whether something solid is between the two chests (their own bodies are not it).
    unsafe fn walled(&mut self, hook: &Hook, ped: Entity, me: [f32; 3], uid: &str, at: [f32; 3], now: Instant) -> bool {
        if let Some((u, wall, next)) = &self.wall
            && u == uid
            && now < *next
        {
            return *wall;
        }
        let (from, to) = ([me[0], me[1], me[2] + CHEST], [at[0], at[1], at[2] + CHEST]);
        let wall = unsafe { probe(hook, from, to, ped) }.is_some_and(|hit| between(from, to, hit));
        self.wall = Some((uid.to_string(), wall, now + WALL_EVERY));
        wall
    }
}

/// Whether a line from `from` that stopped at `hit` stopped short of the body at `to` (half a metre of it).
fn between(from: [f32; 3], to: [f32; 3], hit: [f32; 3]) -> bool {
    let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
    d(from, hit) + 0.5 < d(from, to)
}

/// From heading `was` to `to` by the shorter way, `most` radians at once.
fn turn(was: f32, to: f32, most: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let by = (to - was + PI).rem_euclid(TAU) - PI;
    was + by.clamp(-most, most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_officer_turns_the_shorter_way() {
        assert!((turn(0.0, 0.05, 0.1) - 0.05).abs() < 1e-5);
        assert!((turn(3.0, -3.0, 0.1) - 3.1).abs() < 1e-5, "over the half turn");
        assert!((turn(0.0, -1.0, 0.1) + 0.1).abs() < 1e-5);
    }

    #[test]
    fn a_wall_is_what_stops_the_line_short_of_them() {
        let (a, b) = ([0.0, 0.0, 1.0], [0.0, 1.2, 1.0]);
        assert!(between(a, b, [0.0, 0.5, 1.0]));
        assert!(!between(a, b, [0.0, 0.9, 1.0]), "their own chest");
    }
}
