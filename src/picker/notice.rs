//! The message on the bottom border, in place of the key hints.

use std::time::{Duration, Instant};

/// How long a confirmation stays before retiring itself.
const LINGER: Duration = Duration::from_secs(3);

/// Whether a message reports something done or something that did not happen.
/// A failure is drawn apart from a confirmation, so it is read rather than
/// taken for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Info,
    Problem,
}

/// One message at a time. A new one replaces the last, and the next key
/// clears it.
#[derive(Default)]
pub(super) struct Notice {
    message: Option<(String, Tone)>,
    /// When the message goes quiet on its own. Confirmations say something
    /// that already finished, so they go quiet; failures wait to be read.
    until: Option<Instant>,
}

impl Notice {
    /// A message that stays until the next action replaces it.
    pub(super) fn info(&mut self, text: String) {
        self.show(text, Tone::Info, None);
    }

    /// Something the reader asked for that did not happen. It stays, since
    /// it has to be acted on.
    pub(super) fn problem(&mut self, text: String) {
        self.show(text, Tone::Problem, None);
    }

    /// A confirmation that goes quiet on its own.
    pub(super) fn flash(&mut self, text: String) {
        self.show(text, Tone::Info, Some(Instant::now() + LINGER));
    }

    pub(super) fn clear(&mut self) {
        self.message = None;
        self.until = None;
    }

    /// Retires a confirmation once its time is up. Says whether it did, so the
    /// caller knows the screen needs redrawing.
    pub(super) fn expire(&mut self) -> bool {
        let due = self.until.is_some_and(|until| Instant::now() >= until);
        if due {
            self.clear();
        }
        due
    }

    pub(super) fn text(&self) -> Option<&str> {
        self.message.as_ref().map(|(text, _)| text.as_str())
    }

    pub(super) fn tone(&self) -> Option<Tone> {
        self.message.as_ref().map(|&(_, tone)| tone)
    }

    /// Whether the message will go quiet on its own.
    #[cfg(test)]
    pub(super) fn fades(&self) -> bool {
        self.until.is_some()
    }

    fn show(&mut self, text: String, tone: Tone, until: Option<Instant>) {
        self.message = Some((text, tone));
        self.until = until;
    }

    /// Makes a fading message due, so a test need not wait for it.
    #[cfg(test)]
    pub(super) fn age(&mut self) {
        if self.until.is_some() {
            self.until = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confirmation_fades_and_a_failure_waits_to_be_read() {
        let mut notice = Notice::default();
        notice.flash("Opened: report.xlsx".into());
        assert!(notice.fades());
        assert!(!notice.expire(), "it should not vanish immediately");
        notice.age();
        assert!(notice.expire());
        assert_eq!(notice.text(), None);

        notice.problem("Cannot open report.xlsx: missing".into());
        assert_eq!(notice.tone(), Some(Tone::Problem));
        assert!(!notice.fades(), "a failure must not time out");
        notice.age();
        assert!(!notice.expire());
        assert!(notice.text().is_some());
    }
}
