//! LinkoArts: a LinkoArts server's greeting, the sign-in, the character kept on the server and
//! the shop paid in MurCHAT's Mur tokens (`LinkoArts-Online-план.md`, «Протокол» and «Валюта
//! онлайна»).
//!
//! The server says `welcome` right after `hello_ack`: its name, the message of the day, the
//! rules, whether it keeps accounts (`off`, `optional`, `required`) and what its shop sells.  A
//! server that keeps them is signed in to before `create_lobby`/`join`, with the one-time
//! `mur_token=` LinkoArts Launcher writes into `Multi\settings.ini` (MurCHAT's account), else the
//! 30-day `token=` a sign-in gave.  The answer, `auth_ok`, carries the player's profile: money,
//! Mur tokens and the character saved there, which is put on this player's ped.
//!
//! F10 shows all of it from `Multi\status.ini` ([`status_text`]) and asks through
//! `Multi\command.ini` (`welcome_done`, `character_save`, `login`, `editor_open`…).  What is paid
//! for is in `crate::shop`, the look seen before it is kept in `crate::preview`.
//!
//! Only what needs no game and no socket is here, so it can be tested.

use serde_json::{Value, json};

pub use crate::shop::{CHARACTER_EDIT, Edit, ShopItem};

/// Whether the server keeps accounts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Accounts {
    /// No accounts: everybody plays under the name in the settings.
    #[default]
    Off,
    /// A sign-in is taken, and playing without one is allowed.
    Optional,
    /// No lobby without a sign-in (`auth_required`).
    Required,
}

impl Accounts {
    pub fn parse(text: &str) -> Accounts {
        match text {
            "required" => Accounts::Required,
            "optional" => Accounts::Optional,
            _ => Accounts::Off,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Accounts::Off => "off",
            Accounts::Optional => "optional",
            Accounts::Required => "required",
        }
    }
}

/// The server's `welcome`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Welcome {
    pub server: String,
    pub motd: String,
    pub rules: Vec<String>,
    pub accounts: Accounts,
    pub min_release: u32,
    pub shop: Vec<ShopItem>,
    /// What the server turns off in the players' trainers (Kerosene's F5 menu): `god`, `noclip`,
    /// `weapons`, `teleport`, `wanted`, `spawn` (proposed `welcome.locks`).
    pub locks: Vec<String>,
}

/// The most rules and shop items kept: what a server sends beyond it is not shown.
const MOST: usize = 40;

/// A text cut to `most` characters.
fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

impl Welcome {
    pub fn parse(payload: &Value) -> Welcome {
        let text = |k: &str, most: usize| cut(payload.get(k).and_then(Value::as_str).unwrap_or_default(), most);
        let rules = payload
            .get("rules")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(|r| cut(r, 400))
                    .filter(|r| !r.trim().is_empty())
                    .take(MOST)
                    .collect()
            })
            .unwrap_or_default();
        let shop = crate::shop::parse_items(payload.get("shop"));
        let locks = parse_locks(payload.get("locks"));
        Welcome {
            server: text("server", 80),
            motd: text("motd", 2000),
            rules,
            accounts: Accounts::parse(payload.get("accounts").and_then(Value::as_str).unwrap_or_default()),
            min_release: payload.get("min_release").and_then(Value::as_u64).unwrap_or(0).min(u64::from(u32::MAX)) as u32,
            shop,
            locks,
        }
    }

    /// What the shop asks for `item`, if it sells it.
    pub fn price(&self, item: &str) -> Option<i64> {
        crate::shop::price(&self.shop, item)
    }
}

/// The player's profile on the server (`auth_ok.profile`, `profile`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    pub money: i64,
    /// `None`: no character saved yet (the first one is free).
    pub character: Option<Value>,
    /// MurCHAT's balance; `None` without MurCHAT.
    pub mur_tokens: Option<i64>,
    pub playtime_s: u64,
    /// Changes of look bought and not used yet (server-core's `character_edits`).
    pub character_edits: i64,
}

impl Profile {
    pub fn parse(payload: &Value) -> Profile {
        Profile {
            money: payload.get("money").and_then(Value::as_i64).unwrap_or(0),
            character: payload.get("character").filter(|c| c.is_object()).cloned(),
            mur_tokens: payload.get("mur_tokens").and_then(Value::as_i64),
            playtime_s: payload.get("playtime_s").and_then(Value::as_u64).unwrap_or(0),
            character_edits: payload.get("character_edits").and_then(Value::as_i64).unwrap_or(0),
        }
    }

    /// A `profile` message: only what it names changes (a server may send only the money).
    pub fn merge(&mut self, payload: &Value) {
        if let Some(money) = payload.get("money").and_then(Value::as_i64) {
            self.money = money;
        }
        if let Some(character) = payload.get("character") {
            self.character = character.is_object().then(|| character.clone());
        }
        // LinkoArts: a `null` (the server has not heard MurCHAT yet: a sign-in by its own token)
        // leaves the last balance known; F10 showed «Mur-токены —» (15.12).
        if let Some(tokens) = payload.get("mur_tokens").and_then(Value::as_i64) {
            self.mur_tokens = Some(tokens);
        }
        if let Some(time) = payload.get("playtime_s").and_then(Value::as_u64) {
            self.playtime_s = time;
        }
        if let Some(edits) = payload.get("character_edits").and_then(Value::as_i64) {
            self.character_edits = edits;
        }
    }
}

/// Who this player is signed in as (`auth_ok`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signed {
    pub account: i64,
    pub name: String,
    pub role: String,
    /// The account was made by this sign-in.
    pub new: bool,
}

impl Signed {
    /// LinkoArts: a moderator or an admin (the server's `staff.rs`): the Home menu's admin panel.
    pub fn staff(&self) -> bool {
        self.role == "admin" || self.role == "moderator"
    }
}

/// Everything about the server's accounts this game knows, for `status.ini` and F10's orders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AccountState {
    /// The greeting of the server dialled, `None` for a server that sends none.
    pub welcome: Option<Welcome>,
    /// The welcome page is to open (a server's greeting not yet answered with «Играть»).
    pub welcome_pending: bool,
    /// The greeting's key (see [`welcome_key`]), and the one answered last with «Играть».
    pub key: String,
    pub welcome_done: String,
    pub signed: Option<Signed>,
    pub profile: Option<Profile>,
    /// LinkoArts: MurCHAT's balance last known: (greeting's key, account, tokens).
    pub last_tokens: Option<(String, i64, i64)>,
    /// The server wants a sign-in and this game has nothing to sign in with, or it failed.
    pub need_login: bool,
    /// Why the last sign-in failed (`bad_login`, `banned`, `auth_required`…), and what it said.
    pub auth_error: String,
    pub auth_message: String,
    /// The paid shop's part (`crate::shop`).
    pub shop: crate::shop::Shop,
    /// A new look being seen before it is kept (`crate::preview`).
    pub preview: crate::preview::Preview,
    /// The character last put on this player's ped, so a reconnect does not do it again.
    pub restored: Option<Value>,
    /// What the server said with its last refusal (`error.message`: MurCHAT's reason, the price
    /// and the balance), for F10.
    pub answer_message: String,
    /// What came of the last shop or save order: `buy:ok`, `buy:error:insufficient_tokens`,
    /// `character_save:ok`…, with the order's id first (`<id>:buy:ok`) so F10 knows it is new.
    pub answer: String,
    /// The order that is waiting for the server, with its id: `buy`/`character_save`.
    pub waiting: Vec<(String, String)>,
    /// The character sent with `character_save`, kept until the server says `ok`.
    pub saving: Option<Value>,
    /// Why the server sent this player away (`kicked`, `banned`), shown until the next greeting.
    pub kicked: String,
    /// An admin asked for «режим админа» (F5's locks lifted); the server's `locks` says if it is.
    pub admin_mode: bool,
    /// What may still be spent today (`ok` on `buy`: `daily_left`), when the server says.
    pub daily_left: Option<i64>,
}

impl AccountState {
    /// What saving a look costs now (`crate::shop`).
    pub fn edit(&self) -> Edit {
        crate::shop::edit(self)
    }

    /// A new greeting: the page opens unless this server's was answered in this game already.
    pub fn greet(&mut self, welcome: Welcome, key: &str) {
        // Research only (`LINKOARTS_TEST_ORDERS=1`): a test run without the keyboard takes the greeting as
        // answered, so larp's window, shut only by its own «Далее», never opens over the places.
        self.welcome_pending = self.welcome_done != key && !crate::places::test_orders();
        self.key = key.to_string();
        self.welcome = Some(welcome);
        self.kicked.clear();
    }

    /// The signed-in part forgotten (a new session, or a server without accounts).
    pub fn sign_out(&mut self) {
        // LinkoArts: the balance known, for a sign-in again to the same server ([`Self::signed_in`]).
        if let (Some(signed), Some(tokens)) = (&self.signed, self.profile.as_ref().and_then(|p| p.mur_tokens)) {
            self.last_tokens = Some((self.key.clone(), signed.account, tokens));
        }
        self.signed = None;
        self.profile = None;
        self.shop = crate::shop::Shop::default();
        self.waiting.clear();
        self.saving = None;
        self.admin_mode = false;
        self.daily_left = None;
        self.need_login = false;
        self.auth_error.clear();
        self.auth_message.clear();
    }

    /// Out of every server (the mod off, or out of the lobby): what this game remembers of the
    /// greetings answered, the character put on and why it was sent away is kept.
    pub fn offline(&mut self) {
        *self = AccountState {
            welcome_done: std::mem::take(&mut self.welcome_done),
            restored: self.restored.take(),
            // What the others see of this player is the saved look, whatever server is next.
            preview: crate::preview::Preview { shown: self.preview.shown.take(), ..Default::default() },
            kicked: std::mem::take(&mut self.kicked),
            answer: std::mem::take(&mut self.answer),
            ..AccountState::default()
        };
    }

    /// LinkoArts: whether this server's greeting locks the menus (`menu`): ViceHook's console and
    /// plugin reload go off at once, before any lobby (`game::hook_keys`).
    pub fn menu_locked(&self) -> bool {
        self.welcome.as_ref().is_some_and(|w| w.locks.iter().any(|l| l == "menu"))
    }

    /// `locks`: the server's new list of F5's parts turned off (an admin turned «режим админа» on
    /// or off).  `status.ini`'s `locks=` follows it.
    pub fn set_locks(&mut self, locks: Vec<String>) {
        if let Some(w) = self.welcome.as_mut() {
            w.locks = locks;
        }
    }

    /// «Играть»: the greeting answered, the page stays shut on this server from now on.
    pub fn play(&mut self) {
        self.welcome_pending = false;
        self.welcome_done = self.key.clone();
    }

    /// `auth_ok`: who this is and their profile.  The character to put on this player's ped,
    /// when it is not the one put on already.
    /// LinkoArts: `role {role}`: the server changed this account's role (`staff.rs`); it takes at
    /// once. Whether it is staff now.
    pub fn role_changed(&mut self, payload: &Value) -> bool {
        let role = cut(payload.get("role").and_then(Value::as_str).unwrap_or("player"), 20);
        match self.signed.as_mut() {
            Some(s) => {
                s.role = role;
                s.staff()
            }
            None => false,
        }
    }

    pub fn signed_in(&mut self, payload: &Value) -> Option<Value> {
        self.signed = Some(Signed {
            account: payload.get("account").and_then(Value::as_i64).unwrap_or(0),
            name: cut(payload.get("name").and_then(Value::as_str).unwrap_or_default(), 40),
            role: cut(payload.get("role").and_then(Value::as_str).unwrap_or("player"), 20),
            new: payload.get("new").and_then(Value::as_bool).unwrap_or(false),
        });
        let mut profile = Profile::parse(payload.get("profile").unwrap_or(&Value::Null));
        // LinkoArts: in again as the same account by the server's token, whose `auth_ok` has no
        // balance until MurCHAT answers: the last one known stays meanwhile.
        if profile.mur_tokens.is_none()
            && let (Some((key, account, tokens)), Some(now)) = (self.last_tokens.as_ref(), self.signed.as_ref())
            && *key == self.key
            && *account == now.account
        {
            profile.mur_tokens = Some(*tokens);
        }
        self.need_login = false;
        self.auth_error.clear();
        self.auth_message.clear();
        let character = profile.character.clone();
        self.profile = Some(profile);
        let character = character.filter(|c| self.restored.as_ref() != Some(c))?;
        self.restored = Some(character.clone());
        Some(character)
    }

    /// `ok`: an order the server carried out.  The id of an order whose look is to be saved now
    /// (a change of look bought to save it, `crate::shop`).
    pub fn done(&mut self, payload: &Value) -> Option<String> {
        match payload.get("op").and_then(Value::as_str).unwrap_or_default() {
            "buy" => return crate::shop::bought(self, payload),
            "character_save" => {
                if let Some(saved) = self.saving.take() {
                    if let Some(p) = self.profile.as_mut() {
                        p.character = Some(saved.clone());
                    }
                    // What is on the ped now is the character: a reconnect leaves it alone.
                    self.restored = Some(saved);
                }
                self.shop.bought = false;
                crate::preview::saved(self);
                self.answered("character_save", Ok(()));
            }
            _ => {}
        }
        None
    }

    /// An `error` that answers the order waiting longest.
    pub fn refused(&mut self, code: &str) {
        self.refused_with(code, &Value::Null);
    }

    /// [`AccountState::refused`] with the error's payload (MurCHAT's balance, for the shop).
    pub fn refused_with(&mut self, code: &str, payload: &Value) {
        crate::shop::refused(self, payload);
        self.answer_message = cut(payload.get("message").and_then(Value::as_str).unwrap_or_default(), 200);
        let Some(op) = self.waiting.first().map(|(_, op)| op.clone()) else { return };
        if op == "character_save" {
            self.saving = None;
        }
        self.answered(&op, Err(code));
    }

    /// An order answered: `<id>:<op>:ok` or `<id>:<op>:error:<code>`; the oldest order waiting
    /// for `op` is the one.
    pub fn answered(&mut self, op: &str, outcome: Result<(), &str>) {
        let id = match self.waiting.iter().position(|(_, o)| o == op) {
            Some(at) => self.waiting.remove(at).0,
            None => String::new(),
        };
        self.answer = match outcome {
            Ok(()) => format!("{id}:{op}:ok"),
            Err(code) => format!("{id}:{op}:error:{}", one_word(code)),
        };
    }
}

/// A list of locks (`welcome.locks`, or the `locks` message): ids of F5's parts the server turns
/// off, in lower case, letters, digits and `_` only.
pub fn parse_locks(list: Option<&Value>) -> Vec<String> {
    list.and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(|l| l.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(32).collect::<String>().to_ascii_lowercase())
                .filter(|l| !l.is_empty())
                .take(MOST)
                .collect()
        })
        .unwrap_or_default()
}

/// The key a server's greeting is remembered by: its name and where it is.
pub fn welcome_key(welcome: &Welcome, nodes_url: &str) -> String {
    format!("{}|{}", welcome.server, nodes_url)
}

/// What a code may be in `status.ini`: letters, digits and `_`.
fn one_word(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect()
}

/// The error codes that answer an order (or a sign-in) and leave the session as it is.
pub const ANSWERS: &[&str] = &[
    "insufficient_tokens",
    "murchat_unavailable",
    "forbidden",
    "unknown_item",
    "bad_character",
    "pay_first",
    "not_signed_in",
    "limit",
    "rate_limited",
    "bad_arg",
    "daily_limit",
];

/// Whether an `error` code answers an order rather than ends the session.
pub fn is_answer(code: &str) -> bool {
    ANSWERS.contains(&code)
}

/// The sign-in keys of `settings.ini`: each token with the server it is for (empty: any).
#[derive(Debug, Clone, Copy, Default)]
pub struct Tokens<'a> {
    pub mur_token: &'a str,
    pub mur_token_server: &'a str,
    pub token: &'a str,
    pub token_server: &'a str,
}

impl<'a> Tokens<'a> {
    pub fn of(cfg: &'a crate::config::Config) -> Tokens<'a> {
        Tokens {
            mur_token: &cfg.mur_token,
            mur_token_server: &cfg.mur_token_server,
            token: &cfg.token,
            token_server: &cfg.token_server,
        }
    }
}

/// The sign-ins to try, in order: MurCHAT's one-time token first (the launcher wrote it for
/// this start), then the 30-day token a sign-in gave.  Nothing for a server without accounts.
///
/// Each token goes only to the server it is for (`mur_token_server`, `token_server`, written by
/// LinkoArts Launcher): a host's own server is never given the official one's tokens.  MurCHAT's
/// token needs its server named ([`mur_token_is_for`]); the 30-day one goes anywhere when
/// `token_server` is empty ([`token_is_for`]).
pub fn logins(accounts: Accounts, tokens: Tokens, server: &Server) -> Vec<(Kind, Value)> {
    if accounts == Accounts::Off {
        return Vec::new();
    }
    let nodes_url = server.nodes_url;
    let mut out = Vec::new();
    if !tokens.mur_token.is_empty() && mur_token_is_for(tokens.mur_token_server, server) {
        out.push((Kind::Mur, json!({ "mur_token": tokens.mur_token })));
    }
    if !tokens.token.is_empty() && token_is_for(tokens.token_server, nodes_url) {
        out.push((Kind::Token, json!({ "token": tokens.token })));
    }
    out
}

/// Which of the settings' keys a sign-in used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mur,
    Token,
}

/// The server being signed in to: where it is, the name its `welcome` gave and its node id.
#[derive(Debug, Clone, Copy, Default)]
pub struct Server<'a> {
    pub nodes_url: &'a str,
    pub name: &'a str,
    pub node_id: &'a str,
}

/// Whether MurCHAT's one-time token, issued for `issued_for`, may go to `server`.  Never when
/// the launcher named no server.  `official` and `rp` (MurCHAT issues them for LinkoArts' own
/// servers only) go by the address alone: a server's `welcome.server` is what that server says
/// of itself, and a host's own one could call itself `official` or `rp`.  Another name goes to
/// the server whose `welcome.server` or node id it is, or whose address it is.
pub fn mur_token_is_for(issued_for: &str, server: &Server) -> bool {
    let issued_for = issued_for.trim();
    if issued_for.is_empty() {
        return false;
    }
    if let Some(address) = named_address(issued_for) {
        return token_is_for(address, server.nodes_url);
    }
    issued_for.eq_ignore_ascii_case(server.name.trim())
        || (!server.node_id.is_empty() && issued_for.eq_ignore_ascii_case(server.node_id))
        || token_is_for(issued_for, server.nodes_url)
}

/// The official server, as `mur_token_server=official` names it (LinkoArts Launcher).
pub const OFFICIAL: &str = "https://linkoarst-murchat.ru/linkoarts/online";
/// The RP server, as `mur_token_server=rp` names it (LinkoArts Launcher 0.8.10, MurCHAT's
/// `linkoarts.game_token {server: "rp"}`).
pub const RP: &str = "https://linkoarst-murchat.ru/linkoarts/rp";

/// The address of a server LinkoArts Launcher names by a word: `official`, `rp`.
fn named_address(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("official") {
        Some(OFFICIAL)
    } else if name.eq_ignore_ascii_case("rp") {
        Some(RP)
    } else {
        None
    }
}

/// Whether the server at `nodes_url` is the one `server` names (empty: any).  `server` is
/// `official`, a server's address as `servers.ini` has it (`https://host/path` or `host:port`),
/// or a bare host (any server on it).
pub fn token_is_for(server: &str, nodes_url: &str) -> bool {
    let server = server.trim();
    if server.is_empty() {
        return true;
    }
    let server = named_address(server).unwrap_or(server);
    let (want, have) = (base_of(server), base_of(nodes_url));
    if want.eq_ignore_ascii_case(&have) {
        return true;
    }
    // A bare host: any server there.
    !want.contains(['/', ':']) && host_of(&have).split(':').next().is_some_and(|h| h.eq_ignore_ascii_case(&want))
}

/// A server's address as LinkoArts Launcher writes it (`https://host/path` or `host:port`), from
/// the node list's URL: what the mod writes as `token_server=` beside the token a server gave.
pub fn server_address(nodes_url: &str) -> String {
    let base = base_of(nodes_url);
    if nodes_url.trim().to_ascii_lowercase().starts_with("https://") {
        format!("https://{base}")
    } else {
        base
    }
}

/// An address without its scheme, its `/nodes.json` and its last `/`.
fn base_of(address: &str) -> String {
    let rest = address.trim().split_once("://").map_or(address.trim(), |(_, r)| r);
    let rest = rest.strip_suffix("/nodes.json").unwrap_or(rest);
    rest.trim_end_matches('/').to_string()
}

/// `host:port` of an address, with or without its scheme and path.
fn host_of(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, r)| r);
    rest.split('/').next().unwrap_or_default().to_string()
}

/// The character the server keeps: what the mod already sends of this player's look — the
/// model (`m`, hex), the clothes (`w`, `crate::outfit`), the body (`b`, `crate::shape`) and the
/// face (`h`, `crate::face`).  `None` when nothing of it is known yet (the game has not read it).
/// What a character is saved as (22.12, the owner: «Сервер отказал: story_look»): on an RP
/// server the base worn (the ped itself stays Lucia or Jason, the base put on over it), else the
/// ped's own model; a hero of the story with no base is not sent (the server refuses it).
pub fn save_model(ped: u64, rp: bool, base: Option<u64>) -> Result<u64, &'static str> {
    if rp && let Some(b) = base {
        return Ok(b);
    }
    if crate::lead::Lead::of_model(ped).is_some() {
        return Err("story_look");
    }
    Ok(ped)
}

/// What the player is told when the look is a hero's.
pub const STORY_LOOK: &str = "Облик героя сюжета не сохраняется: выберите основу персонажа в редакторе (Home → Персонаж).";

pub fn character(
    model: u64,
    outfit: Option<&[u64]>,
    shape: Option<&crate::shape::Shape>,
    face: Option<&crate::face::Face>,
) -> Option<Value> {
    if outfit.is_none() && shape.is_none() && face.is_none() {
        return None;
    }
    let mut c = json!({ "v": 1 });
    if model != 0 {
        c["m"] = Value::String(format!("{model:016X}"));
    }
    if let Some(keys) = outfit {
        c["w"] = json!(crate::outfit::to_wire(keys));
    }
    if let Some(shape) = shape {
        c["b"] = Value::String(crate::shape::to_wire(shape));
    }
    if let Some(face) = face {
        c["h"] = Value::String(crate::face::to_wire(face));
    }
    Some(c)
}

/// A saved character, read back: what of it this mod understands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    pub model: u64,
    pub outfit: Option<Vec<u64>>,
    pub shape: Option<crate::shape::Shape>,
    pub face: Option<crate::face::Face>,
}

impl Look {
    pub fn parse(character: &Value) -> Look {
        Look {
            model: character
                .get("m")
                .and_then(Value::as_str)
                .and_then(|m| u64::from_str_radix(m.trim_start_matches("0x"), 16).ok())
                .unwrap_or(0),
            outfit: character
                .get("w")
                .and_then(|w| serde_json::from_value::<Vec<String>>(w.clone()).ok())
                .map(|words| crate::outfit::from_wire(&words))
                .filter(|keys| !keys.is_empty()),
            shape: character.get("b").and_then(Value::as_str).and_then(crate::shape::from_wire),
            face: character.get("h").and_then(Value::as_str).and_then(crate::face::from_wire),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.outfit.is_none() && self.shape.is_none() && self.face.is_none()
    }
}

/// The account part of `Multi\status.ini`, at its end: an `[account]` section with `server`, `motd`, `accounts`, `welcome` (1: the page is to open), `signed_in`,
/// `account_role`, `money`, `mur_tokens` (empty without MurCHAT), `need_login`, `auth_error`,
/// `character` (1: one is saved), `edit` (`local`, `free`, `paid`, `bought`), `edit_price`,
/// `shop_answer`, `kicked`; then a `[rule]` section per rule (`text=`) and a `[shop]` section per
/// item (`id=`, `title=`, `price=`).  Nothing at all when the server sent no greeting and
/// nothing is signed in.
pub fn status_text(state: &AccountState) -> String {
    let mut text = String::new();
    let line = |text: &mut String, k: &str, v: &str| text.push_str(&format!("{k}={}\n", one_line(v)));
    let w = state.welcome.as_ref();
    // LinkoArts: a single-player start (`crate::saves::solo`): Home's Jason or Lucia only.
    if crate::saves::solo() {
        return solo_text();
    }
    if w.is_none() && state.signed.is_none() && state.kicked.is_empty() && state.auth_error.is_empty() {
        return text;
    }
    text.push_str("[account]\n");
    line(&mut text, "server", w.map_or("", |w| w.server.as_str()));
    line(&mut text, "motd", w.map_or("", |w| w.motd.as_str()));
    line(&mut text, "accounts", w.map_or("off", |w| w.accounts.word()));
    line(&mut text, "welcome", if state.welcome_pending && w.is_some() { "1" } else { "0" });
    line(&mut text, "signed_in", state.signed.as_ref().map_or("", |s| s.name.as_str()));
    line(&mut text, "account_role", state.signed.as_ref().map_or("", |s| s.role.as_str()));
    let profile = state.profile.as_ref();
    line(&mut text, "money", &profile.map_or(String::new(), |p| p.money.to_string()));
    // World-sync's: what the game holds of it (the pocket, and BuckMe when the save has one); the
    // rest stays on the server and tops the pocket up.
    line(&mut text, "money_game", &crate::money::in_game().map_or(String::new(), |m| m.to_string()));
    // World-sync's: the server's RP pack against the one on disk (`crate::pack`).
    for (k, v) in crate::pack::status_keys() {
        line(&mut text, k, &v);
    }
    // LinkoArts: Jason or Lucia (`crate::lead`): Home's «Сменить персонажа».
    for (k, v) in crate::lead::status_keys() {
        line(&mut text, k, &v);
    }
    // LinkoArts: the game's story kept off on an RP server (`crate::story`).
    for (k, v) in crate::story::status_keys() {
        line(&mut text, k, &v);
    }
    // LinkoArts: «Мои облики» (`crate::lookbook`): how many, and the answer to `look_use`.
    for (k, v) in crate::lookbook::status_keys() {
        line(&mut text, k, &v);
    }
    line(&mut text, "mur_tokens", &profile.and_then(|p| p.mur_tokens).map_or(String::new(), |t| t.to_string()));
    line(&mut text, "need_login", if state.need_login { "1" } else { "0" });
    line(&mut text, "auth_error", &state.auth_error);
    line(&mut text, "auth_message", &state.auth_message);
    line(&mut text, "character", if profile.is_some_and(|p| p.character.is_some()) { "1" } else { "0" });
    for (k, v) in crate::shop::status_keys(state) {
        line(&mut text, k, &v);
    }
    line(&mut text, "preview", if state.preview.active { "1" } else { "0" });
    line(&mut text, "shop_answer", &state.answer);
    line(&mut text, "shop_message", &state.answer_message);
    line(&mut text, "kicked", &state.kicked);
    line(&mut text, "locks", &w.map_or(String::new(), |w| w.locks.join(",")));
    line(&mut text, "admin_mode", if state.admin_mode { "1" } else { "0" });
    line(&mut text, "daily_left", &state.daily_left.map_or(String::new(), |n| n.to_string()));
    // World-sync's: the newest purchase done in the world, the map's mark, where the list is.
    for (k, v) in crate::perks::status_keys() {
        line(&mut text, k, &v);
    }
    if let Some(w) = w {
        for rule in &w.rules {
            text.push_str("[rule]\n");
            line(&mut text, "text", rule);
        }
        text.push_str(&crate::shop::status_sections(&w.shop));
    }
    text.push_str(&crate::lookbook::status_sections());
    text
}

/// `[account]` of a single-player start: no server (`accounts=off`), and Jason or Lucia for Home.
pub fn solo_text() -> String {
    let mut text = String::from("[account]\naccounts=off\n");
    for (k, v) in crate::lead::status_keys() {
        text.push_str(&format!("{k}={}\n", one_line(&v)));
    }
    text
}

/// A value that stays on its line.
fn one_line(value: &str) -> String {
    value.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_sign_in_again_by_the_servers_token_keeps_the_balance_known() {
        let mut s = AccountState { key: "rp".into(), ..AccountState::default() };
        s.signed_in(&json!({ "account": 7, "name": "Linko", "profile": { "money": 1, "mur_tokens": 601 } }));
        s.sign_out();
        s.key = "rp".into();
        s.signed_in(&json!({ "account": 7, "name": "Linko", "profile": { "money": 1, "mur_tokens": null } }));
        assert_eq!(s.profile.as_ref().and_then(|p| p.mur_tokens), Some(601));
        // Another server: its own balance or none.
        s.sign_out();
        s.key = "other".into();
        s.signed_in(&json!({ "account": 7, "name": "Linko", "profile": { "mur_tokens": null } }));
        assert_eq!(s.profile.as_ref().and_then(|p| p.mur_tokens), None);
    }

    #[test]
    fn the_menus_are_locked_from_the_greeting_on() {
        let mut s = super::AccountState::default();
        assert!(!s.menu_locked(), "no greeting: single player, another's nodes");
        s.greet(super::Welcome::parse(&serde_json::json!({ "server": "S", "accounts": "required", "locks": ["god", "menu"] })), "k");
        assert!(s.menu_locked(), "before any lobby or sign-in");
        s.set_locks(vec!["god".into()]);
        assert!(!s.menu_locked(), "an admin's «режим админа»");
        s.set_locks(vec!["menu".into()]);
        s.offline();
        assert!(!s.menu_locked(), "out of the server");
    }

    use super::*;

    /// 22.12: the RP character's look is saved with its base, never with the hero under it.
    #[test]
    fn a_look_is_saved_with_its_base_never_as_a_hero() {
        let lucia = crate::model::key("player_story000_00");
        let jason = crate::model::key("player_story000_01");
        let mandy = 0x1234_5678_9ABC_DEF0;
        assert_eq!(save_model(lucia, true, Some(mandy)), Ok(mandy), "RP: Lucia wearing Mandy's base");
        assert_eq!(save_model(jason, true, None), Err("story_look"), "a hero with no base");
        assert_eq!(save_model(lucia, false, Some(mandy)), Err("story_look"), "off RP the base is not this mod's");
        assert_eq!(save_model(mandy, false, None), Ok(mandy), "an own model as it is");
    }

    #[test]
    fn a_single_player_start_writes_home_its_jason_or_lucia_only() {
        let text = solo_text();
        assert!(text.starts_with("[account]\naccounts=off\nlead="), "{text}");
        assert!(text.contains("\nlead_can=") && text.contains("\nlead_answer="), "{text}");
        assert!(!text.contains("signed_in") && !text.contains("money"), "nothing of a server");
    }

    fn welcome(accounts: &str, price: Option<i64>) -> Welcome {
        let mut payload = json!({
            "server": "LinkoArts",
            "motd": "Добро пожаловать\nна сервер",
            "rules": ["Без читов", "", "Уважайте других"],
            "accounts": accounts,
            "min_release": 6,
            "spawn": null
        });
        if let Some(price) = price {
            payload["shop"] = json!([{ "id": "character_edit", "title": "Смена внешности", "price": price }, { "title": "no id", "price": 1 }]);
        }
        Welcome::parse(&payload)
    }

    #[test]
    fn the_greeting_is_read() {
        let w = welcome("required", Some(50));
        assert_eq!(w.server, "LinkoArts");
        assert_eq!(w.accounts, Accounts::Required);
        assert_eq!(w.rules, vec!["Без читов".to_string(), "Уважайте других".to_string()]);
        assert_eq!(w.min_release, 6);
        assert_eq!(w.shop.len(), 1, "an item with no id is left out");
        assert_eq!(w.price(CHARACTER_EDIT), Some(50));
        assert_eq!(Welcome::parse(&json!({})).accounts, Accounts::Off);
        assert_eq!(Welcome::parse(&json!({ "accounts": "optional" })).accounts, Accounts::Optional);
        let locked = Welcome::parse(&json!({ "locks": ["god", "NoClip", "bad id!", ""] }));
        assert_eq!(locked.locks, vec!["god".to_string(), "noclip".into(), "badid".into()]);
        let mut s = AccountState::default();
        s.greet(locked, "k");
        assert!(status_text(&s).contains("\nlocks=god,noclip,badid\n"));
    }

    #[test]
    fn the_first_look_is_free_and_a_change_is_paid_for() {
        let mut s = AccountState::default();
        s.greet(welcome("optional", Some(50)), "k");
        assert_eq!(s.edit(), Edit::Local, "not signed in");
        s.signed = Some(Signed { account: 17, name: "Linko".into(), role: "player".into(), new: true });
        s.profile = Some(Profile::default());
        assert_eq!(s.edit(), Edit::Free, "no character yet");
        s.profile.as_mut().unwrap().character = Some(json!({ "v": 1 }));
        assert_eq!(s.edit(), Edit::Paid);
        s.shop.bought = true;
        assert_eq!(s.edit(), Edit::Bought);
        // A server without a shop (the host's own) charges nothing.
        s.shop.bought = false;
        s.welcome = Some(welcome("optional", None));
        assert_eq!(s.edit(), Edit::Free);
    }

    #[test]
    fn a_greeting_already_answered_does_not_open_the_page_again() {
        let mut s = AccountState::default();
        let w = welcome("off", None);
        let key = welcome_key(&w, "http://127.0.0.1:7795/nodes.json");
        s.greet(w.clone(), &key);
        assert!(s.welcome_pending);
        s.welcome_pending = false;
        s.welcome_done = key.clone();
        s.greet(w.clone(), &key);
        assert!(!s.welcome_pending, "a reconnect to the same server");
        s.greet(w, "another|server");
        assert!(s.welcome_pending);
    }

    fn tokens<'a>(mur: &'a str, mur_server: &'a str, token: &'a str, token_server: &'a str) -> Tokens<'a> {
        Tokens { mur_token: mur, mur_token_server: mur_server, token, token_server }
    }

    fn at(nodes_url: &str) -> Server<'_> {
        Server { nodes_url, name: "LinkoArts", node_id: "linkoarts-host" }
    }

    #[test]
    fn the_sign_ins_are_tried_mur_token_first() {
        let (url, home) = (at("https://linkoarst-murchat.ru/linkoarts/online/nodes.json"), at("http://95.1.2.3:7790/nodes.json"));
        let (url, home) = (&url, &home);
        assert!(logins(Accounts::Off, tokens("m", "official", "t", ""), url).is_empty());
        // MurCHAT's token with no server named goes nowhere.
        assert_eq!(logins(Accounts::Required, tokens("m", "", "t", ""), url), vec![(Kind::Token, json!({ "token": "t" }))]);
        let both = logins(Accounts::Required, tokens("m", "official", "t", ""), url);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0], (Kind::Mur, json!({ "mur_token": "m" })));
        assert_eq!(both[1], (Kind::Token, json!({ "token": "t" })));
        // Each token is for one server: another one is not given it.
        let official = tokens("m", "official", "t", "https://linkoarst-murchat.ru/linkoarts/online");
        assert_eq!(logins(Accounts::Optional, official, url).len(), 2);
        assert!(logins(Accounts::Optional, official, home).is_empty());
        let at_home = tokens("m", "official", "t", "95.1.2.3:7790");
        assert_eq!(logins(Accounts::Optional, at_home, home), vec![(Kind::Token, json!({ "token": "t" }))]);
        assert_eq!(logins(Accounts::Optional, at_home, url), vec![(Kind::Mur, json!({ "mur_token": "m" }))]);
        // A bare host: any server on it.
        assert_eq!(logins(Accounts::Optional, tokens("m", "linkoarst-murchat.ru", "", ""), url).len(), 1);
        assert!(logins(Accounts::Optional, tokens("m", "https://linkoarst-murchat.ru/other", "", ""), url).is_empty());
        assert!(logins(Accounts::Required, tokens("", "", "", ""), url).is_empty());
        // By the name the server greets with, or its node id.
        assert!(mur_token_is_for("LinkoArts", home));
        assert!(mur_token_is_for("linkoarts-host", home));
        assert!(!mur_token_is_for("Другой", home));
        // A host's server that calls itself `official` is not the official one.
        let liar = Server { nodes_url: "http://95.1.2.3:7790/nodes.json", name: "official", node_id: "official" };
        assert!(!mur_token_is_for("official", &liar));
        assert_eq!(server_address(url.nodes_url), "https://linkoarst-murchat.ru/linkoarts/online");
        assert_eq!(server_address(home.nodes_url), "95.1.2.3:7790");
        assert!(token_is_for(&server_address(home.nodes_url), home.nodes_url));
    }

    #[test]
    fn a_pass_issued_for_rp_goes_to_the_rp_server_alone() {
        // The live RP server greets as it was named (`--name`, «LinkoArts» by default) with the node
        // id `linkoarts-host`: the launcher's `mur_token_server=rp` is matched by its address.
        let rp = at("https://linkoarst-murchat.ru/linkoarts/rp/nodes.json");
        let official = at("https://linkoarst-murchat.ru/linkoarts/online/nodes.json");
        assert!(mur_token_is_for("rp", &rp));
        assert!(mur_token_is_for("RP", &rp));
        assert_eq!(logins(Accounts::Required, tokens("pass", "rp", "", ""), &rp), vec![(Kind::Mur, json!({ "mur_token": "pass" }))]);
        // Not to the official server, nor the official one's to the RP server.
        assert!(!mur_token_is_for("rp", &official));
        assert!(!mur_token_is_for("official", &rp));
        // A host's server calling itself `rp` is not the RP server.
        let liar = Server { nodes_url: "http://95.1.2.3:7790/nodes.json", name: "rp", node_id: "rp" };
        assert!(!mur_token_is_for("rp", &liar));
        assert!(logins(Accounts::Required, tokens("pass", "rp", "", ""), &liar).is_empty());
        // The 30-day token kept for it goes back to it.
        assert!(token_is_for(&server_address(rp.nodes_url), rp.nodes_url));
        assert_eq!(server_address(rp.nodes_url), RP);
    }

    #[test]
    fn a_profile_message_changes_only_what_it_names() {
        let mut p = Profile::parse(&json!({ "money": 100, "character": { "v": 1 }, "mur_tokens": 120, "playtime_s": 60 }));
        assert_eq!(p.mur_tokens, Some(120));
        p.merge(&json!({ "mur_tokens": 70 }));
        assert_eq!((p.money, p.mur_tokens, p.character.is_some()), (100, Some(70), true));
        p.merge(&json!({ "mur_tokens": null, "money": 5 }));
        assert_eq!((p.money, p.mur_tokens), (5, Some(70)), "a null keeps the last balance known");
        assert_eq!(Profile::parse(&json!({ "character": null })).character, None);
    }

    #[test]
    fn a_character_goes_to_the_server_and_comes_back() {
        let shape = crate::shape::Shape { size: Some(0.05), controls: vec![(0x12, 0.25)] }.tidy();
        let c = character(0x4892_BE1F_9E76_DE37, Some(&[0x1_0000_0002, 7]), Some(&shape), None).unwrap();
        assert_eq!(c["m"], "4892BE1F9E76DE37");
        assert!(c.get("h").is_none());
        let look = Look::parse(&c);
        assert_eq!(look.model, 0x4892_BE1F_9E76_DE37);
        assert_eq!(look.outfit, Some(vec![0x1_0000_0002, 7]));
        assert_eq!(look.shape.unwrap().fold(), shape.fold());
        assert!(character(0, None, None, None).is_none(), "nothing read yet: nothing to save");
        assert!(Look::parse(&json!({ "v": 1, "w": [] })).is_empty());
    }

    #[test]
    fn an_order_is_answered_with_its_id() {
        let mut s = AccountState::default();
        s.waiting.push(("41".into(), "buy".into()));
        s.waiting.push(("42".into(), "character_save".into()));
        s.answered("character_save", Ok(()));
        assert_eq!(s.answer, "42:character_save:ok");
        s.answered("buy", Err("insufficient tokens!"));
        assert_eq!(s.answer, "41:buy:error:insufficienttokens");
        assert!(s.waiting.is_empty());
        assert!(is_answer("insufficient_tokens"));
        assert!(!is_answer("banned"));
    }

    #[test]
    fn the_status_file_has_what_f10_shows() {
        assert_eq!(status_text(&AccountState::default()), "", "an old server: nothing new in the file");
        let mut s = AccountState::default();
        s.greet(welcome("required", Some(50)), "k");
        s.signed = Some(Signed { account: 17, name: "Linko".into(), role: "player".into(), new: false });
        s.profile = Some(Profile { money: 300, character: Some(json!({})), mur_tokens: Some(120), playtime_s: 0, character_edits: 0 });
        let text = status_text(&s);
        for want in [
            "[account]\nserver=LinkoArts\n",
            "motd=Добро пожаловать на сервер\n",
            "accounts=required\n",
            "welcome=1\n",
            "signed_in=Linko\n",
            "money=300\n",
            "mur_tokens=120\n",
            "need_login=0\n",
            "character=1\n",
            "edit=paid\n",
            "edit_price=50\n",
            "[rule]\ntext=Без читов\n",
            "[shop]\nid=character_edit\ntitle=Смена внешности\nprice=50\n",
        ] {
            assert!(text.contains(want), "{want:?} in {text}");
        }
        s.profile.as_mut().unwrap().mur_tokens = None;
        assert!(status_text(&s).contains("mur_tokens=\n"), "no MurCHAT: no balance");
    }
}
