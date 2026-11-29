//! The picker: one screen that searches below a folder, browses it a level
//! at a time, and lists the places kept for going back to.

mod event_loop;
mod header;
mod input;
mod mouse;
mod notice;
mod pin;
mod places;
mod preview;
mod render;
mod roots;
mod source;
mod terminal;
mod tree_view;

use std::path::{Path, PathBuf};

use nucleo::{Config as MatchConfig, Matcher};

use self::header::Tab;
use self::mouse::{Clicks, Hits};
use self::notice::Notice;
use self::roots::{RootHistory, Visit};
use self::source::Source;
use self::tree_view::TreeView;
use crate::browse::Browser;
use crate::config::Config;
use crate::scan::Entry;
use crate::{Mode, PickArgs};

type Error = Box<dyn std::error::Error>;

const MODE_ORDER: [Mode; 5] = [
    Mode::Dirs,
    Mode::Files,
    Mode::Recent,
    Mode::Favorites,
    Mode::Browse,
];

struct Picker {
    /// One per candidate source; the browse slot stays empty.
    sources: [Option<Source>; MODE_ORDER.len()],
    /// State of browse mode, created when the mode is first shown.
    browser: Option<Browser>,
    /// Browse drawn as a tree, and the search typed into it.
    tree_view: TreeView,
    /// The scan root browse was last lined up with.
    ///
    /// Browse keeps where it was, so flipping between it and a search stays
    /// where the reader left off. Once the search itself moves elsewhere the
    /// two are about different folders, and coming back to browse landed on
    /// whatever it had been looking at before, unrelated to the search.
    browser_root: PathBuf,
    /// The search Tab returns to from browse: the last mode used that is not
    /// browse. The one a picker opened in, so `cf` goes back to files.
    search_mode: Mode,
    /// Set once the reader asks for a list that stopped at the ceiling to be
    /// collected in full. Scans started afterwards ignore `scan_limit`.
    unlimited: bool,
    /// Where the search started before, and where it was on the way back.
    roots: RootHistory,
    mode: Mode,
    query: String,
    root: PathBuf,
    config: Config,
    /// Recomputes match positions for the visible rows only.
    highlighter: Matcher,
    /// The folder listed on the right, read on a thread of its own.
    preview: preview::Preview,
    /// Drives the spinner.
    frame_count: u32,
    /// The message on the bottom border.
    notice: Notice,
    pinned: crate::favorites::Index,
    menu: Option<crate::action_menu::Menu>,
    /// The folder whose favorite is being named, and the name typed so far,
    /// while the name prompt is open.
    naming: Option<(PathBuf, String)>,
    /// The panel of keys that Ctrl-Space or F1 opens.
    keys: Option<crate::key_menu::KeyMenu>,
    /// The list of places open over the screen, recent or favorites, and
    /// what is typed into it. Its source is the one kept for that mode.
    places: Option<Mode>,
    places_query: String,
    /// What the last frame put on screen that can be clicked.
    hits: Hits,
    clicks: Clicks,
    /// What follows an action run from the menu, for actions that do not
    /// say themselves. Set by --after-action and switched with Ctrl-X.
    after_action: crate::actions::Then,
    /// The folder handed to the shell when an action ended the run with cd.
    after_cd: Option<PathBuf>,
    /// When Backspace last deleted a letter, or was swallowed on the empty
    /// filter soon after. While that is recent, Backspace does not go up.
    last_erase: Option<std::time::Instant>,
}

/// The buttons drawn at the head of the header, mirroring the history keys
/// (Ctrl or Alt with the arrows) and Left, so the same moves are reachable
/// without the keyboard.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Nav {
    Back,
    Forward,
    Up,
}

impl Nav {
    /// Glyph and the width it is drawn in, padding included.
    const BUTTONS: [(Nav, &'static str); 3] =
        [(Nav::Back, " ◀ "), (Nav::Forward, " ▶ "), (Nav::Up, " ▲ ")];
    const WIDTH: u16 = 3;
}

/// What a key leaves the picker to do.
enum Outcome {
    Continue,
    /// Enter: hand the selection to the shell.
    Accept,
    Cancel,
    /// Run an action from the menu on a path.
    Execute(Box<(crate::actions::Action, PathBuf)>),
}

/// `problem` is something asked for on the command line that could not be
/// done, said on the screen rather than refusing to open it.
pub fn run(
    args: PickArgs,
    root: PathBuf,
    config: Config,
    problem: Option<String>,
) -> Result<Option<PathBuf>, Error> {
    let (mode, refused) = opening_screen(args.mode, &root);
    let mut picker = Picker::new(root, mode, config);
    picker.search_mode = first_search(args.mode);
    picker.after_action = args.after_action;
    picker.reload_pinned();
    if let Some(reason) = refused {
        picker.notice.info(reason);
    }
    if let Some(problem) = problem {
        picker.notice.problem(problem);
    }
    picker.set_query(&args.query);

    if args.select_1 && args.mode != Mode::Browse {
        let source = picker.source();
        source.settle();
        if let Some(error) = source.scan_error() {
            return Err(error.into());
        }
        if source.count() == 0 {
            return Ok(None);
        }
        if source.count() == 1
            && let Some(entry) = source.selected_entry()
        {
            return Ok(Some(entry.output_path(args.mode)));
        }
    }

    // Opened into a list of places, as zi is, the list floats over browse of
    // the folder the shell is in, and Esc leaves that browse behind.
    if matches!(args.mode, Mode::Recent | Mode::Favorites) {
        picker.mode = Mode::Browse;
        picker.browser = Some(Browser::new(picker.root.clone()));
        let query = std::mem::take(&mut picker.query);
        picker.open_places(args.mode);
        picker.set_places_query(&query);
    }
    let result = picker.run_tui()?;
    // An action that ended the run with cd hands over its folder as it is.
    if let Some(folder) = picker.after_cd.take() {
        return Ok(Some(folder));
    }
    // A place chosen from a list is printed as it is, whatever screen the
    // list was over; only a file picked in files hands back its folder.
    let mode = if picker.places.is_some() {
        Mode::Browse
    } else {
        picker.mode
    };
    drop(picker);
    Ok(result.map(|e| e.output_path(mode)))
}

/// The screen a picker opens in, given the one asked for and where. A search
/// that cannot scan its root, such as `c :net` on a favorite that is a share,
/// opens in browse instead, and says why: a refused search shows nothing but
/// the refusal, while browse lists the folder one level at a time.
fn opening_screen(asked: Mode, root: &Path) -> (Mode, Option<String>) {
    if !matches!(asked, Mode::Dirs | Mode::Files) {
        return (asked, None);
    }
    match crate::scan::scan_allowed(root) {
        Ok(()) => (asked, None),
        Err(reason) => (Mode::Browse, Some(format!("Opened in browse: {reason}"))),
    }
}

impl Picker {
    /// A picker showing `mode` with nothing scanned yet. Favorites are not
    /// read here; see `reload_pinned`.
    fn new(root: PathBuf, mode: Mode, config: Config) -> Self {
        Self {
            sources: std::array::from_fn(|_| None),
            browser: (mode == Mode::Browse).then(|| Browser::new(root.clone())),
            browser_root: root.clone(),
            search_mode: first_search(mode),
            mode,
            query: String::new(),
            root,
            config,
            unlimited: false,
            roots: RootHistory::default(),
            highlighter: Matcher::new(MatchConfig::DEFAULT.match_paths()),
            preview: preview::Preview::default(),
            frame_count: 0,
            notice: Notice::default(),
            pinned: crate::favorites::Index::default(),
            menu: None,
            naming: None,
            keys: None,
            tree_view: TreeView::default(),
            places: None,
            places_query: String::new(),
            hits: Hits::default(),
            clicks: Clicks::default(),
            after_action: crate::actions::Then::Stay,
            after_cd: None,
            last_erase: None,
        }
    }
}

fn mode_index(mode: Mode) -> usize {
    MODE_ORDER
        .iter()
        .position(|&m| m == mode)
        .expect("known mode")
}

/// The search a picker opened in `mode` goes back to from browse. Opened
/// into browse or a list of places it has not searched yet, so it gets the
/// directory search.
fn first_search(mode: Mode) -> Mode {
    if mode == Mode::Files {
        Mode::Files
    } else {
        Mode::Dirs
    }
}

/// The other search, for Shift-Tab: dirs and files take turns. Browse is
/// where Tab leads, and recent and favorites are lists over the screen.
fn next_search(mode: Mode) -> Mode {
    if mode == Mode::Dirs {
        Mode::Files
    } else {
        Mode::Dirs
    }
}

/// What browse should be showing when it lines up with the search, beyond
/// the folder being searched itself.
///
/// Only a list of that folder can say. recent and favorites hold places of
/// their own, and Tab passes through both on the way to browse, which opened
/// it on whichever of them the cursor had stopped over.
fn browse_reveal(leaving: Mode, selected: Option<Entry>) -> Option<PathBuf> {
    selected
        .filter(|_| matches!(leaving, Mode::Dirs | Mode::Files))
        .map(|entry| entry.path())
        .filter(|path| path.exists())
}

impl Picker {
    /// The current mode's source, started on first use.
    fn source(&mut self) -> &mut Source {
        self.source_for(self.mode)
    }

    /// The source of `mode`, started on first use. A list of places filters
    /// on what is typed into it, the searches on the prompt.
    fn source_for(&mut self, mode: Mode) -> &mut Source {
        let idx = mode_index(mode);
        if self.sources[idx].is_none() {
            let mut source = self.start_scan(mode, &self.root);
            let query = if matches!(mode, Mode::Recent | Mode::Favorites) {
                &self.places_query
            } else {
                &self.query
            };
            source.set_query(query, false);
            self.sources[idx] = Some(source);
        }
        self.sources[idx].as_mut().expect("just created")
    }

    /// Starts a scan of `root` for `mode`, up to the configured ceiling unless
    /// the reader has asked for everything.
    fn start_scan(&self, mode: Mode, root: &Path) -> Source {
        let limit = if self.unlimited {
            0
        } else {
            self.config.scan_limit
        };
        Source::start(mode, root, &self.config, limit)
    }

    fn set_query(&mut self, query: &str) {
        if self.in_tree() {
            self.set_tree_query(query);
            return;
        }
        if self.mode == Mode::Browse {
            self.browser().set_filter(query);
            return;
        }
        let append = query.starts_with(&self.query);
        self.query = query.to_string();
        let q = self.query.clone();
        self.source().set_query(&q, append);
    }

    fn browser(&mut self) -> &mut Browser {
        let root = self.root.clone();
        self.browser.get_or_insert_with(|| Browser::new(root))
    }

    /// A click on a tab. Browse's two tabs also pick how it is drawn, from a
    /// search as well as from browse.
    fn select_tab(&mut self, (mode, tree): Tab) {
        if mode != Mode::Browse {
            self.switch_to(mode);
        } else if self.mode == Mode::Browse {
            if self.tree_view.shown != tree {
                self.toggle_tree();
            }
        } else if tree {
            self.toggle_tree();
        } else {
            self.tree_view.discard();
            self.tree_view.shown = false;
            self.switch_to(Mode::Browse);
        }
    }

    /// Leaves a search for browse at `path`: inside a folder, or beside a file
    /// with the file selected. Tab from there searches from that folder, so a
    /// favorite or a search result is a way into the rest of the picker and
    /// not only a place to cd to.
    fn browse_at(&mut self, path: &Path) {
        self.mode = Mode::Browse;
        self.browser().navigate_to(path);
    }

    /// Moves the scan root, remembering where the search came from.
    fn set_root(&mut self, root: PathBuf) {
        if root == self.root {
            return;
        }
        self.roots.leave(Visit {
            root: std::mem::replace(&mut self.root, root),
            query: self.query.clone(),
        });
        self.restart_scans();
    }

    /// Steps back or forward through the places the search has started from,
    /// bringing back what had been typed at each one.
    fn root_history(&mut self, forward: bool) -> bool {
        let here = Visit {
            root: self.root.clone(),
            query: self.query.clone(),
        };
        let Some(visit) = self.roots.step(forward, here) else {
            return false;
        };

        self.root = visit.root;
        self.query = visit.query;
        self.restart_scans();
        true
    }

    /// Throws away every list, since each one only covers the place it was
    /// built for. They are released in the background: see `Source::retire`.
    fn restart_scans(&mut self) {
        let discarded = std::mem::replace(&mut self.sources, std::array::from_fn(|_| None));
        for source in discarded.into_iter().flatten() {
            source.retire();
        }
    }

    /// Tab: from a search to browse, and from browse back to the search it
    /// came from.
    ///
    /// Looking for something and looking around are what the picker is
    /// switched between most, so they take one key each way.
    fn toggle_browse(&mut self) {
        let target = if self.mode == Mode::Browse {
            self.search_mode
        } else {
            Mode::Browse
        };
        self.switch_to(target);
    }

    /// Shift-Tab: the next tab in the same bracket. In a search that is the
    /// next kind of search; in browse it switches between the columns and
    /// the tree. Tab is the key that crosses between the two brackets.
    fn next_search_mode(&mut self) {
        if self.mode == Mode::Browse {
            self.toggle_tree();
        } else {
            self.switch_to(next_search(self.mode));
        }
    }

    /// First entry into browse uses the search selection; subsequent mode
    /// switches restore the existing browser, including its filter and selection.
    fn switch_to(&mut self, entering: Mode) {
        if matches!(entering, Mode::Recent | Mode::Favorites) {
            self.open_places(entering);
            return;
        }
        let leaving = self.mode;
        if entering == leaving {
            return;
        }
        if entering != Mode::Browse {
            self.search_mode = entering;
        }

        if leaving == Mode::Browse {
            // From the list of drives the search starts at the drive selected;
            // with none selected it stays where it was.
            let b = self.browser();
            let cwd = if b.at_drives() {
                b.target()
            } else {
                b.cwd.clone()
            };
            let before = self.root.clone();
            if !cwd.as_os_str().is_empty() {
                self.set_root(cwd);
            }
            // Browsing away and switching back moves what the search covers.
            // Saying so, and naming the way back, is what keeps a wander from
            // quietly becoming a search of somewhere else.
            if self.root != before {
                let root = self.root.display().to_string();
                self.notice
                    .info(format!("Searching from {root}  Ctrl-Left: back"));
            }
            self.browser_root = self.root.clone();
        }
        self.mode = entering;
        // Lined up again whenever the search has moved since browse last saw
        // it, which is the only time keeping the old place is a surprise.
        if entering == Mode::Browse && (self.browser.is_none() || self.browser_root != self.root) {
            let selected = self.sources[mode_index(leaving)]
                .as_ref()
                .and_then(Source::selected_entry);
            let mut browser = Browser::new(self.root.clone());
            // Shown in place, not stepped into. The highlight in a list nobody
            // has moved is only its first row, and opening inside that hid the
            // folder the reader was looking at a moment earlier.
            if let Some(path) = browse_reveal(leaving, selected) {
                browser.reveal(&path);
            }
            self.browser = Some(browser);
            self.browser_root = self.root.clone();
        } else if entering != Mode::Browse {
            self.source();
        }
    }

    /// The file or directory under the cursor, as is (files mode gives the
    /// file, not its parent). Browse mode falls back to the directory shown.
    fn selected_path(&mut self) -> Option<PathBuf> {
        if let Some(mode) = self.places {
            return self.source_for(mode).selected_entry().map(|e| e.path());
        }
        if self.in_tree() {
            return self.shown_tree().selected_path();
        }
        if self.mode == Mode::Browse {
            let b = self.browser();
            return b
                .selected_path()
                .or_else(|| (!b.at_drives()).then(|| b.cwd.clone()));
        }
        self.source().selected_entry().map(|e| e.path())
    }

    /// The selected path, unless it is gone. Favorites keeps folders that
    /// have been deleted, so they can be unpinned, and there is nowhere to go
    /// for one; that is said rather than nothing happening.
    fn selected_existing(&mut self) -> Option<PathBuf> {
        let path = self.selected_path()?;
        if path.exists() {
            return Some(path);
        }
        self.notice
            .problem(format!("Not there any more: {}", path.display()));
        None
    }

    /// Hands the selection to the desktop: opens it, or with `reveal` shows
    /// it in the file manager.
    fn hand_over(&mut self, reveal: bool) {
        let Some(path) = self.selected_path() else {
            return;
        };
        let result = if reveal {
            crate::open::reveal(&path)
        } else {
            crate::open::launch(&path)
        };
        self.report_open(&path, result);
    }

    /// Opens the action menu on `target`.
    fn open_menu(&mut self, target: PathBuf) {
        self.menu = Some(crate::action_menu::Menu::new(target).then(self.after_action));
    }

    /// Says what happened to a request that hands the path to another program.
    ///
    /// Nothing on this screen changes when an application is launched, and it
    /// can take seconds to appear, so without a line here the click looks
    /// ignored and a failure is silent. The name is enough: the folder it came
    /// from is on screen already, and the full path crowds the line out.
    ///
    /// There is no progress to show. Handing the path over is where this
    /// program's part ends, so a spinner would be inventing work it cannot
    /// see the end of.
    fn report_open(&mut self, target: &Path, result: std::io::Result<()>) {
        let name = target
            .file_name()
            .unwrap_or(target.as_os_str())
            .to_string_lossy();
        match result {
            Ok(()) => self.notice.flash(format!("Opened: {name}")),
            Err(error) => self.notice.problem(format!("Cannot open {name}: {error}")),
        }
    }

    /// The folder Ctrl-B pins and Ctrl-N names: the selected folder, or the
    /// folder holding the selected file. None on the list of drives.
    fn pin_target(&mut self) -> Option<PathBuf> {
        if let Some(mode) = self.places {
            return self.source_for(mode).selected_entry().map(|e| e.path());
        }
        if self.in_tree() {
            Some(self.shown_tree().target()).filter(|path| !path.as_os_str().is_empty())
        } else if self.mode == Mode::Browse {
            Some(self.browser().target()).filter(|path| !path.as_os_str().is_empty())
        } else {
            let mode = self.mode;
            self.source()
                .selected_entry()
                .map(|entry| entry.output_path(mode))
        }
    }

    /// Runs a navigation button. Kept beside the key handling it mirrors, so
    /// clicking and pressing the key cannot drift apart.
    fn navigate(&mut self, nav: Nav) {
        self.notice.clear();
        // In browse the buttons walk the folders visited; in the search modes
        // they walk the folders the search has started from. Both answer the
        // same question, which is how to get back to where this began.
        if self.mode != Mode::Browse {
            match nav {
                Nav::Up => match self.root.parent().map(Path::to_path_buf) {
                    Some(parent) => self.set_root(parent),
                    None => self
                        .notice
                        .problem("Already at the top of the drive".into()),
                },
                Nav::Back | Nav::Forward => {
                    if self.root_history(nav == Nav::Forward) {
                        let root = self.root.display().to_string();
                        self.notice.info(format!("Searching from {root}"));
                    } else {
                        self.notice.problem("No earlier search location".into());
                    }
                }
            }
            return;
        }
        match nav {
            Nav::Up => {
                if self.tree_view.shown {
                    self.tree().selected = 0;
                    self.tree_left();
                } else {
                    self.browser().up();
                }
            }
            Nav::Back | Nav::Forward => {
                if !self.browser().history(nav == Nav::Forward) {
                    self.notice
                        .problem("No available directory in history".into());
                }
            }
        }
    }

    /// Ctrl-G: up to the root of the repository the screen is in, and from a
    /// root to the repository around it. A search keeps what was typed and
    /// starts from there, so Ctrl-Left comes back; browse goes there as it
    /// goes up, with the folder it came through selected.
    fn jump_to_repository(&mut self) {
        let here = if self.mode == Mode::Browse {
            self.browser().cwd.clone()
        } else {
            self.root.clone()
        };
        let Some(root) = crate::repo::jump_from(&here, &self.config.exclude_roots) else {
            self.notice.problem("Not inside a repository".into());
            return;
        };
        if self.mode != Mode::Browse {
            self.set_root(root);
            return;
        }
        // A search typed in the tree goes on under the new top, as a search
        // in dirs or files does.
        let query =
            (self.in_tree() && self.tree_view.searching()).then(|| self.tree_view.query.clone());
        self.browser().climb_to(&root);
        if let Some(query) = query {
            self.set_tree_query(&query);
        }
    }

    fn reload_pinned(&mut self) {
        match crate::favorites::Index::load() {
            Ok(index) => self.pinned = index,
            Err(error) => self
                .notice
                .problem(format!("Cannot load favorite markers: {error}")),
        }
    }
}

#[cfg(test)]
mod tests;
