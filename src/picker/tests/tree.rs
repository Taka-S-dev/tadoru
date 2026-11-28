//! Browse drawn as a tree, and the search typed into it.

use super::*;

#[test]
fn the_tree_opens_folders_in_place_and_shares_browse_s_place() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treeview-{}", std::process::id()));
    let inner = root.join("top/a");
    std::fs::create_dir_all(inner.join("deep")).unwrap();
    std::fs::write(inner.join("x.txt"), "").unwrap();
    let top = root.join("top");
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let ctrl_space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL);

    let mut picker = test_picker(top.clone(), Mode::Browse);
    picker.browser().navigate_to(&inner);
    picker.handle_key(ctrl_space);
    picker.handle_key(key(KeyCode::Char('v')));
    assert!(picker.in_tree());
    assert_eq!(picker.tree().root, inner);

    // It opens on the row selected in the columns. Down to x.txt: Enter
    // goes to the folder holding it.
    assert_eq!(picker.selected_path(), Some(inner.join("deep")));
    picker.handle_key(key(KeyCode::Down));
    assert_eq!(picker.selected_path(), Some(inner.join("x.txt")));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        Outcome::Accept
    ));
    assert_eq!(picker.tree().target(), inner);

    // Left from a row goes to the root line; Left there moves the root up
    // and browse with it, keeping the old root open and selected.
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().selected, 0);
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().root, top);
    assert_eq!(picker.browser().cwd, top);
    assert_eq!(picker.selected_path(), Some(inner.clone()));
    assert!(picker.tree().selected_node().open);
    // The move is in browse's history.
    picker.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
    assert_eq!(picker.browser().cwd, inner);
    assert_eq!(picker.tree().root, inner);

    // Back to the columns: the row chosen in the tree is selected there.
    assert_eq!(picker.selected_path(), Some(inner.join("deep")));
    picker.handle_key(key(KeyCode::Down));
    picker.handle_key(ctrl_space);
    picker.handle_key(key(KeyCode::Char('v')));
    assert!(!picker.in_tree());
    assert_eq!(picker.browser().selected_path(), Some(inner.join("x.txt")));

    // The tree is remembered: from a search, Tab comes back to it, and a
    // search started from the tree starts at its root.
    picker.handle_key(ctrl_space);
    picker.handle_key(key(KeyCode::Char('v')));
    picker.switch_to(Mode::Dirs);
    assert_eq!(picker.root, inner);
    picker.switch_to(Mode::Browse);
    assert!(picker.in_tree());
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn going_back_in_history_during_a_tree_search_shows_the_new_folder() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treehist-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a/inner")).unwrap();
    std::fs::write(root.join("a/gauge.rs"), "").unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut picker = test_picker(root.join("a"), Mode::Browse);
    picker.tree_view.shown = true;
    // Move up, so that there is somewhere to go back to, then search.
    picker.tree().selected = 0;
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().root, root);
    picker.handle_key(key(KeyCode::Char('g')));
    picker.tree_view.search.as_mut().unwrap().finish_scan();
    while picker
        .tree_view
        .search
        .as_mut()
        .unwrap()
        .matcher
        .tick(TICK_MS)
        .running
    {}
    picker.rebuild_found();
    assert!(picker.tree_view.found.is_some());

    // Ctrl-Left: back to a. The next pass of the run loop ticks the
    // search before drawing, as run_tui does.
    picker.navigate(Nav::Back);
    picker.tick_tree_search();
    assert_eq!(picker.browser().cwd, root.join("a"));
    assert!(
        picker.tree_view.found.is_none(),
        "the search of another folder is over"
    );
    assert!(picker.tree_view.query.is_empty());
    let labels: Vec<&str> = picker
        .tree()
        .nodes()
        .iter()
        .map(|n| n.label.as_str())
        .collect();
    assert!(labels.iter().any(|l| l.starts_with("inner")), "{labels:?}");
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn a_double_click_on_a_match_leaves_the_search_as_right_does() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treeclick-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src/ui")).unwrap();
    std::fs::write(root.join("src/ui/gauge.rs"), "").unwrap();
    std::fs::write(root.join("src/other.rs"), "").unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view.shown = true;
    for c in "src".chars() {
        picker.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    picker.tree_view.search.as_mut().unwrap().finish_scan();
    while picker
        .tree_view
        .search
        .as_mut()
        .unwrap()
        .matcher
        .tick(TICK_MS)
        .running
    {}
    picker.rebuild_found();
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 14)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let ListArea { area, first, .. } = picker.hits.rows;
    let row = picker
        .tree_view
        .found
        .as_ref()
        .unwrap()
        .nodes()
        .iter()
        .position(|n| n.path == root.join("src"))
        .unwrap();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 3,
        row: area.y + (row - first) as u16,
        modifiers: KeyModifiers::NONE,
    };
    picker.handle_mouse(click);
    picker.handle_mouse(click);
    // Not a folder read into the list of matches, where what it holds
    // would pass for matches: the tree of folders, opened to src.
    assert!(picker.tree_view.found.is_none(), "still in the search");
    assert!(picker.tree_view.query.is_empty());
    assert_eq!(picker.selected_path(), Some(root.join("src")));
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn a_search_after_the_tree_moves_up_covers_the_new_top() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treeup-{}", std::process::id()));
    std::fs::create_dir_all(root.join("a/inner")).unwrap();
    std::fs::create_dir_all(root.join("b")).unwrap();
    std::fs::write(root.join("b/openssl.h"), "").unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let settle = |picker: &mut Picker| {
        picker.tree_view.search.as_mut().unwrap().finish_scan();
        while picker
            .tree_view
            .search
            .as_mut()
            .unwrap()
            .matcher
            .tick(TICK_MS)
            .running
        {}
        picker.rebuild_found();
    };

    // A search in a, cleared, keeps its scan of a for the next query.
    let mut picker = test_picker(root.join("a"), Mode::Browse);
    picker.tree_view.shown = true;
    picker.handle_key(key(KeyCode::Char('x')));
    settle(&mut picker);
    picker.handle_key(key(KeyCode::Esc));
    // Left on the top line moves the tree up to root.
    picker.tree().selected = 0;
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.tree().root, root);

    // The next search covers root, not the a it was scanned under.
    for c in "openssl".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    assert_eq!(
        picker.selected_path(),
        Some(root.join("b").join("openssl.h"))
    );
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn typing_in_the_tree_searches_everything_under_it() {
    let root = crate::testing::temp_dir().join(format!("tadoru-treefind-{}", std::process::id()));
    let deep = root.join("src/ui/widgets");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(deep.join("gauge.rs"), "").unwrap();
    std::fs::write(root.join("docs/notes.md"), "").unwrap();
    let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    let settle = |picker: &mut Picker| {
        picker.tree_view.search.as_mut().unwrap().finish_scan();
        while picker
            .tree_view
            .search
            .as_mut()
            .unwrap()
            .matcher
            .tick(TICK_MS)
            .running
        {}
        picker.rebuild_found();
    };

    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view.shown = true;
    for c in "gauge".chars() {
        picker.handle_key(key(c));
    }
    settle(&mut picker);
    // The match is shown under its folders, which are dimmed, and is
    // selected; Enter goes to the folder holding it.
    let found = picker.tree_view.found.as_ref().unwrap();
    let shown: Vec<(PathBuf, bool)> = found
        .nodes()
        .iter()
        .skip(1)
        .map(|node| (node.path.clone(), node.dim))
        .collect();
    assert_eq!(
        shown,
        [
            (root.join("src"), true),
            (root.join("src/ui"), true),
            (deep.clone(), true),
            (deep.join("gauge.rs"), false),
        ]
    );
    assert_eq!(picker.selected_path(), Some(deep.join("gauge.rs")));
    // The letters that matched are coloured in its name, as in the lists.
    assert_eq!(
        picker.tree_view.marks.get(&deep.join("gauge.rs")),
        Some(&vec![0, 1, 2, 3, 4])
    );
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 14)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let cells = |y: u16| {
        (0..100u16)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<Vec<_>>()
    };
    let row = (0..14u16)
        .find(|&y| cells(y).concat().contains("gauge.rs"))
        .expect("the match is drawn");
    let line = cells(row);
    let at = (0..100 - 8)
        .find(|&x| line[x..x + 8].concat() == "gauge.rs")
        .unwrap() as u16;
    assert_eq!(buffer[(at, row)].fg, theme::MATCH.fg.unwrap());
    assert_ne!(buffer[(at + 5, row)].fg, theme::MATCH.fg.unwrap());
    assert!(matches!(
        picker.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        Outcome::Accept
    ));
    assert_eq!(picker.shown_tree().target(), deep);

    // Right leaves the search for the tree of folders, opened down to it.
    picker.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert!(picker.tree_view.found.is_none());
    assert!(picker.tree_view.query.is_empty());
    assert_eq!(picker.selected_path(), Some(deep.join("gauge.rs")));
    assert!(
        picker
            .tree()
            .nodes()
            .iter()
            .any(|n| n.path == deep && n.open)
    );

    // Backspace deletes what was typed; Esc clears it and the tree is back.
    for c in "notes".chars() {
        picker.handle_key(key(c));
    }
    settle(&mut picker);
    assert_eq!(picker.selected_path(), Some(root.join("docs/notes.md")));
    picker.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
    assert_eq!(picker.tree_view.query, "note");
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.tree_view.query.is_empty());
    assert!(picker.tree_view.found.is_none());
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
#[cfg(windows)]
fn the_tree_says_why_a_network_folder_was_not_searched() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-treenet-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.tree_view.shown = true;
    picker.tree();
    // A search already started on a share, which is refused before the
    // server is contacted.
    let mut source = Source::start(
        Mode::Browse,
        Path::new(r"\\unreachable.invalid\share"),
        &Config::default(),
        0,
    );
    source.finish_scan();
    picker.tree_view.search = Some(source);
    picker.tree_view.query = "notes".into();
    picker.tick_tree_search();
    let mut terminal = Terminal::new(TestBackend::new(160, 12)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let screen: String = (0..12u16)
        .flat_map(|y| (0..160u16).map(move |x| (x, y)))
        .map(|(x, y)| buffer[(x, y)].symbol().to_string())
        .collect();
    assert!(
        screen.contains("Not searched: Recursive scan blocked"),
        "{screen}"
    );
    drop(picker);
    crate::testing::remove_tree(&root);
}
