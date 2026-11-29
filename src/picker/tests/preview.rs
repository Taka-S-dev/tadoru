//! The preview pane, read off the drawing thread.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use super::*;
use crate::browse::Item;

fn press(picker: &mut Picker, code: KeyCode) -> Outcome {
    picker.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn screen(picker: &mut Picker) -> String {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(100, 12)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..12)
        .map(|y| {
            (0..100)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                + "\n"
        })
        .collect()
}

/// Browse in a folder holding `names`, each a folder.
fn browse_over(tag: &str, names: &[&str]) -> (PathBuf, Picker) {
    let root =
        crate::testing::temp_dir().join(format!("tadoru-preview-{tag}-{}", std::process::id()));
    for name in names {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let picker = test_picker(root.clone(), Mode::Browse);
    (root, picker)
}

#[test]
fn a_slow_folder_shows_that_it_is_being_read_and_keys_still_answer() {
    let (root, mut picker) = browse_over("slow", &["slow"]);
    // Blocks until the test lets it go, as a stalled share would.
    let (open, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let reader: Reader = Arc::new(move |_: &Path| {
        gate.lock().unwrap().recv().ok();
        Ok(vec![Item {
            name: "inside".into(),
            is_dir: false,
            link: None,
        }])
    });
    picker.preview = Preview::new(reader).with_waits(
        std::time::Duration::from_millis(16),
        std::time::Duration::from_secs(60),
    );

    let started = Instant::now();
    assert!(picker.refresh_preview());
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    let text = screen(&mut picker);
    assert!(text.contains("· reading…"), "{text}");
    // The loop goes on answering the keyboard meanwhile.
    assert!(!picker.tick());
    assert!(matches!(press(&mut picker, KeyCode::Esc), Outcome::Cancel));

    open.send(()).unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while !picker.tick() {
        assert!(Instant::now() < deadline, "the listing never arrived");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let text = screen(&mut picker);
    assert!(
        text.contains("inside") && !text.contains("reading"),
        "{text}"
    );
    crate::testing::remove_tree(&root);
}

#[test]
fn an_unreadable_folder_says_why() {
    let (root, mut picker) = browse_over("denied", &["locked"]);
    let reader: Reader = Arc::new(|_: &Path| Err(std::io::ErrorKind::PermissionDenied.into()));
    picker.preview = Preview::new(reader);
    picker.refresh_preview();
    let text = screen(&mut picker);
    assert!(text.contains("(unreadable: access denied)"), "{text}");
    crate::testing::remove_tree(&root);
}

#[test]
fn moving_back_reuses_the_listing_and_f5_reads_it_again() {
    let (root, mut picker) = browse_over("cache", &["a", "b"]);
    // F5 also reloads the favorite markers, so they come from a place of the
    // test's own.
    let config = crate::testing::temp_dir().join(format!(
        "tadoru-preview-cache-config-{}",
        std::process::id()
    ));
    let _config = crate::testing::config_dir(&config);
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    let reader: Reader = Arc::new(move |_: &Path| {
        counter.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    });
    picker.preview = Preview::new(reader);

    picker.refresh_preview();
    press(&mut picker, KeyCode::Down);
    picker.refresh_preview();
    press(&mut picker, KeyCode::Up);
    picker.refresh_preview();
    assert_eq!(reads.load(Ordering::SeqCst), 2, "a and b, once each");
    assert_eq!(
        picker.preview.listing(&root.join("a")),
        Some(&Listing::Ready(Vec::new().into()))
    );

    press(&mut picker, KeyCode::F(5));
    picker.refresh_preview();
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    press(&mut picker, KeyCode::Down);
    picker.refresh_preview();
    assert_eq!(reads.load(Ordering::SeqCst), 4, "b was forgotten too");
    crate::testing::remove_tree(&root);
    let _ = std::fs::remove_dir_all(&config);
}
