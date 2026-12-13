//! LinkoArts: seeing a new look before it is kept.
//!
//! F10's «Редактор персонажа» starts a preview (`editor_open`) and opens Modmee's editor.  While
//! it lasts the player stands still, the mod's own status line and name tags are hidden, the
//! other players are sent nothing of the new look, and (with `preview_camera=1`) a camera of the
//! mod's looks at the player from the front (`game`'s `preview_cam`); Modmee turns its own camera
//! onto the character while its editor is open.  It ends in one of three ways:
//!
//! * the look is saved (`character_save`, or for a change that costs tokens «Купить смену
//!   внешности — N токенов», which buys and then saves: `crate::shop`);
//! * «Отмена» (`editor_cancel`): the saved look is put back on the player (clothes and body), and
//!   it is what the other players are sent until a new one is saved — so a change not paid for is
//!   never shown to anyone;
//! * «Готово» (`editor_close`) where nothing is to be paid: the look stays on this game.
//!
//! Only the state is here, so it can be tested.

use serde_json::Value;

use crate::account::AccountState;
use crate::shop::Edit;

/// The preview's part of the account.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preview {
    /// A preview is under way.
    pub active: bool,
    /// The look to go back to: the character saved on the server, else the look the player had
    /// when the preview started.
    pub saved: Option<Value>,
    /// The look the other players are sent instead of the one on the player (after «Отмена»,
    /// until a look is saved).
    pub shown: Option<Value>,
}

/// `editor_open`: a preview starts, from the look saved on the server or else `current`.  A
/// preview under way goes on as it is.
pub fn open(state: &mut AccountState, current: Option<Value>) {
    if state.preview.active {
        return;
    }
    let saved = state.profile.as_ref().and_then(|p| p.character.clone()).or(current);
    state.preview = Preview { active: true, saved, shown: state.preview.shown.take() };
}

/// `editor_cancel`: the preview ends and the saved look goes back on.  The look to put on, if
/// there is one.
pub fn cancel(state: &mut AccountState) -> Option<Value> {
    let saved = state.preview.saved.take();
    state.preview.active = false;
    if saved.is_some() {
        state.preview.shown = saved.clone();
    }
    state.shop.save_after = None;
    saved
}

/// `editor_close`: the preview ends keeping the look, unless keeping it is to be paid for: then
/// as [`cancel`].  The look to put back, if any.
pub fn close(state: &mut AccountState) -> Option<Value> {
    if !state.preview.active {
        return None;
    }
    if crate::shop::edit(state) == Edit::Paid {
        return cancel(state);
    }
    state.preview.active = false;
    state.preview.saved = None;
    None
}

/// The look was saved on the server: the preview is over, and the player's own look is the one
/// sent from now on.
pub fn saved(state: &mut AccountState) {
    state.preview = Preview::default();
}

/// What the lobby is sent of this player's look now: `None` while a preview lasts (nothing new
/// is sent), `Some(None)` for the look on the player, `Some(Some(look))` for that look instead.
pub fn sent(state: &AccountState) -> Option<Option<&Value>> {
    if state.preview.active {
        None
    } else {
        Some(state.preview.shown.as_ref())
    }
}

/// Where the preview camera stands and looks, in the player's own frame (x right, y ahead, z up,
/// metres from the ped's root): `turn` radians round the player from straight ahead, `face`
/// close on the head.  The camera's place, the point it looks at, and its field of view.
pub fn camera(turn: f32, face: bool) -> ([f32; 3], [f32; 3], f32) {
    let (distance, height, aim, fov) = if face { (0.95, 0.66, 0.64, 32.0) } else { (2.7, 0.25, 0.05, 45.0) };
    ([turn.sin() * distance, turn.cos() * distance, height], [0.0, 0.0, aim], fov)
}

/// How fast the keys turn the camera round the player, radians a second.
pub const TURN_SPEED: f32 = 1.6;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::{Profile, Signed, Welcome};
    use serde_json::json;

    fn state(character: Option<Value>) -> AccountState {
        let mut s = AccountState::default();
        s.greet(
            Welcome::parse(&json!({ "server": "S", "accounts": "required", "shop": [{ "id": "character_edit", "price": 50 }] })),
            "k",
        );
        s.signed = Some(Signed { name: "Linko".into(), ..Signed::default() });
        s.profile = Some(Profile { character, ..Profile::default() });
        s
    }

    #[test]
    fn a_paid_change_is_seen_first_and_cancel_puts_the_saved_look_back() {
        let old = json!({ "v": 1, "w": ["1"] });
        let mut s = state(Some(old.clone()));
        open(&mut s, Some(json!({ "v": 1, "w": ["9"] })));
        assert!(s.preview.active);
        assert_eq!(s.preview.saved, Some(old.clone()), "the server's look, not the one on the player");
        assert_eq!(sent(&s), None, "nothing of the new look goes out");
        // Opening again changes nothing.
        open(&mut s, None);
        assert_eq!(s.preview.saved, Some(old.clone()));
        assert_eq!(cancel(&mut s), Some(old.clone()));
        assert!(!s.preview.active);
        assert_eq!(sent(&s), Some(Some(&old)), "the others keep seeing the saved look");
        // «Готово» on a paid change is a cancel.
        open(&mut s, None);
        assert_eq!(close(&mut s), Some(old.clone()));
        // Saved (bought and saved): the player's own look goes out again.
        open(&mut s, None);
        saved(&mut s);
        assert_eq!(sent(&s), Some(None));
    }

    #[test]
    fn the_camera_looks_at_the_player_from_the_front_and_closer_at_the_face() {
        let (at, aim, fov) = camera(0.0, false);
        assert!(at[1] > 2.0 && at[0].abs() < 1e-6, "in front: {at:?}");
        assert_eq!(aim[0], 0.0);
        let (side, _, _) = camera(std::f32::consts::FRAC_PI_2, false);
        assert!(side[0] > 2.0 && side[1].abs() < 1e-3, "turned to the side: {side:?}");
        let (close, head, narrow) = camera(0.0, true);
        assert!(close[1] < 1.0 && head[2] > 0.5 && narrow < fov);
    }

    #[test]
    fn a_first_look_is_free_and_kept_by_closing() {
        let mut s = state(None);
        let now = json!({ "v": 1, "w": ["5"] });
        open(&mut s, Some(now.clone()));
        assert_eq!(s.preview.saved, Some(now), "no character yet: the look the player had");
        assert_eq!(close(&mut s), None);
        assert!(!s.preview.active);
        assert_eq!(sent(&s), Some(None));
    }
}
