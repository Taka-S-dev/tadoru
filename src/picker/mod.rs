//! The picker: one screen that searches below a folder, browses it a level
//! at a time, and lists the places kept for going back to.

mod header;
mod input;
mod mouse;
mod pin;
mod places;
mod render;
mod source;
mod terminal;
mod tree_view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind,
};
use nucleo::{Config as MatchConfig, Matcher};
use ratatui::layout::Rect;

use self::header::Tab;
use self::source::Source;
use self::terminal::{ActionScreen, TerminalGuard, wait_for_return};
use crate::browse::Browser;
use crate::config::Config;
use crate::scan::Entry;
use crate::{Mode, PickArgs};

type Error = Box<dyn std::error::Error>;

/// Nucleo tick budget per frame. Keeps redraws under 16 ms while a scan is running.
const TICK_MS: u64 = 10;

const POLL: Duration = Duration::from_millis(16);

/// How long a confirmation stays before retiring itself.
const NOTICE_LINGER: Duration = Duration::from_secs(3);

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
    /// Whether browse is drawn as a tree rather than in columns. Kept while
    /// in a search, so Tab comes back to the layout left.
    tree_view: bool,
    /// The tree, rooted where browse is. Built when first drawn and again
    /// whenever browse has moved somewhere else.
    tree: Option<crate::tree::Tree>,
    /// What is typed in the tree, which searches everything under its root.
    tree_query: String,
    /// The scan behind that search: folders and files under the tree's root,
    /// started at the first letter typed.
    tree_search: Option<Source>,
    /// The folder that scan walked. The tree's root can move without the
    /// tree being built again, as Left on its top line does, and a scan of
    /// the old root must not answer for the new one.
    tree_search_root: PathBuf,
    /// The best matches of that search, under their folders. Shown instead
    /// of the tree while something is typed.
    found: Option<crate::tree::Tree>,
    /// Whether the row selected in `found` is kept when it is built again as
    /// more matches arrive: only once the reader has moved it. Until then the
    /// best match so far is selected, and a new query starts over.
    found_keep: bool,
    /// The matched characters of each row in `found`, as char positions in
    /// its name.
    found_marks: HashMap<PathBuf, Vec<u32>>,
    /// Rows the tree had on screen last time, so a search collects about as
    /// many matches as can be shown.
    tree_rows: usize,
    /// Whether each path shown by the search is a folder, so it is asked of
    /// the disk once rather than on every rebuild.
    tree_dirs: HashMap<PathBuf, bool>,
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
    ///
    /// Leaving browse hands its location to the search modes, which is what
    /// makes browsing to a folder and then searching it one gesture. Wandering
    /// first and leaving second moved the search somewhere nobody chose, with
    /// no way back except to browse there again.
    roots_back: Vec<RootVisit>,
    roots_forward: Vec<RootVisit>,
    mode: Mode,
    query: String,
    root: PathBuf,
    config: Config,
    /// Recomputes match positions for the visible rows only.
    highlighter: Matcher,
    /// Directory listing shown on the right, keyed by the path it was read from.
    preview: Option<(PathBuf, Vec<String>)>,
    /// Drives the spinner.
    frame_count: u32,
    /// When a notice should disappear on its own. Confirmations say something
    /// that already finished, so they go quiet; failures wait to be read.
    notice_until: Option<std::time::Instant>,
    /// Until when a click is treated as left over from the previous screen.
    clicks_blocked_until: Option<std::time::Instant>,
    notice: Option<String>,
    pinned: crate::favorites::Index,
    menu: Option<crate::action_menu::Menu>,
    /// The folder whose favorite is being named, and the name typed so far,
    /// while the name prompt is open.
    naming: Option<(PathBuf, String)>,
    /// The panel of keys that Ctrl-Space opens.
    keys: Option<crate::key_menu::KeyMenu>,
    /// The list of places open over the screen, recent or favorites, and
    /// what is typed into it. Its source is the one kept for that mode.
    places: Option<Mode>,
    places_query: String,
    /// The rows of the list of places, for clicks and the wheel.
    mouse_places: (Rect, usize, usize),
    mouse_rows: (Rect, usize, usize),
    mouse_header: Rect,
    /// Clickable areas of the navigation buttons, empty outside browse mode.
    mouse_nav: Vec<(Rect, Nav)>,
    /// Clickable areas of the header path, one per step of the breadcrumb.
    mouse_crumbs: Vec<(Rect, PathBuf)>,
    /// Column where the mode tabs start, which the buttons push to the right.
    mouse_modes_x: u16,
    mouse_paths: Vec<(Rect, PathBuf)>,
    last_click: Option<(PathBuf, u16, u16, std::time::Instant)>,
    /// What follows an action run from the menu, for actions that do not
    /// say themselves. Set by --after-action and switched with Ctrl-X.
    after_action: crate::actions::Then,
    /// The folder handed to the shell when an action ended the run with cd.
    after_cd: Option<PathBuf>,
    /// When Backspace last deleted a letter, or was swallowed on the empty
    /// filter soon after. While that is recent, Backspace does not go up.
    last_erase: Option<std::time::Instant>,
}

/// A place the search has started from, with what had been typed there.
struct RootVisit {
    root: PathBuf,
    query: String,
}

/// How many steps each direction of the root history keeps, as in browse.
const ROOT_HISTORY: usize = 100;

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

enum Action {
    Continue,
    Accept,
    Cancel,
    Execute(Box<(crate::actions::Action, PathBuf)>),
}

pub fn run(args: PickArgs, root: PathBuf, config: Config) -> Result<Option<PathBuf>, Error> {
    let (pinned, notice) = match crate::favorites::Index::load() {
        Ok(index) => (index, None),
        Err(error) => (
            crate::favorites::Index::default(),
            Some(format!("Cannot load favorite markers: {error}")),
        ),
    };
    let (mode, refused) = opening_screen(args.mode, &root);
    let mut picker = Picker {
        sources: std::array::from_fn(|_| None),
        browser: (mode == Mode::Browse).then(|| Browser::new(root.clone())),
        browser_root: root.clone(),
        search_mode: first_search(args.mode),
        mode,
        query: String::new(),
        root,
        config,
        unlimited: false,
        roots_back: Vec::new(),
        roots_forward: Vec::new(),
        highlighter: Matcher::new(MatchConfig::DEFAULT.match_paths()),
        preview: None,
        frame_count: 0,
        notice_until: None,
        clicks_blocked_until: None,
        notice,
        pinned,
        menu: None,
        naming: None,
        keys: None,
        tree_view: false,
        tree: None,
        tree_query: String::new(),
        tree_search: None,
        tree_search_root: PathBuf::new(),
        found: None,
        found_keep: false,
        found_marks: HashMap::new(),
        tree_rows: 20,
        tree_dirs: HashMap::new(),
        places: None,
        places_query: String::new(),
        mouse_places: (Rect::default(), 0, 0),
        mouse_rows: (Rect::default(), 0, 0),
        mouse_header: Rect::default(),
        mouse_nav: Vec::new(),
        mouse_crumbs: Vec::new(),
        mouse_modes_x: 0,
        mouse_paths: Vec::new(),
        last_click: None,
        after_action: crate::actions::Then::Stay,
        after_cd: None,
        last_erase: None,
    };
    picker.after_action = args.after_action;
    if let Some(reason) = refused {
        picker.set_notice(reason);
    }
    picker.set_query(&args.query);

    if args.select_1 && args.mode != Mode::Browse {
        let source = picker.source();
        source.finish_scan();
        if let Some(error) = &source.scan_error {
            return Err(error.clone().into());
        }
        while source.matcher.tick(TICK_MS).running {}
        if source.matcher.snapshot().matched_item_count() == 0 {
            return Ok(None);
        }
        if source.matcher.snapshot().matched_item_count() == 1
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
        picker.places_query = std::mem::take(&mut picker.query);
        picker.open_places(args.mode);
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
            let limit = if self.unlimited {
                0
            } else {
                self.config.scan_limit
            };
            let mut source = Source::start(mode, &self.root, &self.config, limit);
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
            if self.tree_view != tree {
                self.toggle_tree();
            }
        } else if tree {
            self.toggle_tree();
        } else {
            self.end_tree_search();
            self.tree = None;
            self.tree_view = false;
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
        self.preview = None;
    }

    /// Right on a search result: a look inside, in browse.
    fn go_into(&mut self, path: &Path) {
        self.browse_at(path);
    }

    /// Moves the scan root, remembering where the search came from.
    fn set_root(&mut self, root: PathBuf) {
        if root == self.root {
            return;
        }
        let leaving = RootVisit {
            root: std::mem::replace(&mut self.root, root),
            query: self.query.clone(),
        };
        if self.roots_back.len() == ROOT_HISTORY {
            self.roots_back.remove(0);
        }
        self.roots_back.push(leaving);
        // Going somewhere new ends the trail forward, as it does in browse.
        self.roots_forward.clear();
        self.restart_scans();
    }

    /// Steps back or forward through the places the search has started from,
    /// bringing back what had been typed at each one.
    fn root_history(&mut self, forward: bool) -> bool {
        let (from, to) = if forward {
            (&mut self.roots_forward, &mut self.roots_back)
        } else {
            (&mut self.roots_back, &mut self.roots_forward)
        };
        let Some(visit) = from.pop() else {
            return false;
        };
        to.push(RootVisit {
            root: std::mem::replace(&mut self.root, visit.root),
            query: std::mem::replace(&mut self.query, visit.query),
        });
        self.restart_scans();
        true
    }

    fn has_root_history(&self, forward: bool) -> bool {
        let stack = if forward {
            &self.roots_forward
        } else {
            &self.roots_back
        };
        !stack.is_empty()
    }

    /// Throws away every list, since each one only covers the place it was
    /// built for. They are released in the background: see `Source::retire`.
    fn restart_scans(&mut self) {
        let discarded = std::mem::replace(&mut self.sources, std::array::from_fn(|_| None));
        for source in discarded.into_iter().flatten() {
            source.retire();
        }
        self.preview = None;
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
                self.set_notice(format!("Searching from {root}  Ctrl-Left: back"));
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

    fn run_tui(&mut self) -> Result<Option<Entry>, Error> {
        let mut terminal = TerminalGuard::enter(self.config.mouse)?;
        // Redraw only when something actually changed. Drawing on every pass
        // kept a core busy for as long as the picker was open, with nothing
        // on screen moving.
        let mut dirty = true;
        loop {
            if self.mode != Mode::Browse {
                let source = self.source();
                let just_finished = source.collect_scan_result();
                // A finished list needs no time budget; spending one delayed
                // every keystroke behind it.
                let busy = !source.scan_done.load(Ordering::Acquire);
                let status = source.matcher.tick(if busy { TICK_MS } else { 0 });
                source.refresh_browse_order();
                source.clamp_selection();
                // While the list is still filling the count and the spinner
                // move on their own.
                dirty |= just_finished || status.changed || status.running || busy;
            }
            if let Some(mode) = self.places {
                let source = self.source_for(mode);
                let just_finished = source.collect_scan_result();
                let busy = !source.scan_done.load(Ordering::Acquire);
                let status = source.matcher.tick(if busy { TICK_MS } else { 0 });
                source.clamp_selection();
                dirty |= just_finished || status.changed || status.running || busy;
            }
            if self.in_tree() {
                dirty |= self.tick_tree_search();
            }
            dirty |= self.expire_notice();
            // Draw only once the input queue is empty. A burst of scroll
            // events then costs one redraw at the end instead of one per
            // notch, which is what made the picker stop answering during a
            // fast scroll through a large directory.
            if !event::poll(Duration::ZERO)? && dirty {
                // Only now, because working out what the preview should show
                // asks the filesystem whether the selection is a directory,
                // and nothing can have changed the answer since the last draw.
                self.refresh_preview();
                terminal.draw(|frame| self.render(frame.area(), frame))?;
                dirty = false;
            }

            if !event::poll(POLL)? {
                continue;
            }
            // Anything the reader did can change what belongs on screen.
            dirty = true;
            let key = match event::read()? {
                Event::Mouse(mouse) => {
                    // The menu reads its own clicks, so the guard against
                    // presses left over from the previous screen has to be
                    // applied before handing the event to it as well.
                    if matches!(mouse.kind, MouseEventKind::Down(_)) && self.clicks_blocked() {
                        continue;
                    }
                    if self.config.mouse
                        && let Some(menu) = &mut self.menu
                    {
                        if !menu.handle_mouse(mouse) {
                            continue;
                        }
                        // The menu is about to close under the pointer, so the
                        // rest of a quick double tap must not reach whatever
                        // takes its place.
                        self.block_clicks();
                        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
                    } else if self.config.mouse
                        && let Some(keys) = &mut self.keys
                    {
                        let Some(code) = keys.handle_mouse(mouse) else {
                            continue;
                        };
                        // Closing under the pointer, as the action menu does.
                        self.block_clicks();
                        KeyEvent::new(code, KeyModifiers::NONE)
                    } else {
                        self.handle_mouse(mouse);
                        continue;
                    }
                }
                Event::Key(key) => key,
                Event::Resize(..) => {
                    terminal.reopen()?;
                    continue;
                }
                _ => continue,
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match self.handle_key(key) {
                Action::Continue => {}
                Action::Cancel => return Ok(None),
                Action::Execute(request) => {
                    let (action, target) = *request;
                    let name = action.name().to_string();
                    if action.run_mode() == crate::actions::RunMode::Terminal {
                        drop(terminal);
                        let action_screen = ActionScreen::enter()?;
                        eprintln!("\n{name}\nTarget: {}", target.display());
                        let result = action.execute_terminal(&target);
                        let message = match result {
                            Ok(status) => format!("{name}: {status}"),
                            Err(error) => format!("{name}: {error}"),
                        };
                        eprintln!("\n{message}\nPress Enter or Esc to return to tadoru.");
                        let pause = wait_for_return();
                        drop(action_screen);
                        terminal = TerminalGuard::enter(self.config.mouse)?;
                        self.set_notice(message);
                        pause?;
                        self.preview = None;
                        if let Some(browser) = &mut self.browser {
                            browser.refresh();
                        }
                    } else {
                        self.set_notice(match action.execute_detached(&target) {
                            Ok(Some(path)) => format!("Temporary copy: {}", path.display()),
                            Ok(None) => format!(
                                "{}: {}",
                                if matches!(action, crate::actions::Action::Copy) {
                                    "Copied"
                                } else {
                                    "Started"
                                },
                                name
                            ),
                            Err(error) => format!("{name}: {error}"),
                        });
                    }
                    // What follows: the action's own say, else the run's.
                    match action.then().unwrap_or(self.after_action) {
                        crate::actions::Then::Stay => {}
                        crate::actions::Then::Quit => return Ok(None),
                        crate::actions::Then::Cd => {
                            // A file's folder, since the shell cds there.
                            self.after_cd = Some(match target.parent() {
                                Some(dir) if !target.is_dir() => dir.to_path_buf(),
                                _ => target.clone(),
                            });
                            return Ok(None);
                        }
                    }
                }
                Action::Accept => {
                    if let Some(mode) = self.places {
                        if let Some(entry) = self.source_for(mode).selected_entry() {
                            return Ok(Some(entry));
                        }
                        continue;
                    }
                    if self.mode == Mode::Browse {
                        let target = if self.tree_view {
                            self.shown_tree().target()
                        } else {
                            self.browser().target()
                        };
                        // In the list of drives, with nothing matching the
                        // filter, there is nowhere to go.
                        if target.as_os_str().is_empty() {
                            continue;
                        }
                        return Ok(Some(Entry::absolute(target)));
                    }
                    if let Some(entry) = self.source().selected_entry() {
                        return Ok(Some(entry));
                    }
                }
            }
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
            Ok(()) => self.set_transient_notice(format!("Opened: {name}")),
            Err(error) => self.set_notice(format!("Cannot open {name}: {error}")),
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

    /// A message that stays until the next action replaces it, for anything
    /// the reader has to act on.
    fn set_notice(&mut self, text: String) {
        self.notice = Some(text);
        self.notice_until = None;
    }

    /// A message that goes quiet on its own, for confirming something finished.
    fn set_transient_notice(&mut self, text: String) {
        self.notice = Some(text);
        self.notice_until = Some(std::time::Instant::now() + NOTICE_LINGER);
    }

    fn clear_notice(&mut self) {
        self.notice = None;
        self.notice_until = None;
    }

    /// Retires a confirmation once its time is up. Says whether it did, so the
    /// caller knows the screen needs redrawing.
    fn expire_notice(&mut self) -> bool {
        let due = self
            .notice_until
            .is_some_and(|until| std::time::Instant::now() >= until);
        if due {
            self.clear_notice();
        }
        due
    }

    /// Runs a navigation button. Kept beside the key handling it mirrors, so
    /// clicking and pressing the key cannot drift apart.
    fn navigate(&mut self, nav: Nav) {
        self.clear_notice();
        // In browse the buttons walk the folders visited; in the search modes
        // they walk the folders the search has started from. Both answer the
        // same question, which is how to get back to where this began.
        if self.mode != Mode::Browse {
            match nav {
                Nav::Up => match self.root.parent().map(Path::to_path_buf) {
                    Some(parent) => self.set_root(parent),
                    None => self.set_notice("Already at the top of the drive".into()),
                },
                Nav::Back | Nav::Forward => {
                    if self.root_history(nav == Nav::Forward) {
                        let root = self.root.display().to_string();
                        self.set_notice(format!("Searching from {root}"));
                    } else {
                        self.set_notice("No earlier search location".into());
                    }
                }
            }
            return;
        }
        match nav {
            Nav::Up => {
                if self.tree_view {
                    self.tree().selected = 0;
                    self.tree_left();
                } else {
                    self.browser().up();
                }
                self.preview = None;
            }
            Nav::Back | Nav::Forward => {
                if self.browser().history(nav == Nav::Forward) {
                    self.preview = None;
                } else {
                    self.set_notice("No available directory in history".into());
                }
            }
        }
    }

    fn reload_pinned(&mut self) {
        match crate::favorites::Index::load() {
            Ok(index) => self.pinned = index,
            Err(error) => self.set_notice(format!("Cannot load favorite markers: {error}")),
        }
    }
}

#[cfg(test)]
mod tests;
