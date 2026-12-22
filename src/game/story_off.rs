//! LinkoArts: the fiber's side of the story kept off (`crate::story`): every two seconds the script
//! threads are walked and those of the heroes' house are ended (`TERMINATE_THREAD`), each said once
//! in the log. Research only (`storyoff 1` in `Multi\debug.txt`): in the game on 19.12 this crashed
//! it within a minute, so no server's word turns it on.

use super::*;

const SCRIPT_THREAD_ITERATOR_RESET: u64 = 0x2327_97B2_C6C7_D147;
const SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID: u64 = 0x817C_8283_C31C_04E9;
const TERMINATE_THREAD: u64 = 0xBF15_E5AD_7812_AD51;
const GET_HASH_OF_THREAD: u64 = 0xCA4D_7C2F_8DB3_4762;
const EVERY: Duration = Duration::from_secs(2);

/// (vehicle, state): 2 locked.
const SET_VEHICLE_DOORS_LOCKED: u64 = 0xF8A2_AA26_6908_7595;
/// (entity, decorator).
const DECOR_EXIST_ON: u64 = 0xCB9B_2320_262E_3240;
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;

#[derive(Default)]
pub(super) struct StoryOff {
    next: Option<Instant>,
    /// `crate::story::HOUSE_CONTROLS`, hashed once.
    controls: Vec<u64>,
    /// When the closed ground was last said.
    said: Option<Instant>,
    next_leftovers: Option<Instant>,
    /// The vehicles at the way in already written to the log.
    seen: Vec<Entity>,
    /// The save's vehicles hidden at the way in (each said once).
    hidden: Vec<Entity>,
    /// The vehicles this player has sat in: never taken.
    used: Vec<Entity>,
    phone: u64,
    phone_said: bool,
}

impl StoryOff {
    /// Every frame: at a heroes' house with the story off the game's "do it" keys are not its own.
    unsafe fn house(&mut self, hook: &Hook, ped: Entity, in_world: bool) {
        let at = crate::story::is_off() && ped.valid() && crate::story::at_house(unsafe { coords(hook, ped) });
        crate::story::seen_at_house(at);
        if !at {
            return;
        }
        if self.controls.is_empty() {
            self.controls = crate::story::HOUSE_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
        }
        for c in &self.controls {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, *c, 1]) };
        }
        // Nobody's house on an RP server: whoever comes in is put back outside it (seen 19.12: the
        // game still plays the heroes' lines inside with the keys kept off). Not moved before the
        // player is in the world (`Shared::in_world`): nothing of the mod's moves them on the first frames.
        if !in_world {
            return;
        }
        let p = unsafe { coords(hook, ped) };
        if let Some(out) = crate::story::out_of_house(p) {
            let z = unsafe { ground_z(hook, [out[0], out[1], p[2] + 1.5]) }.map_or(p[2], |g| g + 1.0);
            let who = unsafe { vehicle_in(hook, ped) }.unwrap_or(ped);
            let [a, b] = who.cells();
            let xy = (out[0].to_bits() as u64) | ((out[1].to_bits() as u64) << 32);
            unsafe { call(hook, id::SET_ENTITY_COORDS_NO_OFFSET, &[a, b, xy, z.to_bits() as u64, 0, 0, 0, NO_RADIUS]) };
            if self.said.is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
                self.said = Some(Instant::now());
                crate::chat::local("warn", "Закрытая территория", "Сгоревший дом огорожен: сюда нельзя.");
                log_line(hook, "story: put out of the heroes' house");
            }
        }
    }

    /// The game's own phone kept from the player, every frame with the story off.
    unsafe fn phone(&mut self, hook: &Hook, in_world: bool) {
        if !crate::story::is_off() || !in_world {
            return;
        }
        if self.phone == 0 {
            self.phone = u64::from(crate::model::joaat(crate::story::PHONE_CONTROL));
        }
        if !self.phone_said {
            self.phone_said = true;
            log_line(hook, "story: the heroes' phone is kept shut");
        }
        unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, self.phone, 1]) };
    }

    /// Out of the RP server: what was hidden is seen again.
    unsafe fn give_back(&mut self, hook: &Hook) {
        self.phone_said = false;
        self.used.clear();
        for car in std::mem::take(&mut self.hidden) {
            if unsafe { exists(hook, car) } {
                let [a, b] = car.cells();
                unsafe {
                    call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 1]);
                    call(hook, SET_VEHICLE_DOORS_LOCKED, &[a, b, 1]);
                }
            }
        }
    }

    /// The save's leftovers at the RP way in (seen 19.12: the heroes' motorbike stood by door 4 at
    /// every start from the 100 % save): every few seconds, an empty vehicle the
    /// heroes own (population 8, [`crate::story::HEROES_OWN`]) within [`crate::story::HEROES_CAR_REACH`]
    /// of the player or [`crate::story::WAY_IN_REACH`] of the way in is hidden for this player. Nothing the multiplayer draws is touched.
    unsafe fn leftovers(&mut self, hook: &Hook, ped: Entity, in_world: bool, now: Instant) {
        if !crate::story::is_off() || !in_world || !ped.valid() {
            return;
        }
        if let Some(car) = unsafe { vehicle_in(hook, ped) }
            && !self.used.contains(&car)
        {
            if self.used.len() >= 32 {
                self.used.remove(0);
            }
            self.used.push(car);
        }
        if self.next_leftovers.is_some_and(|t| now < t) {
            return;
        }
        self.next_leftovers = Some(now + Duration::from_secs(3));
        let at = crate::story::WAY_IN;
        let here = unsafe { coords(hook, ped) };
        let mut found = Vec::new();
        match unsafe { scan_managed(hook, id::GET_PED_NEARBY_VEHICLES, ped, None) } {
            Some(list) => found = list,
            None => unsafe { closest_vehicles(hook, here, crate::story::HEROES_CAR_REACH, &mut found) },
        }
        for car in found {
            if !unsafe { exists(hook, car) } {
                continue;
            }
            let p = unsafe { coords(hook, car) };
            let from_player = (p[0] - here[0]).hypot(p[1] - here[1]);
            let from_way_in = (p[0] - at[0]).hypot(p[1] - at[1]);
            if from_player > crate::story::HEROES_CAR_REACH && from_way_in > crate::story::WAY_IN_REACH {
                continue;
            }
            let ours = OURS.lock().is_ok_and(|ours| ours.contains(&car));
            let pop = unsafe { cell(hook, id::GET_ENTITY_POPULATION_TYPE, &car.cells()) } as u32;
            let model = unsafe { cell(hook, id::GET_ENTITY_MODEL, &car.cells()) };
            let empty = unsafe { seat_free(hook, car, -1) };
            // Written once: a vehicle the street does not own (population 7 and up), what to add to the list.
            if pop > 7 && !ours && !self.seen.contains(&car) {
                if self.seen.len() >= 64 {
                    self.seen.remove(0);
                }
                self.seen.push(car);
                log_line(hook, &format!("story: near: vehicle {model:016X}, population {pop}, empty {empty}, ours {ours}"));
            }
            // What the multiplayer draws (other players' cars, their spawns, the host's street) is never ours to take;
            // of the rest only the save's own leftovers by model (the heroes' motorbike), empty.
            let [a, b] = car.cells();
            let registered = unsafe { cell(hook, DECOR_EXIST_ON, &[a, b, u64::from(crate::story::REGISTERED)]) } & 0xFF != 0;
            let used = self.used.contains(&car);
            if !crate::story::heroes_car(&crate::story::Car { ours, empty, used, population: pop, registered, model, from_player, from_way_in }) {
                continue;
            }
            // The game puts it back whenever it is deleted (19.12), so it is kept out of sight where it stands, for this
            // player only: unseen and locked. Not frozen and its collision left on: with those the game's autosave failed
            // («Автосохранение не удалось», 20.12, the 0.49.1 candidate; the same run with the vehicle untouched saved).
            // Done again every pass: the game may bring a new one.
            let [a, b] = car.cells();
            unsafe {
                call(hook, id::SET_ENTITY_VISIBLE, &[a, b, 0]);
                call(hook, SET_VEHICLE_DOORS_LOCKED, &[a, b, 2]);
            }
            if !self.hidden.contains(&car) {
                if self.hidden.len() >= 64 {
                    self.hidden.remove(0);
                }
                self.hidden.push(car);
                log_line(hook, &format!("story: the save's vehicle {model:016X} hidden at {:.0} {:.0}", p[0], p[1]));
            }
        }
    }

    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, in_world: bool, now: Instant) {
        if !crate::story::is_off() && (self.phone_said || !self.hidden.is_empty()) {
            unsafe { self.give_back(hook) };
        }
        unsafe { self.house(hook, ped, in_world) };
        unsafe { self.phone(hook, in_world) };
        unsafe { self.leftovers(hook, ped, in_world, now) };
        if !crate::story::ends_threads() || self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + EVERY);
        let mut ids = Vec::new();
        unsafe { call(hook, SCRIPT_THREAD_ITERATOR_RESET, &[]) };
        for _ in 0..512 {
            let id =
                unsafe { cell(hook, SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID, &[]) } as u32 as u64;
            if id == 0 {
                break;
            }
            ids.push(id);
        }
        // Ended after the walk: the iterator is not ours to change under.
        for id in ids {
            let hash = unsafe { cell(hook, GET_HASH_OF_THREAD, &[id]) } as u32;
            if crate::story::doomed(hash) {
                unsafe { call(hook, TERMINATE_THREAD, &[id]) };
                crate::story::ended();
                log_line(
                    hook,
                    &format!("story off: the house's thread {id}:{hash:08X} ended"),
                );
            }
        }
    }
}
