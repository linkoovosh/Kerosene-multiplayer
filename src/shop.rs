//! LinkoArts: the paid shop of a LinkoArts server, in MurCHAT's Mur tokens
//! (`LinkoArts-Online-план.md`, «Валюта онлайна»).  Everything about paying lives here, so it can
//! be taken out whole: without this module every change of look is free.
//!
//! The server lists what it sells in `welcome.shop` (MurCHAT sets the prices).  A new player's
//! first character is free; a later change of look is the item `character_edit`.  It is bought
//! after the player has seen it (`crate::preview`): «Купить смену внешности — N токенов» sends
//! `buy { item }` and, once the server says `ok`, saves the character (`character_save`).  Only
//! MurCHAT's server takes the tokens, when the game server asks it to; this mod only asks.
//!
//! Stage 2 (`LinkoArts-Online-план.md`, «Этап 2»): the Home menu also buys things done in the
//! world — a car, an aircraft, a trip to a place or to the map's mark (`buy { item, arg }`).  The
//! order is: check here and in `crate::perks` (the list, the map's mark, the player in the world),
//! buy, and only on the server's `ok` with a `grant` hand it to `crate::perks::granted`, which
//! has the game fiber carry it out once per grant (world-sync's part).

use serde_json::{Value, json};

use crate::account::AccountState;

/// The shop item a repeat change of look is.
pub const CHARACTER_EDIT: &str = "character_edit";

/// Stage 2's items, done in the world once bought: a car, motorbike or boat (`arg` = model), a
/// helicopter or plane (`arg` = model), a trip to a place (`arg` = the place's id in `perks.ini`),
/// a trip to the map's mark (no `arg`).
pub const SPAWN_CAR: &str = "spawn_car";
pub const SPAWN_AIR: &str = "spawn_air";
pub const TELEPORT_PLACE: &str = "teleport_place";
pub const TELEPORT_WAYPOINT: &str = "teleport_waypoint";

/// The most items kept: what a server sends beyond it is not shown.
const MOST: usize = 40;

/// Whether `item` is done in the world once bought (it comes with a `grant`).
pub fn in_world(item: &str) -> bool {
    matches!(item, SPAWN_CAR | SPAWN_AIR | TELEPORT_PLACE | TELEPORT_WAYPOINT)
}

/// Whether `item` is bought with an `arg` (which model, which place).
pub fn needs_arg(item: &str) -> bool {
    matches!(item, SPAWN_CAR | SPAWN_AIR | TELEPORT_PLACE)
}

/// What an `arg` may be: a model's or a place's id (letters, digits, `_-.`), at most 64 long.
pub fn good_arg(arg: &str) -> bool {
    arg.len() <= 64 && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// One thing the server's shop sells (`welcome.shop`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShopItem {
    pub id: String,
    pub title: String,
    pub price: i64,
}

/// The items of a `welcome`'s `shop`; one with no id or a price below 0 is left out.
pub fn parse_items(list: Option<&Value>) -> Vec<ShopItem> {
    let cut = |t: &str, most: usize| t.chars().take(most).collect::<String>();
    list.and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?;
                    let price = item.get("price").and_then(Value::as_i64)?;
                    (!id.is_empty() && price >= 0).then(|| ShopItem {
                        id: cut(id, 64),
                        title: cut(item.get("title").and_then(Value::as_str).unwrap_or(id), 100),
                        price,
                    })
                })
                .take(MOST)
                .collect()
        })
        .unwrap_or_default()
}

/// What the shop asks for `item`, if it sells it.
pub fn price(items: &[ShopItem], item: &str) -> Option<i64> {
    items.iter().find(|i| i.id == item).map(|i| i.price)
}

/// What saving a look costs now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Not signed in: the editor opens, nothing can be saved on the server.
    Local,
    /// No character saved yet, or a server that sells no change of look: free.
    Free,
    /// A change of look is bought before it is saved (`buy character_edit`).
    Paid,
    /// Bought, not saved yet.
    Bought,
}

impl Edit {
    pub fn word(self) -> &'static str {
        match self {
            Edit::Local => "local",
            Edit::Free => "free",
            Edit::Paid => "paid",
            Edit::Bought => "bought",
        }
    }
}

/// The shop's part of the account.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shop {
    /// A change of look bought and not saved yet.
    pub bought: bool,
    /// The order (its id) whose look is saved once the purchase is through.
    pub save_after: Option<String>,
}

/// What saving a look costs on this server for this player.
pub fn edit(state: &AccountState) -> Edit {
    let (Some(_), Some(profile)) = (&state.signed, &state.profile) else { return Edit::Local };
    // Bought here, or earlier and not used yet (the server counts them).
    if state.shop.bought || profile.character_edits > 0 {
        return Edit::Bought;
    }
    let priced = state.welcome.as_ref().and_then(|w| price(&w.shop, CHARACTER_EDIT)).is_some_and(|p| p > 0);
    if profile.character.is_none() || !priced { Edit::Free } else { Edit::Paid }
}

/// Whether `item` (with `arg`) can be bought now (F10's and Home's `buy`): why not, else `Ok`.
/// The four things done in the world are also asked of `crate::perks` (sold in `perks.ini`, the
/// map's mark for a trip to it, the player in the world, nothing under way), so nothing this game
/// cannot carry out is paid for.
pub fn check_buy(state: &AccountState, connected: bool, item: &str, arg: &str) -> Result<(), String> {
    if !connected {
        return Err("not_connected".into());
    }
    if state.signed.is_none() {
        return Err("not_signed_in".into());
    }
    if state.welcome.as_ref().and_then(|w| price(&w.shop, item)).is_none() {
        return Err("unknown_item".into());
    }
    if !good_arg(arg) || (needs_arg(item) && arg.is_empty()) || (!needs_arg(item) && !arg.is_empty()) {
        return Err("bad_arg".into());
    }
    // Nothing is made or moved while a new look is being seen (the player stands frozen).
    if in_world(item) && state.preview.active {
        return Err("previewing".into());
    }
    // A change of look that costs nothing now is not bought.
    if item == CHARACTER_EDIT && edit(state) != Edit::Paid {
        return Err("not_needed".into());
    }
    if state.waiting.iter().any(|(_, op)| op == "buy" || op == "character_save") {
        return Err("busy".into());
    }
    if in_world(item) {
        crate::perks::check(item, arg)?;
    }
    Ok(())
}

/// The `buy` message for `item`; `arg` only when there is one.
pub fn buy_payload(item: &str, arg: &str) -> Value {
    if arg.is_empty() { json!({ "item": item }) } else { json!({ "item": item, "arg": arg }) }
}

/// `ok { op: "buy", item }`: the purchase went through.  The id of the order whose look is to be
/// saved now, when the purchase was a change of look bought to save it.
pub fn bought(state: &mut AccountState, payload: &Value) -> Option<String> {
    let item = payload.get("item").and_then(Value::as_str).unwrap_or(CHARACTER_EDIT);
    if item == CHARACTER_EDIT {
        state.shop.bought = true;
    }
    if let (Some(tokens), Some(p)) = (payload.get("mur_tokens").and_then(Value::as_i64), state.profile.as_mut()) {
        p.mur_tokens = Some(tokens);
    }
    // What MurCHAT lets be spent today still, when it says.
    state.daily_left = payload.get("daily_left").and_then(Value::as_i64);
    state.answered("buy", Ok(()));
    if item == CHARACTER_EDIT { state.shop.save_after.take() } else { None }
}

/// A refusal of the server's that says the balance (`insufficient_tokens` carries `tokens`):
/// the balance shown follows it.
pub fn refused(state: &mut AccountState, payload: &Value) {
    if let (Some(tokens), Some(p)) = (payload.get("tokens").and_then(Value::as_i64), state.profile.as_mut()) {
        p.mur_tokens = Some(tokens);
    }
    state.shop.save_after = None;
}

/// The shop's lines of `status.ini`'s `[account]`: `edit`, `edit_price` (the purchases done
/// in the world add `crate::perks::status_keys`).
pub fn status_keys(state: &AccountState) -> Vec<(&'static str, String)> {
    vec![
        ("edit", edit(state).word().to_string()),
        (
            "edit_price",
            state.welcome.as_ref().and_then(|w| price(&w.shop, CHARACTER_EDIT)).map_or(String::new(), |p| p.to_string()),
        ),
    ]
}

/// One `[shop]` section per item.
pub fn status_sections(items: &[ShopItem]) -> String {
    let mut text = String::new();
    for item in items {
        text.push_str(&format!(
            "[shop]\nid={}\ntitle={}\nprice={}\n",
            item.id.replace(['\r', '\n'], " "),
            item.title.replace(['\r', '\n'], " "),
            item.price
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::{Profile, Signed, Welcome};

    fn state(price: Option<i64>, character: bool) -> AccountState {
        let mut payload = json!({ "server": "S", "accounts": "required" });
        if let Some(price) = price {
            payload["shop"] = json!([{ "id": "character_edit", "title": "Смена внешности", "price": price }, { "title": "no id", "price": 1 }]);
        }
        let mut s = AccountState::default();
        s.greet(Welcome::parse(&payload), "k");
        s.signed = Some(Signed { name: "Linko".into(), ..Signed::default() });
        s.profile = Some(Profile { character: character.then(|| json!({ "v": 1 })), mur_tokens: Some(120), ..Profile::default() });
        s
    }

    #[test]
    fn the_shop_is_read_and_the_first_look_is_free() {
        let s = state(Some(50), false);
        assert_eq!(s.welcome.as_ref().unwrap().shop.len(), 1, "an item with no id is left out");
        assert_eq!(edit(&s), Edit::Free);
        assert_eq!(edit(&state(Some(50), true)), Edit::Paid);
        assert_eq!(edit(&state(None, true)), Edit::Free, "a server that sells nothing charges nothing");
        assert_eq!(edit(&AccountState::default()), Edit::Local);
        let mut paid_before = state(Some(50), true);
        paid_before.profile.as_mut().unwrap().character_edits = 1;
        assert_eq!(edit(&paid_before), Edit::Bought, "a change bought before and not used yet");
        assert_eq!(check_buy(&state(Some(50), false), true, CHARACTER_EDIT, ""), Err("not_needed".into()));
        assert_eq!(check_buy(&state(Some(50), true), false, CHARACTER_EDIT, ""), Err("not_connected".into()));
        assert_eq!(check_buy(&state(Some(50), true), true, "hat", ""), Err("unknown_item".into()));
        assert_eq!(check_buy(&state(Some(50), true), true, CHARACTER_EDIT, ""), Ok(()));
    }

    #[test]
    fn a_purchase_made_to_save_says_which_order_to_save() {
        let mut s = state(Some(50), true);
        s.waiting.push(("7".into(), "buy".into()));
        s.shop.save_after = Some("7".into());
        let again = bought(&mut s, &json!({ "op": "buy", "item": "character_edit", "mur_tokens": 70 }));
        assert_eq!(again.as_deref(), Some("7"));
        assert_eq!(edit(&s), Edit::Bought);
        assert_eq!(s.profile.as_ref().unwrap().mur_tokens, Some(70));
        assert_eq!(s.answer, "7:buy:ok");
        // Refused: the balance MurCHAT gave is shown, and nothing is saved after.
        let mut s = state(Some(50), true);
        s.shop.save_after = Some("8".into());
        refused(&mut s, &json!({ "code": "insufficient_tokens", "tokens": 20, "price": 50 }));
        assert_eq!(s.profile.as_ref().unwrap().mur_tokens, Some(20));
        assert!(s.shop.save_after.is_none());
        assert_eq!(status_sections(&s.welcome.unwrap().shop), "[shop]\nid=character_edit\ntitle=Смена внешности\nprice=50\n");
    }

    fn perks() -> AccountState {
        let mut s = AccountState::default();
        s.greet(
            Welcome::parse(&json!({ "server": "S", "accounts": "required", "shop": [
                { "id": "spawn_car", "price": 5 }, { "id": "spawn_air", "price": 10 },
                { "id": "teleport_place", "price": 5 }, { "id": "teleport_waypoint", "price": 15 }
            ] })),
            "k",
        );
        s.signed = Some(Signed { name: "Linko".into(), ..Signed::default() });
        s.profile = Some(Profile { mur_tokens: Some(100), ..Profile::default() });
        s
    }

    #[test]
    fn things_done_in_the_world_are_checked_before_they_are_bought() {
        let _one = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::perks::reset();
        let s = perks();
        assert_eq!(check_buy(&s, true, SPAWN_CAR, ""), Err("bad_arg".into()), "which car");
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "a b"), Err("bad_arg".into()));
        assert_eq!(check_buy(&s, true, TELEPORT_WAYPOINT, "x"), Err("bad_arg".into()), "a mark has no id");
        let mut previewing = perks();
        previewing.preview.active = true;
        assert_eq!(check_buy(&previewing, true, TELEPORT_PLACE, "airport"), Err("previewing".into()));
        // The rest is world-sync's `perks::check`: the list, the player in the world, the mark.
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "nosuchcar"), Err("bad_arg".into()));
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "banshee"), Err("not_in_world".into()));
        crate::perks::set_world(true, None);
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "banshee"), Ok(()));
        assert_eq!(check_buy(&s, true, TELEPORT_WAYPOINT, ""), Err("no_waypoint".into()), "no mark: not paid for");
        crate::perks::set_world(true, Some([1.0, 2.0, 0.0]));
        assert_eq!(check_buy(&s, true, TELEPORT_WAYPOINT, ""), Ok(()));
        crate::perks::reset();
        assert_eq!(buy_payload(SPAWN_AIR, "buzzard"), json!({ "item": "spawn_air", "arg": "buzzard" }));
        assert_eq!(buy_payload(TELEPORT_WAYPOINT, ""), json!({ "item": "teleport_waypoint" }));
    }
}
