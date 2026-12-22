//! A bad network on this PC: a TCP relay that holds bytes back by a profile and keeps their order.
//!
//! The game's WebSocket is TCP, so a lost packet is never a hole: it is a pause (the retransmission)
//! and then everything at once. A profile is therefore a delay over time: [`Profile::at`] is how long
//! the bytes sent at that moment are held; what was sent earlier always leaves earlier.
//!
//! A profile file: lines `<ms> <delay ms>` (between two lines the delay goes in a straight line, so
//! `0 1500` / `1500 0` is a silence of 1.5 s and a burst), `loop <ms>` (the length, repeated), `#` a
//! comment. Beside them the built-in ones: `off`, `jitter`, `loss`, `burst`, `bad`.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The built-in profiles and what each is, for the help.
pub const BUILT_IN: [(&str, &str); 9] = [
    ("off", "ровная сеть"),
    ("jitter", "дрожание: задержка скачет 20–180 мс"),
    ("loss", "потери: раз в 1–3 с пауза 200–400 мс, потом всё сразу"),
    ("burst", "пачки: каждые 5 с связь молчит 1,5 с, потом всё сразу"),
    ("bad", "всё вместе: дрожание, потери и пачки"),
    ("swarm", "плохая связь ботов сервера (swarm --net 40,30,0.5): 40–70 мс, раз в 2 с замирание 200–500 мс"),
    ("j150", "дрожание 20–150 мс (таблица рывков)"),
    ("loss1", "дрожание 20–150 мс и 1 % потерь"),
    ("loss5", "дрожание 20–150 мс и 5 % потерь"),
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    /// (ms, delay ms), by time.
    points: Vec<(u32, u32)>,
    length: u32,
}

/// The same numbers each time: a run can be compared with the next one.
struct Dice(u64);

impl Dice {
    fn next(&mut self, from: u32, to: u32) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        from + ((self.0 >> 33) % u64::from(to - from + 1)) as u32
    }
}

impl Profile {
    pub fn parse(text: &str) -> Result<Profile, String> {
        let mut p = Profile::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let mut words = line.split_whitespace();
            let (a, b) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
            let bad = |_| format!("строка {}: «{line}»", n + 1);
            if a == "loop" {
                p.length = b.parse().map_err(bad)?;
                continue;
            }
            let point = (a.parse::<f64>().map_err(|_| format!("строка {}: «{line}»", n + 1))? as u32, b.parse::<f64>().map_err(|_| format!("строка {}: «{line}»", n + 1))? as u32);
            if p.points.last().is_some_and(|last| last.0 > point.0) {
                return Err(format!("строка {}: время идёт назад", n + 1));
            }
            p.points.push(point);
        }
        if p.points.is_empty() {
            return Err("в профиле нет ни одной строки «мс задержка»".into());
        }
        p.length = p.length.max(p.points.last().map_or(0, |l| l.0)).max(1);
        Ok(p)
    }

    pub fn built_in(name: &str) -> Option<Profile> {
        const LONG: u32 = 60_000;
        let mut dice = Dice(20_261_222);
        let mut points = Vec::new();
        match name {
            "off" => return Some(Profile::default()),
            "jitter" | "loss" | "burst" | "bad" => {}
            "swarm" => return Profile::link("40,30,0.5"),
            // A host sends some 26 packets a second (20 of its own place, 6 of its street): one in a
            // hundred lost is a stall every four seconds, five in a hundred 1.3 a second.
            "j150" => return Profile::link("20,130,0"),
            "loss1" => return Profile::link("20,130,0.26"),
            "loss5" => return Profile::link("20,130,1.3"),
            // The server's load bots' own link, by its numbers.
            spec if spec.contains(',') => return Profile::link(spec),
            _ => return None,
        }
        let calm = |dice: &mut Dice| if name == "jitter" || name == "bad" { dice.next(20, 180) } else { 25 };
        let (mut t, mut next_loss, mut next_burst) = (0u32, 800u32, 4_000u32);
        while t < LONG {
            let hold = if (name == "burst" || name == "bad") && t >= next_burst {
                next_burst = t + 5_000;
                Some(1_500)
            } else if (name == "loss" || name == "bad") && t >= next_loss {
                next_loss = t + dice.next(1_000, 3_000);
                Some(dice.next(200, 400))
            } else {
                None
            };
            match hold {
                // A pause: what is sent while it lasts leaves at its end, all at once.
                Some(ms) => {
                    points.push((t, ms));
                    points.push((t + ms, 0));
                    t += ms + 1;
                }
                None => {
                    points.push((t, calm(&mut dice)));
                    t += 50;
                }
            }
        }
        Some(Profile { points, length: t })
    }

    /// The link of the server's bots (`swarm --net delay ms, jitter ms, stalls a second[, kbit/s]`):
    /// the same numbers, the same meaning. The width of the line is left out: a player's traffic
    /// does not fill it.
    fn link(spec: &str) -> Option<Profile> {
        let v: Vec<f32> = spec.split(',').map(|x| x.trim().parse::<f32>().ok().filter(|x| *x >= 0.0)).collect::<Option<_>>()?;
        let (3 | 4) = v.len() else { return None };
        let (delay, jitter, stalls) = (v[0].min(2_000.0), v[1].min(2_000.0), v[2].min(20.0));
        let mut dice = Dice(20_261_222);
        let gap = |dice: &mut Dice| if stalls <= 0.0 { u32::MAX } else { (-(1.0 - f64::from(dice.next(0, 999_999)) / 1.0e6).ln() / f64::from(stalls) * 1000.0) as u32 };
        let (mut points, mut t) = (Vec::new(), 0u32);
        let mut next = gap(&mut dice);
        while t < 60_000 {
            if t >= next {
                let hold = dice.next(200, 500) + delay as u32;
                points.push((t, hold));
                points.push((t + hold, delay as u32));
                t += hold + 1;
                next = t.saturating_add(gap(&mut dice));
            } else {
                points.push((t, delay as u32 + dice.next(0, jitter as u32)));
                t += 50;
            }
        }
        Some(Profile { points, length: t })
    }

    /// The delay of what is sent `ms` after the start, ms.
    pub fn at(&self, ms: u64) -> u32 {
        let Some(first) = self.points.first() else { return 0 };
        let t = (ms % u64::from(self.length.max(1))) as u32;
        let i = self.points.partition_point(|p| p.0 <= t);
        if i == 0 {
            return first.1;
        }
        let a = self.points[i - 1];
        let Some(b) = self.points.get(i) else { return a.1 };
        let share = f64::from(t - a.0) / f64::from((b.0 - a.0).max(1));
        (f64::from(a.1) + (f64::from(b.1) - f64::from(a.1)) * share).round() as u32
    }
}

/// The profiles now in force: from the player to the server, and back. Changed while it runs.
pub struct Net {
    /// Street packets come down to the player, and those of them with the sender's time (`ts`).
    pub streets: std::sync::atomic::AtomicU32,
    pub stamped: std::sync::atomic::AtomicU32,
    now: Mutex<(Profile, Profile, Instant, String)>,
}

impl Net {
    pub fn new() -> Net {
        Net { streets: 0.into(), stamped: 0.into(), now: Mutex::new((Profile::default(), Profile::default(), Instant::now(), "off".into())) }
    }

    pub fn name(&self) -> String {
        self.now.lock().map(|n| n.3.clone()).unwrap_or_default()
    }

    /// `name`: a built-in one, else `<dir>/<name>.up.txt` and `.down.txt` (or `<name>.txt` for both).
    pub fn set(&self, name: &str, dir: &std::path::Path) -> Result<(), String> {
        let (up, down) = match Profile::built_in(name) {
            Some(p) => (p.clone(), p),
            None => {
                let read = |file: String| std::fs::read_to_string(dir.join(&file)).ok().map(|t| Profile::parse(&t).map_err(|e| format!("{file}: {e}")));
                let both = read(format!("{name}.txt")).transpose()?;
                let up = read(format!("{name}.up.txt")).transpose()?.or_else(|| both.clone());
                let down = read(format!("{name}.down.txt")).transpose()?.or(both);
                if up.is_none() && down.is_none() {
                    return Err(format!("профиля сети «{name}» нет"));
                }
                (up.unwrap_or_default(), down.unwrap_or_default())
            }
        };
        *self.now.lock().map_err(|e| e.to_string())? = (up, down, Instant::now(), name.into());
        Ok(())
    }

    /// The server's frames are plain text: whether the streets in them say when they were read.
    fn look(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        for (at, _) in text.match_indices(r#""t":"e""#) {
            let end = text[at..].find("}}").map_or(text.len(), |e| at + e);
            self.streets.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            // Its keys are in their alphabet's order, so the time is right behind the kind.
            if text[at..end].contains(r#""ts":"#) {
                self.stamped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    fn delay(&self, up: bool) -> Duration {
        let Ok(n) = self.now.lock() else { return Duration::ZERO };
        let ms = n.2.elapsed().as_millis() as u64;
        Duration::from_millis(u64::from(if up { n.0.at(ms) } else { n.1.at(ms) }))
    }
}

/// Listens on `listen` and passes every connection on to `target`, as `net` says.
pub fn relay(listen: &str, target: &str, net: Arc<Net>) -> std::io::Result<()> {
    let listener = TcpListener::bind(listen)?;
    let target = target.to_string();
    std::thread::spawn(move || {
        for from in listener.incoming().flatten() {
            let Ok(to) = TcpStream::connect(&target) else { continue };
            let _ = (from.set_nodelay(true), to.set_nodelay(true));
            if let (Ok(a), Ok(b)) = (from.try_clone(), to.try_clone()) {
                pass(a, b, Arc::clone(&net), true);
                pass(to, from, Arc::clone(&net), false);
            }
        }
    });
    Ok(())
}

fn pass(mut from: TcpStream, mut to: TcpStream, net: Arc<Net>, up: bool) {
    let (tx, rx) = channel::<(Instant, Vec<u8>)>();
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 65_536];
        let mut last = Instant::now();
        while let Ok(n) = from.read(&mut buffer) {
            if n == 0 {
                break;
            }
            if !up {
                net.look(&buffer[..n]);
            }
            // Never before what was sent earlier.
            last = last.max(Instant::now() + net.delay(up));
            if tx.send((last, buffer[..n].to_vec())).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        while let Ok((at, bytes)) = rx.recv() {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            if to.write_all(&bytes).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_lets_everything_go_at_its_end() {
        let p = Profile::parse("# silence\n0 1500\n1500 0\nloop 5000\n").unwrap();
        // Sent at 0, 700 and 1499 ms: out at 1500 ms, together.
        for t in [0u64, 700, 1_499] {
            assert_eq!(t + u64::from(p.at(t)), 1_500, "sent at {t}");
        }
        assert_eq!(p.at(3_000), 0);
        assert_eq!(p.at(5_000), 1_500, "it repeats");
        assert!(Profile::parse("5 1\n4 1").is_err());
        assert!(Profile::parse("").is_err());
        assert!(Profile::parse("x 1").is_err());
    }

    #[test]
    fn the_built_in_ones_are_as_bad_as_they_say_and_the_same_each_time() {
        let worst = |name: &str| (0..60_000u64).map(|t| Profile::built_in(name).unwrap().at(t)).step_by(977).max().unwrap();
        assert_eq!(Profile::built_in("off").unwrap().at(123), 0);
        assert!(Profile::built_in("jitter").unwrap().points.iter().all(|p| (20..=180).contains(&p.1)));
        assert!(worst("loss") <= 400);
        let burst = Profile::built_in("burst").unwrap();
        assert!(burst.points.iter().filter(|p| p.1 == 1_500).count() >= 8);
        assert_eq!(Profile::built_in("bad"), Profile::built_in("bad"));
        assert_eq!(Profile::built_in("nothing"), None);
        // The server's bots' link: 40–70 ms, a stall about every two seconds, 200–500 ms long.
        let swarm = Profile::built_in("swarm").unwrap();
        assert_eq!(Some(&swarm), Profile::built_in("40, 30, 0.5, 4000").as_ref());
        let stalls = swarm.points.iter().filter(|p| p.1 > 70).count();
        assert!((15..=45).contains(&stalls), "{stalls} stalls a minute");
        assert!(swarm.points.iter().all(|p| (40..=540).contains(&p.1)));
        assert_eq!(Profile::built_in("40,30"), None);
        assert_eq!(Profile::built_in("a,b,c"), None);
        for (name, _) in BUILT_IN {
            assert!(Profile::built_in(name).is_some(), "{name}");
        }
    }

    #[test]
    fn bytes_come_through_held_back_and_in_order() {
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = echo.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut s, _) = echo.accept().unwrap();
            let mut got = [0u8; 200];
            s.read_exact(&mut got).unwrap();
            s.write_all(&got).unwrap();
        });
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        let net = Arc::new(Net::new());
        let dir = std::env::temp_dir();
        net.set("jitter", &dir).unwrap();
        assert!(net.set("no-such", &dir).is_err());
        relay(&free, &target, Arc::clone(&net)).unwrap();
        let started = Instant::now();
        let mut c = TcpStream::connect(&free).unwrap();
        for i in 0..200u8 {
            c.write_all(&[i]).unwrap();
        }
        let mut back = [0u8; 200];
        c.read_exact(&mut back).unwrap();
        assert!(back.iter().enumerate().all(|(i, b)| *b == i as u8), "the order is kept");
        assert!(started.elapsed() >= Duration::from_millis(35), "held both ways: {:?}", started.elapsed());
    }
}
