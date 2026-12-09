//! Shared test helpers. Every test works in its own folder below
//! `<project>/sandbox/test-runs` and nowhere else.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use undone::History;

/// Path -> file content (`None` for a folder).
pub type Snapshot = BTreeMap<String, Option<Vec<u8>>>;

pub fn snapshot(dir: &Path) -> Snapshot {
    let mut map = Snapshot::new();
    for entry in walkdir::WalkDir::new(dir).min_depth(1) {
        let entry = entry.unwrap();
        let rel = entry
            .path()
            .strip_prefix(dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let content = if entry.file_type().is_dir() {
            None
        } else {
            Some(fs::read(entry.path()).unwrap())
        };
        map.insert(rel, content);
    }
    map
}

pub struct Fixture {
    _tmp: tempfile::TempDir,
    pub sandbox: PathBuf,
    pub work: PathBuf,
    pub data: PathBuf,
}

impl Fixture {
    pub fn new() -> Fixture {
        // No test reads or writes the key store of the person running them.
        static NO_KEY_STORE: std::sync::Once = std::sync::Once::new();
        NO_KEY_STORE.call_once(|| {
            // SAFETY: set once, before any test starts the code that reads it.
            unsafe { std::env::set_var("UNDONE_KEY_STORE", "off") };
            // And no test leaves a background watcher behind (a test that
            // wants one says so).
            unsafe { std::env::set_var("UNDONE_WATCH", "off") };
            // And no test writes into the agents' own settings of the person
            // running them, or acts on what is written there.
            unsafe { std::env::set_var("UNDONE_EVERYWHERE", "off") };
        });
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("sandbox")
            .join("test-runs");
        fs::create_dir_all(&base).unwrap();
        let tmp = tempfile::Builder::new()
            .prefix("t-")
            .tempdir_in(&base)
            .unwrap();
        let sandbox = tmp.path().to_path_buf();
        let work = sandbox.join("work");
        fs::create_dir(&work).unwrap();
        let data = sandbox.join("data");
        Fixture {
            _tmp: tmp,
            sandbox,
            work,
            data,
        }
    }

    pub fn open(&self) -> History {
        History::open(&self.data, Some(&self.sandbox)).unwrap()
    }

    pub fn write(&self, rel: &str, content: &str) {
        let path = self.work.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.work.join(rel)).unwrap()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.work.join(rel).exists()
    }

    pub fn snapshot(&self) -> Snapshot {
        snapshot(&self.work)
    }
}
