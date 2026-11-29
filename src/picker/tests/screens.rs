//! Moving between the searches and browse, and where each one opens.

use super::*;

#[test]
fn switching_modes_restores_browse_location_selection_and_filter() {
    let root = std::env::temp_dir().join(format!("tadoru-mode-restore-{}", std::process::id()));
    std::fs::create_dir_all(root.join("ahktest")).unwrap();
    std::fs::create_dir_all(root.join("AWS")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().set_filter("AWS");
    let selected = picker.browser().selected_path();
    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Dirs);
    let source = picker.source();
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    picker.toggle_browse();
    assert_eq!(picker.browser().cwd, root);
    assert_eq!(picker.browser().filter, "AWS");
    assert_eq!(picker.browser().selected_path(), selected);
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn browse_opens_on_the_searched_folder_with_the_highlight_in_place() {
    let root = crate::testing::temp_dir().join(format!("tadoru-round-{}", std::process::id()));
    let inside = root.join("crypto");
    let nested = inside.join("aes");
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let file = nested.join("aes_core.c");
    std::fs::write(&file, "").unwrap();
    let pick = |p: &std::path::Path| Some(Entry::absolute(p.to_path_buf()));

    // A list of this folder says what to show; the other two do not.
    assert_eq!(
        browse_reveal(Mode::Dirs, pick(&inside)),
        Some(inside.clone())
    );
    assert_eq!(browse_reveal(Mode::Files, pick(&file)), Some(file.clone()));
    for mode in [Mode::Recent, Mode::Favorites] {
        assert_eq!(
            browse_reveal(mode, pick(&elsewhere)),
            None,
            "{mode:?} chose where browse opened"
        );
    }
    assert_eq!(browse_reveal(Mode::Dirs, None), None);

    // Shown in place: the folder searched stays on screen, with the row
    // that was highlighted still highlighted. Stepping into it instead
    // replaced the list the reader had just been reading.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, root);
    let shown = picker.browser().selected_path();
    assert!(
        shown.is_some_and(|p| p.starts_with(&root)),
        "nothing selected"
    );

    // A highlight further down opens the folder that holds it, not the
    // folder it is, so its neighbours are still in view.
    let mut browser = Browser::new(root.clone());
    browser.reveal(&nested);
    assert_eq!(browser.cwd, inside);
    assert_eq!(browser.selected_path(), Some(nested.clone()));
    browser.reveal(&file);
    assert_eq!(browser.cwd, nested);
    assert_eq!(browser.selected_path(), Some(file));

    crate::testing::remove_tree(&root);
}

#[test]
fn browse_follows_the_search_once_the_search_has_moved() {
    let root = crate::testing::temp_dir().join(format!("tadoru-anchor-{}", std::process::id()));
    let deep = root.join("one").join("two");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Dirs);

    // Browse opens where the search is.
    picker.toggle_browse();
    assert_eq!(picker.browser().cwd, deep);

    // Flipping back and forth keeps the place, which is the point of
    // browse remembering anything at all.
    picker.browser().up();
    let stopped = picker.browser().cwd.clone();
    picker.toggle_browse();
    picker.toggle_browse();
    assert_eq!(picker.browser().cwd, stopped);

    // Once the search moves somewhere else, browse lines up with it
    // rather than coming back to a folder from earlier on. Every way of
    // moving the search has to do this, not just the one tried by hand.
    for (name, mut move_root) in [
        (
            "Left",
            Box::new(|p: &mut Picker| {
                p.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
            }) as Box<dyn FnMut(&mut Picker)>,
        ),
        (
            "Alt-Left",
            Box::new(|p: &mut Picker| {
                p.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
            }),
        ),
        // Alt-Left has just used up the way back, so Ctrl is checked going
        // forward here. Going back with Ctrl has a test of its own.
        (
            "Ctrl-Right",
            Box::new(|p: &mut Picker| {
                p.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL));
            }),
        ),
        (
            "the back button",
            Box::new(|p: &mut Picker| p.navigate(Nav::Back)),
        ),
    ] {
        picker.toggle_browse();
        let before = picker.root.clone();
        move_root(&mut picker);
        let moved = picker.root.clone();
        assert_ne!(moved, before, "{name} did not move the search");
        picker.toggle_browse();
        assert_eq!(picker.browser().cwd, moved, "browse stayed behind: {name}");
    }

    crate::testing::remove_tree(&root);
}

#[cfg(windows)]
#[test]
fn left_at_the_top_of_a_drive_lists_the_drives() {
    let top = crate::testing::temp_dir()
        .ancestors()
        .last()
        .unwrap()
        .to_path_buf();
    let mut picker = test_picker(top.clone(), Mode::Browse);
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert!(picker.browser().at_drives());
    // The drive just left is selected, so Enter goes to it.
    assert_eq!(picker.browser().target(), top);
    assert_eq!(picker.selected_path(), Some(top.clone()));

    // A search started from here starts at the drive selected. Favorites
    // is used because it scans nothing.
    picker.switch_to(Mode::Favorites);
    assert_eq!(picker.root, top);

    // With nothing matching the filter nothing is selected, and neither
    // the actions nor pinning are handed an empty path.
    picker.switch_to(Mode::Browse);
    assert!(picker.browser().at_drives());
    picker.browser().set_filter("no such drive");
    assert_eq!(picker.selected_path(), None);
    picker.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
    assert!(
        picker
            .notice
            .text()
            .unwrap()
            .starts_with("Nothing selected")
    );
    assert_eq!(picker.notice.tone(), Some(Tone::Problem));

    // The tree cannot search the list of drives, and says so in red.
    picker.browser().set_filter("");
    picker.toggle_tree();
    picker.set_tree_query("x");
    assert_eq!(picker.notice.text(), Some("Open a drive to search it"));
    assert_eq!(picker.notice.tone(), Some(Tone::Problem));
}

#[test]
fn leaving_browse_somewhere_else_is_announced_and_can_be_undone() {
    let root = crate::testing::temp_dir().join(format!("tadoru-roots-{}", std::process::id()));
    let deep = root.join("one").join("two");
    std::fs::create_dir_all(&deep).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Dirs);
    picker.query = "keep".into();

    // Wander up in browse, then leave: the search now covers somewhere
    // the reader never chose, which is the whole complaint.
    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Browse);
    picker.browser().up();
    picker.browser().up();
    picker.toggle_browse();
    assert_eq!(picker.root, root);
    // Saying so is what stops it happening unnoticed.
    let notice = picker.notice.text().expect("no notice").to_owned();
    assert!(notice.contains("Ctrl-Left"), "{notice}");

    // One key puts it back, with what had been typed there.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    assert_eq!(picker.root, deep);
    assert_eq!(picker.query, "keep");
    // And forward returns to where it had gone.
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
    assert_eq!(picker.root, root);

    // Widening by hand is part of the same trail.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.root, root.parent().unwrap());
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    assert_eq!(picker.root, root);

    // Nothing further back is said plainly rather than ignored.
    while picker.root_history(false) {}
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    let notice = picker.notice.text().expect("no notice").to_owned();
    assert!(notice.contains("No earlier"), "{notice}");

    crate::testing::remove_tree(&root);
}

#[test]
fn right_goes_into_the_selection_and_tab_searches_from_there() {
    let root = crate::testing::temp_dir().join(format!("tadoru-right-{}", std::process::id()));
    let inner = root.join("only/inner");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(root.join("only/note.txt"), "").unwrap();
    let right = KeyEvent::new(KeyCode::Right, KeyModifiers::NONE);

    // A folder is stepped into. Enter would have ended the session there.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inner");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    assert!(matches!(picker.handle_key(right), Outcome::Continue));
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, inner);
    // Tab goes back to the search, which now covers the folder reached.
    picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(picker.mode, Mode::Dirs);
    assert_eq!(picker.root, inner);
    drop(picker);

    // The lists of places open over the screen, and Right in them takes
    // the screen to the place chosen: a search goes on from there.
    let mut picker = test_picker(root.clone(), Mode::Files);
    picker.switch_to(Mode::Favorites);
    assert_eq!(picker.places, Some(Mode::Favorites));
    picker.query = "inn".into();
    picker.go_to_place(&inner);
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Files);
    assert_eq!(picker.root, inner);
    // The filter that found the favorite is not carried into it, and going
    // back restores it along with where the search started.
    assert_eq!(picker.query, "");
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
    assert_eq!(picker.root, root);
    assert_eq!(picker.query, "inn");
    drop(picker);

    // Over browse, the place is shown in its folder and selected, so
    // Enter goes to it rather than to whatever sorts first inside it.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.switch_to(Mode::Favorites);
    picker.go_to_place(&inner);
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, root.join("only"));
    assert_eq!(picker.browser().target(), inner);
    // Right again goes into it.
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(picker.browser().cwd, inner);
    drop(picker);

    // A file opens the folder holding it, with the file selected. Ctrl-L
    // stands in for Right here as it does in browse.
    let mut picker = test_picker(root.clone(), Mode::Files);
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, root.join("only"));
    assert_eq!(
        picker.browser().selected_path(),
        Some(root.join("only/note.txt"))
    );
    drop(picker);

    // With nothing selected the key does nothing.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("no such folder");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.handle_key(right);
    assert_eq!(picker.mode, Mode::Dirs);
    drop(picker);

    // A folder deleted since it was listed, as a favorite can be, is
    // reported and the search stays where it was.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inner");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    std::fs::remove_dir(&inner).unwrap();
    picker.handle_key(right);
    assert_eq!(picker.mode, Mode::Dirs);
    assert!(picker.notice.text().unwrap().contains("inner"));
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn tab_goes_between_the_search_and_browse() {
    let root = crate::testing::temp_dir().join(format!("tadoru-tab-{}", std::process::id()));
    std::fs::create_dir_all(root.join("inner")).unwrap();
    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
    // The key hints on the bottom border, wide enough not to be cut.
    let hints = |picker: &mut Picker| {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(160, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..160)
            .map(|x| buffer[(x, 11)].symbol())
            .collect::<String>()
    };

    // Opened as cf: Tab pairs browse with files, not with dirs, so a
    // file search is not lost to a look around.
    let mut picker = test_picker(root.clone(), Mode::Files);
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Browse);
    // Browse says where Tab goes back to.
    let shown = hints(&mut picker);
    assert!(shown.contains("Tab: files"), "{shown}");
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Files);
    // The search names both ways out: browse, and the next search.
    let shown = hints(&mut picker);
    assert!(shown.contains("Tab: browse"), "{shown}");
    assert!(shown.contains("S-Tab: dirs"), "{shown}");

    // Shift-Tab picks the other search, and Tab then pairs browse with that.
    picker.handle_key(back_tab);
    assert_eq!(picker.mode, Mode::Dirs);
    picker.handle_key(back_tab);
    assert_eq!(picker.mode, Mode::Files);
    picker.handle_key(back_tab);
    assert_eq!(picker.mode, Mode::Dirs, "Shift-Tab stopped in browse");
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Browse);
    // In browse, Shift-Tab switches between the columns and the tree,
    // and each names where it leads.
    assert!(hints(&mut picker).contains("S-Tab: tree"));
    picker.handle_key(back_tab);
    assert!(picker.in_tree(), "Shift-Tab did not open the tree");
    assert!(hints(&mut picker).contains("S-Tab: browse"));
    picker.handle_key(back_tab);
    assert!(picker.mode == Mode::Browse && !picker.tree_view.shown);
    // Tab still goes back to the search, from either.
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Dirs);

    // Opened straight into browse, Tab starts the directory search.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let shown = hints(&mut picker);
    assert!(shown.contains("Tab: dirs"), "{shown}");
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Dirs);

    // A click on a tab goes to that mode, and a search reached that way
    // is the one Tab comes back to.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.switch_to(Mode::Files);
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Browse);
    picker.handle_key(tab);
    assert_eq!(picker.mode, Mode::Files);

    crate::testing::remove_tree(&root);
}

#[cfg(windows)]
#[test]
fn a_search_asked_for_on_a_share_opens_in_browse_and_says_why() {
    // The share is never touched: the path's prefix refuses the scan.
    let share = Path::new(r"\\server\share");
    let (mode, notice) = opening_screen(Mode::Dirs, share);
    assert_eq!(mode, Mode::Browse);
    assert!(notice.unwrap().starts_with("Opened in browse: "));
    assert_eq!(opening_screen(Mode::Files, share).0, Mode::Browse);
    // Browse itself is not changed.
    assert_eq!(opening_screen(Mode::Browse, share), (Mode::Browse, None));
    // A local folder opens in the search asked for.
    let local = std::env::current_dir().unwrap();
    assert_eq!(opening_screen(Mode::Dirs, &local), (Mode::Dirs, None));
}

#[test]
fn shift_tab_steps_through_the_searches_and_skips_browse() {
    assert_eq!(next_search(Mode::Dirs), Mode::Files);
    assert_eq!(next_search(Mode::Files), Mode::Dirs);
    assert_eq!(first_search(Mode::Files), Mode::Files);
    assert_eq!(first_search(Mode::Browse), Mode::Dirs);
    assert_eq!(first_search(Mode::Recent), Mode::Dirs);
}
