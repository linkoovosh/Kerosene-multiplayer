//! LinkoArts: a player's body shape, the same on every screen.
//!
//! What a character editor such as Modmee changes on a body besides the clothes: the body
//! controls (the game's own per-ped float parameters: shoulders, hips, belly, legs...) and the
//! size. The local player's are read about once a second; when they change they go to the lobby
//! on a packet of their own (`t` = "b"), and again every few seconds for whoever joined since.
//! Each other player's copy then gets them written back while it lives, as the game resets them
//! whenever a ped is dressed (`game`'s `Shaper`). On with `outfit_sync=1`, with the clothes.
//!
//! Where the controls and the size live was found by others: the control store and its writer by
//! KLVS and Z-ROX (`bodyshape.rs`), the size slots by Modmee (Modmee/modmee-character-editor,
//! `plugin.cpp`). This file and `game`'s use of it are our own code; their names are kept here
//! as credit.
//!
//! Only the wire format and the checks that need no game are here, so they can be tested.

/// The most controls a shape carries (a body has about 180).
pub const MAX_CONTROLS: usize = 400;

/// The size's own range, as "size - 1" (Modmee's 0.942 to 1.25 with room to spare).
pub const SIZE_RANGE: std::ops::RangeInclusive<f32> = -0.3..=0.3;

/// A control's range (editors keep them in -0.5 to 1.5).
pub const CONTROL_RANGE: std::ops::RangeInclusive<f32> = -4.0..=4.0;

/// A body: "size - 1" when it was readable, and each control as (id, value).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    pub size: Option<f32>,
    pub controls: Vec<(u32, f32)>,
}

/// Thousandths, the precision sent: finer than an editor's slider step.
pub fn milli(v: f32) -> i32 {
    (v * 1000.0).round() as i32
}

/// Whether a value can be taken from the wire or put on a body.
fn fits(v: f32, range: &std::ops::RangeInclusive<f32>) -> bool {
    v.is_finite() && range.contains(&v)
}

impl Shape {
    /// Its controls in id order, each once, out-of-range ones dropped.
    pub fn tidy(mut self) -> Shape {
        self.controls.retain(|(_, v)| fits(*v, &CONTROL_RANGE));
        self.controls.sort_by_key(|(id, _)| *id);
        self.controls.dedup_by_key(|(id, _)| *id);
        self.controls.truncate(MAX_CONTROLS);
        self.size = self.size.filter(|s| fits(*s, &SIZE_RANGE));
        self
    }

    /// A fingerprint at the precision sent: equal shapes on the wire, equal fingerprints.
    pub fn fold(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |x: u64| {
            h ^= x;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        eat(self.size.map_or(u64::MAX, |s| milli(s) as u32 as u64));
        for (id, v) in &self.controls {
            eat(*id as u64);
            eat(milli(*v) as u32 as u64);
        }
        h
    }
}

/// `<size>|<id>:<value>,...`: the size and the values in thousandths, ids in hex, `-` for no size.
pub fn to_wire(shape: &Shape) -> String {
    let mut text = shape.size.map_or("-".to_string(), |s| milli(s).to_string());
    text.push('|');
    let controls: Vec<String> = shape
        .controls
        .iter()
        .map(|(id, v)| format!("{id:x}:{}", milli(*v)))
        .collect();
    text.push_str(&controls.join(","));
    text
}

/// A shape from its wire text; what does not parse or fit is left out, a text not of this form
/// gives none.
pub fn from_wire(text: &str) -> Option<Shape> {
    if text.len() > MAX_CONTROLS * 24 {
        return None;
    }
    let (size, rest) = text.split_once('|')?;
    let size = match size {
        "-" => None,
        s => Some(s.parse::<i32>().ok()? as f32 / 1000.0),
    };
    let controls = rest
        .split(',')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (id, v) = p.split_once(':')?;
            Some((
                u32::from_str_radix(id, 16).ok()?,
                v.parse::<i32>().ok()? as f32 / 1000.0,
            ))
        })
        .collect();
    Some(Shape { size, controls }.tidy())
}

/// Whether a body's control is near enough the wanted value to leave alone.
pub fn close(have: f32, want: f32) -> bool {
    (have - want).abs() < 0.0015
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_goes_over_the_wire_and_back_at_a_thousandth() {
        let shape = Shape {
            size: Some(0.0625),
            controls: vec![(0x6c83_d62b, 0.4321), (0x12, -0.25), (0xffff_ffff, 1.0)],
        }
        .tidy();
        let text = to_wire(&shape);
        assert_eq!(text, "63|12:-250,6c83d62b:432,ffffffff:1000");
        let back = from_wire(&text).unwrap();
        assert_eq!(back.controls.len(), 3);
        assert_eq!(back.fold(), shape.fold());
        assert!(close(back.controls[1].1, 0.4321));
    }

    #[test]
    fn no_size_and_no_controls_are_kept_apart() {
        let back = from_wire("-|").unwrap();
        assert_eq!(back, Shape::default());
        assert_ne!(
            Shape {
                size: Some(0.0),
                controls: vec![]
            }
            .fold(),
            back.fold()
        );
    }

    #[test]
    fn what_does_not_fit_is_dropped() {
        let back = from_wire("900|a:5000,b:100,zz:1,c:x,b:200").unwrap();
        assert_eq!(back.size, None);
        assert_eq!(back.controls, vec![(0xb, 0.1)]);
        assert!(from_wire("no bar here").is_none());
        assert!(from_wire(&"1:1,".repeat(MAX_CONTROLS * 10)).is_none());
    }

    #[test]
    fn a_shape_carries_at_most_its_limit() {
        let shape = Shape {
            size: None,
            controls: (0..MAX_CONTROLS as u32 + 50).map(|i| (i, 0.5)).collect(),
        }
        .tidy();
        assert_eq!(shape.controls.len(), MAX_CONTROLS);
        assert_eq!(
            from_wire(&to_wire(&shape)).unwrap().controls.len(),
            MAX_CONTROLS
        );
    }
}
