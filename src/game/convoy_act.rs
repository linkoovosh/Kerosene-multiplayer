//! LinkoArts: the RP convoy on the cuffed player's own game (`crate::rp::convoy`, world-sync's
//! contract): led by a policeman (`escort`), the player keeps a step behind him, turned his way;
//! put in his car (`seat`), the player sits in the back of the copy of that car here, and the
//! passenger code (`passenger_of`) shows the other players the same.  Out of the car again
//! (`seat {in: null}`), on foot beside it.
//!
//! Led on foot, the player is moved by this pass: a slide at a walk's pace, a jump to his side when he
//! is far. `lead_task=1` (settings.ini; the default, not seen in the game on the player's own body yet): the
//! player walks behind him by the game's follow task ([`task_follow`]), given again when they stand
//! ([`Walk`]); when they do not walk by it [`STUCK_MOST`] times running, the slide again.

use super::*;

/// How far behind the policeman, metres; nearer than [`LEAD_SLACK`] to that spot nothing moves.
const LEAD_BEHIND: f32 = 1.2;
const LEAD_SLACK: f32 = 0.6;
/// The pace, metres a second, and the distance past which the player is put at his side at once.
const LEAD_PACE: f32 = 3.5;
const LEAD_JUMP: f32 = 20.0;
/// The policeman standing (moved no more than [`LEAD_STILL`]) with the led one this near him: both
/// stay, so that he can turn to them and take the cuffs off (22.12: turned round, he had them slide
/// behind his back again, and never faced them).
const LEAD_STILL: f32 = 0.35;
const LEAD_BESIDE: f32 = 2.2;
const SEAT_EVERY: Duration = Duration::from_millis(500);
/// The follow task: looked at this often; left behind by more than [`STUCK_FAR`] of the spot and moved
/// less than [`STUCK_MOVED`] since is standing. Another pace is ordered no more often than [`PACE_EVERY`].
const STUCK_EVERY: Duration = Duration::from_millis(1000);
const STUCK_FAR: f32 = 1.6;
const STUCK_MOVED: f32 = 0.4;
const STUCK_MOST: u8 = 3;
const PACE_EVERY: Duration = Duration::from_millis(500);
/// Who is led by the task does not walk by the keys: they would break it off.
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const WALK_CONTROLS: [&str; 4] = ["INPUT_MOVE_LR", "INPUT_MOVE_UD", "INPUT_SPRINT", "INPUT_JUMP"];

/// The led one's walk by the game's task.
#[derive(Default)]
struct Walk {
    /// The pace ordered, and when: none, no order.
    order: Option<(f32, Instant)>,
    /// Where they were when last looked at.
    seen: Option<([f32; 3], Instant)>,
    stuck: u8,
}

#[derive(Debug, PartialEq)]
enum Step {
    /// Order the walk at this move-blend ratio.
    Go(f32),
    Keep,
    /// The task does not walk them.
    Slide,
}

impl Walk {
    fn step(&mut self, me: [f32; 3], d: f32, now: Instant) -> Step {
        if self.stuck >= STUCK_MOST {
            return Step::Slide;
        }
        let pace = if d < 2.5 { 1.0 } else if d < 8.0 { 2.0 } else { 3.0 };
        let Some((was, at)) = self.order else {
            self.order = Some((pace, now));
            self.seen = Some((me, now));
            return Step::Go(pace);
        };
        let (from, since) = *self.seen.get_or_insert((me, now));
        if now.duration_since(since) >= STUCK_EVERY {
            self.seen = Some((me, now));
            if d > STUCK_FAR && (me[0] - from[0]).hypot(me[1] - from[1]) < STUCK_MOVED {
                self.stuck += 1;
                if self.stuck >= STUCK_MOST {
                    return Step::Slide;
                }
                self.order = Some((pace, now));
                return Step::Go(pace);
            }
            self.stuck = 0;
        }
        if pace != was && now.duration_since(at) >= PACE_EVERY {
            self.order = Some((pace, now));
            return Step::Go(pace);
        }
        Step::Keep
    }

    /// No order any more; whether there was one.
    fn stop(&mut self) -> bool {
        self.seen = None;
        self.order.take().is_some()
    }
}

#[derive(Default)]
pub(super) struct ConvoyAct {
    last: Option<Instant>,
    next_seat: Option<Instant>,
    seated: bool,
    led: bool,
    /// Where the policeman last walked.
    walked: Option<[f32; 3]>,
    walk: Walk,
    controls: Vec<u64>,
}

impl ConvoyAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, ped: Entity, puppets: &HashMap<String, Puppet>, now: Instant) {
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.last = Some(now);
        if !ped.valid() {
            return;
        }
        let (by, seat) = crate::rp::convoy();
        // In his car: the back seat of the copy of it.
        if let Some((uid, wanted)) = &seat {
            let car = puppets.get(uid).and_then(|p| p.ride).filter(|&c| unsafe { exists(hook, c) });
            // Not at the wheel yet: led to the car still, so that nobody walks off meanwhile.
            if car.is_none() && by.is_some() && unsafe { vehicle_in(hook, ped) }.is_none() {
                unsafe { self.lead(hook, cfg, ped, puppets, by, dt, now) };
                return;
            }
            unsafe { self.halt(hook, ped) };
            if let Some(car) = car
                && self.next_seat.is_none_or(|t| now >= t)
            {
                self.next_seat = Some(now + SEAT_EVERY);
                if unsafe { seat_of(hook, ped, car) }.is_none()
                    && let Some(free) = unsafe { free_passenger_seat(hook, car, Some(*wanted)) }
                {
                    unsafe { sit_in(hook, ped, car, free) };
                    if !self.seated {
                        log_line(hook, &format!("convoy: put in the police car, seat {free}"));
                    }
                    self.seated = true;
                }
            }
            return;
        }
        if self.seated {
            self.seated = false;
            if unsafe { vehicle_in(hook, ped) }.is_some() {
                unsafe { rp_act::get_up(hook, ped) };
            }
            log_line(hook, "convoy: out of the police car");
        }
        unsafe { self.lead(hook, cfg, ped, puppets, by, dt, now) };
    }

    /// The follow task off, when it was given.
    unsafe fn halt(&mut self, hook: &Hook, ped: Entity) {
        if self.walk.stop() {
            unsafe { clear_tasks(hook, ped) };
        }
    }

    /// Led on foot: a step behind him.
    #[allow(clippy::too_many_arguments)]
    unsafe fn lead(&mut self, hook: &Hook, cfg: &Config, ped: Entity, puppets: &HashMap<String, Puppet>, by: Option<String>, dt: f32, now: Instant) {
        let Some(lead) = by.and_then(|uid| puppets.get(&uid)) else {
            unsafe { self.halt(hook, ped) };
            if self.led {
                self.led = false;
                log_line(hook, "convoy: no longer led");
            }
            return;
        };
        if !lead.entity.valid() || unsafe { vehicle_in(hook, ped) }.is_some() {
            return;
        }
        if !self.led {
            self.led = true;
            log_line(hook, "convoy: led by a policeman");
        }
        let o = unsafe { coords(hook, lead.entity) };
        if o == [0.0; 3] {
            return;
        }
        let me = unsafe { coords(hook, ped) };
        if stays(self.walked, o, me) {
            unsafe { self.halt(hook, ped) };
            return;
        }
        self.walked = Some(o);
        let target = behind(o, unsafe { heading(hook, lead.entity) });
        let (dx, dy) = (target[0] - me[0], target[1] - me[1]);
        let d = (dx * dx + dy * dy).sqrt();
        if cfg.lead_task && !crate::rp::is_down() && d <= LEAD_JUMP {
            if self.controls.is_empty() {
                self.controls = WALK_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
            }
            match self.walk.step(me, d, now) {
                Step::Slide => {
                    if self.walk.stop() {
                        unsafe { clear_tasks(hook, ped) };
                        log_line(hook, "convoy: the game's follow task does not walk the led one: moved by the mod again");
                    }
                }
                order => {
                    for &c in &self.controls {
                        unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, c, 1]) };
                    }
                    if let Step::Go(pace) = order {
                        unsafe { task_follow(hook, ped, lead.entity, [0.0, -LEAD_BEHIND, 0.0], pace) };
                        log_line(hook, &format!("convoy: the game's follow task given, pace {pace}, {d:.1} m to go, stood {} times", self.walk.stuck));
                    }
                    return;
                }
            }
        } else {
            unsafe { self.halt(hook, ped) };
        }
        let to = if d > LEAD_JUMP {
            target
        } else if d > LEAD_SLACK {
            let step = (LEAD_PACE * dt).min(d);
            [me[0] + dx / d * step, me[1] + dy / d * step, me[2] + (o[2] - me[2]) * (step / d)]
        } else {
            return;
        };
        // One who lies (a medic's stretcher) is moved with its scenario kept: `place` clears the tasks,
        // and the body stood up each frame till the next look at it (mod-rp-fix, 22.12).
        if crate::rp::is_down() {
            unsafe { place_walking(hook, ped, to) };
            return;
        }
        unsafe { place(hook, ped, to) };
        unsafe { set_heading(hook, ped, facing(to, o)) };
    }
}

/// Whether the led one at `me` stays where it is: beside the policeman at `o`, who has not walked on
/// from `walked`.
fn stays(walked: Option<[f32; 3]>, o: [f32; 3], me: [f32; 3]) -> bool {
    let d = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
    walked.is_some_and(|w| d(w, o) <= LEAD_STILL) && d(o, me) <= LEAD_BESIDE
}

/// A step behind one at `o` turned `h`: the game's heading, radians, 0 north (+y), growing to the west.
fn behind(o: [f32; 3], h: f32) -> [f32; 3] {
    [o[0] + h.sin() * LEAD_BEHIND, o[1] - h.cos() * LEAD_BEHIND, o[2]]
}

/// The heading that looks from `from` at `at`, radians.
pub(super) fn facing(from: [f32; 3], at: [f32; 3]) -> f32 {
    (at[1] - from[1]).atan2(at[0] - from[0]) - std::f32::consts::FRAC_PI_2
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    #[test]
    fn the_led_is_ordered_to_walk_once_faster_when_left_behind_and_moved_by_the_mod_when_they_stand() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let me = |y: f32| [0.0, y, 5.0];
        let mut w = Walk::default();
        assert_eq!(w.step(me(0.0), 1.0, t), Step::Go(1.0));
        assert_eq!(w.step(me(0.5), 1.0, at(300)), Step::Keep);
        assert_eq!(w.step(me(0.6), 4.0, at(400)), Step::Keep, "another pace not at once");
        assert_eq!(w.step(me(0.8), 4.0, at(600)), Step::Go(2.0));
        // Standing at the spot is no failure.
        assert_eq!(w.step(me(0.8), 0.5, at(1100)), Step::Go(1.0));
        assert_eq!(w.step(me(0.8), 0.5, at(2200)), Step::Keep);
        // Standing far from it: ordered again twice, then given up for good.
        assert_eq!(w.step(me(0.8), 2.0, at(3300)), Step::Go(1.0));
        assert_eq!(w.step(me(0.8), 2.0, at(4400)), Step::Go(1.0));
        assert_eq!(w.step(me(0.8), 2.0, at(5500)), Step::Slide);
        assert!(w.stop() && !w.stop());
        assert_eq!(w.step(me(0.8), 2.0, at(9000)), Step::Slide);
        // Walked between: counted anew.
        let mut w = Walk { stuck: 2, ..Walk::default() };
        w.step(me(0.0), 3.0, t);
        w.step(me(2.0), 3.0, at(1100));
        assert_eq!(w.stuck, 0);
    }

    #[test]
    fn an_officer_who_stands_and_turns_round_faces_the_one_he_leads() {
        let (o, me) = ([0.0, 0.0, 5.0], [0.0, -1.2, 5.0]);
        assert!(!stays(None, o, me), "just begun");
        assert!(stays(Some(o), o, me) && stays(Some(o), [0.0, -0.3, 5.0], me), "a turn, a step up to him");
        assert!(!stays(Some(o), [0.0, 0.6, 5.0], me), "walked on");
        assert!(!stays(Some(o), o, [0.0, -3.0, 5.0]), "left behind");
    }

    #[test]
    fn the_led_walks_behind_the_officer_and_looks_his_way_whichever_way_he_goes() {
        // North, west, south, east: the way ahead is (-sin, cos).
        for h in [0.0, FRAC_PI_2, PI, -FRAC_PI_2, 0.7] {
            let o = [100.0, 200.0, 5.0];
            let t = behind(o, h);
            let ahead = [-h.sin(), h.cos()];
            let from = [o[0] - t[0], o[1] - t[1]];
            assert!((from[0] - ahead[0] * LEAD_BEHIND).abs() < 1e-3 && (from[1] - ahead[1] * LEAD_BEHIND).abs() < 1e-3, "{h}");
            let turn = (facing(t, o) - h).sin().abs();
            assert!(turn < 1e-3 && (facing(t, o) - h).cos() > 0.0, "{h}: {turn}");
        }
    }
}
