//! Where the neighbour is at each moment: laps on foot, a car's track, a recorded road, a slide.
//! No game and no network here.

/// A pose: the place and the heading, radians; forward is `(-sin h, cos h)`, as the engine's.
pub type Pose = ([f32; 3], f32);

pub fn forward(h: f32) -> [f32; 2] {
    [-h.sin(), h.cos()]
}

pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The heading from `a` towards `b`.
pub fn towards(a: [f32; 3], b: [f32; 3]) -> f32 {
    (-(b[0] - a[0])).atan2(b[1] - a[1]).rem_euclid(std::f32::consts::TAU)
}

/// Two straights of `length` joined by half circles of `radius` (no straight: a circle), driven at
/// up to `fast` and through the bends at up to `bend`, with a car's acceleration and brakes.
#[derive(Debug, Clone, Copy)]
pub struct Track {
    /// Where the first straight begins, and its heading.
    pub from: [f32; 3],
    pub h: f32,
    pub length: f32,
    pub radius: f32,
    pub fast: f32,
    pub bend: f32,
}

const SPEED_UP: f32 = 5.0;
pub const BRAKE: f32 = 7.0;

impl Track {
    /// A circle beside the player: its nearest point `gap` metres in front of them.
    pub fn circle(player: Pose, radius: f32, speed: f32, gap: f32) -> Track {
        let f = forward(player.1);
        // The straight's side is the near one: across the player's view, `gap` away.
        let from = [player.0[0] + f[0] * gap, player.0[1] + f[1] * gap, player.0[2]];
        Track { from, h: player.1 + std::f32::consts::FRAC_PI_2, length: 0.0, radius, fast: speed, bend: speed }
    }

    /// A road past the player: along their heading, `side` metres to their right, `length` long with
    /// the player beside its middle; the bends at its ends are away from them.
    pub fn line(player: Pose, length: f32, speed: f32, side: f32) -> Track {
        let f = forward(player.1);
        let right = [f[1], -f[0]];
        let at = |along: f32, k: usize| player.0[k] + f[k] * along + right[k] * side;
        let from = [at(-length / 2.0, 0), at(-length / 2.0, 1), player.0[2]];
        Track { from, h: player.1, length, radius: 9.0, fast: speed, bend: speed.min(7.0) }
    }

    pub fn lap(&self) -> f32 {
        2.0 * self.length + std::f32::consts::TAU * self.radius
    }

    /// The pose `s` metres along the lap. The bends turn right.
    pub fn at(&self, s: f32) -> Pose {
        let half = std::f32::consts::PI * self.radius;
        let s = s.rem_euclid(self.lap());
        let (f, right) = (forward(self.h), { let f = forward(self.h); [f[1], -f[0]] });
        let put = |along: f32, across: f32, h: f32| -> Pose {
            ([self.from[0] + f[0] * along + right[0] * across, self.from[1] + f[1] * along + right[1] * across, self.from[2]], h.rem_euclid(std::f32::consts::TAU))
        };
        if s < self.length {
            return put(s, 0.0, self.h);
        }
        if s < self.length + half {
            let a = (s - self.length) / self.radius;
            return put(self.length + self.radius * a.sin(), self.radius * (1.0 - a.cos()), self.h - a);
        }
        if s < 2.0 * self.length + half {
            return put(self.length - (s - self.length - half), 2.0 * self.radius, self.h - std::f32::consts::PI);
        }
        let a = (s - 2.0 * self.length - half) / self.radius;
        put(-self.radius * a.sin(), self.radius * (1.0 + a.cos()), self.h - std::f32::consts::PI - a)
    }

    /// How fast a driver may go at `s`: the bends' speed in them, and before one as the brakes let.
    fn limit(&self, s: f32) -> f32 {
        let half = std::f32::consts::PI * self.radius;
        let s = s.rem_euclid(self.lap()) % (self.length + half);
        if s >= self.length {
            return self.bend;
        }
        (self.bend * self.bend + 2.0 * BRAKE * (self.length - s)).sqrt().min(self.fast)
    }

    /// `dt` seconds on: the new place along the lap and the speed.
    pub fn step(&self, s: f32, v: f32, dt: f32) -> (f32, f32) {
        let v = (v + SPEED_UP * dt).min(self.limit(s)).max(0.0);
        ((s + v * dt).rem_euclid(self.lap()), v)
    }
}

/// A place of a recorded road: seconds from its start, the player's pose, the car (its model key,
/// place and heading) when in one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub t: f32,
    pub p: [f32; 3],
    pub h: f32,
    pub car: Option<(u64, [f32; 3], f32)>,
}

pub fn turn(a: f32, b: f32, k: f32) -> f32 {
    let mut d = (b - a).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    (a + d * k).rem_euclid(std::f32::consts::TAU)
}

/// Where the recorded player was at `t`.
pub fn on_road(road: &[Mark], t: f32) -> Option<Mark> {
    let i = road.partition_point(|m| m.t <= t);
    let Some(b) = road.get(i) else { return road.last().copied() };
    let Some(a) = i.checked_sub(1).map(|i| road[i]) else { return Some(*b) };
    let k = ((t - a.t) / (b.t - a.t).max(0.001)).clamp(0.0, 1.0);
    let mix = |x: [f32; 3], y: [f32; 3]| [x[0] + (y[0] - x[0]) * k, x[1] + (y[1] - x[1]) * k, x[2] + (y[2] - x[2]) * k];
    // A jump in the record (a teleport) is a jump on the road.
    if distance(a.p, b.p) > 40.0 {
        return Some(if k < 1.0 { a } else { *b });
    }
    let car = match (a.car, b.car) {
        (Some((m, p, h)), Some((n, q, g))) if m == n => Some((m, mix(p, q), turn(h, g, k))),
        (c, _) => c,
    };
    Some(Mark { t, p: mix(a.p, b.p), h: turn(a.h, b.h, k), car })
}

pub fn road_text(road: &[Mark]) -> String {
    let mut t = String::from("# t x y z h | car: model x y z h\n");
    for m in road {
        t.push_str(&format!("{:.3} {:.3} {:.3} {:.3} {:.4}", m.t, m.p[0], m.p[1], m.p[2], m.h));
        if let Some((k, p, h)) = m.car {
            t.push_str(&format!(" {k:016X} {:.3} {:.3} {:.3} {h:.4}", p[0], p[1], p[2]));
        }
        t.push('\n');
    }
    t
}

pub fn road_of(text: &str) -> Vec<Mark> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let f = |i: usize| w.get(i)?.parse::<f32>().ok();
            let car = w.get(5).and_then(|k| u64::from_str_radix(k, 16).ok()).and_then(|k| Some((k, [f(6)?, f(7)?, f(8)?], f(9)?)));
            Some(Mark { t: f(0)?, p: [f(1)?, f(2)?, f(3)?], h: f(4)?, car })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Pose = ([100.0, 200.0, 30.0], 0.7);

    #[test]
    fn a_track_has_no_gaps_and_the_car_points_the_way_it_goes() {
        for track in [Track::circle(ME, 20.0, 11.0, 8.0), Track::line(ME, 160.0, 22.0, 6.0)] {
            let (mut s, mut v) = (0.0f32, 0.0f32);
            let mut last = track.at(0.0);
            for i in 0..4_000 {
                (s, v) = track.step(s, v, 0.05);
                let now = track.at(s);
                let moved = distance(last.0, now.0);
                assert!(moved <= track.fast * 0.05 + 0.02, "step {i}: {moved} m at {v}");
                if moved > 0.05 {
                    let off = turn(0.0, towards(last.0, now.0) - now.1, 1.0);
                    let off = off.min(std::f32::consts::TAU - off);
                    assert!(off < 0.1, "step {i}: heading off by {off}");
                }
                last = now;
            }
        }
    }

    #[test]
    fn the_circle_passes_in_front_and_the_line_beside_the_player() {
        let circle = Track::circle(ME, 20.0, 11.0, 8.0);
        let near = (0..200).map(|i| distance(circle.at(i as f32 * circle.lap() / 200.0).0, ME.0)).fold(f32::MAX, f32::min);
        assert!((near - 8.0).abs() < 0.2, "{near}");
        let line = Track::line(ME, 160.0, 22.0, 6.0);
        let near = (0..2_000).map(|i| distance(line.at(i as f32 * line.lap() / 2_000.0).0, ME.0)).fold(f32::MAX, f32::min);
        assert!((near - 6.0).abs() < 0.2, "{near}");
        // Full speed past the player, slow in the bends.
        assert_eq!(line.limit(80.0), 22.0);
        assert_eq!(line.limit(165.0), 7.0);
    }

    #[test]
    fn a_recorded_road_reads_back_and_is_driven_smoothly() {
        let road: Vec<Mark> = (0..50)
            .map(|i| { let t = i as f32 * 0.1; Mark { t, p: [t * 15.0, 1.0, 2.0], h: 4.71, car: Some((0xABCD, [t * 15.0, 1.0, 1.5], 4.71)) } })
            .collect();
        let back = road_of(&road_text(&road));
        assert_eq!(back.len(), 50);
        let m = on_road(&back, 1.25).unwrap();
        assert!((m.p[0] - 18.75).abs() < 0.01 && m.car.unwrap().0 == 0xABCD);
        assert_eq!(on_road(&back, 99.0).unwrap().p, back.last().unwrap().p);
        assert!(on_road(&[], 1.0).is_none());
    }
}
