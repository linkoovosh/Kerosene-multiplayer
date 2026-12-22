//! A player's packets over a bad network, drawn by [`super::Playback`] and by what it replaced.

use super::*;
use std::time::Duration;

/// The arithmetic before 22.12, as it was in the game's loop, to measure against.
mod before {
    use super::super::shortest_angle;

    /// `Glide`: between the last two packets by when they landed.
    pub struct Glide {
        from: [f32; 3],
        to: [f32; 3],
        at: f64,
        span: f32,
        seen: bool,
    }

    impl Glide {
        pub fn new(p: [f32; 3], now: f64) -> Glide {
            Glide { from: p, to: p, at: now, span: 0.05, seen: false }
        }

        pub fn packet(&mut self, p: [f32; 3], now: f64) {
            if self.seen {
                self.from = self.to;
                self.span = ((now - self.at) as f32).clamp(0.01, 0.5);
            }
            self.to = p;
            self.at = now;
            self.seen = true;
        }

        pub fn sample(&self, now: f64) -> [f32; 3] {
            let t = ((now - self.at) as f32 / self.span.max(0.01)).min(1.25);
            std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * t)
        }
    }

    /// `ride_along`: a car's speed over the time since the last packet landed, the copy pushed.
    pub struct Ride {
        pub p: [f32; 3],
        h: f32,
        to: [f32; 3],
        to_h: f32,
        seen_at: f64,
        vel: [f32; 3],
        /// The copy in the world.
        pub at: [f32; 3],
    }

    impl Ride {
        pub fn new(p: [f32; 3], h: f32, now: f64) -> Ride {
            Ride { p, h, to: p, to_h: h, seen_at: now, vel: [0.0; 3], at: p }
        }

        pub fn newest(&self) -> ([f32; 3], f32) {
            (self.to, self.to_h)
        }

        pub fn frame(&mut self, p: [f32; 3], h: f32, now: f64, dt: f32) {
            if p != self.to || h != self.to_h {
                let took = ((now - self.seen_at) as f32).max(1.0e-3);
                self.vel = std::array::from_fn(|i| ((p[i] - self.to[i]) / took).clamp(-60.0, 60.0));
                (self.to, self.to_h, self.seen_at) = (p, h, now);
            }
            let ahead = ((now - self.seen_at) as f32).min(0.25);
            let k = (dt * 16.0).min(1.0);
            let was = self.p;
            for i in 0..3 {
                self.p[i] += (self.to[i] + self.vel[i] * ahead - self.p[i]) * k;
            }
            self.h += shortest_angle(self.to_h - self.h) * k;
            let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
            if d(self.at, self.p) > 8.0 {
                self.at = self.p;
            } else if d(was, self.p) > 0.001 {
                for i in 0..3 {
                    self.at[i] += (self.vel[i] + ((self.p[i] - self.at[i]) * 3.0).clamp(-12.0, 12.0)) * dt;
                }
            }
        }
    }
}

struct Rng(u64);

impl Rng {
    /// 0..1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A link: the way takes 40 ms and up to `jitter` more, in order (it is TCP: one held up holds up
/// those behind it, and they land together); `lost` of them are sent again 220 ms later; the server
/// passes one every `every` seconds.
#[derive(Clone, Copy)]
struct Net {
    jitter: (f64, f64),
    lost: f64,
    every: f64,
    seed: u64,
}

const GOOD: Net = Net { jitter: (0.0, 0.0), lost: 0.0, every: 0.0, seed: 1 };

/// `(sent, landed)` of 20 packets a second for `secs`.
fn land(net: Net, secs: f64) -> Vec<(f64, f64)> {
    let mut rng = Rng(net.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (mut out, mut line, mut passed) = (Vec::new(), 0.0f64, f64::NEG_INFINITY);
    for i in 0..(secs * 20.0) as usize {
        let sent = i as f64 * 0.05;
        let mut way = 0.04 + net.jitter.0 + rng.next() * (net.jitter.1 - net.jitter.0);
        if rng.next() < net.lost {
            way += 0.22;
        }
        if sent - passed + 1e-6 < net.every {
            continue;
        }
        passed = sent;
        line = line.max(sent + way);
        out.push((sent, line));
    }
    out
}

/// The way travelled at second `t`: off at 8 m/s², 25 m/s, braked at 9 to a stop, off again.
fn car_way(t: f64) -> f64 {
    let t = t.max(0.0);
    let lap = 12.0;
    let one = |t: f64| {
        let (a, top, b) = (8.0, 25.0, 9.0);
        let (up, brake, down) = (top / a, 7.0, top / b);
        if t < up {
            0.5 * a * t * t
        } else if t < brake {
            0.5 * a * up * up + top * (t - up)
        } else {
            let x = (t - brake).min(down);
            0.5 * a * up * up + top * (brake - up) + top * x - 0.5 * b * x * x
        }
    };
    (t / lap).floor() * one(lap) + one(t % lap)
}

/// A walker: 4 s at a run (4.5 m/s), 2 s standing.
fn foot_way(t: f64) -> f64 {
    let t = t.max(0.0);
    (t / 6.0).floor() * 18.0 + (t % 6.0).min(4.0) * 4.5
}

/// Where that is: a wide bend, up and down a hill.
fn spot(s: f64) -> [f32; 3] {
    let r = 120.0;
    [(r * (s / r).sin()) as f32, (r * (1.0 - (s / r).cos())) as f32, ((s / 40.0).sin() * 2.0) as f32]
}

fn facing(s: f64) -> f32 {
    ((s / 120.0) as f32).rem_euclid(std::f32::consts::TAU)
}

/// How far along the way a drawn spot is, near `about`.
fn along(p: [f32; 3], about: f64) -> f64 {
    let d = |s: f64| len(sub(spot(s), p));
    let mut best = about;
    for step in [1.0, 0.1, 0.01, 0.001] {
        let from = best;
        for i in -40..=40 {
            let s = from + f64::from(i) * step;
            if d(s) < d(best) {
                best = s;
            }
        }
    }
    best
}

#[derive(Debug, Default, Clone, Copy)]
struct Seen {
    /// The most a frame moved it past what its top speed gives, metres.
    leap: f64,
    /// The farthest it went back along its way, and all of it together, metres.
    back: f64,
    back_all: f64,
    /// The most it was off its way to the side, metres.
    side: f64,
    /// The mean of how late it is drawn, seconds.
    late: f64,
    /// Its speed changed this much from a frame to the next, m/s: the mean.
    rough: f64,
}

/// Runs `secs` at `fps`: `draw(now, dt, landed since the last frame)` gives the spot drawn.
fn watch(net: Net, secs: f64, fps: f64, top: f64, way: fn(f64) -> f64, mut draw: impl FnMut(f64, f64, &[(f64, f64)]) -> [f32; 3]) -> Seen {
    let packets = land(net, secs);
    let (mut next, mut out) = (0, Seen::default());
    let (mut was, mut most, mut speed, mut n, mut frames) = (None::<([f32; 3], f64)>, 0.0f64, 0.0, 0.0, 0.0);
    let dt = 1.0 / fps;
    for f in 0..(secs * fps) as usize {
        let now = f as f64 * dt;
        let from = next;
        while next < packets.len() && packets[next].1 <= now {
            next += 1;
        }
        if next == 0 {
            continue;
        }
        let p = draw(now, dt, &packets[from..next]);
        let s = along(p, was.map_or(way(now), |w| w.1));
        out.side = out.side.max(f64::from(len(sub(spot(s), p))));
        if let Some((q, _)) = was
            // The first seconds: the link is being learnt.
            && now > 3.0
        {
            let moved = f64::from(len(sub(p, q)));
            out.leap = out.leap.max(moved - top * dt);
            let back = (most - s).max(0.0);
            out.back = out.back.max(back);
            let step = s - was.unwrap().1;
            out.back_all += (-step).max(0.0);
            out.rough += (moved / dt - speed).abs();
            speed = moved / dt;
            // The second its spot is of.
            let (mut lo, mut hi) = (0.0, now);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if way(mid) < s { lo = mid } else { hi = mid }
            }
            // (Not about a stop, where a spot is of many seconds.)
            if way(now) - way(now - 0.1) > 0.3 && way(hi + 0.05) - way(hi - 0.05) > 0.3 {
                out.late += now - hi;
                n += 1.0;
            }
            frames += 1.0;
        }
        most = most.max(s);
        was = Some((p, s));
    }
    out.late /= n;
    out.rough /= frames;
    out
}

fn move_of(base: Instant, sent: f64, landed: f64, way: fn(f64) -> f64, car: bool, timed: bool) -> Move {
    let s = way(sent);
    let (p, h) = (spot(s), facing(s));
    Move {
        ts: timed.then_some((sent * 1000.0).round() as u32 + 77_000),
        at: base + Duration::from_secs_f64(landed),
        p,
        h,
        car: car.then_some(CarAt { m: 1, p, h, tilt: Some([0.0, 0.0]) }),
    }
}

fn car_now(net: Net, fps: f64, timed: bool) -> Seen {
    let base = Instant::now();
    let mut play = Playback::new(base);
    let mut at = None::<[f32; 3]>;
    watch(net, 60.0, fps, 25.0, car_way, |now, dt, landed| {
        for &(sent, l) in landed {
            play.heard(&move_of(base, sent, l, car_way, true, timed));
        }
        play.frame(base + Duration::from_secs_f64(now));
        let d = play.car().unwrap();
        // The copy as the engine moves it: by the velocity it is given, for a frame.
        let here = at.unwrap_or(d.p);
        let there = match drive(here, &d) {
            Drive::Leave => here,
            Drive::Place => d.p,
            Drive::Push(v) => std::array::from_fn(|i| here[i] + v[i] * dt as f32),
        };
        at = Some(there);
        there
    })
}

fn car_before(net: Net, fps: f64) -> Seen {
    let mut ride = None::<before::Ride>;
    watch(net, 60.0, fps, 25.0, car_way, |now, dt, landed| {
        // The loop saw the newest packet of a frame only.
        let (p, h) = match landed.last() {
            Some(&(sent, _)) => (spot(car_way(sent)), facing(car_way(sent))),
            None => ride.as_ref().map(|r| r.newest()).unwrap(),
        };
        let r = ride.get_or_insert_with(|| before::Ride::new(p, h, now));
        r.frame(p, h, now, dt as f32);
        r.at
    })
}

fn foot_now(net: Net, fps: f64, timed: bool) -> Seen {
    let base = Instant::now();
    let mut play = Playback::new(base);
    watch(net, 60.0, fps, 4.5, foot_way, |now, _, landed| {
        for &(sent, l) in landed {
            play.heard(&move_of(base, sent, l, foot_way, false, timed));
        }
        play.frame(base + Duration::from_secs_f64(now));
        play.foot().unwrap().p
    })
}

fn foot_before(net: Net, fps: f64) -> Seen {
    let mut glide = None::<before::Glide>;
    let mut last = [f32::NAN; 3];
    watch(net, 60.0, fps, 4.5, foot_way, |now, _, landed| {
        if let Some(&(sent, _)) = landed.last() {
            let p = spot(foot_way(sent));
            let g = glide.get_or_insert_with(|| before::Glide::new(p, now));
            if p != last {
                last = p;
                g.packet(p, now);
            }
        }
        glide.as_ref().unwrap().sample(now)
    })
}

fn nets() -> Vec<(&'static str, Net)> {
    let n = |jitter, lost, seed| Net { jitter, lost, every: 0.0, seed };
    vec![
        ("no jitter", GOOD),
        ("jitter 20-150", n((0.02, 0.15), 0.0, 2)),
        ("jitter, 1% lost", n((0.02, 0.15), 0.01, 3)),
        ("jitter, 5% lost", n((0.02, 0.15), 0.05, 4)),
        ("5% lost, bursts", n((0.0, 0.02), 0.05, 5)),
        ("150-600 m (5/s)", Net { every: 0.2, ..n((0.02, 0.15), 0.01, 6) }),
        ("past 600 m (1/s)", Net { every: 1.0, ..n((0.02, 0.15), 0.01, 7) }),
    ]
}

/// The numbers for the report: `cargo test --lib glide::tests::table -- --nocapture --ignored`.
#[test]
#[ignore = "prints the table"]
fn table() {
    for (name, net) in nets() {
        for fps in [30.0, 60.0] {
            for (what, s) in [
                ("car  before", car_before(net, fps)),
                ("car  now   ", car_now(net, fps, true)),
                ("car  no ts ", car_now(net, fps, false)),
                ("foot before", foot_before(net, fps)),
                ("foot now   ", foot_now(net, fps, true)),
                ("foot no ts ", foot_now(net, fps, false)),
            ] {
                println!(
                    "{name:17} {fps:.0} fps {what}: leap {:6.2} m, back {:5.2} m (all {:6.1}), side {:5.2}, late {:4.0} ms, rough {:5.2} m/s",
                    s.leap, s.back, s.back_all, s.side, s.late * 1000.0, s.rough
                );
            }
        }
    }
}

/// What reads as a player moving: no leap of half a metre, no step back a man would see.
fn smooth(s: &Seen) -> bool {
    s.leap < 0.35 && s.back < 0.35 && s.back_all < 1.0
}

#[test]
fn a_car_over_a_bad_network_neither_leaps_nor_goes_back() {
    for (name, net) in nets().into_iter().filter(|(n, _)| n.contains("jitter ") || n.contains("lost") || n.contains("5/s")) {
        for fps in [30.0, 60.0] {
            let (was, now) = (car_before(net, fps), car_now(net, fps, true));
            assert!(!smooth(&was), "{name}: the test no longer shows the fault: {was:?}");
            assert!(smooth(&now), "{name} at {fps} fps: {now:?}");
            assert!(now.back < 0.02, "{name}: {now:?}");
            assert!(now.late < 0.45, "{name}: {now:?}");
        }
    }
}

#[test]
fn a_walker_over_a_bad_network_neither_leaps_nor_goes_back() {
    for (name, net) in nets().into_iter().filter(|(n, _)| n.contains("jitter ") || n.contains("lost") || n.contains("5/s")) {
        for fps in [30.0, 60.0] {
            let (was, now) = (foot_before(net, fps), foot_now(net, fps, true));
            assert!(!smooth(&was), "{name}: the test no longer shows the fault: {was:?}");
            assert!(smooth(&now), "{name} at {fps} fps: {now:?}");
        }
    }
}

#[test]
fn a_mod_that_says_no_time_is_drawn_better_than_before_too() {
    for (name, net) in nets().into_iter().filter(|(n, _)| n.contains("lost")) {
        let (was, now) = (car_before(net, 60.0), car_now(net, 60.0, false));
        assert!(now.leap < was.leap && now.leap < 0.6 && now.back < 0.1, "{name}: {was:?} {now:?}");
    }
}

#[test]
fn a_player_who_comes_near_is_drawn_sooner_without_a_leap() {
    // Far (one packet a second), then near (every one).
    let base = Instant::now();
    let mut play = Playback::new(base);
    let (mut was, mut leap, mut late) = (None::<f32>, 0.0f32, 0.0);
    let sent: Vec<f64> = (0..20).map(f64::from).chain((0..600).map(|i| 20.0 + f64::from(i) * 0.05)).collect();
    let mut next = 0;
    for f in 0..3000 {
        let now = f64::from(f) / 60.0;
        while next < sent.len() && sent[next] + 0.05 <= now {
            let p = [(sent[next] * 10.0) as f32, 0.0, 0.0];
            let car = Some(CarAt { m: 1, p, h: 0.0, tilt: None });
            play.heard(&Move { ts: Some((sent[next] * 1000.0) as u32), at: base + Duration::from_secs_f64(sent[next] + 0.05), p, h: 0.0, car });
            next += 1;
        }
        play.frame(base + Duration::from_secs_f64(now));
        let Some(d) = play.car() else { continue };
        if now > 3.0 && let Some(x) = was {
            leap = leap.max((d.p[0] - x).abs() - 10.0 / 60.0);
            assert!(d.p[0] >= x - 1e-3, "never back, at {now}");
        }
        was = Some(d.p[0]);
        late = now as f32 - d.p[0] / 10.0;
    }
    // (At most 1.6 times its speed for a moment, catching up.)
    assert!(leap < 0.12, "got {leap}");
    assert!(late < 0.2, "near again, near its packets: {late}");
}

fn at_rest(play: &mut Playback, base: Instant, ts: u32, p: [f32; 3]) {
    let at = base + Duration::from_millis(u64::from(ts));
    play.heard(&Move { ts: Some(ts + 1), at, p, h: 1.0, car: None });
    play.frame(at);
}

#[test]
fn a_teleport_is_a_cut() {
    let base = Instant::now();
    let mut play = Playback::new(base);
    for i in 0..40 {
        at_rest(&mut play, base, i * 50, [1.0, 2.0, 3.0]);
    }
    assert!(!play.foot().unwrap().cut);
    at_rest(&mut play, base, 2000, [400.0, 2.0, 3.0]);
    let d = play.foot().unwrap();
    assert!(d.cut && d.p == [400.0, 2.0, 3.0], "there at once: {d:?}");
}

#[test]
fn a_frame_sent_again_and_a_mod_started_again_are_known() {
    let base = Instant::now();
    let mut play = Playback::new(base);
    let m = |ts, ms, x| Move { ts: Some(ts), at: base + Duration::from_millis(ms), p: [x, 0.0, 0.0], h: 0.0, car: None };
    assert!(play.heard(&m(5000, 0, 0.0)).is_some());
    assert!(play.heard(&m(5000, 50, 0.0)).is_none(), "the sender's game stood still");
    assert!(play.heard(&m(5100, 100, 1.0)).is_some());
    // Their mod started again: its clock is another.
    let mut other = Playback::new(base);
    assert!(other.heard(&m(900_000, 0, 0.0)).is_some());
    assert!(other.heard(&m(20, 100, 2.0)).is_some());
    other.frame(base + Duration::from_millis(300));
    assert_eq!(other.foot().unwrap().p[0], 2.0);
}

#[test]
fn a_car_that_stands_goes_back_to_its_spot_when_pushed_off_it() {
    let d = Drawn { p: [10.0, 0.0, 0.0], ..Drawn::default() };
    assert_eq!(drive([10.05, 0.0, 0.0], &d), Drive::Leave);
    let Drive::Push(v) = drive([11.0, 0.0, 0.0], &d) else { panic!("driven back") };
    assert!(v[0] < -3.0);
    assert_eq!(drive([13.0, 0.0, 0.0], &d), Drive::Place);
}

#[test]
fn the_driver_and_the_car_are_of_the_same_second() {
    let base = Instant::now();
    let mut play = Playback::new(base);
    let net = nets()[3].1;
    let packets = land(net, 20.0);
    let mut next = 0;
    for f in 0..1200 {
        let now = f64::from(f) / 60.0;
        while next < packets.len() && packets[next].1 <= now {
            let (sent, l) = packets[next];
            let mut m = move_of(base, sent, l, car_way, true, true);
            // The driver sits half a metre up in the car.
            m.p[2] += 0.5;
            play.heard(&m);
            next += 1;
        }
        play.frame(base + Duration::from_secs_f64(now));
        if let (Some(f), Some(c)) = (play.foot(), play.car()) {
            let gap = len(sub(f.p, c.p));
            assert!((gap - 0.5).abs() < 0.6, "at {now}: {gap}");
        }
    }
}

#[test]
fn the_carrot_is_ahead_along_the_way_and_nowhere_when_still() {
    let d = Drawn { p: [0.0, 1.0, 0.0], v: [0.0, 4.0, 0.0], ..Drawn::default() };
    assert_eq!(carrot(&d, 20.0), Some([0.0, 21.0, 0.0]));
    assert!(carrot(&Drawn::default(), 20.0).is_none());
}

#[test]
fn a_heading_takes_the_short_way_round() {
    let pi = std::f32::consts::PI;
    assert!((shortest_angle(0.5) - 0.5).abs() < 1e-5);
    assert!((shortest_angle(2.0 * pi - 0.5) + 0.5).abs() < 1e-5);
    assert!((shortest_angle(3.0 * pi / 2.0) + pi / 2.0).abs() < 1e-5);
}

#[test]
fn the_hosts_traffic_six_packets_a_second_goes_as_smoothly() {
    // (One in three of 20 a second: 6.7. Its cars were told a speed read off the arrivals.)
    let net = Net { jitter: (0.02, 0.15), lost: 0.02, every: 0.15, seed: 11 };
    let packets = land(net, 60.0);
    let by_arrival = packets
        .windows(2)
        .map(|w| (car_way(w[1].0) - car_way(w[0].0)) / (w[1].1 - w[0].1).max(0.05))
        .fold(0.0, f64::max);
    assert!(by_arrival > 40.0, "the test no longer shows the fault: {by_arrival}");
    for fps in [30.0, 60.0] {
        let now = car_now(net, fps, true);
        assert!(smooth(&now) && now.back < 0.02, "at {fps} fps: {now:?}");
    }
}

#[test]
fn out_of_the_car_the_measure_starts_over_with_the_ped() {
    let mut m = Measured::default();
    let start = Instant::now();
    let d = |y: f32| Drawn { p: [0.0, y, 0.0], v: [0.0, 10.0, 0.0], ..Drawn::default() };
    m.frame([1, 0], [0.0, 0.0, 0.0], &d(0.0), start);
    m.frame([1, 0], [0.0, 0.2, 0.0], &d(0.2), start + Duration::from_millis(20));
    // (The ped stood 1.2 m from its car's middle: no leap of the player's.)
    m.frame([2, 0], [1.2, 0.0, 0.0], &d(0.2), start + Duration::from_millis(40));
    m.frame([2, 0], [1.2, 0.2, 0.0], &d(0.4), start + Duration::from_millis(60));
    let said = m.said();
    assert!(said.contains("2 frames") && said.contains("a leap of 0.00 m") && said.contains("(0 times)") && said.contains("1 copies changed"), "{said}");
}

/// A car at 14 m/s meets a wall only this game has at 28 m, 2 m thick. The most a frame moved the
/// copy past its speed, and whether it is solid on its line at the end.
fn wall(slips: bool, may: bool) -> (f32, bool) {
    let t0 = Instant::now();
    let (mut x, mut slip, mut leap, dt) = (0.0f32, Slip::default(), 0.0f32, 1.0 / 30.0);
    let mut line = 0.0;
    for f in 0..240 {
        line = 14.0 * f as f32 * dt;
        let d = Drawn { p: [line, 0.0, 0.0], v: [14.0, 0.0, 0.0], ..Drawn::default() };
        if slips {
            slip.frame([x, 0.0, 0.0], &d, t0 + Duration::from_secs_f32(f as f32 * dt), || may);
        }
        let was = x;
        x = match drive([x, 0.0, 0.0], &d) {
            Drive::Place => line,
            // (Pushed, it cannot get into the wall unless let through.)
            Drive::Push(v) if slip.through() || !(28.0..30.0).contains(&(x + v[0] * dt)) => x + v[0] * dt,
            _ => x,
        };
        leap = leap.max(x - was - 14.0 * dt);
    }
    (leap, !slip.through() && (x - line).abs() < 0.6)
}

#[test]
fn a_copy_held_up_goes_through_and_does_not_leap() {
    assert!(wall(false, true).0 > 6.0, "the test no longer shows the fault");
    let (leap, home) = wall(true, true);
    assert!(leap < 0.6 && home, "{leap} {home}");
    // Beside this player it stays solid.
    assert!(wall(true, false).0 > 6.0);
}
