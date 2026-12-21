//! LinkoArts: the city's taxi passenger (the owner, 21.12: «если игроки не вызывают такси, чтобы не
//! стоять без дела — игроку нужно принимать заказы НПС и подвозить их»). The server offers a driver
//! on duty with no player's call a ride for the city (`taxi_calls` with `npc`, `work.rs`); once it
//! is accepted the mod shows its passenger:
//!
//! * `accepted`: a passenger stands at the pick-up, made when the driver is within [`NEAR`];
//! * `riding` (the driver held E at the pick-up, the server's «Пассажир сел»): seated beside the
//!   driver;
//! * `done` (paid at the destination): gets out, and goes after [`LEAVE_FOR`];
//! * any other ride, or none: the passenger goes.
//!
//! The pick-up and the destination are the shift's own point (`places_act`'s waypoint).

use super::*;

/// The passenger's model (a passer-by the mod already makes, `host_act`).
const PASSENGER: &str = "a_f_m_aa_corporate_formal_mixed_high_00";
/// The passenger is made when the driver is this near the pick-up.
const NEAR: f32 = 150.0;
/// After getting out, the passenger goes this long after.
const LEAVE_FOR: Duration = Duration::from_secs(8);

mod nid {
    /// natives.h (ped, vehicle, flags).
    pub const TASK_LEAVE_VEHICLE: u64 = 0x5B6F_41FD_2C24_319E;
}

/// What the passenger should be doing in a ride's `state`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    Waiting,
    Seated,
    Out,
    Gone,
}

fn want(state: &str) -> Want {
    match state {
        "accepted" | "arrived" => Want::Waiting,
        "riding" => Want::Seated,
        "done" => Want::Out,
        _ => Want::Gone,
    }
}

#[derive(Default)]
pub(super) struct TaxiAct {
    /// The ride the passenger is for.
    ride: Option<String>,
    passenger: Option<Entity>,
    seated: bool,
    out_since: Option<Instant>,
    asked: Option<Instant>,
}

impl TaxiAct {
    /// The passenger, while it exists: this player's own spawn.
    pub(super) fn made(&self) -> Vec<Entity> {
        self.passenger.into_iter().collect()
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        let ride = crate::rpcity::taxi_ride().filter(|t| t.npc && t.role == "driver");
        let Some(t) = ride else {
            unsafe { self.go(hook) };
            return;
        };
        if self.ride.as_deref() != Some(t.id.as_str()) {
            unsafe { self.go(hook) };
            self.ride = Some(t.id.clone());
        }
        if self.passenger.is_some_and(|p| !unsafe { exists(hook, p) }) {
            self.passenger = None;
        }
        match want(&t.state) {
            Want::Waiting => {
                if self.passenger.is_some() || !ped.valid() {
                    return;
                }
                let Some(at) = t.at else { return };
                let me = unsafe { coords(hook, ped) };
                if ((at[0] - me[0]).powi(2) + (at[1] - me[1]).powi(2)).sqrt() > NEAR {
                    return;
                }
                let key = crate::model::key(PASSENGER);
                if self.asked.is_none_or(|a| now.duration_since(a) >= Duration::from_secs(1)) {
                    self.asked = Some(now);
                    unsafe { call(hook, id::REQUEST_MODEL, &[key, 0]) };
                }
                if unsafe { cell(hook, id::HAS_MODEL_LOADED, &[key]) } & 0xFF == 0 {
                    return;
                }
                let z = unsafe { ground_from(hook, [at[0], at[1], 0.0], SKY) }.unwrap_or(me[2]);
                match spawner.ped(hook, key, [at[0], at[1], z + 1.0], 0.0) {
                    Ok(p) => {
                        self.passenger = Some(p);
                        log_line(hook, &format!("taxi: the city's passenger waits at ({:.1}, {:.1})", at[0], at[1]));
                    }
                    Err(why) => log_line(hook, &format!("taxi: the city's passenger not made: {why}")),
                }
            }
            Want::Seated => {
                if self.seated {
                    return;
                }
                let (Some(p), Some(car)) = (self.passenger, unsafe { vehicle_in(hook, ped) }) else { return };
                unsafe { sit_in(hook, p, car, 0) };
                self.seated = true;
                log_line(hook, "taxi: the city's passenger is seated beside the driver");
            }
            Want::Out => {
                let Some(p) = self.passenger else { return };
                match self.out_since {
                    None => {
                        if let Some(car) = unsafe { vehicle_in(hook, p) } {
                            let [a, b] = p.cells();
                            let [c, d] = car.cells();
                            unsafe { call(hook, nid::TASK_LEAVE_VEHICLE, &[a, b, c, d, 0]) };
                        }
                        self.out_since = Some(now);
                        log_line(hook, "taxi: the city's passenger gets out");
                    }
                    Some(since) if now.duration_since(since) >= LEAVE_FOR => unsafe { self.go(hook) },
                    Some(_) => {}
                }
            }
            Want::Gone => unsafe { self.go(hook) },
        }
    }

    /// The passenger goes.
    unsafe fn go(&mut self, hook: &Hook) {
        if let Some(p) = self.passenger.take()
            && unsafe { exists(hook, p) }
        {
            unsafe { delete(hook, p) };
        }
        self.ride = None;
        self.seated = false;
        self.out_since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_passenger_follows_the_ride() {
        assert_eq!(want("accepted"), Want::Waiting);
        assert_eq!(want("riding"), Want::Seated);
        assert_eq!(want("done"), Want::Out);
        assert_eq!(want("cancelled"), Want::Gone);
        assert_eq!(want(""), Want::Gone);
    }
}
