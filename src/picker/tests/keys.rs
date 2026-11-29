//! Keys, and what they say when they hand something over.

use super::*;

#[test]
fn ctrl_x_in_the_menu_sets_what_follows_an_action_for_the_rest_of_the_run() {
    let root = crate::testing::temp_dir().join(format!("tadoru-then-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a")).unwrap();
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.after_action = crate::actions::Then::Quit;
    picker.handle_key(ctrl('p'));
    assert!(picker.menu.is_some());
    assert_eq!(
        picker.menu.as_ref().unwrap().after,
        crate::actions::Then::Quit
    );
    picker.handle_key(ctrl('x'));
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.menu.is_none());
    assert_eq!(picker.after_action, crate::actions::Then::Stay);
    // The next menu opens on the switched setting.
    picker.handle_key(ctrl('p'));
    assert_eq!(
        picker.menu.as_ref().unwrap().after,
        crate::actions::Then::Stay
    );
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn ctrl_arrows_step_through_history_where_alt_arrows_are_taken() {
    let root = crate::testing::temp_dir().join(format!("tadoru-ctrlnav-{}", std::process::id()));
    let middle = root.join("a");
    let deep = middle.join("b");
    std::fs::create_dir_all(&deep).unwrap();
    let ctrl = |code| KeyEvent::new(code, KeyModifiers::CONTROL);

    // In browse: jump straight to a/b, so going back (to the root) and
    // going up (to a) lead to different places and cannot be confused.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().navigate_to(&deep);
    assert_eq!(picker.browser().cwd, deep);
    picker.handle_key(ctrl(KeyCode::Left));
    assert_eq!(
        picker.browser().cwd,
        root,
        "Ctrl-Left climbed instead of going back"
    );
    picker.handle_key(ctrl(KeyCode::Right));
    assert_eq!(picker.browser().cwd, deep);
    // The plain arrow still climbs one level.
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.browser().cwd, middle);

    // In a search, the same keys walk the places the search started from.
    let mut picker = test_picker(deep.clone(), Mode::Dirs);
    picker.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(picker.root, middle);
    picker.handle_key(ctrl(KeyCode::Left));
    assert_eq!(picker.root, deep);
    picker.handle_key(ctrl(KeyCode::Right));
    assert_eq!(picker.root, middle);
    // Ctrl-T goes back as Ctrl-Left does, as after a tag jump in Vim.
    picker.handle_key(ctrl(KeyCode::Char('t')));
    assert_eq!(picker.root, deep);
    drop(picker);

    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().navigate_to(&deep);
    picker.handle_key(ctrl(KeyCode::Char('t')));
    assert_eq!(picker.browser().cwd, root);
    // AltGr with t types a character; it does not go back.
    picker.handle_key(ctrl(KeyCode::Right));
    picker.handle_key(KeyEvent::new(
        KeyCode::Char('t'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(picker.browser().cwd, deep);

    crate::testing::remove_tree(&root);
}

#[test]
fn alt_chars_do_not_reach_the_search_or_browse_filter() {
    let root = crate::testing::temp_dir().join(format!("tadoru-alt-{}", std::process::id()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    for mode in [Mode::Dirs, Mode::Browse] {
        let mut picker = test_picker(root.clone(), mode);
        picker.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT));
        let filter = |p: &mut Picker| match mode {
            Mode::Browse => p.browser().filter.clone(),
            _ => p.query.clone(),
        };
        assert!(filter(&mut picker).is_empty(), "{mode:?}");
        picker.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(filter(&mut picker), "d", "{mode:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ctrl_space_opens_the_keys_and_a_plain_letter_runs_one() {
    let root = crate::testing::temp_dir().join(format!("tadoru-keys-{}", std::process::id()));
    let inner = root.join("only/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inner");
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    let ctrl_space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL);
    let plain = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);

    // The letter goes to the panel, not into the filter, and the panel
    // closes once it has run something.
    picker.handle_key(ctrl_space);
    assert!(picker.keys.is_some());
    picker.handle_key(plain('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert!(picker.keys.is_none());
    assert_eq!(picker.query, "inner");
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.places.is_none());

    // Esc closes the panel and nothing else: the filter is still there,
    // where Esc on the picker itself would have cleared it.
    picker.handle_key(ctrl_space);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.keys.is_none());
    assert_eq!(picker.query, "inner");
    assert_eq!(picker.mode, Mode::Dirs);

    // A row that stands for a shortcut does what the shortcut does.
    picker.handle_key(ctrl_space);
    picker.handle_key(plain('d'));
    while picker.source().matcher.tick(TICK_MS).running {}
    picker.handle_key(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
    assert!(picker.keys.is_some(), "a bare NUL is Ctrl-Space too");
    picker.handle_key(plain('l'));
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, inner);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn f1_opens_and_closes_the_keys_on_every_screen() {
    let root = crate::testing::temp_dir().join(format!("tadoru-f1-{}", std::process::id()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    let f1 = KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE);
    // An input method may take Ctrl-Space, so F1 does the same everywhere.
    for (mode, tree) in [
        (Mode::Dirs, false),
        (Mode::Files, false),
        (Mode::Browse, false),
        (Mode::Browse, true),
    ] {
        let mut picker = test_picker(root.clone(), mode);
        picker.tree_view.shown = tree;
        picker.handle_key(f1);
        assert!(picker.keys.is_some(), "{mode:?} tree={tree}");
        picker.handle_key(f1);
        assert!(picker.keys.is_none(), "{mode:?} tree={tree}");
        assert_eq!(picker.mode, mode);
    }
    crate::testing::remove_tree(&root);
}

#[test]
fn ctrl_with_a_letter_goes_straight_to_that_search() {
    let root = crate::testing::temp_dir().join(format!("tadoru-jump-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);

    // The lists open over the screen, which stays as it was; the
    // searches replace it, and close a list that was open.
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.mode, Mode::Dirs);
    picker.handle_key(ctrl('r'));
    assert_eq!(picker.places, Some(Mode::Recent));
    picker.handle_key(ctrl('r'));
    assert!(picker.places.is_none(), "the same key closes the list");
    picker.handle_key(ctrl('s'));
    picker.handle_key(ctrl('f'));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Files);
    picker.handle_key(ctrl('d'));
    assert_eq!(picker.mode, Mode::Dirs);
    // Over browse too, and Tab from there still goes to the search.
    picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(picker.mode, Mode::Browse);
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    picker.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Dirs);

    // The plain letter and AltGr leave the mode alone, and the plain
    // letter is typed into the filter.
    picker.handle_key(ctrl('f'));
    for key in [
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
        KeyEvent::new(
            KeyCode::Char('s'),
            KeyModifiers::ALT | KeyModifiers::CONTROL,
        ),
    ] {
        picker.handle_key(key);
        assert_eq!(picker.mode, Mode::Files, "{key:?}");
    }
    assert_eq!(picker.query, "s");
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn backspace_goes_up_only_once_it_has_not_been_clearing_for_a_while() {
    let root = crate::testing::temp_dir().join(format!("tadoru-ctrl-h-{}", std::process::id()));
    let inner = root.join("only/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let ctrl_h = KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL);
    let backspace = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
    let long_ago = Some(std::time::Instant::now() - ERASE_PAUSE - Duration::from_millis(1));

    // In browse: deleting, then a press too many, stays put; after the
    // pause the same press goes up, and so does the next one at once.
    let mut picker = test_picker(inner.clone(), Mode::Browse);
    picker.browser().set_filter("x");
    picker.handle_key(backspace);
    assert_eq!(picker.browser().filter, "");
    picker.handle_key(backspace);
    picker.handle_key(backspace);
    assert_eq!(
        picker.browser().cwd,
        inner,
        "a press too many must not move"
    );
    picker.last_erase = long_ago;
    picker.handle_key(backspace);
    assert_eq!(picker.browser().cwd, root.join("only"));
    picker.handle_key(backspace);
    assert_eq!(
        picker.browser().cwd,
        root,
        "going up has no pause of its own"
    );
    drop(picker);

    // Esc clears without the pause: Backspace right after it goes up.
    let mut picker = test_picker(inner.clone(), Mode::Browse);
    picker.browser().set_filter("x");
    picker.handle_key(backspace);
    picker.handle_key(esc);
    picker.handle_key(backspace);
    assert_eq!(picker.browser().cwd, root.join("only"));
    drop(picker);

    // Ctrl-H is Left and never waits: it goes up even mid-clearing.
    let mut picker = test_picker(inner.clone(), Mode::Browse);
    picker.browser().set_filter("x");
    picker.handle_key(backspace);
    picker.handle_key(ctrl_h);
    assert_eq!(picker.browser().cwd, root.join("only"));
    drop(picker);

    // In the search the same, widening by a level and keeping nothing.
    let mut picker = test_picker(inner.clone(), Mode::Dirs);
    picker.set_query("ab");
    picker.handle_key(backspace);
    picker.handle_key(backspace);
    picker.handle_key(backspace);
    assert_eq!(picker.query, "");
    assert_eq!(picker.root, inner, "a press too many must not widen");
    picker.last_erase = long_ago;
    picker.handle_key(backspace);
    assert_eq!(picker.root, root.join("only"));
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn escape_clears_active_filter_before_exit_and_ctrl_c_exits_immediately() {
    for mode in [Mode::Browse, Mode::Dirs] {
        let root = std::env::temp_dir().join("tadoru-escape-nonexistent-root");
        let mut picker = test_picker(root, mode);
        picker.set_query("ss");
        let escape = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        assert!(matches!(picker.handle_key(escape), Outcome::Continue));
        assert!(if mode == Mode::Browse {
            picker.browser().filter.is_empty()
        } else {
            picker.query.is_empty()
        });
        assert!(matches!(picker.handle_key(escape), Outcome::Cancel));
        picker.set_query("ss");
        assert!(matches!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Outcome::Cancel
        ));
    }
}

#[test]
fn opening_a_path_elsewhere_always_reports_what_happened() {
    let root = crate::testing::temp_dir().join(format!("tadoru-report-{}", std::process::id()));
    let file = root.join("report.xlsx");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&file, "").unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);

    // Launching an application changes nothing on this screen, so both
    // outcomes have to be said out loud, by name rather than by full path.
    picker.report_open(&file, Ok(()));
    assert_eq!(picker.notice.text(), Some("Opened: report.xlsx"));

    // A confirmation is about something already finished, so it retires
    // itself rather than sitting on the screen.
    assert!(picker.notice.fades());
    assert_eq!(picker.notice.tone(), Some(Tone::Info));

    // A failure has to be read, so it waits for the next action instead.
    picker.report_open(
        &file,
        Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing")),
    );
    let notice = picker.notice.text().unwrap().to_owned();
    assert!(notice.starts_with("Cannot open report.xlsx"), "{notice}");
    assert!(notice.contains("missing"), "{notice}");
    assert!(!picker.notice.fades(), "a failure must not time out");
    assert_eq!(picker.notice.tone(), Some(Tone::Problem));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn every_request_that_does_nothing_is_shown_as_a_problem() {
    let root = crate::testing::temp_dir().join(format!("tadoru-refusals-{}", std::process::id()));
    std::fs::create_dir_all(root.join("gone")).unwrap();
    // Nothing here may reach the real favorites, even when a check fails.
    let config = root.with_extension("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let refused = |picker: &Picker, starts: &str| {
        let text = picker.notice.text().unwrap_or_default().to_owned();
        assert!(text.starts_with(starts), "{text}");
        assert_eq!(picker.notice.tone(), Some(Tone::Problem), "{text}");
    };

    // Pinning or naming with nothing selected: there are no favorites yet.
    let mut picker = test_picker(root.clone(), Mode::Favorites);
    picker.source().settle();
    picker.handle_key(ctrl('b'));
    refused(&picker, "Nothing selected");
    picker.notice.clear();
    picker.handle_key(ctrl('n'));
    refused(&picker, "Nothing selected");

    // A folder that went away after it was listed.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    assert_eq!(picker.selected_path(), Some(root.join("gone")));
    std::fs::remove_dir(root.join("gone")).unwrap();
    assert_eq!(picker.selected_existing(), None);
    refused(&picker, "Not there any more");

    // Up from the top of a drive, and back with nowhere to go back to.
    // Favorites is used because it scans nothing.
    let top = root.ancestors().last().unwrap().to_path_buf();
    let mut picker = test_picker(top, Mode::Favorites);
    picker.navigate(Nav::Up);
    refused(&picker, "Already at the top");
    picker.navigate(Nav::Back);
    refused(&picker, "No earlier search location");

    crate::testing::remove_tree(&root);
    crate::testing::remove_tree(&config);
}

#[test]
fn a_key_with_nothing_to_act_on_says_so_briefly() {
    let root = crate::testing::temp_dir().join(format!("tadoru-nudge-{}", std::process::id()));
    std::fs::create_dir_all(root.join("dir")).unwrap();
    std::fs::write(root.join("file.txt"), "").unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let brief = |picker: &Picker, text: &str| {
        assert_eq!(picker.notice.text(), Some(text));
        assert_eq!(picker.notice.tone(), Some(Tone::Info));
        assert!(picker.notice.fades(), "{text} should fade");
    };

    for tree in [false, true] {
        // Backspace held back by the pause on an empty filter.
        let mut picker = test_picker(root.clone(), Mode::Browse);
        picker.tree_view.shown = tree;
        picker.set_query("x");
        picker.handle_key(key(KeyCode::Backspace));
        assert_eq!(picker.notice.text(), None, "deleting needs no word");
        picker.handle_key(key(KeyCode::Backspace));
        brief(&picker, "Filter is empty · Left goes up");
        assert_eq!(picker.browser().cwd, root);

        // Right on a file, which has no level below it.
        if tree {
            let at = picker
                .tree()
                .nodes()
                .iter()
                .position(|node| node.path == root.join("file.txt"))
                .unwrap();
            picker.tree().selected = at;
        } else {
            picker.browser().reveal(&root.join("file.txt"));
        }
        picker.handle_key(key(KeyCode::Right));
        brief(&picker, "Not a folder");
        assert_eq!(picker.browser().cwd, root);
        // A folder still opens without a word.
        picker.handle_key(key(KeyCode::Up));
        picker.handle_key(key(KeyCode::Right));
        assert_eq!(picker.notice.text(), None);
    }

    // Enter with no match at all.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("nothing-like-it");
    picker.source().settle();
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        Outcome::Accept
    ));
    assert!(picker.accepted().is_none());
    brief(&picker, "No match to cd to");

    // None of these may cover a failure that has not been read yet.
    picker.notice.problem("Cannot open x: denied".into());
    picker.swallowed_backspace();
    assert!(picker.accepted().is_none());
    assert_eq!(picker.notice.tone(), Some(Tone::Problem));
    drop(picker);
    crate::testing::remove_tree(&root);
}
