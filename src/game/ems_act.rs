//! LinkoArts: EMS deeper in the game (`crate::rpems`, server `ems.rs`).
//!
//! * **Hurts**: the player's health is watched; a drop is told to the server as `hurt {cause, part,
//!   pct}`. The cause from what the game says of that moment (on fire, in or hit by a car, falling,
//!   hit by a ped — a shot when it takes much at once), the part from the bone last hit
//!   (`GET_PED_LAST_DAMAGE_BONE`, RAGE's skeleton tags: to check in game; unknown: by the cause).
//! * **Effects** of what the server keeps (`injury`): a limp — no sprint (`limp 1`) or a walk only
//!   (`limp 2`, a broken leg: `SET_PED_MAX_MOVE_BLEND_RATIO` each frame, the move rate slowed, sprint
//!   and jump off); a broken arm — the aim shakes; blood lost or a concussion — the view blurs (the
//!   camera's motion blur each frame and the drunk shake). All of RDR2's and GTA V's names on
//!   1.0.2.1, their layouts to check in game: one that does nothing hurts nothing.
//! * **The one key** (22.12): what the server says can be done for the one hurt beside this player, on
//!   a plate over the places' prompt, with the key to hold (Y, or `aid_key`; not E, the places'
//!   and the cars', nor H, the headlights); the work under way with its bar; lying, what is wrong, who comes and how long till the
//!   hospital, at the top (larp's window of the knocked out is in the middle).
//! * The server's lines (`ems_treating`, a heavy bleeding) in the corner of the screen.

use super::*;

const GET_PED_MAX_HEALTH: u64 = 0x17CD_B10C_B8FF_5BE9;
const IS_ENTITY_ON_FIRE: u64 = 0x31DA_83C1_E428_3C8E;
const IS_ENTITY_BEING_DAMAGED_BY_FIRE: u64 = 0x2308_366D_5BBA_BA6D;
const HAS_ENTITY_BEEN_DAMAGED_BY_ANY_VEHICLE: u64 = 0x219A_3BDC_96A2_83D9;
const HAS_ENTITY_BEEN_DAMAGED_BY_ANY_PED: u64 = 0xD2AD_2781_66CB_163B;
const CLEAR_ENTITY_LAST_DAMAGE_ENTITY: u64 = 0xB231_02F0_44E6_5382;
const IS_PED_RAGDOLL: u64 = 0xA7E3_A4AA_B81B_1688;
const GET_PED_LAST_DAMAGE_BONE: u64 = 0x4261_5B63_28A6_9F09;
const SET_PED_MAX_MOVE_BLEND_RATIO: u64 = 0xBD88_2D14_6BFE_0D2D;
const CLEAR_PED_MAX_MOVE_BLEND_RATIO: u64 = 0x213B_0A1D_34B2_79B2;
const SET_PED_MOVE_RATE_OVERRIDE: u64 = 0x5AF5_C62E_F7A4_07F0;
const CLEAR_PED_MOVE_RATE_OVERRIDE: u64 = 0xA61F_8F08_4BE6_748A;
const DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
const SET_GAMEPLAY_CAM_MAX_MOTION_BLUR_STRENGTH_THIS_UPDATE: u64 = 0xE43A_0FAF_D2A6_321A;
const SHAKE_GAMEPLAY_CAM: u64 = 0xAFAD_FAD6_264C_E4B9;
const STOP_GAMEPLAY_CAM_SHAKING: u64 = 0x6F04_9A06_1F21_BC2D;
const IS_AIM_CAM_ACTIVE: u64 = 0x46F6_1F88_9670_BA90;
/// No sprint, no jump with a broken leg (RAGE's input names, as `rp_act`'s jail).
const LIMP_CONTROLS: [&str; 2] = ["INPUT_SPRINT", "INPUT_JUMP"];
/// The move blend: a walk, a run (RDR2's and GTA V's scale: 1 walk, 2 run, 3 sprint).
const WALK: f32 = 1.0;
const RUN: f32 = 2.0;
/// Health checked this often; a drop smaller than this many points is noise (regeneration back and forth).
const WATCH_EVERY: Duration = Duration::from_millis(100);
const MIN_DROP: i32 = 2;
/// Lines in the corner at most this often.
const LINE_EVERY: Duration = Duration::from_secs(2);

const GET_GAME_TIMER: u64 = 0x582C_0998_B098_1713;
/// Where the plate is: over the places' prompt (0.735), or at the top for the one lying.
const OVER_PROMPT: f32 = 0.67;
const TOP: f32 = 0.05;
const PLATE: f32 = 0.05;
/// What the key is held for over one's own work, and how long.
const STOP: &str = "stop";
const STOP_HOLD: Duration = Duration::from_millis(700);
/// A line longer than this is broken in two.
const LINE_MOST: usize = 62;

/// A text in one line, or two broken at the space nearest its middle (a sentence's end first).
fn halves(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= LINE_MOST {
        return vec![text.to_string()];
    }
    let mid = chars.len() / 2;
    let near = |ends: bool| {
        (1..chars.len() - 1)
            .filter(|i| chars[*i] == ' ' && (!ends || matches!(chars[*i - 1], '.' | ':')))
            .min_by_key(|i| i.abs_diff(mid))
            .filter(|i| !ends || i.abs_diff(mid) <= chars.len() / 4)
    };
    match near(true).or_else(|| near(false)) {
        Some(i) => vec![chars[..i].iter().collect(), chars[i + 1..].iter().collect()],
        None => vec![text.to_string()],
    }
}

/// A plate in the RP banner's look, as the places' prompt: the key's cap (if any), the line, a bar.
unsafe fn plate(hook: &Hook, top: f32, key: Option<&str>, line: &str, done: Option<f32>) {
    // As wide as the line needs, about, in the middle.
    let width = (0.07 + line.chars().count() as f32 * 0.0072).clamp(0.24, 0.62);
    let left = 0.5 - width * 0.5;
    unsafe {
        rect(hook, left, top, width, PLATE - 0.004, ink::glass());
        rect(hook, left, top, 0.0048, PLATE - 0.004, ink::accent());
        let mut x = left + 0.014;
        if let Some(key) = key {
            rect(hook, x, top + 0.007, 0.022, 0.030, ink::RP_ACCENT);
            text(hook, key, x + 0.011, top + 0.009, 0.021, ink::RP_INK, 1);
            x += 0.032;
        }
        text(hook, line, x, top + 0.012, 0.0168, ink::TEXT, 0);
        if let Some(done) = done {
            let (bx, by, bw) = (left + 0.014, top + PLATE - 0.010, width - 0.028);
            rect(hook, bx, by, bw, 0.003, ink::LINE);
            rect(hook, bx, by, bw * done, 0.003, ink::accent());
        }
    }
}

#[derive(Default)]
pub(super) struct EmsAct {
    last_hp: Option<i32>,
    next_watch: Option<Instant>,
    limp_on: bool,
    shake: Option<&'static str>,
    controls: Vec<u64>,
    next_line: Option<Instant>,
    logged_bone: bool,
    /// The key held since, for whom; let go first after a press.
    hold: Option<(String, Instant)>,
    let_go: bool,
    /// The last hint logged.
    told: String,
    /// The game's clock and since when it stands (paused).
    clock: Option<(i64, Instant)>,
    /// Falling or in a ragdoll lately (a fall's hurt comes on landing).
    fell_at: Option<Instant>,
}

impl EmsAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, cfg: &Config, ped: Entity, now: Instant) {
        if !ped.valid() || !crate::rp::is_rp() {
            unsafe { self.off(hook, ped) };
            self.last_hp = None;
            return;
        }
        unsafe { self.watch(hook, ped, now) };
        if self.next_line.is_none_or(|t| now >= t)
            && let Some(line) = crate::rpems::take_line()
        {
            self.next_line = Some(now + LINE_EVERY);
            unsafe { tell(hook, &line) };
        }
        unsafe { self.aid(hook, cfg, now) };
        let e = crate::rpems::effects();
        if crate::rp::is_down() {
            unsafe { self.off(hook, ped) };
            return;
        }
        unsafe { self.limp(hook, ped, e.limp) };
        // The view: blurred by blood lost or a blow to the head; the aim shakes with a broken arm.
        if e.blur > 0 {
            let strength: f32 = if e.blur >= 2 { 1.0 } else { 0.5 };
            unsafe { call(hook, SET_GAMEPLAY_CAM_MAX_MOTION_BLUR_STRENGTH_THIS_UPDATE, &[u64::from(strength.to_bits())]) };
        }
        let aiming = e.arm && unsafe { cell(hook, IS_AIM_CAM_ACTIVE, &[]) } & 0xFF != 0;
        let want = if e.blur >= 2 {
            Some(("DRUNK_SHAKE", 1.0f32))
        } else if aiming {
            Some(("HAND_SHAKE", 2.0))
        } else if e.blur == 1 {
            Some(("DRUNK_SHAKE", 0.4))
        } else {
            None
        };
        if want.map(|w| w.0) != self.shake {
            unsafe { call(hook, STOP_GAMEPLAY_CAM_SHAKING, &[1]) };
            if let Some((name, amp)) = want
                && let Ok(c) = CString::new(name)
            {
                unsafe { call(hook, SHAKE_GAMEPLAY_CAM, &[c.as_ptr() as u64, u64::from(amp.to_bits())]) };
                log_line(hook, &format!("ems: the view shakes ({name} {amp})"));
            } else {
                log_line(hook, "ems: the view steady again");
            }
            self.shake = want.map(|w| w.0);
        }
    }

    /// The plate: the work under way, else what the key does now; lying, what is going on.
    unsafe fn aid(&mut self, hook: &Hook, cfg: &Config, now: Instant) {
        let hint = crate::rpems::hint(now);
        let (vk, name) = crate::rpems::key_of(&cfg.aid_key, hint.as_ref());
        let line = hint.as_ref().map_or(String::new(), |h| h.text.split('{').next().unwrap_or_default().chars().filter(|c| !c.is_ascii_digit()).collect());
        if line != self.told {
            if !line.is_empty() {
                log_line(hook, &format!("ems: hint: {}", hint.as_ref().map_or("", |h| h.text.as_str())));
            }
            self.told = line;
        }
        let timer = unsafe { cell(hook, GET_GAME_TIMER, &[]) } as u32 as i32 as i64;
        let paused = match self.clock {
            Some((was, since)) if was == timer => now.duration_since(since) > Duration::from_millis(150),
            _ => {
                self.clock = Some((timer, now));
                false
            }
        };
        let down = crate::rp::is_down();
        if paused || (if down { crate::cover::bits() & crate::cover::MAP != 0 } else { crate::cover::covered() }) {
            self.hold = None;
            return;
        }
        // Lying: larp's window says who is at work and what to wait for; one place for it.
        if down && crate::cover::bits() & crate::cover::DOWNED != 0 {
            self.hold = None;
            return;
        }
        if let Some((title, left, done, mine)) = crate::rpems::work(now) {
            // One's own work: the same key, held, stops it (let go first after the press that began it).
            let key = mine && !down;
            if key {
                if (unsafe { GetAsyncKeyState(vk as i32) } as u16) & 0x8000 == 0 {
                    self.let_go = false;
                    self.hold = None;
                } else if !self.let_go {
                    let since = match &self.hold {
                        Some((to, t)) if to == STOP => *t,
                        _ => {
                            self.hold = Some((STOP.into(), now));
                            now
                        }
                    };
                    if now.duration_since(since) >= STOP_HOLD {
                        crate::rpems::stop(now);
                        log_line(hook, &format!("ems: stopped by the key: {title}"));
                        self.hold = None;
                        self.let_go = true;
                    }
                }
            } else {
                self.hold = None;
            }
            let line = if key { format!("{title}, {left} с. {name} — прервать") } else { format!("{title}, {left} с") };
            unsafe { plate(hook, if down { TOP } else { OVER_PROMPT }, None, &line, Some(done)) };
            if !down {
                return;
            }
        }
        let Some(h) = hint else {
            self.hold = None;
            self.let_go = false;
            return;
        };
        if down || !h.act {
            self.hold = None;
            // Two lines at most: the sentences broken near the middle.
            for (i, part) in halves(&h.text).into_iter().enumerate() {
                let top = if down { TOP + PLATE * (i as f32 + 1.0) } else { OVER_PROMPT - PLATE * (1.0 - i as f32) };
                unsafe { plate(hook, top, None, &part, None) };
            }
            return;
        }
        let pressed = (unsafe { GetAsyncKeyState(vk as i32) } as u16) & 0x8000 != 0;
        if !pressed {
            self.let_go = false;
        }
        let mut done = 0.0;
        if pressed && !self.let_go {
            let since = match &self.hold {
                Some((to, t)) if *to == h.to => *t,
                _ => {
                    self.hold = Some((h.to.clone(), now));
                    now
                }
            };
            done = (now.duration_since(since).as_millis() as f32 / h.hold_ms.max(1) as f32).min(1.0);
            if done >= 1.0 {
                crate::rpems::press(now);
                log_line(hook, &format!("ems: {name} held: {}", h.text));
                self.hold = None;
                self.let_go = true;
            }
        } else {
            self.hold = None;
        }
        unsafe { plate(hook, OVER_PROMPT, Some(&name), &h.text, Some(done)) };
    }

    /// The health watched: a drop is a hurt.
    unsafe fn watch(&mut self, hook: &Hook, ped: Entity, now: Instant) {
        if self.next_watch.is_some_and(|t| now < t) {
            return;
        }
        self.next_watch = Some(now + WATCH_EVERY);
        let [a, b] = ped.cells();
        let yes = |n: u64| unsafe { cell(hook, n, &[a, b]) } & 0xFF != 0;
        if yes(id::IS_PED_FALLING) || yes(IS_PED_RAGDOLL) {
            self.fell_at = Some(now);
        }
        let hp = unsafe { health(hook, ped) };
        let Some(lost) = crate::rpems::lost(&mut self.last_hp, hp, crate::rp::is_down()).filter(|n| *n >= MIN_DROP) else { return };
        let was = hp + lost;
        let max = unsafe { cell(hook, GET_PED_MAX_HEALTH, &[a, b]) } as u32 as i32;
        let max = if max > 0 { max } else { 200 };
        let pct = (lost as f32 * 100.0 / max as f32).min(100.0);
        let on_fire = yes(IS_ENTITY_ON_FIRE) || yes(IS_ENTITY_BEING_DAMAGED_BY_FIRE);
        let in_car = unsafe { vehicle_in(hook, ped) }.is_some();
        let by_car = yes(HAS_ENTITY_BEEN_DAMAGED_BY_ANY_VEHICLE);
        let by_ped = yes(HAS_ENTITY_BEEN_DAMAGED_BY_ANY_PED);
        let falling = self.fell_at.is_some_and(|t| now < t + Duration::from_secs(2));
        let cause = crate::rpems::cause_of(on_fire, in_car, by_car, falling, by_ped, pct);
        let mut bone: [u64; 2] = [0; 2];
        let hit = unsafe { cell(hook, GET_PED_LAST_DAMAGE_BONE, &[a, b, bone.as_mut_ptr() as u64]) } & 0xFF != 0;
        let tag = bone[0] as u32;
        let part = hit.then(|| crate::rpems::part_of_bone(tag)).flatten().unwrap_or(match cause {
            "fall" => "leg",
            "burn" | "crash" | "other" => "torso",
            _ => "torso",
        });
        if !self.logged_bone {
            self.logged_bone = true;
            log_line(hook, &format!("ems: last damage bone {hit} tag {tag} -> {part}"));
        }
        unsafe { call(hook, CLEAR_ENTITY_LAST_DAMAGE_ENTITY, &[a, b]) };
        crate::rpems::hurt(cause, part, pct, now);
        log_line(hook, &format!("ems: hurt {cause} {part} {pct:.0}% ({was} -> {hp})"));
    }

    /// A limp: a run at most, or a walk with a broken leg; no sprint, no jump.
    unsafe fn limp(&mut self, hook: &Hook, ped: Entity, limp: u8) {
        let [a, b] = ped.cells();
        if limp == 0 {
            if self.limp_on {
                unsafe { self.unlimp(hook, ped) };
            }
            return;
        }
        if !self.limp_on {
            self.limp_on = true;
            log_line(hook, &format!("ems: limping ({limp})"));
        }
        if self.controls.is_empty() {
            self.controls = LIMP_CONTROLS.iter().map(|n| u64::from(crate::model::joaat(n))).collect();
        }
        let n = if limp >= 2 { self.controls.len() } else { 1 };
        for &c in &self.controls[..n] {
            unsafe { call(hook, DISABLE_CONTROL_ACTION, &[0, c, 1]) };
        }
        let (blend, rate) = if limp >= 2 { (WALK, 0.8f32) } else { (RUN, 0.95f32) };
        unsafe {
            call(hook, SET_PED_MAX_MOVE_BLEND_RATIO, &[a, b, u64::from(blend.to_bits())]);
            call(hook, SET_PED_MOVE_RATE_OVERRIDE, &[a, b, u64::from(rate.to_bits())]);
        }
    }

    unsafe fn unlimp(&mut self, hook: &Hook, ped: Entity) {
        self.limp_on = false;
        if ped.valid() {
            let [a, b] = ped.cells();
            unsafe {
                call(hook, CLEAR_PED_MAX_MOVE_BLEND_RATIO, &[a, b]);
                call(hook, CLEAR_PED_MOVE_RATE_OVERRIDE, &[a, b]);
            }
        }
        log_line(hook, "ems: no longer limping");
    }

    /// Nothing shown.
    unsafe fn off(&mut self, hook: &Hook, ped: Entity) {
        if self.limp_on {
            unsafe { self.unlimp(hook, ped) };
        }
        if self.shake.take().is_some() {
            unsafe { call(hook, STOP_GAMEPLAY_CAM_SHAKING, &[1]) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_is_broken_at_a_sentence_near_its_middle() {
        assert_eq!(halves("Вера Раненая: осмотреть").len(), 1);
        let two = halves("Перелом ноги (огнестрельное ранение), сильное кровотечение. Медик Борис Врач едет к вам, 300 м. Больница по кнопке: 1 мин 35 с.");
        assert_eq!(two.len(), 2);
        assert!(two[0].ends_with("кровотечение.") && two[1].starts_with("Медик"), "{two:?}");
        assert_eq!(halves(&"а".repeat(90)).len(), 1);
    }
}
