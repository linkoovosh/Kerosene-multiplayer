//! LinkoArts: RP ranks seen in the world, the game's half (`crate::rpranks` is the rest; the
//! contract: `РП-звания-договор-15.12.md`).
//!
//! * Over a member on duty, above «Имя · №паспорт»: «Сержант · VCPD» in the faction's colour
//!   and the rank as 1–5 bars over it ([`over_name`], from `name_tags`).
//! * Over the roof of a car a member on duty drives: «Сержант · VCPD · борт 214».
//! * A service car (the server gave a board number): this player's, at its wheel on duty, is
//!   put in the server's version (`car_preset`, `_APPLY_VEHICLE_PRESET_BY_HASH`, checked in game
//!   by Kerosene; `world_sync` then sends that version to the others) and given its parts
//!   (`car_mods`, `_ADD_MOD_ITEM_TO_VEHICLE`, VISE's 4 cells); the copies of the others' service
//!   cars are given their parts here. Each car once for what it was given.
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
/// The rows of the name tag: one line's height in text sizes (as `name_tags`' stars).
const ROW: f32 = 1.35;

/// The rank's line over a member on duty, and the bars of their rank over it; how many rows
/// over the name it took (the stars go over them).
pub(super) unsafe fn over_name(hook: &Hook, uid: &str, x: f32, y: f32, size: f32, alpha: u32) -> f32 {
    let Some((line, colour, rank)) = crate::rpranks::head_of(uid) else { return 0.0 };
    let line_y = y - size * ROW;
    unsafe {
        text(hook, &line, x + 0.0012, line_y + 0.0016, size * 0.92, alpha.min(0xB0), 1);
        text(hook, &line, x, line_y, size * 0.92, colour | alpha, 1);
    }
    if rank == 0 {
        return 1.0;
    }
    // The bars: a row of small blocks, as many as the rank, centred over the line.
    let (w, h, gap) = bars(size);
    let n = f32::from(rank.min(5));
    let left = x - (n * w + (n - 1.0) * gap) / 2.0;
    let top = y - size * ROW * 2.0 + size * 0.55;
    for i in 0..rank.min(5) {
        let bx = left + f32::from(i) * (w + gap);
        unsafe {
            rect(hook, bx + 0.0008, top + 0.0012, w, h, alpha.min(0xB0));
            rect(hook, bx, top, w, h, colour | alpha);
        }
    }
    2.0
}

/// A rank bar's width, height and the gap between bars for a text of `size`.
fn bars(size: f32) -> (f32, f32, f32) {
    let k = size / 0.0175;
    (0.0050 * k, 0.0030 * k, 0.0016 * k)
}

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
        // This player's service car, at its wheel on duty.
        if ped.valid()
            && let Some(car) = unsafe { vehicle_in(hook, ped) }
            && let Some(badge) = crate::rpranks::my_badge()
            && !badge.board.is_empty()
            && let Some((preset, mods)) = crate::rpranks::my_car()
            && unsafe { seat_of(hook, ped, car) } == Some(-1)
        {
            seen.push(car);
            unsafe { self.give(hook, car, preset, &mods, true) };
        }
        // The copies of the others' service cars: their parts (the version comes with the car).
        for (uid, peer) in peers {
            if peer.vehicle.is_none() || peer.seat.is_some() {
                continue;
            }
            let Some(car) = puppets.get(uid).and_then(|p| p.ride).filter(Entity::valid) else { continue };
            let Some(badge) = crate::rpranks::badge_of(uid).filter(|b| b.on_duty && !b.board.is_empty()) else { continue };
            if badge.car_mods.is_empty() {
                continue;
            }
            seen.push(car);
            unsafe { self.give(hook, car, 0, &badge.car_mods, false) };
        }
        self.given.retain(|(e, _)| seen.contains(e));
    }

    /// `car` in `preset` (this player's own only) with `mods`, unless it was given them already.
    unsafe fn give(&mut self, hook: &Hook, car: Entity, preset: u32, mods: &[u32], own: bool) {
        let sig = given_sig(preset, mods);
        if self.given.iter().any(|(e, s)| *e == car && *s == sig) {
            return;
        }
        self.given.retain(|(e, _)| *e != car);
        self.given.push((car, sig));
        let [a, b] = car.cells();
        if own && preset != 0 && !BODYLESS.contains(&preset) {
            unsafe { call(hook, APPLY_PRESET, &[a, b, u64::from(preset)]) };
        }
        for m in mods {
            unsafe { call(hook, ADD_MOD_ITEM, &[a, b, u64::from(*m), 0]) };
        }
        log_line(hook, &format!("ranks: {} car given version {preset:08X} and {} parts", if own { "own" } else { "a copy of a" }, mods.len()));
    }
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
        let Some((line, colour, _)) = crate::rpranks::car_of(uid) else { continue };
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
    fn the_look_of_the_lines_and_bars() {
        assert_eq!(car_look(0.0), (0.0160, 255));
        let (far, faint) = car_look(CAR_RANGE - 1.0);
        assert!(far >= 0.0110 && faint < 40, "{far} {faint}");
        let (w, h, gap) = bars(0.0175);
        assert!((w - 0.0050).abs() < 1e-6 && (h - 0.0030).abs() < 1e-6 && (gap - 0.0016).abs() < 1e-6);
        assert_eq!(given_sig(1, &[2, 3]), given_sig(1, &[2, 3]));
        assert_ne!(given_sig(1, &[2, 3]), given_sig(1, &[3, 2]));
        assert_ne!(given_sig(0, &[]), given_sig(1, &[]));
    }
}
