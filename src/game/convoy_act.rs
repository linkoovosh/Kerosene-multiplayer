//! LinkoArts: the RP convoy on the cuffed player's own game (`crate::rp::convoy`, world-sync's
//! contract): led by a policeman (`escort`), the player keeps a step behind him, turned his way;
//! put in his car (`seat`), the player sits in the back of the copy of that car here, and the
//! passenger code (`passenger_of`) shows the other players the same.  Out of the car again
//! (`seat {in: null}`), on foot beside it.
//!
//! Led on foot, the player is moved by this pass, not walked by the game's tasks (their 1.0.2.1
//! layouts are not checked): a slide at a walk's pace, a jump to his side when he is far.

use super::*;

/// How far behind the policeman, metres; nearer than [`LEAD_SLACK`] to that spot nothing moves.
const LEAD_BEHIND: f32 = 1.2;
const LEAD_SLACK: f32 = 0.6;
/// The pace, metres a second, and the distance past which the player is put at his side at once.
const LEAD_PACE: f32 = 3.5;
const LEAD_JUMP: f32 = 20.0;
const SEAT_EVERY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct ConvoyAct {
    last: Option<Instant>,
    next_seat: Option<Instant>,
    seated: bool,
    led: bool,
}

impl ConvoyAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, puppets: &HashMap<String, Puppet>, now: Instant) {
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.last = Some(now);
        if !ped.valid() {
            return;
        }
        let (by, seat) = crate::rp::convoy();
        // In his car: the back seat of the copy of it.
        if let Some((uid, wanted)) = &seat {
            let car = puppets.get(uid).and_then(|p| p.ride).filter(|&c| unsafe { exists(hook, c) });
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
        // Led on foot: a step behind him.
        let Some(lead) = by.and_then(|uid| puppets.get(&uid)) else {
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
        let h = unsafe { heading(hook, lead.entity) }.to_radians();
        // The game's heading: 0 is north (+y), growing to the west.
        let target = [o[0] + h.sin() * LEAD_BEHIND, o[1] - h.cos() * LEAD_BEHIND, o[2]];
        let me = unsafe { coords(hook, ped) };
        let (dx, dy) = (target[0] - me[0], target[1] - me[1]);
        let d = (dx * dx + dy * dy).sqrt();
        let to = if d > LEAD_JUMP {
            target
        } else if d > LEAD_SLACK {
            let step = (LEAD_PACE * dt).min(d);
            [me[0] + dx / d * step, me[1] + dy / d * step, me[2] + (o[2] - me[2]) * (step / d)]
        } else {
            return;
        };
        unsafe { place(hook, ped, to) };
        let face = (o[1] - to[1]).atan2(o[0] - to[0]).to_degrees() - 90.0;
        let [a, b] = ped.cells();
        unsafe { call(hook, id::SET_ENTITY_HEADING, &[a, b, u64::from(face.rem_euclid(360.0).to_bits())]) };
    }
}
