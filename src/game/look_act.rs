//! LinkoArts: the fiber's side of «Мои облики» (`crate::lookbook`): Modmee's look entry
//! (`MODMEE_LOOK_API`, LinkoArts' modmee_core.dll) asked to put a look on or to write out the look
//! worn. Its address is read again before each use: Modmee's core is reloaded in the game, and the
//! variable is gone meanwhile. Asked four times a second at most (Modmee: once a frame or less).

use super::*;
use crate::lookbook::{self, Ask};

/// The longest text taken from Modmee (its own limit).
const TEXT_MOST: usize = 256 * 1024;
const EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct LookAct {
    next: Option<Instant>,
    /// A ticket of Modmee's: what it was for, and since when.
    ticket: Option<(i32, Ask, Instant)>,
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
            log_line(hook, if api.is_some() { "looks: Modmee's look entry is there" } else { "looks: no Modmee look entry (looks are put on the mod's way)" });
        }
        let Some((wear, current, poll)) = api else {
            // Gone while a ticket was out: it ends as Modmee's own limit would end it.
            if let Some((_, ask, _)) = self.ticket.take() {
                self.done(hook, shared, &ask, -3, None);
            }
            return;
        };
        if let Some((ticket, ask, since)) = self.ticket.take() {
            let state = unsafe { poll(ticket, std::ptr::null_mut(), 0, std::ptr::null_mut()) };
            if state == 0 && now < since + lookbook::WEAR_WAIT {
                self.ticket = Some((ticket, ask, since));
                return;
            }
            // Taken (a non-null `len`), with its text when it was one.
            let mut buf = vec![0u8; if matches!(ask, Ask::Current { .. }) { TEXT_MOST } else { 0 }];
            let mut len = 0u32;
            let taken = unsafe { poll(ticket, buf.as_mut_ptr(), buf.len() as u32, &mut len) };
            let state = if state == 0 { -3 } else { taken };
            let text = (state == 1 && (len as usize) <= buf.len()).then(|| String::from_utf8_lossy(&buf[..len as usize]).into_owned());
            self.done(hook, shared, &ask, state, text);
            return;
        }
        let Some(ask) = lookbook::take_ask() else { return };
        let ticket = match &ask {
            Ask::Wear { who, text } => unsafe { wear(*who, text.as_ptr(), text.len() as u32) },
            Ask::Current { who } => unsafe { current(*who) },
        };
        if ticket > 0 {
            self.ticket = Some((ticket, ask, now));
        } else {
            self.done(hook, shared, &ask, ticket, None);
        }
    }

    fn done(&mut self, hook: &Hook, shared: &Shared, ask: &Ask, state: i32, text: Option<String>) {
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
