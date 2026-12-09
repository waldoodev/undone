//! The watcher records every saved version by itself.

mod common;

use common::Fixture;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use undone::watch::{Options, watch};
use undone::{History, PointKind};

/// Waits until the history has `count` save points (the watcher is slower than the test).
fn wait_for_points(fx: &Fixture, count: u64) {
    let started = Instant::now();
    loop {
        let points = fx.open().last_point();
        if points >= count {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the watcher recorded {points} save points, expected {count}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn every_saved_version_is_recorded_while_watching() {
    let fx = Fixture::new();
    fx.write("doc.txt", "version 1");
    fx.write("other.txt", "other");
    fx.open().protect(&fx.work, &[]).unwrap();

    // Something changes before the watcher starts: it is picked up at the start.
    fx.write("other.txt", "changed while nobody watched");

    let stop = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (data, sandbox, stop) = (fx.data.clone(), fx.sandbox.clone(), stop.clone());
        std::thread::spawn(move || {
            let open = || History::open(&data, Some(&sandbox));
            let options = Options {
                quiet: Duration::from_millis(150),
                max_wait: Duration::from_secs(1),
            };
            watch(&open, &options, &stop, &mut |_| {})
        })
    };
    wait_for_points(&fx, 2);

    fx.write("doc.txt", "version 2");
    wait_for_points(&fx, 3);
    fx.write("doc.txt", "version 3");
    wait_for_points(&fx, 4);
    fx.write("sub/new.txt", "a new file in a new folder");
    std::fs::remove_file(fx.work.join("other.txt")).unwrap();
    wait_for_points(&fx, 5);
    // Let the watcher finish with whatever the last burst still delivers.
    std::thread::sleep(Duration::from_millis(1500));

    stop.store(true, Ordering::Relaxed);
    watcher.join().unwrap().unwrap();

    let mut history = fx.open();
    let (_, items, _) = history.diff(None).unwrap();
    assert!(items.is_empty(), "the watcher missed something: {items:?}");
    assert!(
        history
            .log(50)
            .unwrap()
            .iter()
            .rev()
            .skip(1)
            .all(|point| point.kind == PointKind::Auto)
    );

    // Each version in between can be brought back.
    history.undo(Some(3), &[], false).unwrap();
    assert_eq!(fx.read("doc.txt"), "version 2");
    assert!(!fx.exists("sub"));
    history.undo(Some(2), &[], false).unwrap();
    assert_eq!(fx.read("doc.txt"), "version 1");
    assert_eq!(fx.read("other.txt"), "changed while nobody watched");
    history.undo(Some(1), &[], false).unwrap();
    assert_eq!(fx.read("other.txt"), "other");
}
