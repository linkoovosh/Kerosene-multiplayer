//! LinkoArts: the fiber's side of «Мои облики» (`crate::lookbook`): Modmee's look entry
//! (`MODMEE_LOOK_API`, LinkoArts' modmee_core.dll) asked to put a look on or to write out the look
//! worn. Its address is read again before each use: Modmee's core is reloaded in the game, and the
//! variable is gone meanwhile. Asked four times a second at most (Modmee: once a frame or less).

use super::*;
use crate::lookbook::{self, Ask};
use crate::uniform::{self, Do};

/// What a ticket of Modmee's is for: a look of «Мои облики» or the shift's uniform.
enum Job {
    Look(Ask),
    Uniform(Do),
}

/// The longest text taken from Modmee (its own limit).
const TEXT_MOST: usize = 256 * 1024;
const EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct LookAct {
    next: Option<Instant>,
    /// A ticket of Modmee's: what it was for, and since when.
    ticket: Option<(i32, Job, Instant)>,
    seen: Option<bool>,
}

/// Modmee's table now, when it is there and is its.
unsafe fn table() -> Option<(lookbook::WearText, lookbook::CurrentText, lookbook::Poll)> {
    let at = lookbook::address(&std::env::var("MODMEE_LOOK_API").ok()?)?;
    if !unsafe { readable(at as u64, std::mem::size_of::<lookbook::Table>()) } {
        return None;
    }
    unsafe { lookbook::table_at(at) }
}

impl LookAct {
    pub(super) unsafe fn tick(&mut self, hook: &Hook, shared: &Shared, now: Instant) {
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + EVERY);
        let api = unsafe { table() };
        if self.seen != Some(api.is_some()) {
            self.seen = Some(api.is_some());
            lookbook::api_seen(api.is_some());
            uniform::modmee_seen(api.is_some());
            log_line(hook, if api.is_some() { "looks: Modmee's look entry is there" } else { "looks: no Modmee look entry (looks are put on the mod's way)" });
        }
        if let Some(note) = uniform::take_note() {
            log_line(hook, &note);
        }
        let Some((wear, current, poll)) = api else {
            // Gone while a ticket was out: it ends as Modmee's own limit would end it.
            if let Some((_, job, _)) = self.ticket.take() {
                self.done(hook, shared, &job, -3, None);
            }
            return;
        };
        if let Some((ticket, job, since)) = self.ticket.take() {
            let state = unsafe { poll(ticket, std::ptr::null_mut(), 0, std::ptr::null_mut()) };
            if state == 0 && now < since + lookbook::WEAR_WAIT {
                self.ticket = Some((ticket, job, since));
                return;
            }
            // Taken (a non-null `len`), with its text when it was one.
            let reads = matches!(job, Job::Look(Ask::Current { .. }) | Job::Uniform(Do::Read(_)));
            let mut buf = vec![0u8; if reads { TEXT_MOST } else { 0 }];
            let mut len = 0u32;
            let taken = unsafe { poll(ticket, buf.as_mut_ptr(), buf.len() as u32, &mut len) };
            let state = if state == 0 { -3 } else { taken };
            let text = (state == 1 && (len as usize) <= buf.len()).then(|| String::from_utf8_lossy(&buf[..len as usize]).into_owned());
            self.done(hook, shared, &job, state, text);
            return;
        }
        // «Мои облики» first; then the shift's uniform (`crate::uniform`).
        let rp = crate::rp::is_rp() && crate::rp::has_char();
        let job = match lookbook::take_ask() {
            Some(ask) => Job::Look(ask),
            None => match uniform::take_dress().or_else(|| uniform::step(crate::lead::now(), true, uniform_turn(shared, now), rp, now)) {
                Some(step) => Job::Uniform(step),
                None => return,
            },
        };
        let ticket = match &job {
            Job::Look(Ask::Wear { who, text }) => unsafe { wear(*who, text.as_ptr(), text.len() as u32) },
            Job::Look(Ask::Current { who }) => unsafe { current(*who) },
            Job::Uniform(Do::Wear(lead, text)) => unsafe { wear(lookbook::who(*lead), text.as_ptr(), text.len() as u32) },
            Job::Uniform(Do::Read(lead)) => unsafe { current(lookbook::who(*lead)) },
        };
        if ticket > 0 {
            self.ticket = Some((ticket, job, now));
        } else {
            self.done(hook, shared, &job, ticket, None);
        }
    }

    fn done(&mut self, hook: &Hook, shared: &Shared, job: &Job, state: i32, text: Option<String>) {
        let ask = match job {
            Job::Look(ask) => ask,
            Job::Uniform(Do::Read(_)) => {
                log_line(hook, &format!("uniform: the look worn kept: {}", text.as_ref().map_or(format!("none ({state})"), |t| format!("{} bytes", t.len()))));
                uniform::read(text);
                return;
            }
            Job::Uniform(Do::Wear(_, look)) => {
                log_line(hook, &format!("uniform: Modmee {} the look ({} bytes)", if state == 1 { "put on" } else { "did not put on" }, look.len()));
                uniform::worn(state == 1);
                return;
            }
        };
        match ask {
            Ask::Wear { text: look, .. } => {
                log_line(hook, &format!("looks: Modmee {} the look ({} bytes)", if state == 1 { "put on" } else { "did not put on" }, look.len()));
                let result = if state == 1 { Ok(()) } else { Err(state) };
                // Not put on by Modmee: the character, the mod's way.
                if let Some(character) = lookbook::worn(result) {
                    let look = crate::account::Look::parse(&character);
                    if !look.is_empty() {
                        shared.set_restore(&look);
                    }
                }
            }
            Ask::Current { .. } => {
                log_line(hook, &format!("looks: Modmee's text of the look worn: {}", text.as_ref().map_or(format!("none ({state})"), |t| format!("{} bytes", t.len()))));
                lookbook::current(text);
            }
        }
    }
}
