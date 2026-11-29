//! Junctions and symbolic links to folders, in the columns and the tree.

use super::*;
use crate::link::make_folder_link;

/// root/{real/inside.txt, link → real, dangling → a folder since removed}
fn linked(name: &str) -> PathBuf {
    let root =
        crate::testing::temp_dir().join(format!("tadoru-links-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::fs::create_dir_all(root.join("gone")).unwrap();
    std::fs::write(root.join("real/inside.txt"), "").unwrap();
    make_folder_link(&root.join("real"), &root.join("link"));
    make_folder_link(&root.join("gone"), &root.join("dangling"));
    std::fs::remove_dir(root.join("gone")).unwrap();
    root
}

/// The screen's rows as text, and the colour the first cell of `needle`
/// is drawn in on the row holding it.
fn draw(picker: &mut Picker, needle: &str) -> (String, Option<ratatui::style::Color>) {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(260, 14)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let mut screen = String::new();
    let mut colour = None;
    for y in 0..buffer.area.height {
        let width = buffer.area.width;
        let from = |x: u16| -> String { (x..width).map(|x| buffer[(x, y)].symbol()).collect() };
        if colour.is_none()
            && let Some(x) = (0..width).find(|&x| from(x).starts_with(needle))
        {
            colour = Some(buffer[(x, y)].fg);
        }
        screen.push_str(&from(0));
        screen.push('\n');
    }
    (screen, colour)
}

#[test]
fn a_link_to_a_folder_is_walked_into_at_its_own_path() {
    let root = linked("browse");
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let sep = std::path::MAIN_SEPARATOR;
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().navigate_to(&root);

    // Shown among the folders, with where it leads after the name, dimmed.
    let (screen, colour) = draw(&mut picker, " → ");
    let real = root.join("real").display().to_string();
    assert!(screen.contains(&format!("link{sep} → ")), "{screen}");
    assert!(screen.contains(&real), "{screen}");
    assert!(screen.contains(" → (missing)"), "{screen}");
    assert_eq!(colour, theme::TRAIL.fg);
    let names: Vec<&str> = picker
        .browser()
        .items()
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, ["link", "real", "dangling"], "folders first");

    // Right goes inside; the path is the link's, not its target's.
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.browser().cwd, root.join("link"));
    assert_eq!(picker.browser().items()[0].name, "inside.txt");
    // Enter goes there too.
    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.browser().selected_path(), Some(root.join("link")));
    assert!(matches!(
        picker.handle_key(key(KeyCode::Enter)),
        Outcome::Accept
    ));
    assert_eq!(picker.browser().target(), root.join("link"));

    // A link that leads nowhere is not entered; Enter stays where it is.
    picker.browser().set_filter("dangling");
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.browser().cwd, root);
    assert_eq!(picker.browser().target(), root);
    drop(picker);
    crate::testing::remove_tree(&root);
}

#[test]
fn the_tree_opens_a_link_to_a_folder_under_its_own_path() {
    let root = linked("tree");
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut picker = test_picker(root.clone(), Mode::Browse);
    picker.browser().navigate_to(&root);
    picker.tree_view.shown = true;
    let (screen, colour) = draw(&mut picker, " → ");
    assert!(
        screen.contains(&root.join("real").display().to_string()),
        "{screen}"
    );
    assert!(screen.contains(" → (missing)"), "{screen}");
    assert_eq!(colour, theme::TRAIL.fg);

    let tree = picker.tree();
    tree.selected = tree
        .nodes()
        .iter()
        .position(|node| node.path == root.join("link"))
        .unwrap();
    assert!(tree.selected_node().is_dir);
    picker.handle_key(key(KeyCode::Right));
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(
        picker.selected_path(),
        Some(root.join("link").join("inside.txt"))
    );

    let tree = picker.tree();
    tree.selected = tree
        .nodes()
        .iter()
        .position(|node| node.path == root.join("dangling"))
        .unwrap();
    let rows = tree.nodes().len();
    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.tree().nodes().len(), rows, "nothing opens");
    assert_eq!(picker.tree().target(), root);
    drop(picker);
    crate::testing::remove_tree(&root);
}
