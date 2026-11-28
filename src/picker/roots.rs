//! Where the search has started from, to go back and forth through.
//!
//! Leaving browse hands its location to the search modes, which is what makes
//! browsing to a folder and then searching it one gesture. Wandering first and
//! leaving second moved the search somewhere nobody chose, with no way back
//! except to browse there again.

use std::path::PathBuf;

/// How many steps back the history keeps, as in browse.
const LIMIT: usize = 100;

/// A place the search has started from, with what had been typed there.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Visit {
    pub(super) root: PathBuf,
    pub(super) query: String,
}

#[derive(Default)]
pub(super) struct RootHistory {
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

impl RootHistory {
    /// Remembers the place being left for somewhere new. Going somewhere new
    /// ends the trail forward, as it does in browse.
    pub(super) fn leave(&mut self, visit: Visit) {
        if self.back.len() == LIMIT {
            self.back.remove(0);
        }
        self.back.push(visit);
        self.forward.clear();
    }

    /// Steps back or forward from `here`, which is kept for the way back.
    /// None when there is nothing that way, and `here` is dropped.
    pub(super) fn step(&mut self, forward: bool, here: Visit) -> Option<Visit> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let visit = from.pop()?;
        to.push(here);
        Some(visit)
    }

    pub(super) fn can_step(&self, forward: bool) -> bool {
        if forward {
            !self.forward.is_empty()
        } else {
            !self.back.is_empty()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(root: &str) -> Visit {
        Visit {
            root: root.into(),
            query: format!("typed at {root}"),
        }
    }

    #[test]
    fn steps_go_back_and_forward_and_a_new_place_ends_the_trail_forward() {
        let mut history = RootHistory::default();
        assert!(!history.can_step(false));
        assert_eq!(history.step(false, at("a")), None);

        history.leave(at("a"));
        history.leave(at("b"));
        assert_eq!(history.step(false, at("c")), Some(at("b")));
        assert!(history.can_step(true));
        assert_eq!(history.step(true, at("b")), Some(at("c")));

        history.step(false, at("c"));
        history.leave(at("b"));
        assert!(!history.can_step(true));
    }

    #[test]
    fn the_oldest_place_goes_once_the_history_is_full() {
        let mut history = RootHistory::default();
        for n in 0..=LIMIT {
            history.leave(at(&n.to_string()));
        }
        let mut oldest = None;
        while let Some(visit) = history.step(false, at("here")) {
            oldest = Some(visit);
        }
        assert_eq!(oldest, Some(at("1")));
    }
}
