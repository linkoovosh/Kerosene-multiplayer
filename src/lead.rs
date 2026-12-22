//! LinkoArts: Jason or Lucia online (the owner, 14.12: «смена Джейсон ↔ Лусия»). The F5 menu is
//! locked on our servers, so Home's «Сменить персонажа» (F10's `command=switch_lead`) asks
//! Kerosene for its character swap (`switch_lead`, addon API 1.2: a body swap where the player
//! stands, a parked lead brought in). The lead is kept with the progress on the server (`lead`) and
//! the player is swapped into it again at the next sign-in.
//!
//! Not knocked out or jailed on an RP server, not in a vehicle, only as Jason or Lucia (not a
//! model). No natives here: the state the net thread, F10's orders and the game's fiber share; the
//! fiber hands the asked swap to Kerosene (`crate::addon::switch_lead`) and its answer back.
//!
//! `status.ini` `[account]`: `lead` (`jason`, `lucia`, empty: neither), `lead_can` (1: this
//! Kerosene has the swap), `lead_answer` (`<id>:ok`, `<id>:error:<why>`, `<id>:going`).

use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lead {
    Jason,
    Lucia,
}

impl Lead {
    pub fn word(self) -> &'static str {
        match self {
            Lead::Jason => "jason",
            Lead::Lucia => "lucia",
        }
    }

    pub fn parse(w: &str) -> Option<Lead> {
        match w.trim().to_ascii_lowercase().as_str() {
            "jason" => Some(Lead::Jason),
            "lucia" => Some(Lead::Lucia),
            _ => None,
        }
    }

    pub fn other(self) -> Lead {
        match self {
            Lead::Jason => Lead::Lucia,
            Lead::Lucia => Lead::Jason,
        }
    }

    /// Russian, as Home says it.
    pub fn name(self) -> &'static str {
        match self {
            Lead::Jason => "Джейсон",
            Lead::Lucia => "Лусия",
        }
    }

    /// Which lead a ped's model is: Lucia `player_story000_00` (its key confirmed in game), Jason
    /// `player_story000_01`.
    pub fn of_model(model: u64) -> Option<Lead> {
        if model == 0 {
            None
        } else if model == crate::model::key("player_story000_00") {
            Some(Lead::Lucia)
        } else if model == crate::model::key("player_story000_01") {
            Some(Lead::Jason)
        } else {
            None
        }
    }
}

#[derive(Default)]
struct State {
    /// The lead the player is now (the fiber's), when Jason or Lucia.
    now: Option<Lead>,
    /// Whether the player is in a vehicle (the fiber's).
    in_vehicle: bool,
    /// The swap to hand Kerosene (the fiber takes it): the lead, the order's id.
    ask: Option<(Lead, String)>,
    /// A swap Kerosene is doing.
    going: Option<(Lead, String)>,
    /// The lead kept on the server, to be swapped into again (once an entry).
    kept: Option<Lead>,
    answer: String,
    /// Whether this Kerosene has the swap (the fiber's: addon API 1.2).
    can: bool,
    /// The fiber has said all that at least once.
    seen: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// The fiber, each pass: who the player is, whether in a vehicle, whether Kerosene can swap.
pub fn seen(now: Option<Lead>, in_vehicle: bool, can: bool) {
    state(|s| {
        s.now = now;
        s.in_vehicle = in_vehicle;
        s.can = can;
        s.seen = true;
    });
}

pub fn now() -> Option<Lead> {
    state(|s| s.now)
}

/// F10's `command=switch_lead` (Home's «Сменить персонажа»): to the other lead. `Err`: why not,
/// at once (`command=<id>:error:<why>`).
pub fn order(id: &str) -> Result<(), String> {
    // The story off (an RP server): one plays the character chosen in the menu, not the two heroes.
    if crate::story::is_off() {
        return Err("story_off".into());
    }
    if crate::rp::is_down() {
        return Err("downed".into());
    }
    if crate::rp::jail_now(std::time::Instant::now()).is_some() {
        return Err("jailed".into());
    }
    state(|s| {
        if !s.can {
            return Err("old_kerosene".into());
        }
        if s.ask.is_some() || s.going.is_some() {
            return Err("busy".into());
        }
        if s.in_vehicle {
            return Err("in_vehicle".into());
        }
        let Some(now) = s.now else { return Err("not_lead".into()) };
        s.ask = Some((now.other(), id.to_string()));
        s.answer = format!("{id}:going");
        Ok(())
    })
}

/// The server kept this lead (`profile.progress.lead`; none: Jason, the base save's): the player
/// is swapped into it once in the world.
pub fn kept(lead: Option<Lead>) {
    state(|s| s.kept = Some(lead.unwrap_or(Lead::Jason)));
}

/// The fiber: the swap to hand Kerosene now — one asked by Home, or back into the kept lead once
/// the player is Jason or Lucia and out of a vehicle (an RP knockout or jail waits).
pub fn take_ask() -> Option<Lead> {
    let held = crate::rp::is_down() || crate::rp::jail_now(std::time::Instant::now()).is_some();
    state(|s| {
        if s.going.is_some() || !s.can {
            return None;
        }
        if let Some((lead, id)) = s.ask.take() {
            s.going = Some((lead, id));
            return Some(lead);
        }
        let now = s.now?;
        let kept = s.kept?;
        if s.in_vehicle || held {
            return None;
        }
        s.kept = None;
        if kept == now {
            return None;
        }
        s.going = Some((kept, String::new()));
        Some(kept)
    })
}

/// Whether a swap is asked for, going, or still to come (the kept lead is the other one): what is
/// put on the player now would go on the hero about to be left (`crate::dressing`).
pub fn going() -> bool {
    state(|s| s.ask.is_some() || s.going.is_some() || (s.can && s.now.is_some() && s.kept.is_some() && s.kept != s.now))
}

/// Whether the player is yet to become the hero kept on the server: whoever is moved, stripped or
/// armed now is the one about to be left. Not while a knockout or jail holds the swap back.
pub fn to_come() -> bool {
    let held = crate::rp::is_down() || crate::rp::jail_now(std::time::Instant::now()).is_some();
    state(|s| s.going.is_some() || s.ask.is_some() || (!held && (s.can || !s.seen) && s.kept.is_some() && s.kept != s.now))
}

/// Kerosene's answer to the swap handed it: `why` when it could not.
pub fn done(ok: bool, why: &str) -> Option<String> {
    state(|s| {
        let (lead, id) = s.going.take()?;
        let why: String = why.chars().filter(|c| !c.is_control()).take(120).collect();
        if !id.is_empty() {
            s.answer = if ok { format!("{id}:ok") } else { format!("{id}:error:{why}") };
        }
        Some(if ok { format!("Теперь вы — {}.", lead.name()) } else { format!("Не удалось сменить персонажа: {why}") })
    })
}

/// `status.ini` `[account]`'s keys.
pub fn status_keys() -> Vec<(&'static str, String)> {
    state(|s| {
        vec![
            ("lead", s.now.map_or(String::new(), |l| l.word().to_string())),
            ("lead_can", u8::from(s.can).to_string()),
            ("lead_answer", s.answer.clone()),
        ]
    })
}

/// The session is over: what was kept goes with it.
pub fn reset() {
    state(|s| {
        s.kept = None;
        s.ask = None;
        s.answer.clear();
    });
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() {
        *STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    #[test]
    fn the_leads_by_model_and_word() {
        assert_eq!(Lead::of_model(0x6B13_B6B4_3F95_9856), Some(Lead::Lucia), "Lucia's key, confirmed in game");
        assert_eq!(Lead::of_model(crate::model::key("player_story000_01")), Some(Lead::Jason));
        assert_eq!(Lead::of_model(crate::model::key("a_f_y_aa_sugarbaby_swim_mixed_high_00")), None);
        assert_eq!(Lead::parse("LUCIA"), Some(Lead::Lucia));
        assert_eq!(Lead::parse("michael"), None);
        assert_eq!(Lead::Jason.other(), Lead::Lucia);
    }

    #[test]
    fn a_swap_is_asked_answered_and_the_kept_lead_comes_back() {
        // rp's knockout and jail are read: no RP test changes them meanwhile.
        let _perks = crate::perks::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _rp = crate::rp::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        fresh();
        // An old Kerosene: no swap.
        seen(Some(Lead::Jason), false, false);
        assert_eq!(order("1"), Err("old_kerosene".into()));
        // In a car; neither lead (a model).
        seen(Some(Lead::Jason), true, true);
        assert_eq!(order("1"), Err("in_vehicle".into()));
        seen(None, false, true);
        assert_eq!(order("1"), Err("not_lead".into()));
        // Asked: Lucia, handed to Kerosene once; another meanwhile is busy.
        seen(Some(Lead::Jason), false, true);
        assert_eq!(order("7"), Ok(()));
        assert_eq!(order("8"), Err("busy".into()));
        assert!(status_keys().contains(&("lead_answer", "7:going".into())));
        assert_eq!(take_ask(), Some(Lead::Lucia));
        assert_eq!(take_ask(), None, "once");
        assert_eq!(done(true, "").as_deref(), Some("Теперь вы — Лусия."));
        seen(Some(Lead::Lucia), false, true);
        assert!(status_keys().contains(&("lead", "lucia".into())));
        assert!(status_keys().contains(&("lead_answer", "7:ok".into())));
        // Refused by Kerosene: said.
        assert_eq!(order("9"), Ok(()));
        assert_eq!(take_ask(), Some(Lead::Jason));
        assert_eq!(done(false, "Сначала выйдите из машины").as_deref(), Some("Не удалось сменить персонажа: Сначала выйдите из машины"));
        assert!(status_keys().contains(&("lead_answer", "9:error:Сначала выйдите из машины".into())));
        // The server kept Jason: swapped back once the player is out of the car.
        kept(Some(Lead::Jason));
        seen(Some(Lead::Lucia), true, true);
        assert_eq!(take_ask(), None, "in a car: later");
        seen(Some(Lead::Lucia), false, true);
        assert_eq!(take_ask(), Some(Lead::Jason));
        assert_eq!(done(true, ""), Some("Теперь вы — Джейсон.".into()));
        assert_eq!(take_ask(), None, "once an entry");
        // Kept as the one already played: nothing.
        kept(None);
        seen(Some(Lead::Jason), false, true);
        assert_eq!(take_ask(), None);
        reset();
        fresh();
    }
}
