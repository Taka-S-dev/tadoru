//! A list of candidates fed by a scan running in the background.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use nucleo::pattern::{CaseMatching, Normalization, Pattern};
use nucleo::{Config as MatchConfig, Matcher, Nucleo};

use crate::Mode;
use crate::config::Config;
use crate::scan::{self, Entry};

/// Nucleo tick budget per frame. Keeps redraws under 16 ms while a scan is running.
pub(super) const TICK_MS: u64 = 10;

/// What one frame's tick did to a list.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tick {
    /// The matches changed, or the scan finished.
    pub(super) changed: bool,
    /// Something on screen may have moved, including the spinner and the
    /// count while the list is still filling.
    pub(super) redraw: bool,
}

/// The characters of `item` that `pattern` matched, as sorted char positions,
/// for highlighting. Worked out only for the rows on screen.
pub(super) fn match_positions(
    pattern: &Pattern,
    item: &nucleo::Item<'_, Entry>,
    matcher: &mut Matcher,
    out: &mut Vec<u32>,
) {
    out.clear();
    pattern.indices(item.matcher_columns[0].slice(..), matcher, out);
    out.sort_unstable();
    out.dedup();
}

/// One mode's candidates: its matcher and the scan that feeds it.
/// Sources are created the first time a mode is shown and kept, so switching
/// back with Tab is instant.
pub(super) struct Source {
    mode: Mode,
    pub(super) matcher: Nucleo<Entry>,
    scan_done: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    /// Set when the walk stopped at the configured ceiling, so the count on
    /// screen can say the list is short rather than look complete.
    truncated: Arc<AtomicBool>,
    scanner: Option<JoinHandle<Result<Vec<u32>, String>>>,
    scan_error: Option<String>,
    /// Which row is at the top of the list. See `scroll_window`.
    pub(super) first: usize,
    /// The order the scan handed back, held until every item has reached the
    /// snapshot it indexes into.
    scanned_order: Option<Vec<u32>>,
    pub(super) selected: u32,
    query_empty: bool,
    /// Item indices in browse order (shallow paths first, then by name), built
    /// once the scan has finished. With no query nucleo lists items in the order
    /// the parallel walk found them, which is noise to a reader.
    browse_order: Option<Vec<u32>>,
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
    fn browsing(&self) -> bool {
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

    /// Moves the selection by `rows`, stopping at the top. The bottom is
    /// enforced by `clamp_selection`, as matches can still be arriving.
    pub(super) fn move_selection(&mut self, rows: isize) {
        let rows = i32::try_from(rows).unwrap_or(if rows < 0 { i32::MIN } else { i32::MAX });
        self.selected = self.selected.saturating_add_signed(rows);
    }

    pub(super) fn clamp_selection(&mut self) {
        let count = self.matcher.snapshot().matched_item_count();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    /// Moves the scan and the matcher on by one frame.
    pub(super) fn tick(&mut self) -> Tick {
        let just_finished = self.collect_scan_result();
        // A finished list needs no time budget; spending one delayed every
        // keystroke behind it.
        let busy = self.scanning();
        let status = self.matcher.tick(if busy { TICK_MS } else { 0 });
        self.refresh_browse_order();
        self.clamp_selection();
        Tick {
            changed: just_finished || status.changed,
            redraw: just_finished || status.changed || status.running || busy,
        }
    }

    /// Waits for the scan to end and the matcher to take in all it found.
    pub(super) fn settle(&mut self) {
        self.finish_scan();
        while self.matcher.tick(TICK_MS).running {}
    }

    /// Whether the scan is still feeding the list.
    pub(super) fn scanning(&self) -> bool {
        !self.scan_done.load(Ordering::Acquire)
    }

    /// Whether the scan stopped at the ceiling, leaving the list short.
    pub(super) fn truncated(&self) -> bool {
        self.truncated.load(Ordering::Acquire)
    }

    /// Why the list could not be loaded, when it could not.
    pub(super) fn scan_error(&self) -> Option<&str> {
        self.scan_error.as_deref()
    }

    /// Collect only completed workers, keeping slow history queries off the UI thread.
    /// Says whether the walk just finished, so the caller can retire the
    /// spinner and show the final count instead of leaving both mid-scan
    /// until the reader happens to press something.
    fn collect_scan_result(&mut self) -> bool {
        let finished = self
            .scanner
            .as_ref()
            .is_some_and(|handle| handle.is_finished());
        if finished {
            self.finish_scan();
        }
        finished
    }

    /// Waits for the scan to end and takes what it handed back.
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

    /// Throw the source away without making the caller wait for it. Dropping
    /// one waits for its scanner to notice the cancel flag and then frees a
    /// matcher holding every scanned path, which together cost tens of
    /// milliseconds on a large tree. Leaving a mode switch to pay that is
    /// what made switching stutter.
    pub(super) fn retire(self) {
        self.cancel.store(true, Ordering::Relaxed);
        std::thread::spawn(move || drop(self));
    }

    /// A list of `mode` whose scan has already ended, empty, and with `error`
    /// if it failed. Stands in for a history zoxide could not give.
    #[cfg(test)]
    pub(super) fn ended(mode: Mode, error: Option<&str>) -> Self {
        Self {
            mode,
            matcher: Nucleo::new(MatchConfig::DEFAULT.match_paths(), Arc::new(|| {}), None, 1),
            scan_done: Arc::new(AtomicBool::new(true)),
            cancel: Arc::new(AtomicBool::new(false)),
            truncated: Arc::new(AtomicBool::new(false)),
            scanner: None,
            scan_error: error.map(str::to_string),
            first: 0,
            scanned_order: Some(Vec::new()),
            selected: 0,
            query_empty: true,
            browse_order: None,
        }
    }

    /// Whether the list is shown in the order the walk built.
    #[cfg(test)]
    pub(super) fn in_browse_order(&self) -> bool {
        self.browse_order.is_some()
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_real_scan_hands_back_the_whole_path_it_found() {
        let root =
            crate::testing::temp_dir().join(format!("tadoru-roundtrip-{}", std::process::id()));
        let folder = root.join("outer").join("日本語 folder");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("note.txt");
        std::fs::write(&file, "x").unwrap();

        // Entries carry the name relative to the scan root, so what a mode
        // hands the shell is rebuilt rather than stored. It has to come back
        // byte for byte, including a name outside ASCII.
        let config = Config::default();
        for (mode, expected) in [(Mode::Dirs, folder.clone()), (Mode::Files, folder.clone())] {
            let mut source = Source::start(mode, &root, &config, config.scan_limit);
            source.finish_scan();
            let query = if mode == Mode::Files {
                "note.txt"
            } else {
                "日本語 folder"
            };
            source.set_query(query, false);
            while source.matcher.tick(TICK_MS).running {}
            let entry = source.selected_entry().expect("one match");
            // Files hand back the folder that holds the file.
            assert_eq!(entry.output_path(mode), expected, "{mode:?}");
        }
        crate::testing::remove_tree(&root);
    }

    #[test]
    fn typing_takes_fzf_s_marks_for_exact_start_end_and_leaving_out() {
        let root = crate::testing::temp_dir().join(format!("tadoru-exact-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a_x_b_c.txt"), "").unwrap();
        std::fs::write(root.join("abc.txt"), "").unwrap();
        std::fs::write(root.join("abc.md"), "").unwrap();
        let matched = |query: &str| {
            let mut source = Source::start(Mode::Files, &root, &Config::default(), 0);
            source.finish_scan();
            source.set_query(query, false);
            while source.matcher.tick(TICK_MS).running {}
            let snapshot = source.matcher.snapshot();
            let mut names: Vec<String> = (0..snapshot.matched_item_count())
                .filter_map(|n| snapshot.get_matched_item(n))
                .map(|item| item.data.display.clone())
                .collect();
            names.sort();
            names
        };
        // Plain letters match in order with gaps; a leading ' wants them
        // side by side, and ! leaves out what matches.
        assert_eq!(matched("abc"), ["a_x_b_c.txt", "abc.md", "abc.txt"]);
        assert_eq!(matched("'abc"), ["abc.md", "abc.txt"]);
        assert_eq!(matched("!'abc"), ["a_x_b_c.txt"]);
        // After !, the letters are taken side by side even without the '.
        assert_eq!(matched("!abc"), ["a_x_b_c.txt"]);
        // ^ holds to the start of the path and $ to its end.
        assert_eq!(matched("^a_x"), ["a_x_b_c.txt"]);
        assert_eq!(matched(".md$"), ["abc.md"]);
        // Words apart must all match.
        assert_eq!(matched("'abc txt$"), ["abc.txt"]);
        // Upper and lower case are not told apart.
        assert_eq!(matched("'ABC.MD"), ["abc.md"]);
        crate::testing::remove_tree(&root);
    }

    #[test]
    #[cfg(windows)]
    fn network_scan_finishes_with_an_error_and_no_candidates() {
        for mode in [Mode::Dirs, Mode::Files] {
            let mut source = Source::start(
                mode,
                Path::new(r"\\unreachable.invalid\share"),
                &Config::default(),
                0,
            );
            source.finish_scan();
            assert!(source.scan_error().unwrap().contains("blocked"));
            assert!(!source.scanning());
            assert_eq!(source.matcher.snapshot().item_count(), 0);
        }
    }

    /// What a scanned list costs to keep. Every mode visited keeps its own,
    /// so the total is what the reader sees in the task manager.
    #[test]
    #[ignore = "local memory measurement; set TADORU_BENCH_ROOT and run in release mode"]
    fn benchmark_memory() {
        let root = std::env::var_os("TADORU_BENCH_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap());
        let config = Config::default();
        let working_set = || -> f64 {
            let output = std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!("(Get-Process -Id {}).WorkingSet64", std::process::id()),
                ])
                .output()
                .expect("powershell");
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<f64>()
                .unwrap_or(0.0)
                / 1024.0
                / 1024.0
        };
        eprintln!("baseline_mib={:.1}", working_set());

        let ready = |mode: Mode| {
            // Sample while the walk runs, so the peak shows as well as the
            // resting size. The sort keys the walk builds live only until the
            // order is handed over, and would not show in a later reading.
            let peak = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let sampler = {
                let stop = stop.clone();
                let peak = peak.clone();
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let output = std::process::Command::new("powershell")
                            .args([
                                "-NoProfile",
                                "-Command",
                                &format!("(Get-Process -Id {}).WorkingSet64", std::process::id()),
                            ])
                            .output()
                            .expect("powershell");
                        let now: u64 = String::from_utf8_lossy(&output.stdout)
                            .trim()
                            .parse()
                            .unwrap_or(0);
                        peak.fetch_max(now, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(15));
                    }
                })
            };
            let mut source = Source::start(mode, &root, &config, config.scan_limit);
            source.finish_scan();
            while source.matcher.tick(TICK_MS).running {}
            source.refresh_browse_order();
            let count = source.matcher.snapshot().item_count();
            stop.store(true, Ordering::Relaxed);
            let _ = sampler.join();
            eprintln!(
                "after_{}_items={count} mib={:.1} peak_mib={:.1}",
                mode.label(),
                working_set(),
                peak.load(Ordering::Relaxed) as f64 / 1024.0 / 1024.0
            );
            source
        };
        let dirs = ready(Mode::Dirs);
        let files = ready(Mode::Files);
        eprintln!("both_alive_mib={:.1}", working_set());

        // What the paths themselves weigh, against what the process holds.
        let snapshot = files.matcher.snapshot();
        let mut display = 0usize;
        let mut path = 0usize;
        let mut column = 0usize;
        let mut ascii = 0usize;
        for i in 0..snapshot.item_count() {
            let Some(item) = snapshot.get_item(i) else {
                continue;
            };
            display += item.data.display.len();
            if item.data.exact_path_kept() {
                path += 1;
            }
            let text = item.matcher_columns[0].slice(..);
            column += match text {
                nucleo::Utf32Str::Ascii(bytes) => {
                    ascii += 1;
                    bytes.len()
                }
                nucleo::Utf32Str::Unicode(chars) => chars.len() * 4,
            };
        }
        let mib = |bytes: usize| bytes as f64 / 1024.0 / 1024.0;
        eprintln!(
            "files display={:.1} match_column={:.1} MiB, ascii_rows={ascii} exact_paths_kept={path}",
            mib(display),
            mib(column)
        );
        drop(dirs);
        drop(files);
        eprintln!("after_drop_mib={:.1}", working_set());
    }
}
