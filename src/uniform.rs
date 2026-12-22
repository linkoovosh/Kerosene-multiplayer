//! LinkoArts: a profession's uniform worn on a shift or on duty (the owner, 15.12: «когда человек на
//! работе, на него автоматически должна одеваться его форма»), the contract
//! «РП-форма-нитро-мод-договор-15.12.md».
//!
//! * The server says `uniform {on: true, job, title, modmee: {jason, lucia}}` when a shift or a duty
//!   begins (and again after a sign-in on one), `uniform {on: false}` when it ends. The texts are
//!   Modmee's (`modmee_saved\character_*.txt`), from the server's RP pack.
//! * On: the look worn is read from Modmee (`current_text`) and kept, also in
//!   `Multi\uniform_back.txt` (a game closed in uniform gets its look back next time), then the
//!   uniform is put on (`wear_text`). Off, or off an RP server: the look kept is put back.
//! * Without Modmee (its look entry not there): the uniform is put on piece by piece from
//!   Kerosene's wardrobe (`wear_item`, addon API 1.4) when the server names the pieces:
//!   `items: {jason: [id…], lucia: [id…]}` (the Wardrobe's catalog ids, numbers or `"0x…"`; or a
//!   list with `lead`). Off: the pieces put on are taken off, and the player's
//!   own clothes, kept from before the first, go back on whole. With Modmee, its text as before.
//! * The others see it as any look (the clothes go out with outfit sync). It is never saved on the
//!   server: a save or a saved look put on is refused while it is on (`uniform_on`).
//!
//! The fiber drives it ([`step`]) through Modmee's look entry (`game::look_act`); this file holds
//! no game calls, so it is tested here.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::lead::Lead;

/// The file the look kept is written to, beside `settings.ini`.
const BACK_FILE: &str = "uniform_back.txt";
/// A look kept from a game closed in uniform waits this long on an RP server for the server to say
/// the shift goes on, before it is put back.
const BACK_WAIT: Duration = Duration::from_secs(10);
/// Modmee's look text is at most this long.
const TEXT_MOST: usize = 256 * 1024;
/// At most this many wardrobe pieces a uniform.
const PIECES_MOST: usize = 32;
/// A wardrobe piece Kerosene did not put on is asked for this many times in all (the game may take
/// longer to load a garment the first time than Kerosene waits), then left out of the uniform.
const PIECE_TRIES: u8 = 3;

/// What the server wants worn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Uniform {
    pub job: String,
    /// LinkoArts: which of the job's uniforms (the server's `look`: `police:<dept>:<division>`, …;
    /// the job when it says none). Another look of the same job is put on over this one.
    look: String,
    pub title: String,
    jason: Option<String>,
    lucia: Option<String>,
    /// LinkoArts: the same uniform as Kerosene's wardrobe pieces, for a game without Modmee.
    items_jason: Vec<u32>,
    items_lucia: Vec<u32>,
}

impl Uniform {
    fn text(&self, lead: Lead) -> Option<&str> {
        match lead {
            Lead::Jason => self.jason.as_deref(),
            Lead::Lucia => self.lucia.as_deref(),
        }
    }

    fn items(&self, lead: Lead) -> &[u32] {
        match lead {
            Lead::Jason => &self.items_jason,
            Lead::Lucia => &self.items_lucia,
        }
    }
}

/// A step for Modmee, asked by [`step`].
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// Read the look worn by `lead`.
    Read(Lead),
    /// Put `text` on `lead`.
    Wear(Lead, String),
}

#[derive(Debug, Clone, PartialEq, Default)]
enum Phase {
    #[default]
    Idle,
    /// The look worn asked for, to keep it.
    Reading(Uniform, Lead),
    /// The uniform being put on.
    Dressing(Uniform, Lead),
    Worn(Uniform, Lead),
    /// The look kept being put back.
    Undressing,
}

#[derive(Default)]
struct State {
    want: Option<Uniform>,
    phase: Phase,
    /// The look kept: whose, and its text.
    back: Option<(Lead, String)>,
    file: Option<PathBuf>,
    /// The job whose uniform failed (not tried again until the server says another).
    failed: Option<String>,
    /// Since when this player is in an RP world with the character, for a look left from before.
    rp_since: Option<Instant>,
    /// A line for the log, taken by the fiber.
    note: Option<String>,
    /// LinkoArts: the uniform going on is put over this one of the same job (the look kept is the
    /// player's own, from before the first).
    over: Option<Uniform>,
    /// Whether Modmee's look entry is there (`None`: not known yet); without it the wardrobe's
    /// pieces are the uniform.
    modmee: Option<bool>,
    /// The wardrobe pieces this put on, on whom, for which job (and its title).
    pieces: Vec<u32>,
    pieces_lead: Option<Lead>,
    pieces_job: Option<(String, String)>,
    /// The piece asked of Kerosene and not answered yet (on or off).
    pending: Option<(u32, bool)>,
    /// The pieces Kerosene did not put on, and how many times; those left out after
    /// [`PIECE_TRIES`]. Both for this job's uniform.
    tries: Vec<(u32, u8)>,
    skipped: Vec<u32>,
    /// What this player wears, as last read, and as whom.
    wears: Option<(Lead, Vec<u64>)>,
    /// A look was put on whole since: `wears` is of before it. The steps waited for it to be read.
    unread: bool,
    unread_steps: u8,
    /// The player's own clothes, from before the wardrobe pieces: a piece put on takes theirs off for
    /// good, so they go back on whole after the shift. `give`: now.
    own: Option<Vec<u64>>,
    give: Option<Vec<u64>>,
    /// Since when they are going back on: no look is saved meanwhile.
    giving: Option<Instant>,
}

/// The longest a look's saving waits for the player's own clothes to be back on.
const GIVING_MOST: Duration = Duration::from_secs(45);

/// The steps (four a second) waited for the clothes to be read after a look was put on.
const UNREAD_STEPS: u8 = 12;

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

fn lead_word(lead: Lead) -> &'static str {
    match lead {
        Lead::Jason => "jason",
        Lead::Lucia => "lucia",
    }
}

fn lead_of(word: &str) -> Option<Lead> {
    match word.trim().to_lowercase().as_str() {
        "jason" => Some(Lead::Jason),
        "lucia" => Some(Lead::Lucia),
        _ => None,
    }
}

/// Where the look kept is written (the folder of `settings.ini`); one left there is read back.
pub fn set_dir(dir: &std::path::Path) {
    let file = dir.join(BACK_FILE);
    let back = std::fs::read_to_string(&file).ok().and_then(|t| parse_back(&t));
    state(|s| {
        s.file = Some(file);
        if s.back.is_none() {
            s.back = back;
        }
    });
}

/// The file's text: the lead's word on the first line, Modmee's text after it.
fn parse_back(text: &str) -> Option<(Lead, String)> {
    let (first, rest) = text.split_once('\n')?;
    let lead = lead_of(first)?;
    (!rest.trim().is_empty()).then(|| (lead, rest.to_string()))
}

fn write_back(s: &State) {
    let Some(file) = &s.file else { return };
    match &s.back {
        Some((lead, text)) => {
            let _ = std::fs::write(file, format!("{}\n{text}", lead_word(*lead)));
        }
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The server's `uniform`: `{on: true, job, title, modmee: {jason, lucia}}` or `{on: false}`.
pub fn received(payload: &Value) {
    let on = payload.get("on").and_then(Value::as_bool).unwrap_or(false);
    // `modmee` is the text for `lead` (the server's pack v2), or one text a lead (`{jason, lucia}`).
    let one_lead = payload.get("lead").and_then(Value::as_str).and_then(lead_of);
    let text = |lead: Lead| {
        let m = payload.get("modmee")?;
        let t = match m.as_str() {
            Some(t) => (one_lead == Some(lead)).then_some(t)?,
            None => m.get(lead_word(lead)).and_then(Value::as_str)?,
        };
        (!t.trim().is_empty() && t.len() <= TEXT_MOST).then(|| t.to_string())
    };
    let title = payload.get("name").or_else(|| payload.get("title")).and_then(Value::as_str).unwrap_or_default();
    let job: String = payload.get("job").and_then(Value::as_str).unwrap_or_default().chars().take(40).collect();
    let look = payload.get("look").and_then(Value::as_str).map_or_else(|| job.clone(), |l| l.chars().take(80).collect());
    // `items` the same way: a list for `lead`, or one list a lead.
    let items = |lead: Lead| -> Vec<u32> {
        let Some(m) = payload.get("items") else { return Vec::new() };
        let list = match m.as_array() {
            Some(l) if one_lead == Some(lead) => l,
            Some(_) => return Vec::new(),
            None => match m.get(lead_word(lead)).and_then(Value::as_array) {
                Some(l) => l,
                None => return Vec::new(),
            },
        };
        let mut out: Vec<u32> = Vec::new();
        for id in list.iter().filter_map(piece_id) {
            if !out.contains(&id) && out.len() < PIECES_MOST {
                out.push(id);
            }
        }
        out
    };
    let want = on.then(|| Uniform {
        look,
        job,
        title: title.chars().take(60).collect(),
        jason: text(Lead::Jason),
        lucia: text(Lead::Lucia),
        items_jason: items(Lead::Jason),
        items_lucia: items(Lead::Lucia),
    });
    state(|s| {
        if s.want.as_ref().map(|w| &w.job) != want.as_ref().map(|w| &w.job) {
            s.failed = None;
            s.tries.clear();
            s.skipped.clear();
        }
        s.want = want;
    });
}

/// A wardrobe piece's id: a number, or a text `"0x…"` or decimal; 0 is none.
fn piece_id(v: &Value) -> Option<u32> {
    let n = match v {
        Value::Number(n) => n.as_u64()?,
        Value::String(t) => {
            let t = t.trim();
            match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok()?,
                None => t.parse().ok()?,
            }
        }
        _ => return None,
    };
    u32::try_from(n).ok().filter(|&n| n != 0)
}

/// Off an RP server, or a new connection: nothing is wanted (what is worn comes off at the next
/// [`step`] once the player is in the world).
pub fn reset() {
    state(|s| {
        s.want = None;
        s.failed = None;
        s.rp_since = None;
    });
}

/// Whether a uniform is on (or going on): saves and saved looks wait.
pub fn on() -> bool {
    state(|s| !matches!(s.phase, Phase::Idle) || s.back.is_some() || !s.pieces.is_empty() || s.pending.is_some()
            || s.own.is_some()
            || s.give.is_some()
            || s.giving.is_some_and(|at| at.elapsed() < GIVING_MOST))
}

/// The fiber's word on Modmee's look entry: there or not.
pub fn modmee_seen(there: bool) {
    state(|s| s.modmee = Some(there));
}

/// The pieces `lead` should wear now: the uniform's, unless it failed, without those left out.
fn pieces_wanted(s: &State, lead: Lead) -> Vec<u32> {
    s.want
        .as_ref()
        .filter(|w| s.failed.as_ref() != Some(&w.job))
        .map(|w| w.items(lead).iter().copied().filter(|p| !s.skipped.contains(p)).collect())
        .unwrap_or_default()
}

/// A whole look went on the player (`crate::rpstart`): the uniform's wardrobe pieces are gone with
/// the clothes before it, and go on again.
pub fn look_replaced() {
    state(|s| {
        s.pieces.clear();
        s.pieces_lead = None;
        s.pieces_job = None;
        s.own = None;
        (s.unread, s.unread_steps) = (true, 0);
    });
}

/// What `lead`, this player, wears, read about once a second.
pub fn wearing(lead: Option<Lead>, keys: &[u64]) {
    state(|s| {
        s.wears = lead.filter(|_| !keys.is_empty()).map(|l| (l, keys.to_vec()));
        s.unread = false;
    });
}

/// The player's own clothes to put back on now that the uniform is off, once.
pub fn take_own() -> Option<Vec<u64>> {
    state(|s| {
        let own = s.give.take()?;
        s.giving = Some(Instant::now());
        Some(own)
    })
}

/// Clothes are going on this player: the server's (a sign-in again) are newer than those kept from
/// before the uniform, which would else come back over them at the shift's end.
pub fn going_on(keys: &[u64]) {
    state(|s| {
        if s.giving.is_none() && s.own.is_some() {
            s.own = Some(keys.to_vec());
        }
    });
}

/// The clothes asked for are on this player (or given up on).
pub fn own_back() {
    state(|s| s.giving = None);
}

/// The fiber, a few times a second, without Modmee and with Kerosene's `wear_item` (`supported`),
/// once the player is dressed (`crate::dressing`):
/// the next wardrobe piece to put on (`true`) or take off, one at a time. The pieces of another
/// lead (the player swapped) are forgotten: they are on the other character.
pub fn step_items(lead: Option<Lead>, supported: bool) -> Option<(u32, bool)> {
    state(|s| {
        if s.modmee != Some(false) || !supported || s.pending.is_some() {
            return None;
        }
        let lead = lead?;
        if s.pieces_lead.is_some_and(|l| l != lead) {
            s.pieces.clear();
            s.pieces_lead = None;
            s.pieces_job = None;
            s.own = None;
        }
        let target = pieces_wanted(s, lead);
        let next = match s.pieces.iter().find(|p| !target.contains(p)) {
            Some(&off) => (off, false),
            None => {
                if target.is_empty() && s.own.is_some() {
                    s.give = s.own.take();
                    s.note = Some("uniform: the player's own clothes go back on".into());
                }
                let &on = target.iter().find(|p| !s.pieces.contains(p))?;
                if s.pieces.is_empty() && s.own.is_none() {
                    let of_them = s.wears.as_ref().is_none_or(|(l, _)| *l == lead);
                    if (s.unread || !of_them) && s.unread_steps < UNREAD_STEPS {
                        s.unread_steps += 1;
                        return None;
                    }
                    s.unread_steps = 0;
                    s.own = s.wears.as_ref().filter(|(l, _)| *l == lead && !s.unread).map(|(_, keys)| keys.clone());
                }
                if let Some(w) = &s.want {
                    s.pieces_job = Some((w.job.clone(), w.title.clone()));
                }
                s.pieces_lead = Some(lead);
                (on, true)
            }
        };
        s.pending = Some(next);
        Some(next)
    })
}

/// Kerosene's answer to [`step_items`]' piece: put on or taken off, or not (`why`).
pub fn piece_done(ok: bool, why: &str) {
    state(|s| {
        let Some((item, on)) = s.pending.take() else { return };
        let job = s.pieces_job.as_ref().map(|(j, t)| if t.is_empty() { j.clone() } else { t.clone() }).unwrap_or_default();
        if on {
            if !ok {
                // Asked again (the game may still be loading it), then left out: the rest is worn.
                let n = match s.tries.iter_mut().find(|(p, _)| *p == item) {
                    Some((_, n)) => {
                        *n += 1;
                        *n
                    }
                    None => {
                        s.tries.push((item, 1));
                        1
                    }
                };
                if n < PIECE_TRIES {
                    s.note = Some(format!("uniform: Kerosene did not put the piece {item:08X} of {job} on ({why}): asked again ({n} of {PIECE_TRIES})"));
                    return;
                }
                s.skipped.push(item);
                s.note = Some(format!("uniform: the piece {item:08X} of {job} left out after {PIECE_TRIES} tries ({why})"));
                // None of it would go on: the uniform is not worn (not tried again for this job).
                if s.want.as_ref().is_some_and(|w| s.pieces_lead.is_some_and(|l| w.items(l).iter().all(|p| s.skipped.contains(p)))) {
                    s.failed = s.want.as_ref().map(|w| w.job.clone());
                    s.note = Some(format!("uniform: no piece of {job} went on: the uniform is not worn"));
                    return;
                }
            } else {
                s.pieces.push(item);
            }
            let lead = s.pieces_lead;
            if !s.pieces.is_empty() && lead.is_some_and(|l| pieces_wanted(s, l).iter().all(|p| s.pieces.contains(p))) {
                let left = if s.skipped.is_empty() { String::new() } else { format!(", {} left out", s.skipped.len()) };
                s.note = Some(format!("uniform: {job} on ({} pieces of Kerosene's wardrobe{left})", s.pieces.len()));
            }
        } else {
            // Off either way: a piece Kerosene will not take off is not asked for again.
            s.pieces.retain(|&p| p != item);
            if !ok {
                s.note = Some(format!("uniform: Kerosene did not take the piece {item:08X} off ({why})"));
            }
            if s.pieces.is_empty() {
                if ok {
                    s.note = Some("uniform: off, the wardrobe pieces taken off".into());
                }
                s.pieces_lead = None;
                s.pieces_job = None;
            }
        }
    })
}

/// The fiber, a few times a second, with Modmee's entry there (`api`) and nothing of its asked
/// (`idle`): what to ask Modmee now. `rp`: on an RP server with the character.
pub fn step(lead: Option<Lead>, api: bool, idle: bool, rp: bool, now: Instant) -> Option<Do> {
    state(|s| {
        s.rp_since = if rp { Some(s.rp_since.unwrap_or(now)) } else { None };
        if !api || !idle {
            return None;
        }
        let lead = lead?;
        match s.phase.clone() {
            Phase::Idle => {
                if let Some(want) = s.want.clone()
                    && s.failed.as_ref() != Some(&want.job)
                    && let Some(text) = want.text(lead)
                {
                    if s.back.as_ref().is_some_and(|(l, _)| *l == lead) {
                        // Still in uniform from before (a look kept): the uniform at once.
                        s.phase = Phase::Dressing(want.clone(), lead);
                        return Some(Do::Wear(lead, text.to_string()));
                    }
                    s.phase = Phase::Reading(want, lead);
                    return Some(Do::Read(lead));
                }
                // A look kept and no shift: back, after a moment on an RP server (the server may
                // say the shift goes on), at once elsewhere.
                if let Some((who, text)) = s.back.clone()
                    && who == lead
                    && s.want.is_none()
                    && s.rp_since.is_none_or(|t| now >= t + BACK_WAIT)
                {
                    s.phase = Phase::Undressing;
                    return Some(Do::Wear(lead, text));
                }
                None
            }
            Phase::Worn(worn, who) => {
                let still = s.want.as_ref().is_some_and(|w| w.job == worn.job && w.look == worn.look) && who == lead;
                if still {
                    return None;
                }
                // The same job's other uniform (a department's division changed): put on over it,
                // the look kept from before staying the one to come back to.
                if who == lead
                    && let Some(want) = s.want.clone().filter(|w| w.job == worn.job)
                {
                    // Refused once over this one: it stays until the server says another.
                    if s.failed.as_ref() == Some(&want.look) {
                        return None;
                    }
                    if let Some(text) = want.text(lead).map(str::to_string) {
                        s.phase = Phase::Dressing(want, lead);
                        s.over = Some(worn);
                        return Some(Do::Wear(lead, text));
                    }
                }
                let (back_lead, text) = s.back.clone()?;
                s.phase = Phase::Undressing;
                Some(Do::Wear(back_lead, text))
            }
            _ => None,
        }
    })
}

/// Modmee's answer to [`Do::Read`]: the look worn (`None`: it could not say).
pub fn read(text: Option<String>) {
    state(|s| {
        let Phase::Reading(want, lead) = s.phase.clone() else { return };
        match text.filter(|t| !t.trim().is_empty()) {
            Some(text) => {
                s.back = Some((lead, text));
                write_back(s);
                s.phase = Phase::Dressing(want, lead);
            }
            None => {
                s.note = Some(format!("uniform: Modmee could not say the look worn: the uniform of {} is not put on", want.job));
                s.failed = Some(want.job);
                s.phase = Phase::Idle;
            }
        }
    });
}

/// The uniform's text to put on now, after [`read`] kept the look (the fiber asks right after).
pub fn take_dress() -> Option<Do> {
    state(|s| match &s.phase {
        Phase::Dressing(want, lead) if s.back.is_some() => want.text(*lead).map(|t| Do::Wear(*lead, t.to_string())),
        _ => None,
    })
}

/// Modmee's answer to a [`Do::Wear`]: put on or not.
pub fn worn(ok: bool) {
    state(|s| match s.phase.clone() {
        Phase::Dressing(want, lead) => {
            let over = s.over.take();
            if ok {
                s.note = Some(format!("uniform: {} on", if want.title.is_empty() { &want.job } else { &want.title }));
                s.phase = Phase::Worn(want, lead);
            } else if let Some(first) = over {
                // Still in the first uniform: the look kept stays, put back when the duty ends.
                s.note = Some(format!("uniform: Modmee did not put the uniform {} on over the first", want.look));
                s.failed = Some(want.look);
                s.phase = Phase::Worn(first, lead);
            } else {
                s.note = Some(format!("uniform: Modmee did not put the uniform of {} on", want.job));
                s.failed = Some(want.job);
                // The look is still the one kept: nothing to put back.
                s.back = None;
                write_back(s);
                s.phase = Phase::Idle;
            }
        }
        Phase::Undressing => {
            s.note = Some(if ok { "uniform: off, the look kept is back".into() } else { "uniform: Modmee did not put the look kept back".into() });
            // Not tried again either way: a look Modmee refuses would be asked for forever.
            s.back = None;
            write_back(s);
            s.phase = Phase::Idle;
        }
        _ => {}
    });
}

/// A line for the log, once.
pub fn take_note() -> Option<String> {
    state(|s| s.note.take())
}

/// `[rp]`'s `uniform` (the job worn, empty: none) and `uniform_title`.
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| {
        let worn = match &s.phase {
            Phase::Worn(w, _) => Some((w.job.clone(), w.title.clone())),
            _ => s.pieces_job.clone().filter(|_| !s.pieces.is_empty()),
        };
        vec![
            ("uniform", worn.as_ref().map(|w| w.0.clone()).unwrap_or_default()),
            ("uniform_title", worn.map(|w| w.1).unwrap_or_default()),
        ]
    })
}

#[cfg(test)]
pub(crate) fn clear() {
    state(|s| *s = State::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The state is one for the process: these tests take turns.
    static LOCK: Mutex<()> = Mutex::new(());

    fn at(ms: u64) -> Instant {
        static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *BASE.get_or_init(Instant::now) + Duration::from_millis(ms)
    }

    #[test]
    fn a_shift_puts_the_uniform_on_and_its_end_the_look_back() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let dir = std::env::temp_dir().join(format!("uniform-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        set_dir(&dir);
        let j = Some(Lead::Jason);
        assert_eq!(step(j, true, true, true, at(0)), None, "nothing wanted");
        received(&json!({ "on": true, "job": "police", "title": "Полиция", "modmee": { "jason": "cop", "lucia": "copess" } }));
        assert_eq!(step(j, true, true, true, at(10)), Some(Do::Read(Lead::Jason)));
        read(Some("my look".into()));
        assert!(std::fs::read_to_string(dir.join(BACK_FILE)).unwrap().starts_with("jason\nmy look"));
        assert_eq!(take_dress(), Some(Do::Wear(Lead::Jason, "cop".into())));
        worn(true);
        assert!(on());
        assert_eq!(status_keys()[0].1, "police");
        assert_eq!(step(j, true, true, true, at(20)), None, "still on shift");
        received(&json!({ "on": false }));
        assert_eq!(step(j, true, true, true, at(30)), Some(Do::Wear(Lead::Jason, "my look".into())));
        worn(true);
        assert!(!on());
        assert!(!dir.join(BACK_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_closed_in_uniform_gets_its_look_back_unless_the_shift_goes_on() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let dir = std::env::temp_dir().join(format!("uniform-test2-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join(BACK_FILE), "lucia\nher look\n").unwrap();
        set_dir(&dir);
        let l = Some(Lead::Lucia);
        assert!(on(), "a look kept: saves wait");
        assert_eq!(step(l, true, true, true, at(0)), None, "the server may say the shift goes on");
        // The shift goes on: the uniform at once, the look kept stays the one from before.
        received(&json!({ "on": true, "job": "ems", "modmee": { "lucia": "medic" } }));
        assert_eq!(step(l, true, true, true, at(1000)), Some(Do::Wear(Lead::Lucia, "medic".into())));
        worn(true);
        reset();
        assert_eq!(step(l, true, true, false, at(2000)), Some(Do::Wear(Lead::Lucia, "her look\n".into())), "off the server: back");
        worn(true);
        // A look kept and no shift on an RP server: back after the wait.
        std::fs::write(dir.join(BACK_FILE), "lucia\nher look\n").unwrap();
        clear();
        set_dir(&dir);
        assert_eq!(step(l, true, true, true, at(3000)), None);
        assert_eq!(step(l, true, true, true, at(3000) + BACK_WAIT), Some(Do::Wear(Lead::Lucia, "her look\n".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_servers_one_text_for_its_lead_is_read() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        received(&json!({ "job": "police", "on": true, "lead": "lucia", "name": "Форма полиции", "modmee": "# Форма\nwear 1\n" }));
        assert_eq!(step(Some(Lead::Jason), true, true, true, at(0)), None, "not Jason's");
        assert_eq!(step(Some(Lead::Lucia), true, true, true, at(0)), Some(Do::Read(Lead::Lucia)));
        read(Some("hers".into()));
        assert_eq!(take_dress(), Some(Do::Wear(Lead::Lucia, "# Форма\nwear 1\n".into())));
        worn(true);
        assert_eq!(status_keys()[1].1, "Форма полиции");
        // On without a text (none in the pack for this lead): nothing changes; off: the look back.
        received(&json!({ "job": "police", "on": false }));
        assert_eq!(step(Some(Lead::Lucia), true, true, true, at(10)), Some(Do::Wear(Lead::Lucia, "hers".into())));
        worn(true);
        received(&json!({ "job": "taxi", "on": true, "lead": "lucia", "modmee": "" }));
        assert_eq!(step(Some(Lead::Lucia), true, true, true, at(20)), None);
    }

    #[test]
    fn server_core_433fd71s_message_is_read() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        // `uniform_json` of server-core 433fd71: name and title the same, a text only for a lead
        // with one in the pack.
        received(&json!({ "job": "ems", "on": true, "name": "Форма EMS", "title": "Форма EMS", "modmee": { "jason": "medic j" } }));
        assert_eq!(step(Some(Lead::Lucia), true, true, true, at(0)), None, "no text for Lucia");
        assert_eq!(step(Some(Lead::Jason), true, true, true, at(0)), Some(Do::Read(Lead::Jason)));
        read(Some("his".into()));
        assert_eq!(take_dress(), Some(Do::Wear(Lead::Jason, "medic j".into())));
        worn(true);
        assert_eq!((status_keys()[0].1.as_str(), status_keys()[1].1.as_str()), ("ems", "Форма EMS"));
        received(&json!({ "job": "ems", "on": false }));
        assert_eq!(step(Some(Lead::Jason), true, true, true, at(10)), Some(Do::Wear(Lead::Jason, "his".into())));
        worn(true);
        // The pack's empty entries: `modmee: {}`: nothing.
        received(&json!({ "job": "taxi", "on": true, "name": "Форма такси", "title": "Форма такси", "modmee": {} }));
        assert_eq!(step(Some(Lead::Jason), true, true, true, at(20)), None);
    }

    #[test]
    fn a_departments_other_uniform_is_put_on_over_the_first() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let j = Some(Lead::Jason);
        received(&json!({ "on": true, "job": "police", "look": "police:vcpd", "name": "Форма VCPD", "modmee": { "jason": "vcpd" } }));
        assert_eq!(step(j, true, true, true, at(0)), Some(Do::Read(Lead::Jason)));
        read(Some("mine".into()));
        assert_eq!(take_dress(), Some(Do::Wear(Lead::Jason, "vcpd".into())));
        worn(true);
        assert_eq!(step(j, true, true, true, at(10)), None);
        // The division changed: the K9's uniform over the patrol's, the look kept the player's own.
        received(&json!({ "on": true, "job": "police", "look": "police:vcpd:k9", "name": "Форма K9", "modmee": { "jason": "k9" } }));
        assert_eq!(step(j, true, true, true, at(20)), Some(Do::Wear(Lead::Jason, "k9".into())));
        worn(true);
        assert_eq!(status_keys()[1].1, "Форма K9");
        assert_eq!(step(j, true, true, true, at(30)), None);
        received(&json!({ "on": false }));
        assert_eq!(step(j, true, true, true, at(40)), Some(Do::Wear(Lead::Jason, "mine".into())));
        worn(true);
        assert!(!on());
        // Refused over the first: the player's own look is still the one to come back to.
        received(&json!({ "on": true, "job": "police", "look": "police:vcpd", "modmee": { "jason": "vcpd" } }));
        assert_eq!(step(j, true, true, true, at(50)), Some(Do::Read(Lead::Jason)));
        read(Some("mine".into()));
        take_dress();
        worn(true);
        received(&json!({ "on": true, "job": "police", "look": "police:vcpd:swat", "modmee": { "jason": "swat" } }));
        assert_eq!(step(j, true, true, true, at(60)), Some(Do::Wear(Lead::Jason, "swat".into())));
        worn(false);
        assert_eq!(step(j, true, true, true, at(70)), None, "not asked again");
        received(&json!({ "on": false }));
        assert_eq!(step(j, true, true, true, at(80)), Some(Do::Wear(Lead::Jason, "mine".into())));
        worn(true);
        assert!(!on());
    }

    #[test]
    fn no_text_for_this_lead_or_a_refusal_changes_nothing() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        received(&json!({ "on": true, "job": "taxi", "modmee": { "lucia": "cab" } }));
        assert_eq!(step(Some(Lead::Jason), true, true, true, at(0)), None);
        assert_eq!(step(Some(Lead::Lucia), false, true, true, at(0)), None, "no Modmee entry");
        assert_eq!(step(Some(Lead::Lucia), true, true, true, at(0)), Some(Do::Read(Lead::Lucia)));
        read(None);
        assert!(take_note().is_some());
        assert_eq!(step(Some(Lead::Lucia), true, true, true, at(10)), None, "not asked again for the same job");
        assert!(!on());
    }

    #[test]
    fn without_modmee_the_uniform_is_the_wardrobes_pieces_put_on_and_taken_off() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let l = Some(Lead::Lucia);
        received(&json!({ "on": true, "job": "courier", "name": "Форма курьера",
            "modmee": { "lucia": "text" }, "items": { "lucia": ["0x1A2B3C4D", 7, "0x1A2B3C4D", "junk", 0], "jason": [9] } }));
        assert_eq!(step_items(l, true), None, "Modmee not known yet");
        modmee_seen(true);
        assert_eq!(step_items(l, true), None, "Modmee there: its text");
        modmee_seen(false);
        assert_eq!(step_items(l, false), None, "an old Kerosene: nothing");
        assert_eq!(step_items(l, true), Some((0x1A2B_3C4D, true)));
        assert_eq!(step_items(l, true), None, "one at a time");
        piece_done(true, "");
        assert_eq!(step_items(l, true), Some((7, true)));
        piece_done(true, "");
        assert_eq!(take_note().as_deref(), Some("uniform: Форма курьера on (2 pieces of Kerosene's wardrobe)"));
        assert!(on());
        assert_eq!(status_keys()[0].1, "courier");
        assert_eq!(step_items(l, true), None, "all on");
        assert_eq!(step(l, false, true, true, at(0)), None, "Modmee's way asks nothing");
        received(&json!({ "on": false, "job": "courier" }));
        assert_eq!(step_items(l, true), Some((0x1A2B_3C4D, false)));
        piece_done(true, "");
        assert_eq!(step_items(l, true), Some((7, false)));
        piece_done(true, "");
        assert_eq!(take_note().as_deref(), Some("uniform: off, the wardrobe pieces taken off"));
        assert!(!on());
        assert_eq!(status_keys()[0].1, "");
    }

    #[test]
    fn a_piece_refused_is_asked_again_then_left_out_and_the_rest_stays_on() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let j = Some(Lead::Jason);
        modmee_seen(false);
        received(&json!({ "on": true, "job": "taxi", "lead": "jason", "items": [1, 2] }));
        assert_eq!(step_items(j, true), Some((1, true)));
        // The game slow to load the first piece (Kerosene's 6 s): asked again.
        piece_done(false, "the game did not put it on");
        assert!(take_note().unwrap().contains("asked again (1 of 3)"));
        assert_eq!(step_items(j, true), Some((1, true)));
        piece_done(true, "");
        for n in 1..PIECE_TRIES {
            assert_eq!(step_items(j, true), Some((2, true)));
            piece_done(false, "busy");
            assert!(take_note().unwrap().contains(&format!("asked again ({n} of 3)")));
        }
        assert_eq!(step_items(j, true), Some((2, true)));
        piece_done(false, "busy");
        assert_eq!(take_note().as_deref(), Some("uniform: taxi on (1 pieces of Kerosene's wardrobe, 1 left out)"));
        assert!(on(), "the first piece stays on");
        assert_eq!(step_items(j, true), None, "the piece left out is not asked for again");
        // Every piece refused: no uniform, what went on comes off.
        received(&json!({ "on": true, "job": "garbage", "lead": "jason", "items": [3] }));
        assert_eq!(step_items(j, true), Some((1, false)));
        piece_done(true, "");
        for _ in 0..PIECE_TRIES {
            assert_eq!(step_items(j, true), Some((3, true)));
            piece_done(false, "busy");
        }
        assert!(take_note().unwrap().contains("no piece of garbage went on"));
        assert_eq!(step_items(j, true), None, "not tried again for this job");
        // Another lead's list is not this one's; a swap forgets the other's pieces.
        received(&json!({ "on": true, "job": "bus", "items": { "lucia": [5] } }));
        assert_eq!(step_items(j, true), None);
        assert_eq!(step_items(Some(Lead::Lucia), true), Some((5, true)));
        piece_done(true, "");
        assert_eq!(step_items(j, true), None, "Lucia's piece is on Lucia");
        assert!(!on());
    }

    /// The run of 23.12: after a courier's shift the player stood in the base's top and shorts.
    #[test]
    fn after_the_shift_the_players_own_clothes_go_back_on() {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        modmee_seen(false);
        let l = Some(Lead::Lucia);
        let coat = [0x44E2_1C90_E317_07B1, 0x44E2_1C90_0000_0002];
        wearing(l, &coat);
        received(&json!({ "on": true, "job": "courier", "items": { "lucia": [11, 12] } }));
        assert_eq!(step_items(l, true), Some((11, true)));
        piece_done(true, "");
        // Read with a piece of the uniform on: not theirs.
        wearing(l, &[11]);
        assert_eq!(step_items(l, true), Some((12, true)));
        piece_done(true, "");
        assert_eq!(take_own(), None, "on the shift");
        // Another job's uniform straight after: still the clothes from before the first.
        received(&json!({ "on": true, "job": "taxi", "items": { "lucia": [21] } }));
        for off in [11, 12] {
            assert_eq!(step_items(l, true), Some((off, false)));
            piece_done(true, "");
        }
        assert_eq!(step_items(l, true), Some((21, true)));
        piece_done(true, "");
        wearing(l, &[21]);
        assert_eq!(take_own(), None);
        received(&json!({ "on": false }));
        assert_eq!(step_items(l, true), Some((21, false)));
        assert_eq!(take_own(), None, "not before it is off");
        piece_done(true, "");
        assert_eq!(step_items(l, true), None);
        assert_eq!(take_own().as_deref(), Some(&coat[..]));
        assert_eq!((step_items(l, true), take_own()), (None, None), "once");
        assert!(on(), "going back on: the base's look is not saved as theirs");
        own_back();
        assert!(!on());
        // Signed in again meanwhile: the server's clothes are the ones to come back to.
        received(&json!({ "on": true, "job": "courier", "items": { "lucia": [11] } }));
        assert_eq!(step_items(l, true), Some((11, true)));
        piece_done(true, "");
        going_on(&[7, 8]);
        received(&json!({ "on": false }));
        assert_eq!(step_items(l, true), Some((11, false)));
        piece_done(true, "");
        assert_eq!(step_items(l, true), None);
        assert_eq!(take_own(), Some(vec![7, 8]));
        own_back();
        // The other hero's clothes are never kept for this one.
        wearing(Some(Lead::Jason), &[5]);
        received(&json!({ "on": true, "job": "courier", "items": { "lucia": [11] } }));
        assert_eq!(step_items(l, true), None, "hers are not read yet");
        wearing(l, &coat);
        assert_eq!(step_items(l, true), Some((11, true)));
        // Never read: the uniform goes on all the same, and nothing is put back.
        clear();
        modmee_seen(false);
        look_replaced();
        received(&json!({ "on": true, "job": "courier", "items": { "lucia": [11] } }));
        assert_eq!((0..UNREAD_STEPS).find_map(|_| step_items(l, true)), None);
        assert_eq!(step_items(l, true), Some((11, true)));
        clear();
    }

    /// The run of 23.12: back in the game on a shift, as Jason for a moment, then Lucia. The first
    /// piece asked was Jason's cap, and it stayed on her.
    #[test]
    fn after_a_sign_in_on_a_shift_the_uniform_waits_for_the_hero_and_the_look() {
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _lead = crate::lead::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        crate::rpstart::reset();
        crate::lead::reset();
        let _ = crate::lead::done(false, "");
        modmee_seen(false);
        received(&json!({ "on": true, "job": "courier", "items": { "jason": ["0x795F7723"], "lucia": ["0xAC992416"] } }));
        crate::lead::seen(Some(Lead::Jason), false, true);
        crate::lead::kept(Some(Lead::Lucia));
        crate::rpstart::want_look(Some(&json!({ "m": "95460BFDB3907738" })));
        let mut wait = crate::dressing::Wait::default();
        // The fiber's pass (`game::lead_tick`): the piece handed over, if any.
        let mut pass = |ms: u64| {
            wait.over(crate::dressing::base_going(), at(ms)).then(|| step_items(crate::lead::now(), true)).flatten()
        };
        assert_eq!(pass(0), None, "the swap is to come");
        assert_eq!(crate::lead::take_ask(), Some(Lead::Lucia));
        assert_eq!(pass(10), None, "the swap is going: not Jason's cap");
        let _ = crate::lead::done(true, "");
        crate::lead::seen(Some(Lead::Lucia), false, true);
        assert_eq!(pass(20), None, "the look is to come");
        assert!(crate::rpstart::take_model().is_some());
        assert_eq!(pass(30), None, "the look is going on");
        crate::rpstart::model_done(true, "");
        wearing(Some(Lead::Lucia), &[1]);
        assert_eq!(pass(40), Some((0xAC99_2416, true)), "hers, last");
        piece_done(true, "");
        assert_eq!(pass(50), None);
        // The look put on whole again: the uniform's pieces went with the clothes, and go on again.
        look_replaced();
        assert_eq!(pass(55), None, "what the look brought is not read yet");
        wearing(Some(Lead::Lucia), &[1]);
        assert_eq!(pass(60), Some((0xAC99_2416, true)));
        piece_done(true, "");
        clear();
        crate::rpstart::reset();
        crate::lead::reset();
    }
}
