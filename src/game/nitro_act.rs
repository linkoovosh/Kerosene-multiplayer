//! LinkoArts: the fiber's side of a car's nitro on an RP server (`crate::nitro`): the car the
//! garage's answer was for is marked when it is made, and at its wheel the key pushes it forward
//! (`SET_VEHICLE_FORWARD_SPEED`, a few metres a second more each second, up to a ceiling).

use super::*;

const SET_VEHICLE_FORWARD_SPEED: u64 = 0x60ED_0918_0606_D50B;
/// How much faster a push makes the car each second (m/s), at a boost of 1.
const PUSH_RATE: f32 = 9.0;
/// No push past this speed (m/s, about 250 km/h).
const PUSH_CEILING: f32 = 70.0;

#[derive(Default)]
pub(super) struct NitroAct {
    /// The last car made for a purchase or the garage, already told to `crate::nitro`.
    marked: Option<u64>,
    rp: bool,
    last: Option<Instant>,
}

impl NitroAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, ped: Entity, made: Option<Entity>, now: Instant) {
        let dt = self.last.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(0.1);
        self.last = Some(now);
        if !crate::rp::is_rp() {
            if self.rp {
                self.rp = false;
                self.marked = None;
                crate::nitro::reset();
            }
            return;
        }
        self.rp = true;
        if let Some(car) = made.filter(Entity::valid)
            && self.marked != Some(car.a)
        {
            self.marked = Some(car.a);
            crate::nitro::attach(car.a);
        }
        if !ped.valid() {
            return;
        }
        let driving = unsafe { vehicle_in(hook, ped) }.filter(|car| unsafe { seat_of(hook, ped, *car) } == Some(DRIVER_SEAT));
        let key = crate::config::key_code(&cfg.nitro_key);
        let down = key != 0 && (unsafe { GetAsyncKeyState(key as i32) } as u16) & 0x8000 != 0;
        let Some(boost) = crate::nitro::tick(driving.map(|c| c.a), down, now) else { return };
        let Some(car) = driving else { return };
        let [a, b] = car.cells();
        let speed = f32::from_bits(unsafe { cell(hook, id::GET_ENTITY_SPEED, &[a, b]) } as u32);
        if !speed.is_finite() || speed >= PUSH_CEILING {
            return;
        }
        let to = (speed + PUSH_RATE * boost * dt).min(PUSH_CEILING);
        unsafe { call(hook, SET_VEHICLE_FORWARD_SPEED, &[a, b, u64::from(to.to_bits()), 0]) };
    }
}
