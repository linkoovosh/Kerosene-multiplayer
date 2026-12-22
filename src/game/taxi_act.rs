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
//! The pick-up and the destination are the shift's own point (`places_act`'s waypoint). The
//! waiting passenger has a taxi mark on the map of its own, named «Пассажир» the way the places'
//! marks are (`_BLIP_SET_TEXT_BY_HASH` with our label in `Multi\text_labels.txt`, `rp_act`), while
//! the build's text label hook is in (`LARP_TEXT_LABELS=1`).

use super::*;

/// The passenger's model (a passer-by the mod already makes, `crate::npcs`).
const PASSENGER: &str = "a_f_m_aa_corporate_formal_mixed_high_00";
/// The passenger is made when the driver is this near the pick-up.
const NEAR: f32 = 150.0;
/// After getting out, the passenger goes this long after.
const LEAVE_FOR: Duration = Duration::from_secs(8);

mod nid {
    /// natives.h (ped, vehicle, flags).
    pub const TASK_LEAVE_VEHICLE: u64 = 0x5B6F_41FD_2C24_319E;
    /// As `rp_act`'s marks: (style, packed position), the icon, a name by a label's hash, gone.
    pub const BLIP_ADD_FOR_COORDS: u64 = 0x0969_2FFD_AAB2_62AC;
    pub const SET_BLIP_SPRITE: u64 = 0xF812_ADA3_8B08_B2CD;
    pub const BLIP_SET_TEXT_BY_HASH: u64 = 0xDDBB_343E_2839_E45E;
    pub const REMOVE_BLIP: u64 = 0xB855_5AB5_0D3C_3625;
}

/// The passenger mark's name, and its label's hash as `rp_act` makes the places' (`la_mark_…`).
pub(super) const MARK_NAME: &str = "Пассажир";

fn mark_label() -> u32 {
    crate::model::joaat(&format!("la_mark_{MARK_NAME}"))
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
    /// The waiting passenger's mark on the map.
    blip: u32,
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
                        unsafe { self.mark(hook, [at[0], at[1], z]) };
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
                unsafe { self.unmark(hook) };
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

    /// The waiting passenger's mark: a taxi on the map, named «Пассажир» when the build names marks.
    unsafe fn mark(&mut self, hook: &Hook, at: [f32; 3]) {
        unsafe { self.unmark(hook) };
        let [xy, z] = pack(at);
        let style = u64::from(crate::model::joaat("blip_style_activity"));
        let blip = unsafe { cell(hook, nid::BLIP_ADD_FOR_COORDS, &[style, xy, z]) } as u32;
        if blip == 0 {
            return;
        }
        self.blip = blip;
        unsafe { call(hook, nid::SET_BLIP_SPRITE, &[u64::from(blip), u64::from(crate::model::joaat("blip_taxi")), 0]) };
        if std::env::var("LARP_TEXT_LABELS").is_ok_and(|v| v.trim() == "1") {
            unsafe { call(hook, nid::BLIP_SET_TEXT_BY_HASH, &[u64::from(blip), u64::from(mark_label())]) };
        }
    }

    unsafe fn unmark(&mut self, hook: &Hook) {
        if self.blip != 0 {
            let held: [u64; 2] = [u64::from(self.blip), 0];
            unsafe { call(hook, nid::REMOVE_BLIP, &[held.as_ptr() as u64]) };
            self.blip = 0;
        }
    }

    /// The passenger goes.
    unsafe fn go(&mut self, hook: &Hook) {
        unsafe { self.unmark(hook) };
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
        // The mark's label as rp_act names the places' (`la_mark_` and the words).
        assert_eq!(mark_label(), crate::model::joaat("la_mark_Пассажир"));
    }
}
