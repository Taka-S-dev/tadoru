//! A list of candidates fed by a scan running in the background.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use nucleo::pattern::{CaseMatching, Normalization};
use nucleo::{Config as MatchConfig, Nucleo};

use crate::Mode;
use crate::config::Config;
use crate::scan::{self, Entry};

/// One mode's candidates: its matcher and the scan that feeds it.
/// Sources are created the first time a mode is shown and kept, so switching
/// back with Tab is instant.
pub(super) struct Source {
    pub(super) mode: Mode,
    pub(super) matcher: Nucleo<Entry>,
    pub(super) scan_done: Arc<AtomicBool>,
    pub(super) cancel: Arc<AtomicBool>,
    /// Set when the walk stopped at the configured ceiling, so the count on
    /// screen can say the list is short rather than look complete.
    pub(super) truncated: Arc<AtomicBool>,
    pub(super) scanner: Option<JoinHandle<Result<Vec<u32>, String>>>,
    pub(super) scan_error: Option<String>,
    /// Which row is at the top of the list. See `scroll_window`.
    pub(super) first: usize,
    /// The order the scan handed back, held until every item has reached the
    /// snapshot it indexes into.
    pub(super) scanned_order: Option<Vec<u32>>,
    pub(super) selected: u32,
    pub(super) query_empty: bool,
    /// Item indices in browse order (shallow paths first, then by name), built
    /// once the scan has finished. With no query nucleo lists items in the order
    /// the parallel walk found them, which is noise to a reader.
    pub(super) browse_order: Option<Vec<u32>>,
}

impl Source {
    /// `limit` is the ceiling for this scan alone, so a reader who asked for
    /// the rest of a folder gets it without editing a file and starting over.
    pub(super) fn start(mode: Mode, root: &Path, config: &Config, limit: usize) -> Self {
        let matcher = Nucleo::new(MatchConfig::DEFAULT.match_paths(), Arc::new(|| {}), None, 1);
        let scan_done = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let truncated = Arc::new(AtomicBool::new(false));
        let scanner = scan::spawn(
            root.to_path_buf(),
            mode,
            &config.exclude,
            limit,
            matcher.injector(),
            scan::Signals {
                done: scan_done.clone(),
                cancel: cancel.clone(),
                truncated: truncated.clone(),
            },
        );
        Self {
            mode,
            matcher,
            scan_done,
            cancel,
            truncated,
            scanner: Some(scanner),
            scan_error: None,
            first: 0,
            selected: 0,
            query_empty: true,
            browse_order: None,
            scanned_order: None,
        }
    }

    /// Browse order applies to scanned modes with an empty query. zoxide's own
    /// order (by score) is the point of recent mode, so it is left alone.
    pub(super) fn browsing(&self) -> bool {
        self.query_empty && !matches!(self.mode, Mode::Recent | Mode::Favorites)
    }

    /// Takes the order the scan built, once every item it names has reached
    /// the snapshot. The order itself is produced by the walk, so nothing is
    /// sorted here.
    pub(super) fn refresh_browse_order(&mut self) {
        if matches!(self.mode, Mode::Recent | Mode::Favorites)
            || self.browse_order.is_some()
            || self.scanned_order.is_none()
            || !self.scan_done.load(Ordering::Acquire)
        {
            return;
        }
        let snapshot = self.matcher.snapshot();
        if snapshot.item_count() != self.matcher.injector().injected_items() {
            return;
        }
        self.browse_order = self.scanned_order.take();
    }

    /// The nth row as shown: browse order when browsing, nucleo's ranking otherwise.
    pub(super) fn visible(&self, n: u32) -> Option<nucleo::Item<'_, Entry>> {
        let snapshot = self.matcher.snapshot();
        match (&self.browse_order, self.browsing()) {
            (Some(order), true) => snapshot.get_item(*order.get(n as usize)?),
            _ => snapshot.get_matched_item(n),
        }
    }

    pub(super) fn set_query(&mut self, query: &str, append: bool) {
        self.matcher
            .pattern
            .reparse(0, query, CaseMatching::Ignore, Normalization::Smart, append);
        self.query_empty = query.is_empty();
        self.selected = 0;
    }

    pub(super) fn selected_entry(&self) -> Option<Entry> {
        Some(self.visible(self.selected)?.data.clone())
    }

    pub(super) fn clamp_selection(&mut self) {
        let count = self.matcher.snapshot().matched_item_count();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    /// Collect only completed workers, keeping slow history queries off the UI thread.
    /// Says whether the walk just finished, so the caller can retire the
    /// spinner and show the final count instead of leaving both mid-scan
    /// until the reader happens to press something.
    pub(super) fn collect_scan_result(&mut self) -> bool {
        let finished = self
            .scanner
            .as_ref()
            .is_some_and(|handle| handle.is_finished());
        if finished {
            self.finish_scan();
        }
        finished
    }

    pub(super) fn finish_scan(&mut self) {
        if let Some(handle) = self.scanner.take() {
            match handle
                .join()
                .unwrap_or_else(|_| Err("scan thread panicked".into()))
            {
                Ok(order) => self.scanned_order = Some(order),
                Err(error) => self.scan_error = Some(error),
            }
            self.scan_done.store(true, Ordering::Release);
        }
    }
}

impl Source {
    /// Throw the source away without making the caller wait for it. Dropping
    /// one waits for its scanner to notice the cancel flag and then frees a
    /// matcher holding every scanned path, which together cost tens of
    /// milliseconds on a large tree. Leaving a mode switch to pay that is
    /// what made switching stutter.
    pub(super) fn retire(self) {
        self.cancel.store(true, Ordering::Relaxed);
        std::thread::spawn(move || drop(self));
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(handle) = self.scanner.take() {
            let _ = handle.join();
        }
    }
}
