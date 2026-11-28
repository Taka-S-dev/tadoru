//! Clicks and the wheel, tested against what was drawn.

use super::*;

#[test]
fn double_click_enters_directory_and_filters_its_children() {
    use ratatui::backend::TestBackend;
    let root = std::env::temp_dir().join(format!("tadoru-double-click-{}", std::process::id()));
    std::fs::create_dir_all(root.join("C/ssl")).unwrap();
    std::fs::create_dir_all(root.join("C/other")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(100, 25)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let area = picker.hits.rows.area;
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    picker.handle_mouse(click);
    assert_eq!(picker.browser().cwd, root);
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..click
    });
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    picker.handle_mouse(click);
    assert_eq!(picker.browser().cwd, root.join("C"));
    for ch in "ssl".chars() {
        picker.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    assert_eq!(picker.browser().rows().len(), 1);
    assert_eq!(picker.browser().selected_path(), Some(root.join("C/ssl")));
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    // The path row names the folder being filtered, so the prompt does
    // not repeat it.
    assert!(!screen.contains("[Filter:"), "the label came back");
    let shown = root.join("C");
    assert!(
        screen.contains(&shown.display().to_string()),
        "the path row should name the folder being filtered"
    );
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_click_left_over_from_the_action_menu_does_not_reach_the_list() {
    let root = crate::testing::temp_dir().join(format!("tadoru-guard-{}", std::process::id()));
    let child = root.join("child");
    std::fs::create_dir_all(child.join("grandchild")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().move_selection(0);
    let start = picker.browser().cwd.clone();
    picker.hits.rows = ListArea::new(Rect::new(0, 0, 20, 5), 0, 1);
    let click = |x, y| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };

    // Picking from the menu closes it under the pointer, so the rest of a
    // quick double tap must not land on whatever moved into that spot.
    picker.clicks.block();
    picker.handle_mouse(click(0, 0));
    assert_eq!(picker.browser().cwd, start, "a leftover click got through");

    // The wheel is not a press and keeps working.
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        ..click(0, 0)
    });

    // Once the moment has passed, clicks count again.
    picker.clicks.age();
    assert!(!picker.clicks.blocked());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_mode_tabs_answer_clicks_from_the_border_they_moved_to() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-tabs-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let area = Rect::new(0, 0, 100, 12);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
    terminal.draw(|frame| picker.render(area, frame)).unwrap();

    // The tabs sit on the top border, one row above the box contents.
    assert_eq!(picker.hits.header.y, area.y);
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: picker.hits.modes_x,
        row: picker.hits.header.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(picker.mode, Mode::Dirs);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn browse_sits_apart_from_the_searches_and_each_tab_takes_its_own_clicks() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-groups-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    // The top border, one cell per column: the border glyphs are multi-byte.
    let top_row = |picker: &mut Picker| {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..100u16)
            .map(|x| buffer[(x, 0)].symbol().to_string())
            .collect::<Vec<_>>()
    };
    let find = |cells: &[String], text: &str| -> u16 {
        let len = text.chars().count();
        (0..=cells.len() - len)
            .find(|&x| cells[x..x + len].concat() == text)
            .unwrap_or_else(|| panic!("{text:?} not in {}", cells.concat())) as u16
    };
    let click = |picker: &mut Picker, column: u16| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
    };

    // The two searches share one bracket; browse, which Tab pairs with
    // them, has its own, with the columns and the tree side by side.
    // Recent and favorites are lists over the screen, not tabs.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    find(&top_row(&mut picker), "[dirs|files]  [browse|tree]");

    // The first and last letter of each label switch to that mode.
    for mode in [Mode::Dirs, Mode::Files, Mode::Browse] {
        let start_in = if mode == Mode::Browse {
            Mode::Dirs
        } else {
            Mode::Browse
        };
        for offset in [0, mode.label().len() as u16 - 1] {
            let mut picker = test_picker(root.clone(), start_in);
            let at = find(&top_row(&mut picker), mode.label()) + offset;
            click(&mut picker, at);
            assert_eq!(picker.mode, mode, "{} at +{offset}", mode.label());
        }
    }

    // The space between the groups switches nothing.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let gap = find(&top_row(&mut picker), "]  [") + 1;
    click(&mut picker, gap);
    assert_eq!(picker.mode, Mode::Browse, "the gap switched modes");

    // tree draws browse as a tree, from browse or from a search, and
    // browse draws it as columns again.
    for start_in in [Mode::Browse, Mode::Dirs] {
        let mut picker = test_picker(root.clone(), start_in);
        let at = find(&top_row(&mut picker), "|tree") + 1;
        click(&mut picker, at);
        assert!(picker.in_tree(), "tree from {start_in:?}");
        let at = find(&top_row(&mut picker), "browse");
        click(&mut picker, at);
        assert_eq!(picker.mode, Mode::Browse);
        assert!(!picker.tree_view.shown, "browse from the tree");
    }

    // From a search, browse is columns even if the tree was used last.
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let at = find(&top_row(&mut picker), "|tree") + 1;
    click(&mut picker, at);
    let at = find(&top_row(&mut picker), "dirs");
    click(&mut picker, at);
    assert_eq!(picker.mode, Mode::Dirs);
    let at = find(&top_row(&mut picker), "browse");
    click(&mut picker, at);
    assert!(picker.mode == Mode::Browse && !picker.tree_view.shown);

    crate::testing::remove_tree(&root);
}

#[test]
fn clicking_a_step_of_the_header_path_jumps_to_that_ancestor() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-crumb-{}", std::process::id()));
    let deep = root.join("one").join("two").join("three");
    std::fs::create_dir_all(&deep).unwrap();
    let mut picker = test_picker(deep.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(120, 20)).unwrap();
    terminal
        .draw(|frame| picker.render(Rect::new(0, 0, 120, 20), frame))
        .unwrap();

    // Every visible step offers the directory it names, the last being
    // where we already are.
    let target = root.join("one");
    let (area, _) = picker
        .hits
        .crumbs
        .iter()
        .find(|(_, dir)| dir == &target)
        .expect("the ancestor is clickable")
        .clone();
    picker.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(picker.browser().cwd, target);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn header_buttons_move_back_forward_and_up_and_dim_where_they_cannot() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-nav-{}", std::process::id()));
    let child = root.join("child");
    std::fs::create_dir_all(child.join("grandchild")).unwrap();
    let mut picker = test_picker(child.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
    let draw = |picker: &mut Picker, terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 20), frame))
            .unwrap();
    };
    let button = |picker: &Picker, nav: Nav| {
        picker
            .hits
            .nav
            .iter()
            .find(|(_, kind)| *kind == nav)
            .map(|(area, _)| *area)
    };
    let click = |picker: &mut Picker, area: Rect| {
        picker.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        });
    };

    // Nothing visited yet, so only the step to the parent is offered.
    draw(&mut picker, &mut terminal);
    assert!(button(&picker, Nav::Back).is_none());
    assert!(button(&picker, Nav::Forward).is_none());
    let up = button(&picker, Nav::Up).expect("up is available below the root");
    click(&mut picker, up);
    assert_eq!(picker.browser().cwd, root);

    // Having moved, back becomes available and returns to the child.
    draw(&mut picker, &mut terminal);
    let back = button(&picker, Nav::Back).expect("back after moving up");
    click(&mut picker, back);
    assert_eq!(picker.browser().cwd, child);

    // And forward retraces that step.
    draw(&mut picker, &mut terminal);
    let forward = button(&picker, Nav::Forward).expect("forward after going back");
    click(&mut picker, forward);
    assert_eq!(picker.browser().cwd, root);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_preview_click_targets_child_without_changing_search_for_menu() {
    use ratatui::backend::TestBackend;
    let root = std::env::temp_dir().join(format!("tadoru-preview-mouse-{}", std::process::id()));
    let child = root.join("child");
    std::fs::create_dir_all(&child).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    // The real loop loads the listing before drawing; rendering never does.
    picker.preview = Some((root.clone(), list_dir(&root)));
    terminal
        .draw(|frame| picker.render_preview(Rect::new(40, 3, 35, 12), frame, Some(&root)))
        .unwrap();
    let (area, target) = picker.hits.paths.first().unwrap().clone();
    assert_eq!(target, child);
    let mut click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::CONTROL,
    };
    picker.handle_mouse(click);
    assert_eq!(picker.menu.as_ref().unwrap().target, child);
    assert_eq!(picker.mode, Mode::Dirs);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    click.kind = MouseEventKind::Down(MouseButton::Left);
    click.modifiers = KeyModifiers::NONE;
    picker.handle_mouse(click);
    assert_eq!(picker.mode, Mode::Browse);
    assert_eq!(picker.browser().cwd, child);
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mouse_uses_rendered_rows_and_ignores_blank_space_and_disabled_input() {
    use ratatui::backend::TestBackend;
    let root = std::env::temp_dir().join(format!("tadoru-mouse-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for index in 0..30 {
        std::fs::create_dir_all(root.join(format!("item-{index:02}"))).unwrap();
    }
    let child = root.join("item-00/child");
    std::fs::create_dir_all(&child).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().selected = 20;
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    let ListArea { area, first, .. } = picker.hits.rows;
    assert!(first > 0);
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    picker.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        area.y,
    ));
    assert_eq!(picker.browser().selected, first);
    picker.handle_mouse(mouse(MouseEventKind::ScrollDown, area.x, area.y));
    assert_eq!(picker.browser().selected, first + 3);
    picker.config.mouse = false;
    picker.handle_mouse(mouse(MouseEventKind::ScrollUp, area.x, area.y));
    assert_eq!(picker.browser().selected, first + 3);
    picker.config.mouse = true;
    picker.set_query("item-00");
    picker.refresh_preview();
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    let area = picker.hits.rows.area;
    picker.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        area.x,
        area.y + 2,
    ));
    assert_eq!(picker.browser().selected, 0);
    let (hit, _) = picker
        .hits
        .paths
        .iter()
        .find(|(_, path)| path == &child)
        .unwrap()
        .clone();
    picker.handle_mouse(MouseEvent {
        modifiers: KeyModifiers::CONTROL,
        ..mouse(MouseEventKind::Down(MouseButton::Right), hit.x, hit.y)
    });
    assert_eq!(picker.menu.as_ref().unwrap().target, child);
    assert_eq!(picker.browser().cwd, root);
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(picker.menu.is_none());
    picker.handle_mouse(MouseEvent {
        modifiers: KeyModifiers::CONTROL,
        ..mouse(MouseEventKind::Down(MouseButton::Right), area.x, area.y)
    });
    assert_eq!(picker.menu.as_ref().unwrap().target, root.join("item-00"));
    picker.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    picker.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), hit.x, hit.y));
    assert_eq!(picker.browser().cwd, child);
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    // Another sibling in the parent column navigates to it.
    let sibling = root.join("item-00/sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    picker.browser().refresh();
    terminal
        .draw(|frame| picker.render(Rect::new(2, 5, 90, 15), frame))
        .unwrap();
    let (hit, _) = picker
        .hits
        .paths
        .iter()
        .find(|(_, path)| path == &sibling)
        .unwrap()
        .clone();
    picker.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), hit.x, hit.y));
    assert_eq!(picker.browser().cwd, sibling);
    // The tabs do not start at the first column: the navigation
    // buttons sit in front of them in browse mode.
    let header = picker.hits.header;
    picker.handle_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        picker.hits.modes_x,
        header.y,
    ));
    assert_eq!(picker.mode, Mode::Dirs);
    drop(picker);
    std::fs::remove_dir_all(root).unwrap();
}
