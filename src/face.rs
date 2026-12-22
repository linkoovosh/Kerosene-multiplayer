//! LinkoArts: a player's face shape, the same on every screen.
//!
//! A character editor such as Modmee shapes a face by moving and scaling some of the head's bones
//! each time the game poses the skeleton (`game`'s pose hook). Those changes are the same in the
//! bone's own frame from pose to pose, so they can be watched on the local player (the bone before
//! the editor's step and after it) and replayed on another player's copy: added to the moves, a
//! factor on the scales. The local player's go to the lobby on a packet of their own (`t` = "h")
//! when they change. On with `outfit_sync=1`, with the clothes.
//!
//! Only the bones are carried: the parts an editor writes into the head's model itself (jaw, chin,
//! cheeks, nose, lips in Modmee) are shared by every body with that head in a game, so they
//! cannot differ between players.
//!
//! The bones an editor steers and the way a pose is changed in place were found by Modmee
//! (Modmee/modmee-character-editor, `sculpt.inc`, `posehook.inc`). This file and `game`'s use of
//! it are our own code; the name is kept here as credit.
//!
//! Only the wire format and the arithmetic that needs no game are here, so they can be tested.

/// The bones a face shape is carried on: the head, eyes, ears, teeth, the back of the head, the
/// throat and the neck's sides.
pub const BONES: [&str; 19] = [
    "bm_head",
    "fb_l_eyeball",
    "fb_r_eyeball",
    "fb_l_iris",
    "fb_r_iris",
    "fb_l_pupil",
    "fb_r_pupil",
    "earrig_l_canal",
    "earrig_r_canal",
    "earrig_l_lobe",
    "earrig_r_lobe",
    "earrig_l_top",
    "earrig_r_top",
    "fb_teeth_root_top",
    "fb_teeth_root_bot",
    "bm_occipitalis",
    "bm_throat2",
    "bm_l_mastoid2",
    "bm_r_mastoid2",
];

/// The game's name hash (Jenkins one-at-a-time over the lower-case name).
pub fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes() {
        h = h.wrapping_add(b.to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// The largest move (metres) and scale factor taken: an editor's face stays well inside them.
pub const MAX_MOVE: f32 = 0.05;
pub const SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.0;

/// One bone's change: a move added to its own position, a factor on its own scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bone {
    pub id: u32,
    pub t: [f32; 3],
    pub s: [f32; 3],
}

impl Bone {
    /// Whether it changes nothing (at the precision sent).
    pub fn still(&self) -> bool {
        self.t.iter().all(|v| tenth_mm(*v) == 0) && self.s.iter().all(|v| ten_thousandth(*v - 1.0) == 0)
    }

    fn fits(&self) -> bool {
        self.t.iter().all(|v| v.is_finite() && v.abs() <= MAX_MOVE) && self.s.iter().all(|v| v.is_finite() && SCALE_RANGE.contains(v))
    }
}

fn tenth_mm(v: f32) -> i32 {
    (v * 10_000.0).round() as i32
}

fn ten_thousandth(v: f32) -> i32 {
    (v * 10_000.0).round() as i32
}

/// A face: the bones it changes, in id order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Face {
    pub bones: Vec<Bone>,
}

impl Face {
    /// Still and unfitting bones dropped, the rest in id order, each once.
    pub fn tidy(mut self) -> Face {
        self.bones.retain(|b| b.fits() && !b.still());
        self.bones.sort_by_key(|b| b.id);
        self.bones.dedup_by_key(|b| b.id);
        self.bones.truncate(BONES.len());
        self
    }

    /// This face with `saved` under it: a bone it does not change is as saved.
    pub fn over(mut self, saved: &Face) -> Face {
        let more: Vec<Bone> = saved.bones.iter().filter(|b| !self.bones.iter().any(|m| m.id == b.id && !m.still())).copied().collect();
        self.bones.retain(|b| !b.still());
        self.bones.extend(more);
        self.tidy()
    }

    pub fn fold(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |x: u64| {
            h ^= x;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        eat(self.bones.len() as u64);
        for b in &self.bones {
            eat(b.id as u64);
            for v in b.t {
                eat(tenth_mm(v) as u32 as u64);
            }
            for v in b.s {
                eat(ten_thousandth(v - 1.0) as u32 as u64);
            }
        }
        h
    }
}

/// `<id>:<tx>,<ty>,<tz>,<sx>,<sy>,<sz>;...`: ids in hex, moves in tenths of a millimetre, scales
/// as ten-thousandths off 1.
pub fn to_wire(face: &Face) -> String {
    let bones: Vec<String> = face
        .bones
        .iter()
        .map(|b| {
            let t: Vec<String> = b.t.iter().map(|v| tenth_mm(*v).to_string()).collect();
            let s: Vec<String> = b.s.iter().map(|v| ten_thousandth(*v - 1.0).to_string()).collect();
            format!("{:x}:{},{}", b.id, t.join(","), s.join(","))
        })
        .collect();
    bones.join(";")
}

/// A face from its wire text; bones that do not parse or fit are left out.
pub fn from_wire(text: &str) -> Option<Face> {
    if text.len() > BONES.len() * 80 {
        return None;
    }
    let bones = text
        .split(';')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (id, rest) = p.split_once(':')?;
            let v: Vec<i32> = rest.split(',').map(|x| x.parse().ok()).collect::<Option<_>>()?;
            let v: [i32; 6] = v.try_into().ok()?;
            Some(Bone {
                id: u32::from_str_radix(id, 16).ok()?,
                t: [v[0], v[1], v[2]].map(|x| x as f32 / 10_000.0),
                s: [v[3], v[4], v[5]].map(|x| 1.0 + x as f32 / 10_000.0),
            })
        })
        .collect();
    Some(Face { bones }.tidy())
}

/// A bone's pose as the skeleton keeps it: position, then scale.
pub type Pose = [f32; 6];

fn finite(p: &Pose) -> bool {
    p.iter().all(|v| v.is_finite())
}

/// Replays a change on one bone of a copy, pose after pose. The game does not pose every bone
/// anew each time: a bone it left alone still holds what was written last, and the change must
/// not be added on top of itself, so the pose it started from is kept until the game gives a new
/// one (as Modmee does).
#[derive(Debug, Clone, Copy, Default)]
pub struct Steer {
    last: Pose,
    base: Pose,
    seen: bool,
}

impl Steer {
    /// The bone's pose with the change on; `None` when it is not to be touched.
    pub fn apply(&mut self, now: &Pose, bone: &Bone) -> Option<Pose> {
        if !finite(now) {
            return None;
        }
        if !self.seen || *now != self.last {
            self.base = *now;
        }
        let b = self.base;
        let out = [b[0] + bone.t[0], b[1] + bone.t[1], b[2] + bone.t[2], b[3] * bone.s[0], b[4] * bone.s[1], b[5] * bone.s[2]];
        if !finite(&out) {
            return None;
        }
        self.last = out;
        self.seen = true;
        Some(out)
    }
}

/// Watches one bone of the local player across the editor's step: when the game had posed it
/// anew, what the editor did to it is the change; when it had not, nothing is learnt.
#[derive(Debug, Clone, Copy, Default)]
pub struct Watch {
    last: Pose,
    seen: bool,
    pub change: Option<([f32; 3], [f32; 3])>,
}

impl Watch {
    /// Whether the editor changes this bone now.
    pub fn edited(&self) -> bool {
        self.change.is_some_and(|(t, s)| !Bone { id: 0, t, s }.still())
    }

    /// The bone was written after the editor's step: that is no pose of the game's either.
    pub fn observe_put(&mut self, put: &Pose) {
        self.last = *put;
    }

    pub fn observe(&mut self, before: &Pose, after: &Pose) {
        if !finite(before) || !finite(after) {
            return;
        }
        let fresh = !self.seen || *before != self.last;
        self.last = *after;
        self.seen = true;
        if !fresh {
            return;
        }
        let ratio = |a: f32, b: f32| if b.abs() > 1e-6 { a / b } else { 1.0 };
        self.change = Some((
            [after[0] - before[0], after[1] - before[1], after[2] - before[2]],
            [ratio(after[3], before[3]), ratio(after[4], before[4]), ratio(after[5], before[5])],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_hash_is_the_games() {
        assert_eq!(joaat("skel_head"), joaat("SKEL_Head"));
        // The game's own: "player_zero" is 0xD7114C9.
        assert_eq!(joaat("player_zero"), 0x0D71_14C9);
    }

    #[test]
    fn a_face_goes_over_the_wire_and_back() {
        let face = Face {
            bones: vec![
                Bone { id: 0xabc, t: [0.002, -0.0015, 0.0], s: [1.05, 1.0, 0.98] },
                Bone { id: 0x12, t: [0.0, 0.0, 0.0], s: [1.0, 1.0, 1.0] },
            ],
        }
        .tidy();
        assert_eq!(face.bones.len(), 1, "a bone that changes nothing is not sent");
        let text = to_wire(&face);
        assert_eq!(text, "abc:20,-15,0,500,0,-200");
        let back = from_wire(&text).unwrap();
        assert_eq!(back.fold(), face.fold());
    }

    #[test]
    fn the_saved_face_is_worn_until_the_editor_changes_the_bone() {
        let bone = |id, x| Bone { id, t: [x, 0.0, 0.0], s: [1.0; 3] };
        let saved = Face { bones: vec![bone(1, 0.01), bone(2, 0.02)] };
        assert_eq!(Face::default().over(&saved), saved, "signed in again, no editor: saving it again loses nothing");
        assert_eq!(Face { bones: vec![bone(2, 0.03)] }.over(&saved).bones, [bone(1, 0.01), bone(2, 0.03)]);
        let mut w = Watch::default();
        let p = [1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        w.observe(&p, &p);
        assert!(!w.edited());
        w.observe(&[2.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[2.01, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert!(w.edited());
    }

    #[test]
    fn what_does_not_fit_is_dropped() {
        let back = from_wire("1:1,2,3,0,0,0;2:9000,0,0,0,0,0;3:1,2;4:0,0,0,90000,0,0;zz:1,1,1,1,1,1").unwrap();
        assert_eq!(back.bones.len(), 1);
        assert_eq!(back.bones[0].id, 1);
        assert_eq!(from_wire("").unwrap(), Face::default());
    }

    #[test]
    fn a_change_is_not_added_on_top_of_itself_when_the_game_left_the_bone_alone() {
        let bone = Bone { id: 1, t: [0.01, 0.0, 0.0], s: [2.0, 1.0, 1.0] };
        let mut steer = Steer::default();
        let posed = [1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let out = steer.apply(&posed, &bone).unwrap();
        assert_eq!(out, [1.01, 0.0, 0.0, 2.0, 1.0, 1.0]);
        // The game did not pose it again: the same change, not twice.
        assert_eq!(steer.apply(&out, &bone).unwrap(), out);
        // A new pose: the change on that.
        let again = steer.apply(&[2.0, 0.0, 0.0, 1.0, 1.0, 1.0], &bone).unwrap();
        assert_eq!(again, [2.01, 0.0, 0.0, 2.0, 1.0, 1.0]);
    }

    #[test]
    fn the_editors_change_is_learnt_only_from_a_fresh_pose() {
        let mut w = Watch::default();
        w.observe(&[1.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[1.02, 0.0, 0.0, 1.1, 1.0, 1.0]);
        let (t, s) = w.change.unwrap();
        assert!((t[0] - 0.02).abs() < 1e-6 && (s[0] - 1.1).abs() < 1e-6);
        // The game left it alone; the editor wrote the same: nothing new, the change is kept.
        w.observe(&[1.02, 0.0, 0.0, 1.1, 1.0, 1.0], &[1.02, 0.0, 0.0, 1.1, 1.0, 1.0]);
        assert!((w.change.unwrap().0[0] - 0.02).abs() < 1e-6);
        // Posed anew and the editor no longer changes it: no change.
        w.observe(&[1.5, 0.0, 0.0, 1.0, 1.0, 1.0], &[1.5, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(w.change.unwrap(), ([0.0; 3], [1.0; 3]));
    }
}
