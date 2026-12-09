//! End-to-end tests of the engine. Every test works in its own folder below
//! `<project>/sandbox/test-runs` and nowhere else.

mod common;

use common::{Fixture, Snapshot};
use std::fs;
use std::path::Path;
use std::time::Duration;
use undone::engine::Refused;
use undone::{ChangeKind, History, PointKind, Root};

#[allow(clippy::permissions_set_readonly_false)]
fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).unwrap();
}

fn remove_any(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path).unwrap(),
        Ok(_) => fs::remove_file(path).unwrap(),
        Err(_) => {}
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

const NAMES: [&str; 4] = ["a", "b", "c", "ż"];

/// Creates, overwrites or removes a random file or folder. Names are reused,
/// so files turn into folders and back.
fn random_change(rng: &mut Rng, root: &Path) {
    let depth = 1 + rng.below(3) as usize;
    let mut path = root.to_path_buf();
    for level in 0..depth {
        path.push(NAMES[rng.below(4) as usize]);
        if level + 1 < depth && !path.is_dir() {
            remove_any(&path);
            fs::create_dir(&path).unwrap();
        }
    }
    match rng.below(10) {
        0..=5 => {
            if path.is_dir() || rng.below(2) == 0 {
                remove_any(&path);
            }
            let content: Vec<u8> = if rng.below(4) == 0 {
                b"the same text in many places".to_vec()
            } else {
                (0..rng.below(3000)).map(|_| rng.next() as u8).collect()
            };
            fs::write(&path, content).unwrap();
        }
        6..=7 => {
            if !path.is_dir() {
                remove_any(&path);
                fs::create_dir(&path).unwrap();
            }
        }
        _ => remove_any(&path),
    }
}

#[test]
fn undo_puts_everything_back_and_redo_takes_the_undo_back() {
    let fx = Fixture::new();
    fx.write("keep.txt", "same");
    fx.write("edit.txt", "version one");
    fx.write("gone.txt", "delete me");
    fx.write("dir/inner/deep.txt", "deep");
    fs::create_dir(fx.work.join("empty")).unwrap();
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let before = fx.snapshot();

    fx.write("edit.txt", "version two, longer");
    fs::remove_file(fx.work.join("gone.txt")).unwrap();
    fs::remove_dir_all(fx.work.join("dir")).unwrap();
    fs::remove_dir(fx.work.join("empty")).unwrap();
    fx.write("new/file.txt", "brand new");
    let changed = fx.snapshot();
    assert_ne!(before, changed);

    let report = history.undo(None, &[], false).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!((report.restored, report.deleted), (3, 1));
    assert_eq!(fx.snapshot(), before);

    let report = history.redo().unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.snapshot(), changed);

    // The first state is still reachable after all of that.
    history.undo(Some(1), &[], false).unwrap();
    assert_eq!(fx.snapshot(), before);
}

#[test]
fn random_histories_always_come_back_exactly() {
    for seed in [1u64, 7, 42] {
        let fx = Fixture::new();
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut history = fx.open();
        let (_, first) = history.protect(&fx.work, &[]).unwrap();
        let mut saved: Vec<(u64, Snapshot)> = vec![(first.point.unwrap().id, fx.snapshot())];
        for round in 0..25 {
            for _ in 0..1 + rng.below(6) {
                random_change(&mut rng, &fx.work);
            }
            let outcome = history.mark(Some(format!("round {round}")), None).unwrap();
            assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
            saved.push((outcome.point.unwrap().id, fx.snapshot()));
        }
        for _ in 0..12 {
            // Half of the time there are changes no save point has seen yet.
            if rng.below(2) == 0 {
                for _ in 0..3 {
                    random_change(&mut rng, &fx.work);
                }
            }
            let before_undo = fx.snapshot();
            let (id, expected) = &saved[rng.below(saved.len() as u64) as usize];
            let report = history.undo(Some(*id), &[], false).unwrap();
            assert!(
                report.failed.is_empty(),
                "seed {seed}, undo to #{id}: {:?}",
                report.failed
            );
            assert!(
                report.warnings.is_empty(),
                "seed {seed}, undo to #{id}: {:?}",
                report.warnings
            );
            assert!(
                &fx.snapshot() == expected,
                "seed {seed}: undo to #{id} gave a different tree"
            );
            if report.point.is_some() && rng.below(3) == 0 {
                let report = history.redo().unwrap();
                assert!(
                    report.failed.is_empty(),
                    "seed {seed}, redo: {:?}",
                    report.failed
                );
                assert!(
                    fx.snapshot() == before_undo,
                    "seed {seed}: redo after undo to #{id} gave a different tree"
                );
            }
        }
    }
}

#[test]
fn excluded_folders_are_left_alone() {
    let fx = Fixture::new();
    fx.write("app.js", "v1");
    fx.write("node_modules/lib/index.js", "lib v1");
    fx.write("private/key.txt", "key v1");
    let mut history = fx.open();
    history.protect(&fx.work, &["private".to_string()]).unwrap();

    fx.write("app.js", "v2");
    fx.write("node_modules/lib/index.js", "lib v2");
    fx.write("node_modules/other.js", "new");
    fx.write("private/key.txt", "key v2");
    let (_, items, _) = history.diff(None).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].path.as_str(), items[0].kind),
        ("app.js", ChangeKind::Modified)
    );

    let report = history.undo(None, &[], false).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.read("app.js"), "v1");
    assert_eq!(fx.read("node_modules/lib/index.js"), "lib v2");
    assert_eq!(fx.read("node_modules/other.js"), "new");
    assert_eq!(fx.read("private/key.txt"), "key v2");
}

#[test]
fn unusual_names_and_read_only_files() {
    let fx = Fixture::new();
    fx.write("zażółć gęślą jaźń.txt", "polski");
    fx.write("日本語/ファイル.txt", "nihongo");
    fx.write("with space & (brackets) [1].txt", "odd");
    fx.write("locked.txt", "locked v1");
    let locked = fx.work.join("locked.txt");
    set_read_only(&locked, true);
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let before = fx.snapshot();

    set_read_only(&locked, false);
    fx.write("locked.txt", "locked v2");
    set_read_only(&locked, true);
    fs::remove_dir_all(fx.work.join("日本語")).unwrap();
    fx.write("zażółć gęślą jaźń.txt", "zmienione");
    fs::remove_file(fx.work.join("with space & (brackets) [1].txt")).unwrap();

    let report = history.undo(None, &[], false).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.snapshot(), before);
    assert!(fs::metadata(&locked).unwrap().permissions().readonly());
    set_read_only(&locked, false);
}

#[test]
fn nothing_outside_the_sandbox_is_accepted() {
    let fx = Fixture::new();
    let outside = Fixture::new();
    fx.write("inside.txt", "inside");
    outside.write("outside.txt", "outside");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    let error = history.protect(&outside.work, &[]).unwrap_err().to_string();
    assert!(error.contains("outside the sandbox"), "{error}");
    let error = history
        .protect(fx.sandbox.parent().unwrap(), &[])
        .unwrap_err()
        .to_string();
    assert!(error.contains("outside the sandbox"), "{error}");
    let error = history
        .undo(None, &[outside.work.join("outside.txt")], false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("not inside a protected folder"), "{error}");

    // A history that was edited by hand to point outside is refused as well.
    history.config.roots.push(Root {
        id: "r9".into(),
        path: fs::canonicalize(&outside.work)
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        added_ms: 0,
        excludes: Vec::new(),
    });
    history.save_config().unwrap();
    drop(history);
    let error = History::open(&fx.data, Some(&fx.sandbox))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("outside the sandbox"), "{error}");

    // The history itself must be inside the sandbox, and nothing is created otherwise.
    let stray = outside.sandbox.join("stray-data");
    let error = History::open(&stray, Some(&fx.sandbox))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("outside the sandbox"), "{error}");
    assert!(!stray.exists());

    if cfg!(feature = "sandbox-only") {
        assert!(History::open(&outside.data, None).is_err());
        assert!(!outside.data.exists());
    }
    assert_eq!(outside.snapshot().len(), 1);
    assert_eq!(outside.read("outside.txt"), "outside");
}

#[test]
fn whole_drives_home_folders_and_system_folders_are_never_protected() {
    let fx = Fixture::new();
    for dir in [
        "home/me/shop",
        "home/me/AppData/Local/Code",
        "Windows/System32",
    ] {
        fs::create_dir_all(fx.work.join(dir)).unwrap();
    }
    let canon = |rel: &str| fs::canonicalize(fx.work.join(rel)).unwrap();
    let mut history = fx.open();
    // A pretend computer inside the sandbox: its home, its system and its programs' data.
    history.refused = Some(Refused {
        homes: vec![canon("home/me")],
        system: vec![canon("Windows")],
        busy: vec![canon("home/me/AppData/Local")],
    });
    for (dir, why) in [
        ("home/me", "your whole home folder"),
        ("home", "your home folder is inside it"),
        ("Windows/System32", "the system"),
        ("home/me/AppData/Local", "their own data"),
    ] {
        let error = history
            .protect(&fx.work.join(dir), &[])
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("is not protected yet")
                && error.contains(why)
                && error.contains("--anyway"),
            "{dir}: {error}"
        );
        assert!(history.caution(&fx.work.join(dir)).is_some(), "{dir}");
    }
    assert_eq!(history.last_point(), 0, "nothing was saved");
    // The folders people work in are fine, also inside the busy ones.
    history.protect(&fx.work.join("home/me/shop"), &[]).unwrap();
    history
        .protect(&fx.work.join("home/me/AppData/Local/Code"), &[])
        .unwrap();
    assert!(history.caution(&fx.work.join("home/me/shop")).is_none());
    // Told what it is and asked for all the same, a big folder is protected too.
    history.anyway = true;
    history.protect(&fx.work.join("Windows"), &[]).unwrap();

    // A whole drive: the top of any path.
    let top = canon("home").ancestors().last().unwrap().to_path_buf();
    assert_eq!(Refused::default().why(&top), Some("that is a whole drive"));
    // This computer's own folders are found.
    let here = Refused::of_this_computer();
    assert!(
        !here.homes.is_empty() && !here.system.is_empty(),
        "{here:?}"
    );
    assert_eq!(
        here.why(&here.homes[0]),
        Some("that is your whole home folder")
    );
    assert_eq!(
        here.why(&here.system[0].join("some-program")),
        Some("it belongs to the system or to installed programs")
    );
    // A folder among the temporary files is an ordinary place to work in.
    // (On a Mac they are all under /private, next to folders of the system.)
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    assert_eq!(here.why(&temp.join("some-project")), None, "{temp:?}");
}

#[test]
fn changes_no_save_point_has_seen_survive_an_undo() {
    let fx = Fixture::new();
    fx.write("notes.txt", "v1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("notes.txt", "v2, never saved by hand");
    fx.write("extra.txt", "extra");

    let report = history.undo(None, &[], false).unwrap();
    assert!(report.saved_before.is_some());
    assert_eq!(fx.read("notes.txt"), "v1");
    assert!(!fx.exists("extra.txt"));
    let kinds: Vec<PointKind> = history
        .log(10)
        .unwrap()
        .iter()
        .map(|point| point.kind)
        .collect();
    assert_eq!(
        kinds,
        [PointKind::Undo, PointKind::PreUndo, PointKind::Baseline]
    );

    history.redo().unwrap();
    assert_eq!(fx.read("notes.txt"), "v2, never saved by hand");
    assert_eq!(fx.read("extra.txt"), "extra");
}

#[test]
fn undo_can_be_limited_to_one_file_or_folder() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    fx.write("b.txt", "b1");
    fx.write("sub/c.txt", "c1");
    fx.write("sub/d.txt", "d1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "a2");
    fx.write("b.txt", "b2");
    fx.write("sub/c.txt", "c2");
    fs::remove_file(fx.work.join("sub/d.txt")).unwrap();
    fx.write("sub/new.txt", "new");

    history.undo(None, &[fx.work.join("a.txt")], false).unwrap();
    assert_eq!(fx.read("a.txt"), "a1");
    assert_eq!(fx.read("b.txt"), "b2");
    assert_eq!(fx.read("sub/c.txt"), "c2");

    history
        .undo(Some(1), &[fx.work.join("sub")], false)
        .unwrap();
    assert_eq!(fx.read("sub/c.txt"), "c1");
    assert_eq!(fx.read("sub/d.txt"), "d1");
    assert!(!fx.exists("sub/new.txt"));
    assert_eq!(fx.read("b.txt"), "b2");
}

#[test]
fn looking_changes_nothing() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    fx.write("b.txt", "b1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "a2");
    fs::remove_file(fx.work.join("b.txt")).unwrap();
    fx.write("c.txt", "c");
    let changed = fx.snapshot();

    let (since, items, _) = history.diff(None).unwrap();
    assert_eq!(since, 1);
    let found: Vec<(&str, ChangeKind)> = items
        .iter()
        .map(|item| (item.path.as_str(), item.kind))
        .collect();
    assert_eq!(
        found,
        [
            ("a.txt", ChangeKind::Modified),
            ("b.txt", ChangeKind::Deleted),
            ("c.txt", ChangeKind::Added)
        ]
    );

    let report = history.undo(None, &[], true).unwrap();
    assert!(report.dry_run);
    assert_eq!(report.planned.len(), 3);
    assert_eq!(fx.snapshot(), changed);
    assert_eq!(history.last_point(), 1);
}

#[test]
fn files_that_could_not_be_saved_are_never_deleted_or_replaced() {
    let fx = Fixture::new();
    fx.write("small.txt", "small");
    fx.write("grows.txt", "tiny");
    let mut history = fx.open();
    history.config.max_file_bytes = 64;
    history.save_config().unwrap();
    history.protect(&fx.work, &[]).unwrap();

    let big = "x".repeat(500);
    fx.write("big.bin", &big);
    fx.write("grows.txt", &big);
    fx.write("small.txt", "changed");
    let outcome = history.mark(Some("with big files".into()), None).unwrap();
    assert_eq!(outcome.warnings.len(), 2, "{:?}", outcome.warnings);

    let report = history.undo(Some(1), &[], false).unwrap();
    assert_eq!(report.failed.len(), 2, "{:?}", report.failed);
    assert_eq!(fx.read("small.txt"), "small");
    assert_eq!(fx.read("big.bin"), big);
    assert_eq!(fx.read("grows.txt"), big);
}

#[test]
fn history_survives_a_restart_and_a_lost_state_file() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let first = fx.snapshot();
    fx.write("a.txt", "two");
    fx.write("b/c.txt", "c");
    history
        .mark(Some("second".into()), Some("test-agent".into()))
        .unwrap();
    fs::remove_file(fx.work.join("a.txt")).unwrap();
    history.mark(None, None).unwrap();
    let last = fx.snapshot();
    drop(history);

    fs::remove_file(fx.data.join("state").join("r1.json")).unwrap();
    let mut history = fx.open();
    assert_eq!(history.last_point(), 3);
    let (_, items, _) = history.diff(None).unwrap();
    assert!(items.is_empty(), "{items:?}");
    assert_eq!(
        history.log(10).unwrap()[1].agent.as_deref(),
        Some("test-agent")
    );

    history.undo(Some(1), &[], false).unwrap();
    assert_eq!(fx.snapshot(), first);
    history.redo().unwrap();
    assert_eq!(fx.snapshot(), last);
}

#[test]
fn a_damaged_saved_copy_is_noticed_and_nothing_is_lost() {
    let fx = Fixture::new();
    fx.write("doc.txt", "the original text");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("doc.txt", "the newer text");

    for entry in walkdir::WalkDir::new(fx.data.join("blobs")).min_depth(2) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            fs::write(entry.path(), b"garbage").unwrap();
        }
    }
    let report = history.undo(None, &[], false).unwrap();
    assert_eq!(report.failed.len(), 1, "{:?}", report.failed);
    assert_eq!(fx.read("doc.txt"), "the newer text");
    assert_eq!(
        fx.snapshot().len(),
        1,
        "no temporary file may be left behind"
    );
}

#[test]
fn a_damaged_saved_copy_is_replaced_when_the_same_content_is_saved_again() {
    let fx = Fixture::new();
    fx.write("doc.txt", "the original text");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    // The saved copy gets damaged, as a power cut before it reached the disk can do.
    for entry in walkdir::WalkDir::new(fx.data.join("blobs")).min_depth(2) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            fs::write(entry.path(), b"garbage").unwrap();
        }
    }
    fx.write("doc.txt", "the original text, edited");
    history.mark(Some("two".to_string()), None).unwrap();
    // The same content as the damaged copy is saved again: the fresh copy takes its place.
    fx.write("doc.txt", "the original text");
    history.mark(Some("three".to_string()), None).unwrap();
    fx.write("doc.txt", "something else");

    let report = history.undo(Some(3), &[], false).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.read("doc.txt"), "the original text");
}

#[test]
fn the_first_copy_is_checked_later_and_repaired_after_a_power_cut() {
    let fx = Fixture::new();
    fx.write("doc.txt", "text that never changes again");
    fx.write("other.txt", "another file");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    // A power cut right after the first copy: the saved copies are damaged
    // (one is garbage, one is cut down to nothing), the originals are fine.
    let mut blobs: Vec<std::path::PathBuf> = walkdir::WalkDir::new(fx.data.join("blobs"))
        .min_depth(2)
        .into_iter()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .collect();
    blobs.sort();
    assert_eq!(blobs.len(), 2);
    fs::write(&blobs[0], b"garbage").unwrap();
    fs::write(&blobs[1], b"").unwrap();

    // The time for the check comes (here: set to "now" by hand).
    let state_path = fx.data.join("state").join("r1.json");
    let mut state: serde_json::Value =
        serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    assert!(
        state["check_after_ns"].as_i64().unwrap() > 0,
        "the first copy is marked for a later check"
    );
    state["check_after_ns"] = serde_json::json!(1);
    fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();

    // The next automatic save point reads every saved copy back and repairs it.
    assert!(
        history.mark_auto(None).unwrap().point.is_none(),
        "nothing changed, so no save point"
    );
    let state: serde_json::Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    assert!(
        state.get("check_after_ns").is_none(),
        "the check is done once"
    );

    // Now an agent deletes the files: they can be brought back.
    fs::remove_file(fx.work.join("doc.txt")).unwrap();
    fs::remove_file(fx.work.join("other.txt")).unwrap();
    let report = history.undo(Some(1), &[], false).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.read("doc.txt"), "text that never changes again");
    assert_eq!(fx.read("other.txt"), "another file");
}

#[test]
fn old_history_can_be_cleaned_up_and_the_rest_still_works() {
    let fx = Fixture::new();
    fx.write("a.txt", "v1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    for (label, text) in [("two", "v2"), ("three", "v3"), ("four", "v4")] {
        fx.write("a.txt", text);
        history.mark(Some(label.to_string()), None).unwrap();
    }

    // Looking first removes nothing.
    let plan = history.clean(3, true).unwrap();
    assert_eq!(
        (
            plan.dry_run,
            plan.points_removed,
            plan.versions_removed,
            plan.oldest_kept
        ),
        (true, 2, 1, 3)
    );
    assert_eq!(history.log(10).unwrap().len(), 4);

    // Save points #1 and #2 go, and the one saved copy only they needed ("v1").
    let done = history.clean(3, false).unwrap();
    assert_eq!((done.points_removed, done.versions_removed), (2, 1));
    assert_eq!(
        history
            .log(10)
            .unwrap()
            .iter()
            .map(|point| point.id)
            .collect::<Vec<_>>(),
        [4, 3]
    );
    assert_eq!(history.status().unwrap().points, 2);
    assert_eq!(
        history.compare(2, Some(3)).unwrap()[0].changes.len(),
        1,
        "what the oldest kept save point changed can still be shown"
    );

    // Going back to a kept save point works, and so does taking that back.
    history.undo(Some(3), &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "v3");
    history.redo().unwrap();
    assert_eq!(fx.read("a.txt"), "v4");
    // A cleaned-up save point says so, and nothing is touched.
    let error = history.undo(Some(1), &[], false).unwrap_err().to_string();
    assert!(error.contains("cleaned up"), "{error}");
    assert_eq!(fx.read("a.txt"), "v4");

    // After opening the history again, new save points carry on.
    drop(history);
    let mut history = fx.open();
    fx.write("a.txt", "v5");
    let point = history
        .mark(Some("five".to_string()), None)
        .unwrap()
        .point
        .unwrap();
    assert!(point.id > 4);
    history.undo(Some(4), &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "v4");
    // Cleaning again with nothing old removes nothing that is needed.
    let again = history.clean(history.first_point(), false).unwrap();
    assert_eq!(again.points_removed, 0);
    history.redo().unwrap();
    assert_eq!(fx.read("a.txt"), "v5");
}

#[test]
fn a_folder_can_be_forgotten_and_protected_again() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "two");
    history.mark(Some("edit".to_string()), None).unwrap();

    assert!(
        history.forget(&fx.work.join("a.txt")).is_err(),
        "only a protected folder itself can be forgotten"
    );
    history.forget(&fx.work).unwrap();
    assert!(history.config.roots.is_empty());
    assert!(
        history.log(10).unwrap().is_empty(),
        "its save points are no longer listed"
    );
    assert_eq!(fx.read("a.txt"), "two", "the folder itself is not touched");
    assert!(
        history.forget(&fx.work).is_err(),
        "it is not protected any more"
    );

    // Its save points and saved copies go at the next clean-up.
    let report = history.clean(history.first_point(), false).unwrap();
    assert_eq!(
        (
            report.points_removed,
            report.versions_removed,
            report.points_left
        ),
        (2, 2, 0)
    );
    let status = history.status().unwrap();
    assert_eq!((status.points, status.stored_versions), (0, 0));
    assert!(history.undo(None, &[], false).is_err());

    // Protecting it again starts a fresh history, also after opening the
    // history again. Save point numbers are not used a second time.
    drop(history);
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let points: Vec<(u64, PointKind)> = history
        .log(10)
        .unwrap()
        .iter()
        .map(|point| (point.id, point.kind))
        .collect();
    assert_eq!(points, [(3, PointKind::Baseline)]);
    fx.write("a.txt", "three");
    history.undo(None, &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "two");
}

#[test]
fn a_forgotten_folder_does_not_come_back_when_it_is_protected_again() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "two");
    history.mark(Some("old history".to_string()), None).unwrap();
    history.forget(&fx.work).unwrap();

    // No clean-up in between: the old save points are still on the disk.
    fx.write("a.txt", "three");
    history.protect(&fx.work, &[]).unwrap();
    let labels: Vec<PointKind> = history
        .log(10)
        .unwrap()
        .iter()
        .map(|point| point.kind)
        .collect();
    assert_eq!(
        labels,
        [PointKind::Baseline],
        "the old save points are not listed"
    );
    assert!(
        history
            .file_history(&fx.work.join("a.txt"))
            .unwrap()
            .1
            .len()
            == 1,
        "and not part of the file's history"
    );
    fx.write("a.txt", "four");
    history.mark(Some("new history".to_string()), None).unwrap();

    // A clean-up frees what only the old history needed ("one" and "two"),
    // and what the new one needs is all still there.
    let report = history.clean(history.first_point(), false).unwrap();
    assert_eq!((report.points_removed, report.versions_removed), (2, 2));
    history.undo(Some(3), &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "three");
    history.redo().unwrap();
    assert_eq!(fx.read("a.txt"), "four");
}

#[test]
fn a_lost_settings_file_never_makes_a_clean_up_throw_things_away() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "two");
    history.mark(Some("edit".to_string()), None).unwrap();
    drop(history);

    // The settings are gone: Undone no longer knows which folders it protects.
    fs::remove_file(fx.data.join("config.json")).unwrap();
    let mut history = fx.open();
    assert!(history.config.roots.is_empty());
    let report = history.clean(history.last_point(), false).unwrap();
    assert_eq!(
        report.versions_removed, 0,
        "nothing it does not know about is removed"
    );
    assert_eq!(history.status().unwrap().stored_versions, 2);

    // Protecting the folder again starts a history of its own, with a
    // number no earlier folder had.
    let (root, _) = history.protect(&fx.work, &[]).unwrap();
    assert_eq!(root.id, "r2");
    assert_eq!(history.log(10).unwrap().len(), 1);
    fx.write("a.txt", "three");
    history.undo(None, &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "two");
}

#[test]
fn a_quiet_folder_survives_the_clean_up_of_a_busy_one() {
    let fx = Fixture::new();
    let other = fx.sandbox.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("o.txt"), "o").unwrap();
    fx.write("a.txt", "v0");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    history.protect(&other, &[]).unwrap();
    // Forty save points in one folder; the other one is never looked at.
    for number in 1..=40 {
        fx.write("a.txt", &format!("v{number}"));
        history
            .mark_in(&fx.work, PointKind::Auto, None, None, false)
            .unwrap();
    }
    let report = history.clean(history.last_point() - 2, false).unwrap();
    assert_eq!((report.points_removed, report.points_left), (39, 3));
    drop(history);

    // The quiet folder still works: a change in it is seen and can be undone.
    let mut history = fx.open();
    fs::write(other.join("o.txt"), "changed").unwrap();
    let point = history
        .mark(Some("after".to_string()), None)
        .unwrap()
        .point
        .unwrap();
    assert_eq!(point.counts.modified, 1);
    history.undo(Some(point.id - 1), &[], false).unwrap();
    assert_eq!(fs::read_to_string(other.join("o.txt")).unwrap(), "o");
    assert_eq!(fx.read("a.txt"), "v40");
}

#[test]
fn files_written_just_before_a_scan_are_not_read_again_forever() {
    let fx = Fixture::new();
    for number in 0..20 {
        fx.write(&format!("file{number}.txt"), "content");
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let scan_time = || {
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(fx.data.join("state/r1.json")).unwrap(),
        )
        .unwrap()["scan_ns"]
            .as_i64()
            .unwrap()
    };
    let first = scan_time();

    // The files were written in the seconds before the first copy. A second
    // change in the same clock tick would not show, so the next scan reads
    // them to be sure. Looking (no save point) notes down that it did ...
    assert!(history.diff(None).unwrap().1.is_empty());
    let looked = scan_time();
    assert!(looked > first);
    // ... and so does an automatic save that finds nothing.
    assert!(history.mark_auto(None).unwrap().point.is_none());
    let saved = scan_time();
    assert!(saved > looked);

    // Once the files are old enough they are not read again, so the time
    // of the last scan stays where it is.
    std::thread::sleep(Duration::from_millis(3200));
    history.mark_auto(None).unwrap();
    let settled = scan_time();
    assert!(settled > saved);
    history.mark_auto(None).unwrap();
    assert!(history.diff(None).unwrap().1.is_empty());
    assert_eq!(scan_time(), settled);

    // A change is still seen.
    fx.write("file3.txt", "changed");
    assert_eq!(
        history
            .mark_auto(None)
            .unwrap()
            .point
            .unwrap()
            .counts
            .modified,
        1
    );
}

#[test]
fn a_change_that_keeps_size_and_time_is_still_found_after_a_look() {
    let fx = Fixture::new();
    for number in 0..20 {
        fx.write(&format!("file{number}.txt"), "content");
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    // The same size and the same time stamp, but other content: only
    // reading the file shows it.
    let path = fx.work.join("file3.txt");
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, "CONTENT").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    for _ in 0..2 {
        let changed: Vec<String> = history
            .diff(None)
            .unwrap()
            .1
            .iter()
            .map(|item| item.path.clone())
            .collect();
        assert_eq!(changed, ["file3.txt"]);
    }
    assert_eq!(
        history
            .mark_auto(None)
            .unwrap()
            .point
            .unwrap()
            .counts
            .modified,
        1
    );
    assert!(history.diff(None).unwrap().1.is_empty());
    assert_eq!(fx.read("file3.txt"), "CONTENT");
}

#[test]
fn the_first_and_last_save_point_are_found_without_reading_the_whole_folder() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    for number in 2..=70 {
        history
            .mark(Some(format!("save point {number}")), None)
            .unwrap();
    }
    drop(history);
    let range = |history: &History| (history.first_point(), history.last_point());
    let mut history = fx.open();
    assert_eq!(range(&history), (1, 70));
    history.clean(23, false).unwrap();
    drop(history);
    let mut history = fx.open();
    assert_eq!(range(&history), (23, 70));
    assert_eq!(
        history
            .mark(Some("one more".to_string()), None)
            .unwrap()
            .point
            .unwrap()
            .id,
        71
    );
    drop(history);

    // A wrong note of where the row starts (a clean-up that was cut short
    // leaves one) is noticed, and the folder is read instead.
    let config_path = fx.data.join("config.json");
    for wrong in [5, 40, 500] {
        let mut config: serde_json::Value =
            serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
        config["first_point"] = wrong.into();
        fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
        assert_eq!(range(&fx.open()), (23, 71), "with a note that says {wrong}");
    }
}

/// Not part of the normal run (it only measures): `cargo test --release
/// --test roundtrip -- --ignored --nocapture a_long_history`.
#[test]
#[ignore = "slow; times a history of 10,000 save points"]
fn a_long_history_stays_usable() {
    let fx = Fixture::new();
    for number in 0..200 {
        fx.write(&format!("src/file{number}.txt"), "content\n");
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    drop(history);
    // Months of use: ten thousand save points, as the engine writes them.
    let points = fx.data.join("points");
    for id in 2..=10_000u64 {
        let point = undone::Point {
            id,
            time_ms: 1_700_000_000_000 + id as i64 * 60_000,
            kind: PointKind::Auto,
            label: Some(format!("edit {id}")),
            agent: Some("claude-code".to_string()),
            dir: None,
            prompt: None,
            roots: Vec::new(),
        };
        fs::write(
            points.join(format!("{id:010}.json")),
            serde_json::to_vec(&point).unwrap(),
        )
        .unwrap();
    }
    let timed = |what: &str, start: std::time::Instant| {
        let took = start.elapsed();
        eprintln!("{what}: {} ms", took.as_millis());
        took
    };
    let now = std::time::Instant::now;

    let start = now();
    let mut history = fx.open();
    let opened = timed("open the history", start);
    assert_eq!(history.last_point(), 10_000);
    let start = now();
    history.mark_auto(None).unwrap();
    timed("first automatic save (catches the state up)", start);
    drop(history);
    let start = now();
    let mut history = fx.open();
    history.mark_auto(None).unwrap();
    let saved = timed("open + automatic save, nothing changed", start);
    let start = now();
    assert_eq!(history.log(50).unwrap().len(), 50);
    timed("the newest 50 save points", start);
    let start = now();
    assert_eq!(history.log(usize::MAX).unwrap().len(), 10_000);
    timed("all 10,000 save points (the window, once)", start);
    let start = now();
    history.status().unwrap();
    timed("status", start);
    let start = now();
    assert_eq!(
        history
            .file_history(&fx.work.join("src/file7.txt"))
            .unwrap()
            .1
            .len(),
        1
    );
    timed("history of one file", start);
    let start = now();
    assert!(history.undo(Some(1), &[], true).unwrap().planned.is_empty());
    timed("what going back to the oldest save point would do", start);
    let start = now();
    let report = history.clean(9_001, false).unwrap();
    timed("clean-up of 9,000 save points", start);
    assert_eq!((report.points_removed, report.points_left), (9_000, 1_000));
    assert!(opened.as_secs() < 2 && saved.as_secs() < 2);
}

#[test]
fn comparing_two_save_points_sums_up_what_lies_between() {
    let fx = Fixture::new();
    fx.write("a.txt", "v1");
    fx.write("gone.txt", "was here");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "v2");
    fx.write("short-lived.txt", "made and deleted again");
    history.mark(Some("two".to_string()), None).unwrap();
    fx.write("a.txt", "v3");
    fx.write("new.txt", "new");
    fs::remove_file(fx.work.join("short-lived.txt")).unwrap();
    fs::remove_file(fx.work.join("gone.txt")).unwrap();
    history.mark(Some("three".to_string()), None).unwrap();

    let between = |since: u64, until: u64| -> Vec<(String, ChangeKind)> {
        history
            .compare(since, Some(until))
            .unwrap()
            .iter()
            .flat_map(|diff| diff.changes.iter())
            .map(|change| (change.path.clone(), change.kind()))
            .collect()
    };
    assert_eq!(
        between(1, 3),
        [
            ("a.txt".to_string(), ChangeKind::Modified),
            ("gone.txt".to_string(), ChangeKind::Deleted),
            ("new.txt".to_string(), ChangeKind::Added)
        ]
    );
    assert_eq!(between(2, 3).len(), 4);
    assert!(between(3, 3).is_empty());
    // The first of the two is the content before, the last the content after.
    let diffs = history.compare(1, Some(3)).unwrap();
    let a = diffs[0]
        .changes
        .iter()
        .find(|change| change.path == "a.txt")
        .unwrap();
    let text = |entry: &Option<undone::Entry>| match entry {
        Some(undone::Entry::File { hash, .. }) => {
            String::from_utf8(history.read_blob(hash).unwrap()).unwrap()
        }
        _ => String::new(),
    };
    assert_eq!(
        (text(&a.before), text(&a.after)),
        ("v1".to_string(), "v3".to_string())
    );
}

#[test]
fn every_version_of_one_file_is_listed() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    fx.write("b.txt", "b");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    fx.write("a.txt", "two!");
    history.mark(Some("edit a".to_string()), None).unwrap();
    fx.write("b.txt", "bb");
    history.mark(Some("edit b".to_string()), None).unwrap();
    fs::remove_file(fx.work.join("a.txt")).unwrap();
    history.mark(Some("delete a".to_string()), None).unwrap();

    let (path, versions) = history.file_history(&fx.work.join("a.txt")).unwrap();
    assert_eq!(path, "a.txt");
    let seen: Vec<(u64, ChangeKind, Option<u64>)> = versions
        .iter()
        .map(|version| (version.point.id, version.what, version.size))
        .collect();
    assert_eq!(
        seen,
        [
            (4, ChangeKind::Deleted, None),
            (2, ChangeKind::Modified, Some(4)),
            (1, ChangeKind::Added, Some(3))
        ]
    );

    // Any listed version can be brought back, alone.
    history
        .undo(Some(2), &[fx.work.join("a.txt")], false)
        .unwrap();
    assert_eq!(fx.read("a.txt"), "two!");
    assert_eq!(fx.read("b.txt"), "bb");
}

#[test]
fn file_times_come_back_too() {
    let fx = Fixture::new();
    fx.write("a.txt", "one");
    let original = fs::metadata(fx.work.join("a.txt"))
        .unwrap()
        .modified()
        .unwrap();
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    fx.write("a.txt", "two");
    assert_ne!(
        fs::metadata(fx.work.join("a.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        original
    );

    history.undo(None, &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "one");
    assert_eq!(
        fs::metadata(fx.work.join("a.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        original
    );
}

#[test]
fn a_mass_change_raises_the_alarm_and_normal_work_does_not() {
    let fx = Fixture::new();
    for i in 0..40 {
        fx.write(&format!("docs/file{i}.txt"), &format!("my document {i}"));
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let limit = history.config.alarm_files;
    assert_eq!(limit, 25);

    fx.write("docs/file1.txt", "a normal edit");
    fx.write("docs/new.txt", "a new file");
    let normal = history.mark_auto(None).unwrap().point.unwrap();
    assert!(!normal.is_mass_change(limit));

    // Something "encrypts" every file at once.
    for i in 0..40 {
        fx.write(&format!("docs/file{i}.txt"), "x8#k@!encrypted");
    }
    let burst = history.mark_auto(None).unwrap().point.unwrap();
    assert!(burst.is_mass_change(limit));

    history.undo(Some(burst.id - 1), &[], false).unwrap();
    assert_eq!(fx.read("docs/file7.txt"), "my document 7");
    assert_eq!(fx.read("docs/file1.txt"), "a normal edit");
}

#[test]
fn several_folders_and_overlapping_ones() {
    let fx = Fixture::new();
    let second = fx.sandbox.join("second");
    fs::create_dir(&second).unwrap();
    fx.write("sub/a.txt", "a1");
    fs::write(second.join("b.txt"), "b1").unwrap();
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    history.protect(&second, &[]).unwrap();

    assert!(history.protect(&fx.work, &[]).is_err());
    assert!(history.protect(&fx.work.join("sub"), &[]).is_err());
    assert!(history.protect(&fx.sandbox, &[]).is_err());
    assert!(history.protect(&fx.data, &[]).is_err());
    assert_eq!(history.config.roots.len(), 2);

    fx.write("sub/a.txt", "a2");
    fs::write(second.join("b.txt"), "b2").unwrap();
    fs::write(second.join("new.txt"), "new").unwrap();
    let report = history.undo(None, &[], false).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.read("sub/a.txt"), "a1");
    assert_eq!(fs::read_to_string(second.join("b.txt")).unwrap(), "b1");
    assert!(!second.join("new.txt").exists());
}
