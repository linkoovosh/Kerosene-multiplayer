//! LinkoArts: the fiber's side of the RP voice (`crate::voice_net`): where each voice heard is for
//! this player, what the player sees while talking, and a call that rings over the game.
//!
//! * Each 100 ms: for every voice heard, its player's double — the distance, the side (by the
//!   player's facing), a wall between (one ray from head to head, `probe`), a car one of the two
//!   sits in. Knocked out, this player hears all muffled.
//! * While the player talks: «Шёпот · 3 м», «Говорите · 15 м» or «Крик · 30 м» at the bottom.
//! * A call ringing: who calls and the keys (PageUp, PageDown unless changed); in a call, its time.
//!
//! The mouth does not move: this build has no facial-mood native known to work (the task allowed
//! the mark by the name instead, `crate::talking`).

use super::*;
use crate::voice::{self, Between};
use crate::voice_net::{self, Place};

const PLACE_EVERY: Duration = Duration::from_millis(100);
/// A head above the feet the game gives, m.
const HEAD: f32 = 0.6;

#[derive(Default)]
pub(super) struct VoiceAct {
    next_place: Option<Instant>,
    /// The call keys as they were last frame (a press is a change to down).
    answer_down: bool,
    decline_down: bool,
}

impl VoiceAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, ped: Entity, puppets: &HashMap<String, Puppet>, now: Instant) {
        if !crate::rp::is_rp() {
            voice_net::off();
            return;
        }
        if crate::rp::has_char() {
            voice_net::ask_ticket(now);
        }
        let down = crate::rp::is_down();
        voice_net::set_down(down);
        if self.next_place.is_none_or(|t| now >= t) && ped.valid() {
            self.next_place = Some(now + PLACE_EVERY);
            voice_net::set_names(puppets.iter().filter(|(_, p)| !p.name.is_empty()).map(|(u, p)| (u.clone(), p.name.clone())));
            let me = unsafe { coords(hook, ped) };
            let facing = unsafe { heading(hook, ped) };
            let in_car = unsafe { riding(hook, ped) };
            let mut places = HashMap::new();
            for uid in voice_net::heard_uids() {
                let Some(p) = puppets.get(&uid).filter(|p| p.entity.valid()) else { continue };
                let them = p.p;
                let d = ((them[0] - me[0]).powi(2) + (them[1] - me[1]).powi(2) + (them[2] - me[2]).powi(2)).sqrt();
                // The range is the server's to choose: a voice it sent is in range, so the curve
                // is the loudest range's, and the server stops it past the speaker's own.
                let gain = voice::gain(d, voice::Range::Shout.metres() * 1.1).max(0.02);
                let (l, r) = voice::pan(me, facing, them);
                let head = |a: [f32; 3]| [a[0], a[1], a[2] + HEAD];
                let wall = unsafe { probe(hook, head(me), head(them), ped) }.is_some_and(|hit| {
                    let to = head(them);
                    ((hit[0] - to[0]).powi(2) + (hit[1] - to[1]).powi(2) + (hit[2] - to[2]).powi(2)).sqrt() > 1.0
                });
                // One in a car and the other not (two in cars may share one: not muffled).
                let other_car = in_car != (p.ride.is_some() || p.passenger_of.is_some());
                let (m, low_pass) = voice::muffle(Between { wall, other_room: false, other_car, dazed: down });
                places.insert(uid, Place { gain: gain * m, l, r, low_pass });
            }
            voice_net::set_places(places);
        }
        unsafe { self.draw(hook, now) };
    }

    unsafe fn draw(&mut self, hook: &Hook, now: Instant) {
        if let Some(range) = voice_net::talking() {
            let line = format!("● {}", range.label());
            unsafe { text(hook, &line, 0.5, 0.905, 0.024, ink::accent(), 1) };
        }
        let call = voice_net::call();
        match call.state.as_str() {
            "ringing_in" => {
                let (answer, decline) = voice_net::call_keys();
                let line = format!("Входящий звонок · {}", call.number);
                unsafe { rect(hook, 0.36, 0.12, 0.28, 0.075, ink::RP_GLASS) };
                unsafe { text(hook, &line, 0.5, 0.128, 0.026, ink::TEXT, 1) };
                let keys = format!("{} — ответить   {} — отклонить", key_name(answer), key_name(decline));
                unsafe { text(hook, &keys, 0.5, 0.163, 0.02, ink::DIM, 1) };
                let a = key_down(answer);
                let d = key_down(decline);
                let id = call.id.to_string();
                if a && !self.answer_down {
                    let _ = voice_net::order("call_answer", &[("id".into(), id.clone())]);
                }
                if d && !self.decline_down {
                    let _ = voice_net::order("call_decline", &[("id".into(), id)]);
                }
                (self.answer_down, self.decline_down) = (a, d);
            }
            "ringing_out" | "dialing" => {
                unsafe { text(hook, &format!("Вызов · {}", call.number), 0.5, 0.128, 0.024, ink::TEXT, 1) };
            }
            "talking" => {
                let s = call.since.map_or(0, |t| now.saturating_duration_since(t).as_secs());
                let line = format!("Звонок · {} · {:02}:{:02}", call.number, s / 60, s % 60);
                unsafe { text(hook, &line, 0.5, 0.128, 0.022, ink::OK, 1) };
                // The decline key hangs up.
                let (_, decline) = voice_net::call_keys();
                let d = key_down(decline);
                if d && !self.decline_down {
                    let _ = voice_net::order("call_hangup", &[]);
                }
                self.decline_down = d;
            }
            _ => {}
        }
    }
}

fn key_down(vk: u32) -> bool {
    voice_net::key_held(vk)
}

/// A key's name as the player knows it.
fn key_name(vk: u32) -> String {
    match vk {
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(String::from).unwrap_or_default(),
        _ => format!("0x{vk:02X}"),
    }
}
