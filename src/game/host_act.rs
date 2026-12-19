//! LinkoArts: who stands at an RP server's places: the «Гид штата Леонида» of the arrival points
//! (the server's places of kind `guide`, `crate::rpstart`). One at a time, the nearest within
//! [`NEAR`]: made where the place is, facing the player, frozen and deaf to the street; gone when
//! the player is [`FAR`] away or the place is. Each player's game makes its own.
//!
//! Natives: the ones `game.rs` already uses. Not watched in game yet.

use super::*;

/// How near the place a guide is made, and how far it is taken away again.
const NEAR: f32 = 70.0;
const FAR: f32 = 110.0;
const EVERY: Duration = Duration::from_secs(1);
/// After a guide could not be made.
const AGAIN: Duration = Duration::from_secs(20);
/// A woman in office clothes (one of the editor's bases).
const MODEL: &str = "a_f_m_aa_corporate_formal_mixed_high_00";

#[derive(Default)]
pub(super) struct HostAct {
    next: Option<Instant>,
    /// The place's id, where it is, who stands there.
    stood: Option<(String, [f32; 2], Entity)>,
}

/// The game's heading (degrees, 0: north, counter-clockwise) from `from` towards `to`.
fn facing(from: [f32; 2], to: [f32; 2]) -> f32 {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    (-dx).atan2(dy).to_degrees().rem_euclid(360.0)
}

fn apart2(a: [f32; 2], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl HostAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, spawner: &mut create::Spawner, ped: Entity, now: Instant) {
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + EVERY);
        let me = if ped.valid() { crate::places::me() } else { None };
        let places = crate::places::all();
        // The one standing: away when the player or its place is.
        if let Some((id, at, who)) = self.stood.clone() {
            let there = places.iter().any(|p| p.id == id);
            if !there || me.is_none_or(|m| apart2(at, m) > FAR) || !unsafe { exists(hook, who) } {
                if unsafe { exists(hook, who) } {
                    unsafe { delete(hook, who) };
                }
                self.stood = None;
            }
        }
        let Some(me) = me else { return };
        if self.stood.is_some() || !spawner.room() {
            return;
        }
        let Some(place) = places
            .iter()
            .filter(|p| p.kind == "guide" && apart2(p.at, me) <= NEAR)
            .min_by(|a, b| apart2(a.at, me).total_cmp(&apart2(b.at, me)))
        else {
            return;
        };
        let z = match place.z {
            Some(z) => z,
            None => unsafe { ground_z(hook, [place.at[0], place.at[1], me[2]]) }.unwrap_or(me[2]),
        };
        match spawner.ped(hook, crate::model::key(MODEL), [place.at[0], place.at[1], z], facing(place.at, [me[0], me[1]])) {
            Ok(who) => {
                let [a, b] = who.cells();
                unsafe {
                    call(hook, id::SET_ENTITY_AS_MISSION_ENTITY, &[a, b, 1, 1]);
                    call(hook, id::FREEZE_ENTITY_POSITION, &[a, b, 1]);
                    call(hook, id::SET_ENTITY_INVINCIBLE, &[a, b, 1]);
                    call(hook, id::SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &[a, b, 1]);
                }
                log_line(hook, &format!("rp: the guide stands at {} ({:.1} {:.1} {:.1})", place.id, place.at[0], place.at[1], z));
                self.stood = Some((place.id.clone(), place.at, who));
            }
            Err(why) => {
                log_line(hook, &format!("rp: no guide at {}: {why}", place.id));
                self.next = Some(now + AGAIN);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guide_faces_the_player() {
        // North is 0, west 90, south 180, east 270.
        assert!((facing([0.0, 0.0], [0.0, 5.0]) - 0.0).abs() < 0.01);
        assert!((facing([0.0, 0.0], [-5.0, 0.0]) - 90.0).abs() < 0.01);
        assert!((facing([0.0, 0.0], [0.0, -5.0]) - 180.0).abs() < 0.01);
        assert!((facing([0.0, 0.0], [5.0, 0.0]) - 270.0).abs() < 0.01);
    }
}
