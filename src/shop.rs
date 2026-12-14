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
//! order is: check here, buy, and only on the server's `ok` with a `grant` hand the grant to the
//! game fiber ([`Grant`], world-sync does it), once per grant.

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

/// The most grant ids remembered, so a grant said twice is done once.
const SEEN: usize = 64;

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

/// A purchase the server let through, to be done in the world once: `ok { op: "buy", item, arg,
/// grant }`.  The game fiber takes it (`Shared::take_grants`) and says how it went
/// (`Shared::grant_done`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    /// `spawn_car`, `spawn_air`, `teleport_place`, `teleport_waypoint`.
    pub item: String,
    /// The model, the place's id, or nothing (the map's mark).
    pub arg: String,
}

/// How the last grant went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantState {
    /// Handed to the game, not done yet.
    Pending,
    Done,
    /// Could not be done (the code: `no_waypoint`, `no_model`, `no_place`, `failed`…).
    Failed(String),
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
    /// Grants not yet handed to the game fiber (the net thread moves them to `Shared`).
    pub grants: Vec<Grant>,
    /// The grant ids handed already, newest last.
    pub seen: Vec<String>,
    /// The last grant and how it went, for the Home menu.
    pub last: Option<(Grant, GrantState)>,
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
/// `waypoint`: a mark stands on the map (the fiber says so), checked before a trip to it is paid.
pub fn check_buy(state: &AccountState, connected: bool, item: &str, arg: &str, waypoint: bool) -> Result<(), String> {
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
    if item == TELEPORT_WAYPOINT && !waypoint {
        return Err("no_waypoint".into());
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
    let grant = match payload.get("grant") {
        Some(Value::String(g)) => g.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    if in_world(item) && !grant.is_empty() && !state.shop.seen.contains(&grant) {
        let arg = payload.get("arg").and_then(Value::as_str).unwrap_or_default();
        let grant = Grant { id: grant.chars().take(64).collect(), item: item.to_string(), arg: arg.chars().take(64).collect() };
        state.shop.seen.push(grant.id.clone());
        if state.shop.seen.len() > SEEN {
            state.shop.seen.remove(0);
        }
        state.shop.last = Some((grant.clone(), GrantState::Pending));
        state.shop.grants.push(grant);
    }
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

/// The game fiber did grant `id` (or could not).
pub fn grant_done(state: &mut AccountState, id: &str, outcome: Result<(), &str>) {
    if let Some((grant, how)) = state.shop.last.as_mut()
        && grant.id == id
    {
        *how = match outcome {
            Ok(()) => GrantState::Done,
            Err(code) => GrantState::Failed(code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect()),
        };
    }
}

/// The shop's lines of `status.ini`'s `[account]`: `edit`, `edit_price`, and the last grant:
/// `grant` (its id), `grant_item`, `grant_arg`, `grant_state` (`pending`, `done`, `failed`),
/// `grant_reason`.
pub fn status_keys(state: &AccountState) -> Vec<(&'static str, String)> {
    let last = state.shop.last.as_ref();
    let (how, why) = match last.map(|(_, how)| how) {
        None => ("", ""),
        Some(GrantState::Pending) => ("pending", ""),
        Some(GrantState::Done) => ("done", ""),
        Some(GrantState::Failed(code)) => ("failed", code.as_str()),
    };
    vec![
        ("edit", edit(state).word().to_string()),
        (
            "edit_price",
            state.welcome.as_ref().and_then(|w| price(&w.shop, CHARACTER_EDIT)).map_or(String::new(), |p| p.to_string()),
        ),
        ("grant", last.map_or(String::new(), |(g, _)| g.id.clone())),
        ("grant_item", last.map_or(String::new(), |(g, _)| g.item.clone())),
        ("grant_arg", last.map_or(String::new(), |(g, _)| g.arg.clone())),
        ("grant_state", how.to_string()),
        ("grant_reason", why.to_string()),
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
        assert_eq!(check_buy(&state(Some(50), false), true, CHARACTER_EDIT, "", false), Err("not_needed".into()));
        assert_eq!(check_buy(&state(Some(50), true), false, CHARACTER_EDIT, "", false), Err("not_connected".into()));
        assert_eq!(check_buy(&state(Some(50), true), true, "hat", "", false), Err("unknown_item".into()));
        assert_eq!(check_buy(&state(Some(50), true), true, CHARACTER_EDIT, "", false), Ok(()));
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
        let s = perks();
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "banshee", false), Ok(()));
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "", false), Err("bad_arg".into()), "which car");
        assert_eq!(check_buy(&s, true, SPAWN_CAR, "a b", false), Err("bad_arg".into()));
        assert_eq!(check_buy(&s, true, TELEPORT_WAYPOINT, "x", true), Err("bad_arg".into()), "a mark has no id");
        assert_eq!(check_buy(&s, true, TELEPORT_WAYPOINT, "", false), Err("no_waypoint".into()), "no mark: not paid for");
        assert_eq!(check_buy(&s, true, TELEPORT_WAYPOINT, "", true), Ok(()));
        let mut previewing = perks();
        previewing.preview.active = true;
        assert_eq!(check_buy(&previewing, true, TELEPORT_PLACE, "airport", false), Err("previewing".into()));
        assert_eq!(buy_payload(SPAWN_AIR, "buzzard"), json!({ "item": "spawn_air", "arg": "buzzard" }));
        assert_eq!(buy_payload(TELEPORT_WAYPOINT, ""), json!({ "item": "teleport_waypoint" }));
    }

    #[test]
    fn a_grant_is_handed_on_once_and_its_outcome_is_shown() {
        let mut s = perks();
        s.waiting.push(("9".into(), "buy".into()));
        let ok = json!({ "op": "buy", "item": "spawn_car", "arg": "banshee", "mur_tokens": 95, "grant": "g1" });
        assert_eq!(bought(&mut s, &ok), None);
        assert_eq!(s.shop.grants, vec![Grant { id: "g1".into(), item: "spawn_car".into(), arg: "banshee".into() }]);
        assert_eq!(s.answer, "9:buy:ok");
        // Said again: not done again.
        bought(&mut s, &ok);
        assert_eq!(s.shop.grants.len(), 1);
        let keys = |s: &AccountState| status_keys(s).into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(";");
        assert!(keys(&s).contains("grant=g1;grant_item=spawn_car;grant_arg=banshee;grant_state=pending;grant_reason="));
        grant_done(&mut s, "other", Ok(()));
        assert!(keys(&s).contains("grant_state=pending"), "another grant's outcome changes nothing");
        grant_done(&mut s, "g1", Err("no model!"));
        assert!(keys(&s).contains("grant_state=failed;grant_reason=nomodel"));
        // No grant (an old server), or a change of look: nothing to do in the world.
        let mut s = perks();
        bought(&mut s, &json!({ "op": "buy", "item": "spawn_car", "arg": "banshee" }));
        bought(&mut s, &json!({ "op": "buy", "item": "character_edit", "grant": 7 }));
        assert!(s.shop.grants.is_empty());
        // A number is an id too.
        bought(&mut s, &json!({ "op": "buy", "item": "teleport_waypoint", "grant": 12 }));
        assert_eq!(s.shop.grants[0].id, "12");
    }
}
