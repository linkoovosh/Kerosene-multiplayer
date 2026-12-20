//! LinkoArts: the RP editor's «Внешность» (the owner's «ТЗ: Стартовый цикл игрока», 1.2, step 2):
//! a base's figure, height and proportions, each a step from -5 to +5 on top of the base's own body.
//!
//! The game shapes a ped's body by named float controls (fat and muscle per body part, hip width…)
//! and its size (`game`'s `Shaper`, `crate::shape`). A step here moves a group of them: «Полнота»
//! every fat control, «Мышцы» every muscle control, «Бёдра» the hips' width, «Рост» the size,
//! «Грудь» the breasts' size (a body without breasts: its chest's muscle), «Ягодицы» the butt's size.
//! A control with two inputs (one for more than the base's own, one for less) gets the step on the
//! one its sign names; with one input the step is added to it; two looks' steps on one control add up. Values stay within the game's
//! sliders' range, and the size within adults' (never below 0.96 of the base's own).
//!
//! The control ids are the game's own names' hashes, as Kerosene's body shape lists them
//! (`src/bodyshape.cpp`, from KLVS and Z-ROX's research). This file is our own code.
//!
//! No game here: what the fiber writes is worked out here, so it can be tested.

use std::collections::HashMap;

/// A step's range.
pub const STEP_MOST: i8 = 5;

/// One step of fat or muscle, in the control's units.
const CONTROL_STEP: f32 = 0.2;
/// A control's value is kept inside this (the game's sliders').
const CONTROL_MIN: f32 = -0.5;
const CONTROL_MAX: f32 = 1.5;
/// One step of height, "size - 1": taller by 1.2 %, shorter by 0.8 % (adults only).
const TALLER_STEP: f32 = 0.012;
const SHORTER_STEP: f32 = 0.008;

/// Fat controls: (more, less) inputs.
const FAT: [(u32, u32); 12] = [
    (0xFBC1_8785, 0x4716_4EB7), // chest
    (0xEFC8_58C0, 0x74A5_940E), // belly
    (0xB0C8_1E7F, 0x9FFE_C641), // love handles
    (0x0978_BF99, 0x596B_89F1), // hips
    (0xB65F_7951, 0x1D70_BFC2), // butt
    (0x525A_6395, 0x7636_CA63), // thighs
    (0x4C92_B04A, 0xB392_5C52), // calves
    (0x6D82_64CA, 0xFB03_9566), // shoulders
    (0xC8A4_1369, 0x5A70_29E5), // upper arms
    (0x7E5F_130B, 0x49C5_AC98), // forearms
    (0x722B_3991, 0xE794_22CF), // back
    (0x3346_33C1, 0xEFC4_DBFF), // neck
];

/// Muscle controls: one input each.
const MUSCLE: [u32; 13] = [
    0xF8CA_1901, // chest
    0x860A_629A, // belly
    0xFC1A_AED3, // hips
    0x2267_FEEB, // butt
    0x9E37_DC2E, // thighs
    0x798A_A11F, // calves
    0xAB82_DA7B, // shoulders
    0x3765_7A6B, // upper arms
    0xC0FD_5915, // biceps
    0xA981_E727, // triceps
    0x33C4_E1EA, // forearms
    0x083E_8443, // back
    0x97D1_11CF, // neck
];

/// The hips' width: one input.
const HIP_WIDTH: u32 = 0x6C83_D62B;
/// The breasts' size: (more, less).
const BREAST_SIZE: (u32, u32) = (0x377B_0101, 0x48F9_0678);
/// The chest's muscle (in `MUSCLE` too): «Грудь» on a body without breasts.
const CHEST_MUSCLE: u32 = 0xF8CA_1901;
/// The butt's size: one input.
const BUTT_SIZE: u32 = 0x5A50_2AE2;

/// The editor's «Внешность»: each from -[`STEP_MOST`] to +[`STEP_MOST`], 0 the base's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Body {
    pub fat: i8,
    pub muscle: i8,
    pub height: i8,
    pub chest: i8,
    pub hips: i8,
    pub butt: i8,
    /// «Причёска»: 0 the base's own, else one of the starting hairstyles (`crate::rpstart`); no
    /// body control of its own.
    pub hair: i8,
}

impl Body {
    /// The keys in the order the build shows them.
    pub const KEYS: [&'static str; 7] = ["fat", "muscle", "height", "chest", "hips", "butt", "hair"];

    pub fn get(&self, key: &str) -> Option<i8> {
        match key {
            "fat" => Some(self.fat),
            "muscle" => Some(self.muscle),
            "height" => Some(self.height),
            "chest" => Some(self.chest),
            "hips" => Some(self.hips),
            "butt" => Some(self.butt),
            "hair" => Some(self.hair),
            _ => None,
        }
    }

    fn set(&mut self, key: &str, v: i8) -> bool {
        match key {
            "fat" => self.fat = v,
            "muscle" => self.muscle = v,
            "height" => self.height = v,
            "chest" => self.chest = v,
            "hips" => self.hips = v,
            "butt" => self.butt = v,
            "hair" => self.hair = v,
            _ => return false,
        }
        true
    }

    /// `fat=2,muscle=-1,…`: every key, in [`Body::KEYS`]' order.
    pub fn to_line(&self) -> String {
        Body::KEYS.iter().map(|k| format!("{k}={}", self.get(k).unwrap_or(0))).collect::<Vec<_>>().join(",")
    }

    /// The parts of a base step's value after its id (`fat=2`, `hips=-1`; separated by `|` or `,`).
    /// `None`: a key that is not one, a number that is not one or out of range.
    pub fn parse<'a>(parts: impl IntoIterator<Item = &'a str>) -> Option<Body> {
        let mut b = Body::default();
        for part in parts.into_iter().flat_map(|p| p.split(',')).map(str::trim).filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=')?;
            let v: i8 = v.trim().parse().ok()?;
            if !(-STEP_MOST..=STEP_MOST).contains(&v) || !b.set(k.trim(), v) {
                return None;
            }
        }
        Some(b)
    }

    pub fn is_own(&self) -> bool {
        *self == Body::default()
    }

    /// The controls to write: each one the base has, its own value moved by the steps.
    /// `own`: the base's controls as read before any step was put on them.
    pub fn controls(&self, own: &HashMap<u32, f32>) -> Vec<(u32, f32)> {
        // Each control's move, summed over the looks that move it.
        let mut moved: Vec<(u32, f32)> = Vec::new();
        let mut add = |id: u32, d: f32| match moved.iter_mut().find(|(i, _)| *i == id) {
            Some((_, v)) => *v += d,
            None => moved.push((id, d)),
        };
        // A pair: the step on the input its sign names.
        let pair = |add: &mut dyn FnMut(u32, f32), (more, less): (u32, u32), d: f32| {
            add(more, d.max(0.0));
            add(less, (-d).max(0.0));
        };
        let fat = f32::from(self.fat) * CONTROL_STEP;
        for p in FAT {
            pair(&mut add, p, fat);
        }
        let muscle = f32::from(self.muscle) * CONTROL_STEP;
        for id in MUSCLE {
            add(id, muscle);
        }
        let chest = f32::from(self.chest) * CONTROL_STEP;
        if own.contains_key(&BREAST_SIZE.0) {
            pair(&mut add, BREAST_SIZE, chest);
        } else {
            add(CHEST_MUSCLE, chest);
        }
        add(HIP_WIDTH, f32::from(self.hips) * CONTROL_STEP);
        add(BUTT_SIZE, f32::from(self.butt) * CONTROL_STEP);
        moved
            .into_iter()
            .filter_map(|(id, d)| own.get(&id).map(|v| (id, (v + d).clamp(CONTROL_MIN, CONTROL_MAX))))
            .collect()
    }

    /// The size to write ("size - 1"), from the base's own.
    pub fn size(&self, own: f32) -> f32 {
        let h = f32::from(self.height);
        let step = if h >= 0.0 { TALLER_STEP } else { SHORTER_STEP };
        (own + h * step).clamp(-0.3, 0.3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bases_value_carries_its_body_and_refuses_what_is_out_of_range() {
        assert_eq!(Body::parse([]), Some(Body::default()));
        assert_eq!(Body::parse(["fat=2", "hips=-1"]), Some(Body { fat: 2, hips: -1, ..Body::default() }));
        assert_eq!(Body::parse(["fat=2,muscle=-5,height=5,hips=0"]), Some(Body { fat: 2, muscle: -5, height: 5, ..Body::default() }));
        assert_eq!(Body::parse(["chest=3", "butt=-2"]), Some(Body { chest: 3, butt: -2, ..Body::default() }));
        assert_eq!(Body::parse(["fat=6"]), None);
        assert_eq!(Body::parse(["nose=1"]), None);
        assert_eq!(Body::parse(["fat=a"]), None);
        assert_eq!(Body { fat: 2, muscle: -5, height: 5, chest: 1, ..Body::default() }.to_line(), "fat=2,muscle=-5,height=5,chest=1,hips=0,butt=0,hair=0");
    }

    #[test]
    fn the_steps_move_the_bases_own_controls_on_the_input_their_sign_names() {
        let (chest_more, chest_less) = FAT[0];
        let own: HashMap<u32, f32> = [(chest_more, 0.1), (chest_less, 0.0), (MUSCLE[0], 0.3), (HIP_WIDTH, 0.0)].into_iter().collect();
        // Nothing moved: the base's own values.
        let none = Body::default().controls(&own);
        assert!(none.iter().all(|(id, v)| (own[id] - v).abs() < 1e-6), "{none:?}");
        // Fuller: the "more" input grows, the "less" one stays.
        let fuller: HashMap<u32, f32> = Body { fat: 2, ..Body::default() }.controls(&own).into_iter().collect();
        assert!((fuller[&chest_more] - 0.5).abs() < 1e-6 && fuller[&chest_less].abs() < 1e-6);
        // Leaner: the "less" input grows, the "more" one stays.
        let leaner: HashMap<u32, f32> = Body { fat: -3, ..Body::default() }.controls(&own).into_iter().collect();
        assert!((leaner[&chest_more] - 0.1).abs() < 1e-6 && (leaner[&chest_less] - 0.6).abs() < 1e-6);
        // Within the game's range; a control the base has not got is not written.
        let most: HashMap<u32, f32> = Body { muscle: 5, hips: 5, ..Body::default() }.controls(&own).into_iter().collect();
        assert!((most[&MUSCLE[0]] - 1.3).abs() < 1e-6 && (most[&HIP_WIDTH] - 1.0).abs() < 1e-6);
        assert!(!most.contains_key(&MUSCLE[1]));
        let clamp: HashMap<u32, f32> = Body { muscle: -5, ..Body::default() }.controls(&own).into_iter().collect();
        assert!((clamp[&MUSCLE[0]] - CONTROL_MIN).abs() < 1e-6);
    }

    #[test]
    fn the_chest_is_the_breasts_where_the_body_has_them_else_its_muscle_and_steps_add_up() {
        let hers: HashMap<u32, f32> = [(BREAST_SIZE.0, 0.2), (BREAST_SIZE.1, 0.0), (CHEST_MUSCLE, 0.1), (BUTT_SIZE, 0.0)].into_iter().collect();
        let her: HashMap<u32, f32> = Body { chest: 2, butt: -1, ..Body::default() }.controls(&hers).into_iter().collect();
        assert!((her[&BREAST_SIZE.0] - 0.6).abs() < 1e-6 && her[&BREAST_SIZE.1].abs() < 1e-6);
        assert!((her[&CHEST_MUSCLE] - 0.1).abs() < 1e-6, "the breasts move, not the muscle");
        assert!((her[&BUTT_SIZE] + 0.2).abs() < 1e-6);
        // A man's chest: no breasts, its muscle; with «Мышцы» too, the two steps add up.
        let his: HashMap<u32, f32> = [(CHEST_MUSCLE, 0.1)].into_iter().collect();
        let him: HashMap<u32, f32> = Body { chest: 2, muscle: 1, ..Body::default() }.controls(&his).into_iter().collect();
        assert!((him[&CHEST_MUSCLE] - 0.7).abs() < 1e-6, "{him:?}");
        assert!(!him.contains_key(&BREAST_SIZE.0));
    }

    #[test]
    fn height_stays_an_adults() {
        assert!((Body::default().size(0.0)).abs() < 1e-6);
        assert!((Body { height: 5, ..Body::default() }.size(0.0) - 0.06).abs() < 1e-6);
        // Never below 0.96 of the base's own.
        assert!((Body { height: -5, ..Body::default() }.size(0.0) + 0.04).abs() < 1e-6);
    }
}
