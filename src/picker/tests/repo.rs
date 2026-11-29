//! Ctrl-G: up to the root of the repository, from a search and from browse.

use super::*;

/// `outer` is a repository holding another, `inner`, whose `.git` is a file
/// as in a submodule. Returns the fixture's folder, outer and inner.
fn nested_repositories(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let base = crate::testing::temp_dir().join(format!("tadoru-{name}-{}", std::process::id()));
    let outer = base.join("outer");
    let inner = outer.join("inner");
    std::fs::create_dir_all(outer.join(".git")).unwrap();
    std::fs::create_dir_all(inner.join("src").join("deep")).unwrap();
    std::fs::write(inner.join(".git"), "gitdir: ../.git/modules/inner\n").unwrap();
    (base, outer, inner)
}

/// A picker that sees no repository above the temporary directory, whatever
/// the machine running the test has there.
fn picker_at(root: PathBuf, mode: Mode) -> Picker {
    let mut picker = test_picker(root, mode);
    picker.config.exclude_roots = crate::testing::temp_dir()
        .ancestors()
        .map(PathBuf::from)
        .collect();
    picker
}

fn ctrl_g() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)
}

#[test]
fn in_a_search_ctrl_g_starts_from_each_enclosing_root_and_ctrl_left_undoes_it() {
    let (base, outer, inner) = nested_repositories("repo-search");
    let deep = inner.join("src").join("deep");
    let mut picker = picker_at(deep.clone(), Mode::Dirs);
    picker.set_query("main");

    picker.handle_key(ctrl_g());
    assert_eq!(picker.root, inner);
    assert_eq!(picker.query, "main", "what was typed stays");
    // At a root it goes on to the repository around it.
    picker.handle_key(ctrl_g());
    assert_eq!(picker.root, outer);
    // With none further up it says so and stays.
    picker.handle_key(ctrl_g());
    assert_eq!(picker.root, outer);
    assert_eq!(picker.notice.text(), Some("Not inside a repository"));
    assert_eq!(picker.notice.tone(), Some(Tone::Problem));

    picker.handle_key(ctrl_left());
    assert_eq!(picker.root, inner);
    picker.handle_key(ctrl_left());
    assert_eq!(picker.root, deep);
    assert_eq!(picker.query, "main");
    drop(picker);
    crate::testing::remove_tree(&base);
}

#[test]
fn in_browse_ctrl_g_goes_up_with_the_folder_it_came_through_selected() {
    let (base, outer, inner) = nested_repositories("repo-browse");
    let deep = inner.join("src").join("deep");
    let mut picker = picker_at(deep.clone(), Mode::Browse);

    picker.handle_key(ctrl_g());
    assert_eq!(picker.browser().cwd, inner);
    assert_eq!(picker.browser().selected_path(), Some(inner.join("src")));
    // The row in the panel of keys presses the same key.
    picker.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
    picker.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert!(picker.keys.is_none());
    assert_eq!(picker.browser().cwd, outer);
    assert_eq!(picker.browser().selected_path(), Some(inner.clone()));

    // Recorded in browse's own history.
    picker.handle_key(ctrl_left());
    assert_eq!(picker.browser().cwd, inner);
    picker.handle_key(ctrl_left());
    assert_eq!(picker.browser().cwd, deep);

    // The tree is rooted where browse is, so it moves the same way.
    picker.toggle_tree();
    assert!(picker.in_tree());
    picker.handle_key(ctrl_g());
    assert_eq!(picker.tree().root, inner);
    assert_eq!(picker.tree().selected_path(), Some(inner.join("src")));
    drop(picker);
    crate::testing::remove_tree(&base);
}

#[test]
fn ctrl_g_in_a_tree_search_searches_again_from_the_new_top() {
    let (base, _outer, inner) = nested_repositories("repo-tree-search");
    let deep = inner.join("src").join("deep");
    let mut picker = picker_at(deep, Mode::Browse);
    picker.toggle_tree();
    picker.set_tree_query("needle");
    assert!(picker.tree_view.searching());

    picker.handle_key(ctrl_g());
    assert_eq!(picker.browser().cwd, inner);
    assert_eq!(picker.tree_view.query, "needle");
    assert!(picker.tree_view.searching());
    assert_eq!(picker.tree().root, inner);
    drop(picker);
    crate::testing::remove_tree(&base);
}

#[test]
fn ctrl_g_and_the_rows_of_the_keys_close_a_list_of_places() {
    let (base, _outer, inner) = nested_repositories("repo-places");
    let config = base.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let _config = crate::testing::config_dir(&config);
    let deep = inner.join("src").join("deep");

    // Ctrl-G moves the screen under the list, so the list makes way.
    let mut picker = picker_at(deep.clone(), Mode::Browse);
    picker.open_places(Mode::Favorites);
    picker.handle_key(ctrl_g());
    assert!(picker.places.is_none());
    assert_eq!(picker.browser().cwd, inner);

    // A row of the keys that changes screen closes it as its shortcut does.
    let mut picker = picker_at(deep, Mode::Browse);
    picker.open_places(Mode::Favorites);
    picker.handle_key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
    assert!(picker.keys.is_some());
    picker.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    assert!(picker.places.is_none());
    assert_eq!(picker.mode, Mode::Files);
    drop(picker);
    crate::testing::remove_tree(&base);
}
