//! The lists of recent places and favorites, and naming a favorite.

use super::*;

#[test]
fn ctrl_n_names_the_selected_folder_s_favorite_from_the_screen() {
    let root = crate::testing::temp_dir().join(format!("tadoru-name-{}", std::process::id()));
    std::fs::create_dir_all(root.join("work")).unwrap();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    // The picker reads and writes favorites through the configuration
    // folder, pointed at this test's own for as long as the guard lives.
    let _config = crate::testing::config_dir(&config);
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().reveal(&root.join("work"));
    assert_eq!(picker.browser().target(), root.join("work"));

    picker.handle_key(ctrl('n'));
    assert!(picker.naming.is_some());
    for c in "wo rk".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    picker.handle_key(key(KeyCode::Enter));
    assert!(picker.naming.is_none());
    let file = crate::favorites::path().unwrap();
    let named = crate::favorites::find(&file, "work")
        .unwrap()
        .expect("named");
    assert_eq!(named.path, root.join("work"));
    assert!(picker.pinned.contains(&root.join("work")));
    assert!(picker.notice.text().unwrap().ends_with("is now :work"));

    // Opens on the name it has; Esc changes nothing, an empty name clears it.
    picker.handle_key(ctrl('n'));
    assert_eq!(picker.naming.as_ref().unwrap().1, "work");
    picker.handle_key(key(KeyCode::Esc));
    assert!(crate::favorites::find(&file, "work").unwrap().is_some());
    picker.handle_key(ctrl('n'));
    for _ in 0..4 {
        picker.handle_key(key(KeyCode::Backspace));
    }
    picker.handle_key(key(KeyCode::Enter));
    assert!(crate::favorites::find(&file, "work").unwrap().is_none());
    assert!(picker.pinned.contains(&root.join("work")), "still pinned");
    drop(_config);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn a_double_click_on_a_place_goes_there_as_right_does() {
    let root = crate::testing::temp_dir().join(format!("tadoru-dblclick-{}", std::process::id()));
    std::fs::create_dir_all(root.join("notes")).unwrap();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("notes"), Some(true), Some("notes")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let source = picker.source_for(Mode::Favorites);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    source.clamp_selection();
    // Where the rows were last drawn.
    picker.hits.places = ListArea::new(Rect::new(10, 10, 50, 4), 0, 1);
    let click = |picker: &mut Picker| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 12,
            row: 10,
            modifiers: KeyModifiers::NONE,
        });
    };

    // One click selects and keeps the list open; the second, on the
    // same row, takes the search to the place and closes it.
    click(&mut picker);
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.selected_path(), Some(root.join("notes")));
    click(&mut picker);
    assert_eq!(picker.places, None);
    assert_eq!(picker.mode, Mode::Dirs);
    assert_eq!(picker.root, root.join("notes"));
    drop(_config);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn the_favorites_list_opens_over_the_screen_and_enter_or_right_take_a_place() {
    let root = crate::testing::temp_dir().join(format!("tadoru-places-{}", std::process::id()));
    std::fs::create_dir_all(root.join("work/inner")).unwrap();
    std::fs::create_dir_all(root.join("notes")).unwrap();
    let config = root.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("work"), Some(true), Some("work")).unwrap();
    crate::favorites::pin(&file, &root.join("notes"), Some(true), Some("notes")).unwrap();
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let settle = |picker: &mut Picker| {
        let source = picker.source_for(Mode::Favorites);
        source.finish_scan();
        while source.matcher.tick(TICK_MS).running {}
        source.clamp_selection();
    };

    // Over a search, the list takes the typing, and Enter chooses the
    // place while the search under it keeps what it had.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.set_query("inn");
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    for c in "not".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    assert_eq!(picker.places_query, "not");
    assert_eq!(picker.query, "inn", "the search's own filter is untouched");
    assert_eq!(picker.selected_path(), Some(root.join("notes")));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        Outcome::Accept
    ));

    // Esc clears what was typed first, then closes the list.
    picker.handle_key(key(KeyCode::Esc));
    assert_eq!(picker.places_query, "");
    assert!(picker.places.is_some());
    picker.handle_key(key(KeyCode::Esc));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Dirs);

    // Right takes the search to the place: it starts there, with the
    // filter cleared, and Ctrl-Left brings both back.
    picker.handle_key(ctrl('s'));
    for c in "work".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    picker.handle_key(key(KeyCode::Right));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Dirs);
    assert_eq!(picker.root, root.join("work"));
    assert_eq!(picker.query, "");
    picker.handle_key(ctrl_left());
    assert_eq!(picker.root, root);
    assert_eq!(picker.query, "inn");

    // Over browse, Right shows the place in its folder, selected.
    picker.handle_key(key(KeyCode::Tab));
    assert_eq!(picker.mode, Mode::Browse);
    picker.handle_key(ctrl('s'));
    for c in "work".chars() {
        picker.handle_key(key(KeyCode::Char(c)));
    }
    settle(&mut picker);
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.browser().cwd, root);
    assert_eq!(picker.browser().target(), root.join("work"));

    // The tab bar has no tab for the lists.
    assert_eq!(
        tabs(),
        [
            (Mode::Dirs, false),
            (Mode::Files, false),
            (Mode::Browse, false),
            (Mode::Browse, true)
        ]
    );
    drop(_config);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn the_lists_of_places_open_from_buttons_after_the_tabs() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-buttons-{}", std::process::id()));
    std::fs::create_dir_all(root.join("config")).unwrap();
    let _config = crate::testing::config_dir(&root.join("config"));
    let top_row = |picker: &mut Picker, width: u16| {
        let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..width)
            .map(|x| buffer[(x, 0)].symbol().to_string())
            .collect::<Vec<_>>()
    };
    let find = |cells: &[String], text: &str| -> Option<u16> {
        let len = text.chars().count();
        (0..=cells.len() - len)
            .find(|&x| cells[x..x + len].concat() == text)
            .map(|x| x as u16)
    };
    let click = |picker: &mut Picker, column: u16| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
    };

    // Outside the brackets, each with its icon.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let row = top_row(&mut picker, 100);
    let favorites = find(&row, "[browse|tree]  ★ favorites  ◷ recent ").unwrap() + 15;
    let recent = find(&row, "◷ recent").unwrap();

    // A click opens the list, the other button swaps, and the same
    // button closes it, as the keys do. The screen under it stays.
    click(&mut picker, favorites);
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.mode, Mode::Dirs);
    click(&mut picker, recent + 5);
    assert_eq!(picker.places, Some(Mode::Recent));
    click(&mut picker, recent);
    assert_eq!(picker.places, None);

    // A screen too narrow for the buttons keeps the tabs and drops them,
    // and a click where they would have been does nothing.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let row = top_row(&mut picker, 40);
    assert!(find(&row, "[dirs|files]  [browse|tree]").is_some());
    assert!(find(&row, "favorites").is_none(), "{}", row.concat());
    click(&mut picker, 33);
    assert_eq!(picker.places, None);
    drop(_config);
    crate::testing::remove_tree(&root);
}

#[test]
fn history_errors_are_visible_on_entry_and_mode_switch_but_empty_history_is_distinct() {
    use ratatui::backend::TestBackend;
    for via_tab in [false, true] {
        for error in [
            Some("cannot run zoxide: missing"),
            Some("zoxide query failed: fixture error"),
            None,
        ] {
            let root = std::env::temp_dir().join("tadoru-nonexistent-history-test-root");
            let mut picker = test_picker(root.clone(), Mode::Browse);
            picker.sources[mode_index(Mode::Recent)] = Some(Source::ended(Mode::Recent, error));
            if via_tab {
                picker.mode = Mode::Files;
            }
            picker.places = Some(Mode::Recent);
            let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
            terminal
                .draw(|frame| picker.render(frame.area(), frame))
                .unwrap();
            let text: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            if let Some(error) = error {
                assert!(text.contains(error), "{text}");
                assert!(text.contains("F5: retry"));
                assert!(!text.contains("No history yet"));
            } else {
                assert!(text.contains("No history yet"));
            }
            // Esc closes the list and leaves the screen under it alone.
            picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            assert!(picker.places.is_none());
            assert_eq!(
                picker.mode,
                if via_tab { Mode::Files } else { Mode::Browse }
            );
        }
    }
}

#[test]
fn the_lists_of_places_open_on_any_width_of_screen() {
    use ratatui::backend::TestBackend;
    let root =
        crate::testing::temp_dir().join(format!("tadoru-places-narrow-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.open_places(Mode::Favorites);
    // A list narrower than the 60 columns it asks for still draws.
    for width in 0..80 {
        for height in [0, 3, 10] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| picker.render(frame.area(), frame))
                .unwrap();
        }
    }
    crate::testing::remove_tree(&root);
}

#[test]
fn keys_the_list_has_no_use_for_reach_the_screen_under_it() {
    let root =
        crate::testing::temp_dir().join(format!("tadoru-places-keys-{}", std::process::id()));
    let deep = root.join("a/b");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join("notes")).unwrap();
    // Outside the folder browsed, so no scan of it meets the favorites.
    let config = root.with_extension("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("notes"), Some(true), Some("notes")).unwrap();
    let key = |code, modifiers| KeyEvent::new(code, modifiers);
    let none = KeyModifiers::NONE;
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);

    // zi opens on the list over browse. The list of keys opens over it,
    // by either key, and the list is still there once it closes.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.open_places(Mode::Favorites);
    for open in [
        key(KeyCode::Char(' '), KeyModifiers::CONTROL),
        key(KeyCode::F(1), none),
        key(KeyCode::Null, none),
    ] {
        picker.handle_key(open);
        assert!(picker.keys.is_some(), "{open:?}");
        assert_eq!(picker.places, Some(Mode::Favorites));
        picker.handle_key(key(KeyCode::Esc, none));
        assert!(picker.keys.is_none());
        assert_eq!(picker.places, Some(Mode::Favorites));
    }

    // With no history the step says so and the list stays.
    for step in [
        ctrl_left(),
        key(KeyCode::Right, KeyModifiers::CONTROL),
        key(KeyCode::Left, KeyModifiers::ALT),
        key(KeyCode::Right, KeyModifiers::ALT),
        ctrl('t'),
    ] {
        picker.handle_key(step);
        assert_eq!(picker.places, Some(Mode::Favorites), "{step:?}");
        assert_eq!(picker.notice.tone(), Some(Tone::Problem), "{step:?}");
        assert_eq!(picker.browser().cwd, root, "{step:?}");
    }

    // With somewhere to go back to, the screen goes there and the list
    // gets out of the way to show it.
    picker.browser().navigate_to(&deep);
    picker.handle_key(ctrl('t'));
    assert_eq!(picker.places, None);
    assert_eq!(picker.browser().cwd, root);
    picker.open_places(Mode::Favorites);
    picker.handle_key(key(KeyCode::Right, KeyModifiers::ALT));
    assert_eq!(picker.places, None);
    assert_eq!(picker.browser().cwd, deep);

    // The keys the list owns are still its own: typing, Backspace and
    // Ctrl-H delete from its filter, not from the screen under it.
    picker.open_places(Mode::Favorites);
    for c in "nox".chars() {
        picker.handle_key(key(KeyCode::Char(c), none));
    }
    picker.handle_key(key(KeyCode::Backspace, none));
    assert_eq!(picker.places_query, "no");
    picker.handle_key(ctrl('h'));
    assert_eq!(picker.places_query, "n");
    assert_eq!(picker.browser().cwd, deep);
    assert_eq!(picker.places, Some(Mode::Favorites));
    drop(picker);
    drop(_config);
    crate::testing::remove_tree(&root);
    crate::testing::remove_tree(&config);
}

#[test]
fn the_lists_open_with_nothing_typed_whatever_the_search_had() {
    let root =
        crate::testing::temp_dir().join(format!("tadoru-places-fresh-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let config = root.with_extension("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.sources[mode_index(Mode::Recent)] = Some(Source::ended(Mode::Recent, None));
    picker.set_query("opnssl");
    // What was typed named something under the search, not a place.
    picker.handle_key(ctrl('s'));
    assert_eq!(picker.places, Some(Mode::Favorites));
    assert_eq!(picker.places_query, "");
    picker.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    picker.handle_key(ctrl('r'));
    assert_eq!(picker.places, Some(Mode::Recent));
    assert_eq!(picker.places_query, "", "the other list starts afresh too");
    assert_eq!(picker.query, "opnssl", "the search keeps its own");
    drop(picker);
    drop(_config);
    crate::testing::remove_tree(&root);
    crate::testing::remove_tree(&config);
}

#[test]
fn the_favorites_open_in_the_middle_over_a_greyed_screen() {
    use ratatui::backend::TestBackend;
    let root =
        crate::testing::temp_dir().join(format!("tadoru-places-middle-{}", std::process::id()));
    std::fs::create_dir_all(root.join("work")).unwrap();
    std::fs::create_dir_all(root.join("notes")).unwrap();
    let config = crate::testing::temp_dir().join(format!(
        "tadoru-places-middle-config-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let file = crate::favorites::path().unwrap();
    crate::favorites::pin(&file, &root.join("work"), Some(true), Some("work")).unwrap();
    crate::favorites::pin(&file, &root.join("notes"), Some(true), None).unwrap();

    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.open_places(Mode::Favorites);
    let source = picker.source_for(Mode::Favorites);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    let (width, height) = (100u16, 30u16);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y: u16| -> String { (0..width).map(|x| buffer[(x, y)].symbol()).collect() };
    // The column where `text` starts on row `y`, counted in cells.
    let column = |y: u16, text: &str| -> Option<u16> {
        let cells: Vec<&str> = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
        let want: Vec<String> = text.chars().map(String::from).collect();
        (0..cells.len().saturating_sub(want.len()))
            .find(|&x| want.iter().enumerate().all(|(i, c)| cells[x + i] == c))
            .map(|x| x as u16)
    };

    // The panel's top border is as far from the top as its bottom border is
    // from the bottom, give or take a row, and as far in from either side.
    let top = (0..height)
        .find(|&y| row(y).contains("╭ Favorites"))
        .unwrap();
    let bottom = (top..height)
        .find(|&y| row(y).contains("Enter: cd"))
        .unwrap();
    assert!(
        (top as i32 - (height - 1 - bottom) as i32).abs() <= 1,
        "{top} {bottom}"
    );
    let left = column(top, "╭").unwrap();
    let right = width - 1 - column(top, "╮").unwrap();
    assert!((left as i32 - right as i32).abs() <= 1, "{left} {right}");

    // What is outside the panel is greyed out.
    assert_eq!(buffer[(0, 0)].fg, ratatui::style::Color::Indexed(239));

    // A named favorite shows its :name; one without shows its folder's
    // name there, drawn as the names are, with no colon.
    let text: Vec<String> = (top..=bottom).map(row).collect();
    let named = text.iter().find(|line| line.contains(":work")).unwrap();
    assert!(named.contains("work"), "{text:?}");
    let y = top
        + text
            .iter()
            .position(|line| line.contains("notes  "))
            .unwrap() as u16;
    let x = column(y, "notes").unwrap();
    assert!(!row(y).contains(":notes"), "{text:?}");
    // The same colour as the path beside it, not greyed as a hint is.
    // The path is the first thing after the blanks that follow the name,
    // whatever the system's paths start with.
    let path_x = (x + "notes".len() as u16..width)
        .skip_while(|&cx| buffer[(cx, y)].symbol() != " ")
        .find(|&cx| buffer[(cx, y)].symbol() != " ")
        .unwrap();
    assert_eq!(buffer[(x, y)].fg, buffer[(path_x, y)].fg);

    drop(picker);
    drop(_config);
    crate::testing::remove_tree(&root);
    crate::testing::remove_tree(&config);
}
