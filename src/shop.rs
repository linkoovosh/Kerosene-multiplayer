//! LinkoArts: the paid shop of a LinkoArts server, in MurCHAT's Mur tokens
//! (`LinkoArts-Online-план.md`, «Валюта онлайна»).  Everything about paying lives here, so it can
//! be taken out whole: without this module every change of look is free.
//!
//! The server lists what it sells in `welcome.shop` (MurCHAT sets the prices).  A new player's
//! first character is free; a later change of look is the item `character_edit`.  It is bought
//! after the player has seen it (`crate::preview`): «Купить смену внешности — N токенов» sends
//! `buy { item }` and, once the server says `ok`, saves the character (`character_save`).  Only
//! MurCHAT's server takes the tokens, when the game server asks it to; this mod only asks.

use serde_json::{Value, json};

use crate::account::AccountState;

/// The shop item a repeat change of look is.
pub const CHARACTER_EDIT: &str = "character_edit";

/// The most items kept: what a server sends beyond it is not shown.
const MOST: usize = 40;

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

/// Whether `item` can be bought now (F10's `buy`): why not, else `Ok`.
pub fn check_buy(state: &AccountState, connected: bool, item: &str) -> Result<(), String> {
    if !connected {
        return Err("not_connected".into());
    }
    if state.signed.is_none() {
        return Err("not_signed_in".into());
    }
    if state.welcome.as_ref().and_then(|w| price(&w.shop, item)).is_none() {
        return Err("unknown_item".into());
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

/// The `buy` message for `item`.
pub fn buy_payload(item: &str) -> Value {
    json!({ "item": item })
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

/// The shop's lines of `status.ini`'s `[account]`: `edit`, `edit_price`.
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
        assert_eq!(check_buy(&state(Some(50), false), true, CHARACTER_EDIT), Err("not_needed".into()));
        assert_eq!(check_buy(&state(Some(50), true), false, CHARACTER_EDIT), Err("not_connected".into()));
        assert_eq!(check_buy(&state(Some(50), true), true, "hat"), Err("unknown_item".into()));
        assert_eq!(check_buy(&state(Some(50), true), true, CHARACTER_EDIT), Ok(()));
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
}
