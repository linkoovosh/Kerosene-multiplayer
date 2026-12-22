//! A host's street without a game: NPC cars on a few roads round a point, for the packets a host
//! sends of its city (`t` = "e"). Each road is a lap driven once beforehand; its cars are the same
//! drive some seconds apart, so they never run into each other. No game and no network here.

use crate::track::{Pose, Track, distance};

/// How the lap is kept: a pose this often, seconds.
const EVERY: f32 = 0.02;
/// How long a car stands at a road's stop.
pub const STANDS: f32 = 3.0;

pub struct Road {
    lap: Vec<Pose>,
    /// Its cars' models, spaced evenly along the lap's time.
    cars: Vec<u64>,
}

impl Road {
    /// The lap of `track`, with a stop `stop` metres along it, as driven once round already.
    fn new(track: Track, stop: Option<f32>, cars: Vec<u64>) -> Road {
        let (mut s, mut v, mut stood, mut lap) = (0.0f32, 0.0f32, 0.0f32, Vec::new());
        let long = track.lap();
        let mut gone = 0.0f32;
        // Once round to be up to speed, the second round is the lap.
        while gone < 2.0 * long && lap.len() < 60_000 {
            let left = stop.map(|at| (at - s).rem_euclid(long));
            let was = s;
            if left.is_some_and(|d| d < 0.05) && stood < STANDS {
                (v, stood) = (0.0, stood + EVERY);
            } else {
                (s, v) = track.step(s, v, EVERY);
                // The brakes for the stop ahead, unless it was just made.
                if let Some(d) = left.filter(|_| stood == 0.0) {
                    v = v.min((2.0 * crate::track::BRAKE * d).sqrt().max(0.4));
                    s = (was + v.min(d / EVERY) * EVERY).rem_euclid(long);
                }
                gone += (s - was).rem_euclid(long);
                if left.is_some_and(|d| d > long / 2.0) {
                    stood = 0.0;
                }
            }
            if gone >= long {
                lap.push(track.at(s));
            }
        }
        Road { lap, cars }
    }

    fn at(&self, t: f32) -> Pose {
        let x = (t / EVERY).rem_euclid(self.lap.len().max(1) as f32);
        let (i, k) = (x as usize % self.lap.len(), x.fract());
        let (a, b) = (self.lap[i], self.lap[(i + 1) % self.lap.len()]);
        if distance(a.0, b.0) > 2.0 {
            return a;
        }
        let mix = |n: usize| a.0[n] + (b.0[n] - a.0[n]) * k;
        ([mix(0), mix(1), mix(2)], crate::track::turn(a.1, b.1, k))
    }
}

/// The street round `point`: a straight road at speed, one with a stop and a start, a wide bend and
/// a tight one; `cars` in all.
pub struct Street {
    roads: Vec<Road>,
}

impl Street {
    pub fn round(point: Pose, cars: usize, models: &[u64]) -> Street {
        let left = (point.0, point.1 + std::f32::consts::FRAC_PI_2);
        // Behind and a little to the left: clear of the straight road and of the wide bend.
        let f = crate::track::forward(left.1);
        let behind = ([point.0[0] + f[0] * 9.0, point.0[1] + f[1] * 9.0, point.0[2]], point.1 + std::f32::consts::PI);
        let mut share = [0usize; 4];
        (0..cars.clamp(1, 24)).for_each(|i| share[i % 4] += 1);
        let mut left_models = models.iter().copied().cycle();
        let mut take = |n: usize| (0..n).map(|_| left_models.next().unwrap_or_default()).collect::<Vec<_>>();
        let roads = [
            (Track::line(point, 160.0, 20.0, 6.0), None),
            (Track::line(point, 120.0, 13.0, 32.0), Some(60.0)),
            (Track::circle(left, 22.0, 10.0, 10.0), None),
            (Track::circle(behind, 10.0, 5.0, 22.0), None),
        ];
        Street { roads: roads.into_iter().zip(share).filter(|(_, n)| *n > 0).map(|((t, stop), n)| Road::new(t, stop, take(n))).collect() }
    }

    /// Every car `t` seconds in: its model and where its driver sits.
    pub fn at(&self, t: f32) -> Vec<(u64, Pose)> {
        self.roads
            .iter()
            .flat_map(|r| {
                let apart = r.lap.len() as f32 * EVERY / r.cars.len().max(1) as f32;
                r.cars.iter().enumerate().map(move |(i, m)| (*m, r.at(t + i as f32 * apart)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_street_moves_without_jumps_stops_and_starts_and_no_two_cars_meet() {
        let me: Pose = ([-2860.0, -273.0, 4.0], 0.4);
        let models: Vec<u64> = (1..=12).collect();
        let street = Street::round(me, 11, &models);
        let first = street.at(0.0);
        assert_eq!(first.len(), 11);
        let mut names: Vec<u64> = first.iter().map(|c| c.0).collect();
        names.dedup();
        assert_eq!(names.len(), 11, "a model of its own each: the mod tells copies apart by it");
        let (mut last, mut stood, mut fastest) = (first, vec![0.0f32; 11], 0.0f32);
        for i in 1..6_000 {
            let now = street.at(i as f32 * 0.05);
            for (n, (a, b)) in last.iter().zip(&now).enumerate() {
                let d = distance(a.1.0, b.1.0);
                assert!(d <= 20.0 * 0.05 + 0.05, "car {n} jumped {d} m at {i}");
                fastest = fastest.max(d / 0.05);
                if d < 0.001 {
                    stood[n] += 0.05;
                }
                assert!(distance(b.1.0, me.0) > 4.0, "car {n} runs the player over");
            }
            for a in 0..now.len() {
                for b in a + 1..now.len() {
                    assert!(distance(now[a].1.0, now[b].1.0) > 3.0, "{a} and {b} met at {i}");
                }
            }
            last = now;
        }
        assert!(fastest > 18.0, "{fastest}");
        assert!(stood.iter().filter(|s| **s > 20.0).count() >= 2, "the cars of the road with a stop stand: {stood:?}");
        assert!(stood.iter().filter(|s| **s == 0.0).count() >= 6, "the others do not: {stood:?}");
    }
}
