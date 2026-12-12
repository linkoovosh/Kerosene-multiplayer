//! LinkoArts: players hurting each other.
//!
//! Who hit whom is decided where the shot was fired, as most shooters online do it: each copy
//! of another player in this game takes damage like any ped (it has health to spare, so it never
//! falls from it), and what this player's gun, fists or car took off a copy goes to that player on
//! a packet of its own (`t` = "d", with the victim's id); their game takes it off their own body.
//! A player who dies because of it says who did (`t` = "k"), and every game shows it.
//!
//! The rounds other players fire are still fired in this world, so the bullets, sounds and
//! impacts are there; one that passes by this player takes nothing off (the damage came, or
//! will come, on the shooter's packet), so nobody is hurt twice. Off with `pvp=0`.
//!
//! Only the arithmetic that needs no game is here, so it can be tested.

/// The health a copy of another player is given: far more than any one hit takes off.
pub const COPY_HEALTH: i32 = 2000;

/// The most one packet takes off: a hit bigger than this is a copy's health gone wrong.
pub const MAX_HIT: i32 = 400;

/// A round that passes this close to the player (metres) takes nothing off them here.
pub const NEAR_MISS: f32 = 2.0;

/// How long after a hit a death is put down to whoever made it.
pub const KILL_WINDOW_SECS: u64 = 6;

/// A hit as sent: what a copy lost, clamped to what one hit can take.
pub fn hit_size(lost: i32) -> Option<i32> {
    (lost > 0).then(|| lost.min(MAX_HIT))
}

/// How far the point `p` is from the segment `a`-`b`.
pub fn distance_to_segment(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
    let t = if len2 > 1e-9 { ((ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let c = [a[0] + ab[0] * t - p[0], a[1] + ab[1] * t - p[1], a[2] + ab[2] * t - p[2]];
    (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()
}

/// Whether another player's round, fired here from `o` to `e`, passes by a player standing at
/// `feet` (the body is taken as the line from the feet to the head).
pub fn passes_by(feet: [f32; 3], o: [f32; 3], e: [f32; 3]) -> bool {
    (0..=4).any(|i| {
        let p = [feet[0], feet[1], feet[2] + 0.45 * i as f32];
        distance_to_segment(p, o, e) <= NEAR_MISS
    })
}

/// The line a kill is shown with, from the names of the one who made it and the one who died.
pub fn kill_line(killer: &str, victim: &str, killer_is_me: bool, victim_is_me: bool) -> String {
    match (killer_is_me, victim_is_me) {
        (true, _) => format!("Вы убили {victim}"),
        (_, true) => format!("Вас убил {killer}"),
        _ => format!("{killer} убил {victim}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_is_what_was_lost_up_to_its_limit() {
        assert_eq!(hit_size(0), None);
        assert_eq!(hit_size(-5), None);
        assert_eq!(hit_size(37), Some(37));
        assert_eq!(hit_size(COPY_HEALTH), Some(MAX_HIT));
    }

    #[test]
    fn a_round_passing_by_the_body_is_seen_and_one_far_off_is_not() {
        let feet = [0.0, 0.0, 0.0];
        // Through the chest.
        assert!(passes_by(feet, [-20.0, 0.0, 1.2], [20.0, 0.0, 1.2]));
        // A metre and a half to the side of the head.
        assert!(passes_by(feet, [-20.0, 1.5, 1.8], [20.0, 1.5, 1.8]));
        // Ten metres off.
        assert!(!passes_by(feet, [-20.0, 10.0, 1.0], [20.0, 10.0, 1.0]));
        // Ending well before reaching the player.
        assert!(!passes_by(feet, [-40.0, 0.0, 1.0], [-10.0, 0.0, 1.0]));
    }

    #[test]
    fn a_point_on_a_segment_is_at_no_distance_and_one_past_its_end_is_measured_from_the_end() {
        assert!(distance_to_segment([1.0, 0.0, 0.0], [0.0; 3], [2.0, 0.0, 0.0]) < 1e-6);
        assert!((distance_to_segment([5.0, 0.0, 0.0], [0.0; 3], [2.0, 0.0, 0.0]) - 3.0).abs() < 1e-6);
        assert!((distance_to_segment([3.0, 4.0, 0.0], [3.0, 0.0, 0.0], [3.0, 0.0, 0.0]) - 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_kill_is_told_from_where_it_is_seen() {
        assert_eq!(kill_line("Ann", "Bob", true, false), "Вы убили Bob");
        assert_eq!(kill_line("Ann", "Bob", false, true), "Вас убил Ann");
        assert_eq!(kill_line("Ann", "Bob", false, false), "Ann убил Bob");
    }
}
