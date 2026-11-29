//! A list of candidates fed by a scan running in the background.

use std::cmp::Reverse;
use std::path::{MAIN_SEPARATOR, Path};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use nucleo::pattern::{Atom, CaseMatching, Normalization, Pattern};
use nucleo::{Config as MatchConfig, Matcher, Nucleo, Snapshot, Utf32Str};

use crate::Mode;
use crate::config::Config;
use crate::scan::{self, Entry};

/// Nucleo tick budget per frame. Keeps redraws under 16 ms while a scan is running.
pub(super) const TICK_MS: u64 = 10;

/// Rows at the top of a search put in a fixed order, a few screens' worth.
/// Below them nucleo's ranking is shown as it is: only the top is read, and
/// sorting every match on every keystroke would cost a frame on a big tree.
const ORDERED_ROWS: usize = 200;
/// How far the ordered rows reach when the matches around the 200th row all
/// score the same. Taking the whole run of equal scores keeps which rows make
/// it into the top from depending on the order the walk found them in.
const ORDERED_ROWS_MAX: usize = 2_000;
/// How far down a moved selection is looked for when the list changes.
const ANCHOR_ROWS: u32 = 1_000;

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
    /// The order the rows are shown in, for the snapshot it was built from.
    view: Option<View>,
    /// Scores rows for `view`, apart from the matcher that highlights them.
    scorer: Matcher,
    /// The row the reader moved the selection to, by its `display`, so the
    /// selection stays on it while matches keep arriving above it. Dropped
    /// when the query changes.
    anchor: Option<String>,
}

/// The rows of one snapshot in the order they are shown.
struct View {
    key: ViewKey,
    order: Order,
}

/// What tells snapshots apart: the items only grow, and the matches follow
/// the pattern, so the counts and the pattern together say whether a view
/// still fits the snapshot.
struct ViewKey {
    items: u32,
    matched: u32,
    atoms: Vec<Atom>,
}

impl ViewKey {
    fn of(snapshot: &Snapshot<Entry>) -> Self {
        Self {
            items: snapshot.item_count(),
            matched: snapshot.matched_item_count(),
            atoms: snapshot.pattern().column_pattern(0).atoms.clone(),
        }
    }

    /// Whether this is the key of `snapshot`, without copying its pattern.
    fn fits(&self, snapshot: &Snapshot<Entry>) -> bool {
        self.items == snapshot.item_count()
            && self.matched == snapshot.matched_item_count()
            && self.atoms == snapshot.pattern().column_pattern(0).atoms
    }
}

enum Order {
    /// Nucleo's ranking as it is.
    Ranked,
    /// Row `r` shows nucleo's match `rows[r]`; the rows past the end of
    /// `rows` are nucleo's own.
    Top(Vec<u32>),
    /// Every row, by item index, in the order the items arrived.
    Items(Vec<u32>),
}

fn is_separator(c: char) -> bool {
    c == MAIN_SEPARATOR || c == '/'
}

/// Whether `pattern` matches the last segment of `path` on its own, rather
/// than only by reaching into the folders above it. A trailing separator is
/// not a segment.
fn matches_last_segment(pattern: &Pattern, path: Utf32Str<'_>, scorer: &mut Matcher) -> bool {
    let mut end = path.len();
    while end > 0 && is_separator(path.get(end as u32 - 1)) {
        end -= 1;
    }
    let start = (0..end)
        .rev()
        .find(|&i| is_separator(path.get(i as u32)))
        .map_or(0, |i| i + 1);
    if start == 0 && end == path.len() {
        return true;
    }
    pattern.score(path.slice(start..end), scorer).is_some()
}

/// The top of a dirs or files search in a fixed order: matches in the last
/// segment first, then by score, then shallow paths first, then by path
/// ignoring case. Which rows are taken depends on score alone, so the same
/// query over the same tree shows the same rows in the same order, however
/// the walk's threads happened to hand them in.
fn top_order(snapshot: &Snapshot<Entry>, scorer: &mut Matcher) -> Vec<u32> {
    let pattern = snapshot.pattern().column_pattern(0);
    let typed = !pattern.atoms.is_empty();
    let matched = snapshot.matched_item_count().min(ORDERED_ROWS_MAX as u32);
    let mut boundary = None;
    let mut rows = Vec::new();
    for n in 0..matched {
        let Some(item) = snapshot.get_matched_item(n) else {
            break;
        };
        let text = item.matcher_columns[0].slice(..);
        let score = pattern.score(text, scorer).unwrap_or(0);
        // Past the first screens, only the rest of a run of equal scores.
        match boundary {
            Some(last) if n as usize >= ORDERED_ROWS && score != last => break,
            _ => boundary = Some(score),
        }
        let display = item.data.display.as_str();
        let ancestors_only = typed && !matches_last_segment(pattern, text, scorer);
        let depth = display.chars().filter(|&c| is_separator(c)).count();
        let key = (
            ancestors_only,
            Reverse(score),
            depth,
            display.to_lowercase(),
            display,
        );
        rows.push((key, n));
    }
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter().map(|(_, n)| n).collect()
}

/// Recent places in the order of the history, filtered by the query: the
/// places whose last segment matches first, those matched only through the
/// folders above them after.
fn history_order(snapshot: &Snapshot<Entry>, scorer: &mut Matcher) -> Vec<u32> {
    let pattern = snapshot.pattern().column_pattern(0);
    let typed = !pattern.atoms.is_empty();
    let mut first = Vec::new();
    let mut later = Vec::new();
    for index in 0..snapshot.item_count() {
        let Some(item) = snapshot.get_item(index) else {
            continue;
        };
        let text = item.matcher_columns[0].slice(..);
        if !typed {
            first.push(index);
        } else if pattern.score(text, scorer).is_some() {
            if matches_last_segment(pattern, text, scorer) {
                first.push(index);
            } else {
                later.push(index);
            }
        }
    }
    first.append(&mut later);
    first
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
            view: None,
            scorer: Matcher::new(MatchConfig::DEFAULT.match_paths()),
            anchor: None,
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
    /// Says whether the rows on screen changed order.
    pub(super) fn refresh_browse_order(&mut self) -> bool {
        if matches!(self.mode, Mode::Recent | Mode::Favorites)
            || self.browse_order.is_some()
            || self.scanned_order.is_none()
            || !self.scan_done.load(Ordering::Acquire)
        {
            return false;
        }
        let snapshot = self.matcher.snapshot();
        if snapshot.item_count() != self.matcher.injector().injected_items() {
            return false;
        }
        self.browse_order = self.scanned_order.take();
        self.browsing()
    }

    /// The nth row as shown: browse order when browsing, otherwise the order
    /// `refresh_view` built. Everything that reads rows (drawing, the
    /// selection, Enter, clicks, the preview) goes through here, so a row
    /// number names the same item to all of them.
    pub(super) fn visible(&self, n: u32) -> Option<nucleo::Item<'_, Entry>> {
        let snapshot = self.matcher.snapshot();
        if let (Some(order), true) = (&self.browse_order, self.browsing()) {
            return snapshot.get_item(*order.get(n as usize)?);
        }
        match self.order() {
            Some(Order::Top(rows)) => {
                snapshot.get_matched_item(rows.get(n as usize).copied().unwrap_or(n))
            }
            Some(Order::Items(items)) => snapshot.get_item(*items.get(n as usize)?),
            Some(Order::Ranked) | None => snapshot.get_matched_item(n),
        }
    }

    /// How many rows there are.
    pub(super) fn count(&self) -> u32 {
        match self.order() {
            Some(Order::Items(items)) => items.len() as u32,
            _ => self.matcher.snapshot().matched_item_count(),
        }
    }

    /// The order of the rows, while it still fits the snapshot. One that
    /// does not, as after the matcher was ticked from outside `tick`, is not
    /// used: the rows are nucleo's ranking until it is built again.
    fn order(&self) -> Option<&Order> {
        let view = self.view.as_ref()?;
        view.key
            .fits(self.matcher.snapshot())
            .then_some(&view.order)
    }

    /// Builds the order of the rows again if the snapshot has changed since
    /// it was built. Says whether it did.
    pub(super) fn refresh_view(&mut self) -> bool {
        let snapshot = self.matcher.snapshot();
        if self
            .view
            .as_ref()
            .is_some_and(|view| view.key.fits(snapshot))
        {
            return false;
        }
        let key = ViewKey::of(snapshot);
        let order = match self.mode {
            Mode::Dirs | Mode::Files => Order::Top(top_order(snapshot, &mut self.scorer)),
            Mode::Recent => Order::Items(history_order(snapshot, &mut self.scorer)),
            // Favorites keep the order they have, and the tree's search
            // builds a tree of its own from the matches.
            Mode::Favorites | Mode::Browse => Order::Ranked,
        };
        self.view = Some(View { key, order });
        true
    }

    /// Puts the selection back on the item the reader moved it to, when that
    /// item is still near the top.
    fn follow_anchor(&mut self) {
        let Some(anchor) = self.anchor.as_deref() else {
            return;
        };
        let found = (0..self.count().min(ANCHOR_ROWS)).find(|&n| {
            self.visible(n)
                .is_some_and(|item| item.data.display == anchor)
        });
        if let Some(row) = found {
            self.selected = row;
        }
    }

    /// Brings the order of the rows up to date with the snapshot, keeping
    /// the selection on the item it was moved to. Says whether the rows
    /// changed order.
    fn reorder(&mut self) -> bool {
        // Both are asked, so neither is left for a later frame.
        let browse = self.refresh_browse_order();
        let view = self.refresh_view();
        if browse || view {
            self.follow_anchor();
        }
        self.clamp_selection();
        browse || view
    }

    pub(super) fn set_query(&mut self, query: &str, append: bool) {
        self.matcher
            .pattern
            .reparse(0, query, CaseMatching::Ignore, Normalization::Smart, append);
        self.query_empty = query.is_empty();
        self.selected = 0;
        self.anchor = None;
    }

    pub(super) fn selected_entry(&self) -> Option<Entry> {
        Some(self.visible(self.selected)?.data.clone())
    }

    /// Moves the selection by `rows`, stopping at either end.
    pub(super) fn move_selection(&mut self, rows: isize) {
        let rows = i32::try_from(rows).unwrap_or(if rows < 0 { i32::MIN } else { i32::MAX });
        self.select(self.selected.saturating_add_signed(rows));
    }

    /// Selects `row` as the reader chose it, by key, wheel or click. The
    /// selection then stays on that item while the rows move under it.
    pub(super) fn select(&mut self, row: u32) {
        self.selected = row;
        self.clamp_selection();
        self.anchor = self
            .visible(self.selected)
            .map(|item| item.data.display.clone());
    }

    pub(super) fn clamp_selection(&mut self) {
        let count = self.count();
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
        let changed = self.reorder() || just_finished || status.changed;
        Tick {
            changed,
            redraw: changed || status.running || busy,
        }
    }

    /// Waits for the scan to end and the matcher to take in all it found.
    pub(super) fn settle(&mut self) {
        self.finish_scan();
        while self.matcher.tick(TICK_MS).running {}
        self.reorder();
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
            view: None,
            scorer: Matcher::new(MatchConfig::DEFAULT.match_paths()),
            anchor: None,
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

    /// A list whose scan is still running, fed by hand.
    fn filling(mode: Mode) -> Source {
        let mut source = Source::ended(mode, None);
        source.scan_done.store(false, Ordering::Release);
        source.scanned_order = None;
        source
    }

    fn feed(source: &Source, paths: &[&str]) {
        let injector = source.matcher.injector();
        for path in paths {
            injector.push(Entry::absolute(PathBuf::from(path)), |item, cols| {
                cols[0] = item.display.as_str().into()
            });
        }
    }

    /// Ticks until the matcher has taken in everything fed so far.
    fn catch_up(source: &mut Source) {
        while source.matcher.tick(TICK_MS).running {}
        source.tick();
    }

    fn rows(source: &Source) -> Vec<String> {
        (0..source.count())
            .filter_map(|n| source.visible(n))
            .map(|item| item.data.display.clone())
            .collect()
    }

    fn selected(source: &Source) -> String {
        source.selected_entry().expect("a row").display
    }

    const TIED: [&str; 9] = [
        "lib/src/main",
        "b/src",
        "a/src",
        "src",
        "c/d/src",
        "B/Src",
        "srcs",
        "x/y",
        "tools/src-gen",
    ];

    #[test]
    fn the_same_query_lists_the_same_rows_whatever_order_they_arrived_in() {
        let mut orders: Vec<Vec<&str>> = vec![TIED.to_vec()];
        orders.push(TIED.iter().rev().copied().collect());
        let mut rotated = TIED.to_vec();
        rotated.rotate_left(4);
        orders.push(rotated);

        let mut seen = Vec::new();
        for order in &orders {
            let mut source = filling(Mode::Dirs);
            source.set_query("src", false);
            feed(&source, order);
            catch_up(&mut source);
            seen.push(rows(&source));
        }
        assert_eq!(seen[0], seen[1]);
        assert_eq!(seen[0], seen[2]);
        let shown = &seen[0];
        // A folder named for the query comes before a path that matches it
        // only through a folder above, and among equal scores the shallower
        // path, then the path ignoring case, comes first.
        assert_eq!(shown.last().unwrap(), "lib/src/main", "{shown:?}");
        let at = |path: &str| shown.iter().position(|row| row == path).unwrap();
        assert!(at("src") < at("a/src"), "{shown:?}");
        assert!(at("a/src") < at("b/src"), "{shown:?}");
        assert!(at("a/src") < at("B/Src"), "{shown:?}");
        assert!(at("b/src") < at("c/d/src"), "{shown:?}");
        assert!(!shown.contains(&"x/y".to_string()));
    }

    #[test]
    fn a_moved_selection_stays_on_its_item_while_better_matches_arrive() {
        let mut source = filling(Mode::Dirs);
        source.set_query("src", false);
        feed(&source, &["a/b/src", "a/c/src", "a/d/src"]);
        catch_up(&mut source);
        source.move_selection(1);
        let chosen = selected(&source);
        assert_eq!(chosen, "a/c/src");

        // Shallower matches land above it; the highlight follows the item,
        // not the row number.
        feed(&source, &["src", "x/src", "y/src"]);
        catch_up(&mut source);
        assert_eq!(rows(&source)[0], "src");
        assert_eq!(selected(&source), chosen);
        assert_eq!(source.selected, 4);

        // A new query starts again from the best match.
        source.set_query("sr", false);
        catch_up(&mut source);
        assert_eq!(source.selected, 0);
        assert_eq!(selected(&source), "src");
        feed(&source, &["sr"]);
        catch_up(&mut source);
        assert_eq!(selected(&source), "sr", "nothing chosen: the best row");
    }

    #[test]
    fn an_unmoved_selection_stays_on_the_best_row() {
        let mut source = filling(Mode::Files);
        source.set_query("note", false);
        feed(&source, &["deep/er/note"]);
        catch_up(&mut source);
        feed(&source, &["note"]);
        catch_up(&mut source);
        assert_eq!(selected(&source), "note");
    }

    #[test]
    fn recent_keeps_the_history_order_with_last_segment_matches_first() {
        let mut source = filling(Mode::Recent);
        feed(
            &source,
            &[
                "C:/w/proj/inner",
                "C:/w/other",
                "C:/b/proj",
                "C:/a/project",
                "C:/w/proj",
            ],
        );
        catch_up(&mut source);
        // Nothing typed: the history as it is.
        assert_eq!(rows(&source)[0], "C:/w/proj/inner");
        assert_eq!(rows(&source).len(), 5);

        source.set_query("proj", false);
        catch_up(&mut source);
        assert_eq!(
            rows(&source),
            ["C:/b/proj", "C:/a/project", "C:/w/proj", "C:/w/proj/inner"]
        );
        assert_eq!(source.count(), 4);
    }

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
