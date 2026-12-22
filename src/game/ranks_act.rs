//! LinkoArts: RP ranks seen in the world, the game's half (`crate::rpranks` is the rest; the
//! contract: `РП-звания-договор-15.12.md`).
//!
//! * Over a member on duty, with their name: the service's badge and the rank (`tags_act`).
//! * Over the roof of a car a member on duty drives: «Сержант · VCPD · борт VCPD-214» (the rank
//!   the server puts «on its rear window», its board; GTA VI has no plate text to write it on).
//! * A department car (`fleet_car`, the departments' server): this player's, at its wheel on
//!   duty, and the copies of the others', when the car is of the fleet's model, are put in the
//!   department's version (`preset`, its livery: `_APPLY_VEHICLE_PRESET_BY_HASH`, checked in
//!   game by Kerosene) and given its parts (`car_mods`, `_ADD_MOD_ITEM_TO_VEHICLE`, VISE's 4
//!   cells). Each car once for what it was given; an unmarked car (`ghost`) is left as it is.
//!
//! GTA VI 1.0.2.1 has no plate text, livery or extra setters (VISE's list), so the board and
//! the rank are drawn, and the car's look is the preset's and the parts'. None of this has been
//! watched in game yet.

use super::*;

/// `_APPLY_VEHICLE_PRESET_BY_HASH` (vehicle, preset): kit, parts and livery (Kerosene, checked).
const APPLY_PRESET: u64 = 0x6641_A3E9_5C5A_9BCF;
/// `_ADD_MOD_ITEM_TO_VEHICLE` (vehicle 16 B, u32 item, bool 0): VISE `player-swap-and-mods`.
const ADD_MOD_ITEM: u64 = 0xF8D9_720A_B963_3C40;
/// Presets that leave a car without its body (Kerosene 0.10.0, as `world_sync`'s): never applied.
const BODYLESS: [u32; 3] = [0x526B_C3A0, 0x6459_677B, 0x691E_2C3B];
/// How often the cars are looked at for their version and parts.
const CARS_EVERY: Duration = Duration::from_millis(1000);
/// How far a car's line is drawn, metres.
const CAR_RANGE: f32 = 60.0;

/// The text size and opacity of a car's line `d` metres away.
fn car_look(d: f32) -> (f32, u32) {
    let size = (0.0160 - d * 0.00006).clamp(0.0110, 0.0160);
    let fade = if d <= CAR_RANGE * 0.6 { 1.0 } else { ((CAR_RANGE - d) / (CAR_RANGE * 0.4)).clamp(0.0, 1.0) };
    (size, ((fade * 255.0) as u32).max(1))
}

/// What a car was given, as one number: its version and its parts.
fn given_sig(preset: u32, mods: &[u32]) -> u64 {
    // FNV-1a over the hashes.
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for v in std::iter::once(preset).chain(mods.iter().copied()) {
        for byte in v.to_le_bytes() {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0100_0000_01B3);
        }
    }
    h
}

#[derive(Default)]
pub(super) struct RanksAct {
    /// The cars given a version or parts, and what they were given.
    given: Vec<(Entity, u64)>,
    next: Option<Instant>,
}

impl RanksAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, peers: &[(String, crate::share::Peer)], puppets: &HashMap<String, Puppet>, now: Instant) {
        if !crate::rp::is_rp() {
            self.given.clear();
            return;
        }
        unsafe { car_lines(hook, ped, peers, puppets) };
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + CARS_EVERY);
        let mut seen = Vec::new();
        // This player's department car, at its wheel on duty.
        if ped.valid()
            && let Some(look) = crate::rpranks::my_car()
            && let Some(car) = unsafe { vehicle_in(hook, ped) }
            && unsafe { seat_of(hook, ped, car) } == Some(-1)
            && unsafe { is_model(hook, car, &look.model) }
        {
            seen.push(car);
            unsafe { self.give(hook, car, &look, true) };
        }
        // The copies of the others' department cars, as their drivers' (`world_sync` gives a copy
        // its kit's first version: the department's livery is put here).
        for (uid, peer) in peers {
            if peer.vehicle.is_none() || peer.seat.is_some() {
                continue;
            }
            let Some(car) = puppets.get(uid).and_then(|p| p.ride).filter(Entity::valid) else { continue };
            let Some(look) = crate::rpranks::car_look_of(uid) else { continue };
            if !unsafe { is_model(hook, car, &look.model) } {
                continue;
            }
            seen.push(car);
            unsafe { self.give(hook, car, &look, false) };
        }
        self.given.retain(|(e, _)| seen.contains(e));
    }

    /// `car` in the look's version with its parts, unless it was given them already.
    unsafe fn give(&mut self, hook: &Hook, car: Entity, look: &crate::rpranks::CarLook, own: bool) {
        let sig = given_sig(look.preset, &look.mods);
        if self.given.iter().any(|(e, s)| *e == car && *s == sig) {
            return;
        }
        self.given.retain(|(e, _)| *e != car);
        self.given.push((car, sig));
        let [a, b] = car.cells();
        if look.preset != 0 && !BODYLESS.contains(&look.preset) {
            unsafe { call(hook, APPLY_PRESET, &[a, b, u64::from(look.preset)]) };
        }
        for m in &look.mods {
            unsafe { call(hook, ADD_MOD_ITEM, &[a, b, u64::from(*m), 0]) };
        }
        log_line(
            hook,
            &format!("ranks: {} {} given version {:08X} and {} parts", if own { "own" } else { "a copy of a" }, look.model, look.preset, look.mods.len()),
        );
    }
}

/// Whether `car` is of the model named `name` (a department car is given its look only then).
unsafe fn is_model(hook: &Hook, car: Entity, name: &str) -> bool {
    let Ok(key) = crate::model::key_of(name) else { return false };
    unsafe { cell(hook, id::GET_ENTITY_MODEL, &car.cells()) == key }
}

/// The rank's line over each car a member on duty drives.
unsafe fn car_lines(hook: &Hook, ped: Entity, peers: &[(String, crate::share::Peer)], puppets: &HashMap<String, Puppet>) {
    if !NAMES.load(Ordering::Relaxed) || peers.is_empty() || !ped.valid() {
        return;
    }
    let at = unsafe { coords(hook, ped) };
    for (uid, peer) in peers {
        if peer.vehicle.is_none() || peer.seat.is_some() {
            continue;
        }
        let Some(car) = puppets.get(uid).and_then(|p| p.ride).filter(Entity::valid) else { continue };
        let Some((line, colour)) = crate::rpranks::car_of(uid) else { continue };
        let p = unsafe { coords(hook, car) };
        if p == [0.0; 3] {
            continue;
        }
        let d = distance(at, p);
        if d > CAR_RANGE {
            continue;
        }
        let Some((x, y)) = (unsafe { screen_of(hook, [p[0], p[1], p[2] + 2.1 + d * 0.004]) }) else { continue };
        let (size, alpha) = car_look(d);
        unsafe {
            text(hook, &line, x + 0.0012, y + 0.0016, size, alpha.min(0xB0), 1);
            text(hook, &line, x, y, size, colour | alpha, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_of_the_lines() {
        assert_eq!(car_look(0.0), (0.0160, 255));
        let (far, faint) = car_look(CAR_RANGE - 1.0);
        assert!(far >= 0.0110 && faint < 40, "{far} {faint}");
        assert_eq!(given_sig(1, &[2, 3]), given_sig(1, &[2, 3]));
        assert_ne!(given_sig(1, &[2, 3]), given_sig(1, &[3, 2]));
        assert_ne!(given_sig(0, &[]), given_sig(1, &[]));
    }
}
