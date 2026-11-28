//! What reaches the screen, and what drawing is not allowed to do.

use super::*;

#[test]
fn drawing_never_reads_a_directory_so_a_scroll_burst_costs_nothing() {
    use ratatui::backend::TestBackend;
    let root =
        crate::testing::temp_dir().join(format!("tadoru-preview-idle-{}", std::process::id()));
    std::fs::create_dir_all(root.join("child")).unwrap();
    let mut picker = test_picker(root.clone(), Mode::Browse);
    let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();

    // Every frame drawn while input is still queued must leave the listing
    // alone, otherwise a fast scroll queues one directory read per notch.
    for _ in 0..5 {
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 20), frame))
            .unwrap();
        assert!(
            picker.preview.is_none(),
            "rendering loaded a directory listing"
        );
    }

    // Once the queue drains the update phase fills it in.
    picker.refresh_preview();
    let (path, names) = picker.preview.clone().expect("listing after refresh");
    assert_eq!(path, root.join("child"));
    assert!(names.is_empty(), "child is empty: {names:?}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_notice_reaches_the_screen_in_its_own_colour() {
    use ratatui::backend::TestBackend;
    let root = crate::testing::temp_dir().join(format!("tadoru-notice-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();

    for (mode, expected) in [
        (Mode::Browse, theme::NOTICE_BAD),
        (Mode::Dirs, theme::NOTICE_BAD),
    ] {
        let mut picker = test_picker(root.clone(), mode);
        picker.notice.problem("Cannot open it: denied".into());
        let mut terminal = Terminal::new(TestBackend::new(90, 12)).unwrap();
        terminal
            .draw(|frame| picker.render(Rect::new(0, 0, 90, 12), frame))
            .unwrap();

        // Find the message on the bottom border and check it is not drawn
        // in the same colour as the key hints it replaced.
        let buffer = terminal.backend().buffer();
        let bottom = 11;
        // Count in columns, not bytes: the border glyphs are multi-byte.
        let cells: Vec<&str> = (0..90).map(|x| buffer[(x, bottom)].symbol()).collect();
        let at = (0..cells.len() - 6)
            .find(|&x| cells[x..x + 6].concat() == "Cannot")
            .unwrap_or_else(|| panic!("{mode:?}: {}", cells.concat())) as u16;
        assert_eq!(buffer[(at, bottom)].fg, expected.fg.unwrap(), "{mode:?}");
        assert_ne!(buffer[(at, bottom)].fg, theme::BORDER.fg.unwrap());
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_tab_hints_stay_on_a_narrow_screen() {
    let root = crate::testing::temp_dir().join(format!("tadoru-hints-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    for width in [80u16, 120] {
        for (mode, wanted) in [(Mode::Dirs, "Tab: browse"), (Mode::Browse, "Tab: dirs")] {
            let mut picker = test_picker(root.clone(), mode);
            let mut terminal =
                Terminal::new(ratatui::backend::TestBackend::new(width, 12)).unwrap();
            terminal
                .draw(|frame| picker.render(frame.area(), frame))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let bottom: String = (0..width).map(|x| buffer[(x, 11)].symbol()).collect();
            // Whole, and first: what does not fit is left off the end
            // rather than cut from the start of the line. Nothing but
            // border comes before it, however much or little of that
            // the hints leave room for.
            let (before, _) = bottom
                .split_once(&format!(" {wanted}  "))
                .unwrap_or_else(|| panic!("{width} {mode:?}: {bottom}"));
            assert!(
                before.chars().all(|ch| ch == '╰' || ch == '─'),
                "{width} {mode:?}: {bottom}"
            );
        }
    }
    crate::testing::remove_tree(&root);
}
