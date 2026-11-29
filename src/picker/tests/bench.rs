//! Local measurements, ignored by default. Set TADORU_BENCH_ROOT and run
//! them in release mode with --ignored.

use super::*;

/// What browsing costs, as a mode switch and a walk would do it.
#[test]
#[ignore = "local memory measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_browse_memory() {
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let mib = || -> f64 {
        let output = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {}).WorkingSet64", std::process::id()),
            ])
            .output()
            .expect("powershell");
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            / 1048576.0
    };
    eprintln!("baseline mib={:.1}", mib());

    // Open the way c does, let the scan finish, then Tab across to browse.
    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    eprintln!("dirs_scanned mib={:.1}", mib());

    picker.toggle_browse();
    assert_eq!(picker.mode, Mode::Browse);
    eprintln!("entered_browse mib={:.1}", mib());

    // Walk down into the first directory at each level, then back up.
    for step in 1..=6 {
        let before = picker.browser().cwd.clone();
        picker.browser().enter();
        let cwd = picker.browser().cwd.clone();
        eprintln!("descend_{step} mib={:.1} cwd={}", mib(), cwd.display());
        if cwd == before {
            break;
        }
    }
    for _ in 0..6 {
        picker.browser().up();
    }
    eprintln!(
        "back_up mib={:.1} cwd={}",
        mib(),
        picker.browser().cwd.display()
    );

    // Tab out: the browse location becomes the scan root, so every list
    // starts again from there.
    picker.toggle_browse();
    picker.source().finish_scan();
    while picker.source().matcher.tick(TICK_MS).running {}
    let items = picker.source().matcher.snapshot().item_count();
    eprintln!(
        "left_browse_and_rescanned mode={} items={items} root={} mib={:.1}",
        picker.mode.label(),
        picker.root.display(),
        mib()
    );
}

/// Mode switching used to stall: leaving browse threw away every cached
/// source on the drawing thread, and finishing a scan sorted its result
/// there too. Both are measured here so a regression is visible.
#[test]
#[ignore = "local performance measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_mode_switch() {
    use std::time::Instant;
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let config = Config::default();

    let mut source = Source::start(Mode::Files, &root, &config, config.scan_limit);
    source.finish_scan();
    while source.matcher.tick(TICK_MS).running {}
    let count = source.matcher.snapshot().item_count();
    let start = Instant::now();
    source.refresh_browse_order();
    assert!(source.in_browse_order());
    eprintln!(
        "take_browse_order items={count} ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.0
    );

    for wait_ms in [0, 60] {
        let source = Source::start(Mode::Files, &root, &config, config.scan_limit);
        std::thread::sleep(Duration::from_millis(wait_ms));
        let start = Instant::now();
        source.retire();
        eprintln!(
            "retire_mid_scan_after_{wait_ms}ms ms={:.3}",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }

    let mut picker = test_picker(root.clone(), Mode::Dirs);
    picker.source().finish_scan();
    picker.mode = Mode::Files;
    picker.source().finish_scan();
    picker.mode = Mode::Browse;
    picker.browser().enter();
    let start = Instant::now();
    picker.toggle_browse();
    eprintln!(
        "switch_out_of_browse ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.0
    );
}

#[test]
#[ignore = "local performance measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_local_tree() {
    use ratatui::backend::TestBackend;
    use std::time::Instant;
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    assert!(root.is_dir());
    eprintln!(
        "root={} OS={} arch={} profile={} excludes={:?}",
        root.display(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        Config::default().exclude
    );
    for mode in [Mode::Dirs, Mode::Files] {
        for trial in 1..=3 {
            let start = Instant::now();
            let mut source = Source::start(
                mode,
                &root,
                &Config::default(),
                Config::default().scan_limit,
            );
            source.finish_scan();
            assert!(source.scan_error().is_none());
            let scan = start.elapsed();
            while source.matcher.tick(TICK_MS).running {}
            source.refresh_browse_order();
            let ready = start.elapsed();
            let count = source.matcher.snapshot().item_count();
            let filter_start = Instant::now();
            source.set_query("src", false);
            while source.matcher.tick(TICK_MS).running {}
            let filter = filter_start.elapsed();
            eprintln!(
                "mode={} trial={trial} items={count} scan_ms={:.3} ready_ms={:.3} filter_ms={:.3}",
                mode.label(),
                scan.as_secs_f64() * 1000.0,
                ready.as_secs_f64() * 1000.0,
                filter.as_secs_f64() * 1000.0
            );
        }
    }
    let start = Instant::now();
    let mut picker = test_picker(root, Mode::Browse);
    picker.browser();
    let load = start.elapsed();
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal
        .draw(|frame| picker.render(frame.area(), frame))
        .unwrap();
    let mut samples = Vec::new();
    for _ in 0..100 {
        let start = Instant::now();
        terminal
            .draw(|frame| picker.render(frame.area(), frame))
            .unwrap();
        samples.push(start.elapsed());
    }
    samples.sort();
    eprintln!(
        "browse_load_ms={:.3} cached_render_p50_ms={:.3} cached_render_p95_ms={:.3} (TestBackend, excludes terminal I/O and process startup)",
        load.as_secs_f64() * 1000.0,
        samples[49].as_secs_f64() * 1000.0,
        samples[94].as_secs_f64() * 1000.0
    );
}

/// What a keystroke costs with the top of the list put in order: nucleo's
/// matching, then the re-ordering `tick` does once the matches change. The
/// re-ordering runs on the thread that draws, so it has to fit in a frame
/// beside the matching.
#[test]
#[ignore = "local performance measurement; set TADORU_BENCH_ROOT and run in release mode"]
fn benchmark_typing_order() {
    use std::time::Instant;
    let root = std::env::var_os("TADORU_BENCH_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap());
    let config = Config::default();
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    for mode in [Mode::Dirs, Mode::Files] {
        // While the walk is still running every frame re-orders, with the
        // matches growing under it.
        let mut source = Source::start(mode, &root, &config, config.scan_limit);
        source.set_query("s", false);
        let mut samples = Vec::new();
        loop {
            let scanning = source.scanning();
            let running = source.matcher.tick(TICK_MS).running;
            let start = Instant::now();
            if source.refresh_view() {
                samples.push(ms(start));
            }
            if !scanning && !running {
                break;
            }
        }
        samples.sort_by(f64::total_cmp);
        let at = |q: f64| samples[((samples.len() - 1) as f64 * q) as usize];
        eprintln!(
            "mode={} during_scan reorders={} order_p50_ms={:.3} order_p95_ms={:.3} order_max_ms={:.3}",
            mode.label(),
            samples.len(),
            at(0.5),
            at(0.95),
            at(1.0)
        );

        let mut query = String::new();
        for c in ["s", "r", "c", " ", "m", "a"] {
            query.push_str(c);
            let start = Instant::now();
            source.set_query(&query, true);
            while source.matcher.tick(TICK_MS).running {}
            let matching = ms(start);
            let start = Instant::now();
            source.tick();
            let ordering = ms(start);
            eprintln!(
                "mode={} query={query:?} matched={} match_ms={matching:.3} order_ms={ordering:.3}",
                mode.label(),
                source.count()
            );
        }
    }
}
