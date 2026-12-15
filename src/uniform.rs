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
}

impl Uniform {
    fn text(&self, lead: Lead) -> Option<&str> {
        match lead {
            Lead::Jason => self.jason.as_deref(),
            Lead::Lucia => self.lucia.as_deref(),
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
}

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
    let want = on.then(|| Uniform {
        look,
        job,
        title: title.chars().take(60).collect(),
        jason: text(Lead::Jason),
        lucia: text(Lead::Lucia),
    });
    state(|s| {
        if s.want.as_ref().map(|w| &w.job) != want.as_ref().map(|w| &w.job) {
            s.failed = None;
        }
        s.want = want;
    });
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
    state(|s| !matches!(s.phase, Phase::Idle) || s.back.is_some())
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
            Phase::Worn(w, _) => Some(w.clone()),
            _ => None,
        };
        vec![
            ("uniform", worn.as_ref().map(|w| w.job.clone()).unwrap_or_default()),
            ("uniform_title", worn.map(|w| w.title).unwrap_or_default()),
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
}
