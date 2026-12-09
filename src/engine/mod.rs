//! The engine: scans protected folders, records save points and puts earlier
//! states back.
//!
//! Safety rules that everything here follows:
//! 1. Nothing on disk is deleted or overwritten unless its current content is
//!    already in the store.
//! 2. History is append-only. An undo records the state before and after
//!    itself, so it can always be taken back.
//! 3. With a sandbox folder set, nothing outside it is read or changed.

mod clean;
mod files;
mod read;
mod refused;
mod save;
mod scan;
mod state;
mod tasks;
mod undo;

pub use refused::Refused;
pub use scan::show_progress;
pub use state::diff_states;
pub use tasks::UndoThat;

use crate::model::*;
use crate::store::Store;
use files::*;
use refused::*;
use serde::Serialize;
use state::*;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Error(format!("damaged history file: {error}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

/// Temporary files Undone writes next to a file it restores.
const TMP_PREFIX: &str = ".undone-tmp-";
/// A file changed this close to a scan is read again at the next scan, because
/// a second change in the same clock tick would not show in its timestamp.
const RACY_NS: i64 = 3_000_000_000;
/// A scan that had to read at least this many files again, without finding
/// a change, writes the state down (see `mark_inner`).
const READ_AGAIN_LIMIT: usize = 8;
/// How long after the first copy of a folder its saved copies are checked:
/// long enough for the system to have written them to the disk.
const SETTLE_NS: i64 = 120_000_000_000;
/// How much of what the person asked an AI agent for is kept with the
/// task's save point, in characters.
pub const ASKED_MAX: usize = 2000;
/// Requests further apart than this are not taken as one piece of work.
const EARLIER_MS: i64 = 2 * 60 * 60 * 1000;
/// How many tasks that changed nothing "undo that" steps over on its way
/// back to one that did.
const TASKS_BACK: usize = 8;
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// For finding slow spots: with the environment variable `UNDONE_TIMING`
/// set, the engine says on the error output how long its steps took.
struct Clock(Option<std::time::Instant>);

impl Clock {
    fn start() -> Clock {
        Clock(std::env::var_os("UNDONE_TIMING").map(|_| std::time::Instant::now()))
    }

    fn lap(&self, what: &str) {
        if let Some(start) = self.0 {
            eprintln!("[timing] {what}: {} ms", start.elapsed().as_millis());
        }
    }
}

pub fn now_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

pub fn now_ms() -> i64 {
    now_ns() / 1_000_000
}

/// A path as people write it (without the Windows `\\?\` prefix).
pub fn display_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct Counts {
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
}

#[derive(Serialize, Debug, Clone)]
pub struct PointInfo {
    pub id: u64,
    pub time_ms: i64,
    pub kind: PointKind,
    pub label: Option<String>,
    pub agent: Option<String>,
    /// The protected folder this point was taken for, when it covers only one.
    pub dir: Option<String>,
    pub counts: Counts,
    /// The protected folders (their ids) in which this point changed a file.
    #[serde(skip)]
    pub changed_in: Vec<String>,
}

impl PointInfo {
    /// True when this point changed or deleted so many files at once that
    /// it may be a runaway program (or ransomware) rather than normal work.
    pub fn is_mass_change(&self, alarm_files: usize) -> bool {
        matches!(self.kind, PointKind::Auto | PointKind::Mark)
            && self.counts.modified + self.counts.deleted >= alarm_files.max(1)
    }
}

/// The label of the save point an agent's hook makes when the agent says it
/// is done. What changes after it, without the agent's name on it, is the
/// person's own work again.
pub const TASK_END: &str = "after task";

/// The protected folders of the history in `data_dir`, read without
/// opening it, so without waiting for whoever is using it. For what runs
/// very often (an agent's hook before every tool call, in every folder) and
/// mostly has nothing to do with a protected folder.
/// `None`: they cannot be read right now; open the history instead.
pub fn protected_folders(data_dir: &Path) -> Option<Vec<Root>> {
    match fs::read(data_dir.join("config.json")) {
        Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
            .ok()
            .map(|config| config.roots),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

/// True for a path of one of Undone's own short-lived files inside a
/// protected folder (a file being put back, a request left for the
/// watcher). Their names start alike; they are never part of a save point.
pub fn own_temp(path: &Path) -> bool {
    own_temp_part(path).is_some()
}

/// The part of `path` up to and including the first name that is one of
/// Undone's own short-lived ones (see `own_temp`).
pub fn own_temp_part(path: &Path) -> Option<PathBuf> {
    let mut so_far = PathBuf::new();
    for part in path.components() {
        so_far.push(part);
        if part
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.starts_with(TMP_PREFIX))
        {
            return Some(so_far);
        }
    }
    None
}

/// The folder among `roots` that contains `path`, if any.
pub fn root_of(roots: &[Root], path: &Path) -> Option<Root> {
    let absolute = resolve(path).ok()?;
    roots
        .iter()
        .find(|root| absolute.starts_with(Path::new(&root.path)))
        .cloned()
}

/// What the person asked an AI agent for.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    /// The request that started the task.
    pub task: String,
    /// Their requests shortly before it in the same folder, oldest first.
    pub earlier: Vec<String>,
}

/// The differences in one protected folder between two moments.
#[derive(Debug, Clone)]
pub struct RootDiff {
    /// The folder as people write it.
    pub root: String,
    /// The folder as stored (may carry the Windows `\\?\` prefix).
    pub root_path: String,
    pub changes: Vec<Change>,
}

/// The new state of one protected folder, ready to be recorded.
struct Update {
    root: String,
    scan_ns: i64,
    /// See `StateFile::check_after_ns`.
    check_after_ns: i64,
    /// This scan read every saved copy back.
    checked: bool,
    changes: Vec<Change>,
    entries: State,
}

#[derive(Serialize, Debug, Default)]
pub struct MarkOutcome {
    /// The new save point; `None` when nothing had changed.
    pub point: Option<PointInfo>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct DiffItem {
    pub root: String,
    pub path: String,
    pub kind: ChangeKind,
    pub is_dir: bool,
}

#[derive(Serialize, Debug, Default)]
pub struct UndoReport {
    pub target: u64,
    pub dry_run: bool,
    /// Point holding the state from right before the undo, if anything had changed.
    pub saved_before: Option<u64>,
    /// Point recorded after the undo.
    pub point: Option<u64>,
    pub restored: usize,
    pub deleted: usize,
    /// What the undo changes on disk (added = brought back, deleted = removed).
    pub planned: Vec<DiffItem>,
    /// Things that could not be put back; they were left untouched.
    pub failed: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct RootStatus {
    pub path: String,
    pub entries: usize,
}

/// One saved version of a file: the save point that recorded it and what
/// happened to the file there.
#[derive(Serialize, Debug, Clone)]
pub struct FileVersion {
    pub point: PointInfo,
    pub what: ChangeKind,
    /// The file's size after that save point (`None`: it was deleted).
    pub size: Option<u64>,
}

/// What a clean-up removed (or, with `dry_run`, would remove).
#[derive(Serialize, Debug, Default)]
pub struct CleanReport {
    pub dry_run: bool,
    pub points_removed: u64,
    pub versions_removed: u64,
    pub bytes_freed: u64,
    /// How many save points are left.
    pub points_left: u64,
    /// The oldest save point that is kept (if any is left).
    pub oldest_kept: u64,
}

#[derive(Serialize, Debug)]
pub struct Status {
    pub data_dir: String,
    pub sandbox: Option<String>,
    pub roots: Vec<RootStatus>,
    pub points: u64,
    pub stored_versions: u64,
    pub stored_bytes: u64,
    pub excludes: Vec<String>,
    pub max_file_bytes: u64,
}

pub struct History {
    dir: PathBuf,
    store: Store,
    pub config: Config,
    /// The oldest save point that is kept (older ones may have been cleaned up).
    first_id: u64,
    last_id: u64,
    sandbox: Option<PathBuf>,
    /// The folders that are never protected as a whole (`None`: those of
    /// this computer, found when a folder is protected).
    pub refused: Option<Refused>,
    /// Protect those big folders all the same: the person was told what
    /// they are and said yes.
    pub anyway: bool,
    /// How many files the running scan had to read although nothing about
    /// them looked changed (see `RACY_NS`).
    read_again: AtomicUsize,
    _lock: File,
}

impl History {
    /// Opens (or creates) the history in `data_dir`. With `sandbox`, the data
    /// folder and every protected folder must be inside it.
    pub fn open(data_dir: &Path, sandbox: Option<&Path>) -> Result<History> {
        if cfg!(feature = "sandbox-only") && sandbox.is_none() {
            return fail("this development build only works inside a sandbox folder");
        }
        let sandbox = match sandbox {
            Some(dir) => Some(
                fs::canonicalize(dir)
                    .map_err(|e| Error(format!("sandbox folder {}: {e}", dir.display())))?,
            ),
            None => None,
        };
        if let Some(sandbox) = &sandbox {
            check_sandbox_folder(sandbox)?;
        }
        let dir = resolve(data_dir)
            .map_err(|e| Error(format!("data folder {}: {e}", data_dir.display())))?;
        if let Some(sandbox) = &sandbox
            && !dir.starts_with(sandbox)
        {
            return fail(format!(
                "the data folder {} is outside the sandbox folder; refusing",
                display_path(&dir.to_string_lossy())
            ));
        }
        fs::create_dir_all(dir.join("points"))?;
        fs::create_dir_all(dir.join("state"))?;
        let dir = fs::canonicalize(&dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        lock.lock()?;
        let config_path = dir.join("config.json");
        let config: Config = if config_path.is_file() {
            serde_json::from_slice(&fs::read(&config_path)?)?
        } else {
            Config::default()
        };
        let (mut first_id, mut last_id) = (u64::MAX, 0u64);
        let exists = |id: u64| dir.join("points").join(format!("{id:010}.json")).is_file();
        let oldest = config.first_point.max(1);
        if exists(oldest) && (oldest == 1 || !exists(oldest - 1)) {
            // The save points form one unbroken row from the oldest one on.
            // Its end is found with a few look-ups (in steps that double,
            // then by halving), so that opening a history of a hundred
            // thousand save points does not read the whole folder.
            let (mut low, mut step) = (oldest, 1u64);
            while exists(low + step) {
                low += step;
                step *= 2;
            }
            let mut high = low + step;
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                if exists(middle) {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            (first_id, last_id) = (oldest, low);
        } else {
            // No note of where the row starts (or a clean-up was cut
            // short): read the folder.
            for entry in fs::read_dir(dir.join("points"))? {
                let name = entry?.file_name();
                if let Some(id) = name
                    .to_str()
                    .and_then(|s| s.strip_suffix(".json"))
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    last_id = last_id.max(id);
                    first_id = first_id.min(id);
                }
            }
        }
        // Numbers are never used a second time, also after a clean-up
        // removed every save point: then the row of save points is empty
        // (`first_id` is one more than `last_id`).
        let none_left = first_id == u64::MAX;
        last_id = last_id.max(config.points_made);
        if none_left {
            first_id = last_id + 1;
        }
        let store = Store::open(&dir.join("blobs"))?;
        let history = History {
            dir,
            store,
            config,
            first_id,
            last_id,
            sandbox,
            refused: None,
            anyway: false,
            read_again: AtomicUsize::new(0),
            _lock: lock,
        };
        for root in &history.config.roots {
            history.check_sandbox(Path::new(&root.path), "a protected folder")?;
        }
        Ok(history)
    }

    pub fn data_dir(&self) -> &Path {
        &self.dir
    }

    pub fn last_point(&self) -> u64 {
        self.last_id
    }

    fn check_sandbox(&self, path: &Path, what: &str) -> Result<()> {
        if let Some(sandbox) = &self.sandbox
            && !path.starts_with(sandbox)
        {
            return fail(format!(
                "{what} ({}) is outside the sandbox folder {}; refusing",
                display_path(&path.to_string_lossy()),
                display_path(&sandbox.to_string_lossy())
            ));
        }
        Ok(())
    }

    pub fn save_config(&self) -> Result<()> {
        write_json(&self.dir.join("config.json"), &self.config, true)
    }

    fn point_path(&self, id: u64) -> PathBuf {
        self.dir.join("points").join(format!("{id:010}.json"))
    }

    fn state_path(&self, root_id: &str) -> PathBuf {
        self.dir.join("state").join(format!("{root_id}.json"))
    }

    pub fn load_point(&self, id: u64) -> Result<Point> {
        let path = self.point_path(id);
        let bytes =
            fs::read(&path).map_err(|e| Error(format!("save point #{id} cannot be read: {e}")))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    fn write_point(&mut self, point: &Point) -> Result<()> {
        // History is only ever added to: a save point is never written over.
        if self.point_path(point.id).exists() {
            return fail(format!(
                "save point #{} is already there: the history folder is damaged or was changed by hand",
                point.id
            ));
        }
        write_json(&self.point_path(point.id), point, true)?;
        self.last_id = point.id;
        Ok(())
    }

    /// The recorded state of a protected folder as of the last save point.
    fn load_state_file(&self, root_id: &str) -> Result<StateFile> {
        let path = self.state_path(root_id);
        let mut file: StateFile = if path.is_file() {
            serde_json::from_slice(&fs::read(&path)?)?
        } else {
            StateFile::default()
        };
        // A crash between writing a point and writing the state leaves the
        // state behind; the points are the truth, so replay them.
        let behind = self.last_id.saturating_sub(file.at_point);
        // Should save points the file has not seen be gone (a clean-up
        // catches every state up first, so they should not), then what they
        // changed is unknown: the next scan reads every file again.
        let mut replayed = file.at_point + 1 < self.first_id && path.is_file();
        for id in (file.at_point + 1).max(self.first_id)..=self.last_id {
            for changes in self
                .load_point(id)?
                .roots
                .iter()
                .filter(|r| r.root == root_id)
            {
                apply_forward(&mut file.entries, &changes.changes);
                replayed = true;
            }
        }
        file.at_point = self.last_id;
        if replayed {
            file.scan_ns = 0;
        }
        // Catch the file up, so that the same save points are not read again
        // every time. (They pile up while another protected folder is the
        // busy one.) If that fails, the next time simply does it again.
        if replayed || behind >= 32 {
            let _ = write_json(&path, &file, false);
        }
        Ok(file)
    }

    pub fn load_state(&self, root_id: &str) -> Result<State> {
        Ok(self.load_state_file(root_id)?.entries)
    }

    /// The state of a protected folder as of save point `target`.
    fn state_at(&self, root_id: &str, target: u64) -> Result<State> {
        if target + 1 < self.first_id {
            return fail(format!(
                "save point #{target} was cleaned up; the oldest one kept is #{}",
                self.first_id
            ));
        }
        let mut state = self.load_state(root_id)?;
        for id in (target + 1..=self.last_id).rev() {
            for changes in self
                .load_point(id)?
                .roots
                .iter()
                .rev()
                .filter(|r| r.root == root_id)
            {
                apply_backward(&mut state, &changes.changes);
            }
        }
        Ok(state)
    }

    /// Why `dir` is a folder to think twice about (a whole drive, the home
    /// folder, a folder of the system), if it is one. It can still be
    /// protected, with `anyway`.
    pub fn caution(&self, dir: &Path) -> Option<&'static str> {
        let canon = fs::canonicalize(dir).ok()?;
        self.refused
            .clone()
            .unwrap_or_else(Refused::of_this_computer)
            .why(&canon)
    }

    /// Whether `dir` could be protected now: its full path, or the reason
    /// it is refused. Changes nothing; `protect` asks this first.
    pub fn can_protect(&self, dir: &Path) -> Result<PathBuf> {
        let canon = fs::canonicalize(dir)
            .map_err(|e| Error(format!("cannot open {}: {e}", dir.display())))?;
        if !canon.is_dir() {
            return fail(format!("{} is not a folder", dir.display()));
        }
        self.check_sandbox(&canon, "that folder")?;
        if !self.anyway
            && let Some(why) = self.caution(&canon)
        {
            return fail(format!(
                "{} is not protected yet: {why}. Undone is made for the folders you work in, so it asks first. To protect it anyway, add --anyway",
                display_path(&canon.to_string_lossy())
            ));
        }
        if canon.starts_with(&self.dir) {
            return fail("that folder is inside Undone's own data folder");
        }
        for root in &self.config.roots {
            let existing = Path::new(&root.path);
            if canon == existing {
                return fail("that folder is already protected");
            }
            if canon.starts_with(existing) || existing.starts_with(&canon) {
                return fail(format!(
                    "that folder overlaps with the protected folder {}",
                    display_path(&root.path)
                ));
            }
        }
        Ok(canon)
    }

    /// Starts protecting a folder and saves a first copy of everything in it.
    pub fn protect(&mut self, dir: &Path, excludes: &[String]) -> Result<(Root, MarkOutcome)> {
        let canon = self.can_protect(dir)?;
        let Some(path) = canon.to_str() else {
            return fail("the folder name is not valid text");
        };
        let number = self.next_root_number()?;
        self.config.roots_made = number;
        let root = Root {
            id: format!("r{number}"),
            path: path.to_string(),
            added_ms: now_ms(),
            excludes: excludes.to_vec(),
        };
        self.config.roots.push(root.clone());
        self.save_config()?;
        write_json(
            &self.state_path(&root.id),
            &StateFile {
                at_point: self.last_id,
                scan_ns: 0,
                check_after_ns: 0,
                entries: State::new(),
            },
            false,
        )?;
        let label = format!("protect {}", display_path(&root.path));
        // The first copy is not forced onto the disk file by file: for
        // thousands of files that takes minutes. The originals are all still
        // there, and a later scan checks every saved copy once (see
        // `StateFile::check_after_ns`).
        let outcome = self.mark_inner(
            PointKind::Baseline,
            Some(label),
            None,
            None,
            Some(&root.id),
            true,
            false,
        )?;
        Ok((root, outcome))
    }

    /// The number for a newly protected folder. A number is never used a
    /// second time: a folder that is protected again must not pick up the
    /// history of an earlier one.
    fn next_root_number(&self) -> Result<u64> {
        let number_of = |id: &str| {
            id.strip_prefix('r')
                .and_then(|number| number.parse::<u64>().ok())
        };
        let known = self
            .config
            .roots
            .iter()
            .chain(&self.config.forgotten)
            .filter_map(|root| number_of(&root.id))
            .max()
            .unwrap_or(0);
        let mut highest = known.max(self.config.roots_made);
        if self.config.roots_made == 0 {
            // A history from before folders were counted, or one whose
            // settings file was lost: see which numbers its save points use.
            for id in self.first_id..=self.last_id {
                for changes in self.load_point(id)?.roots {
                    highest = highest.max(number_of(&changes.root).unwrap_or(0));
                }
            }
        }
        Ok(highest + 1)
    }

    /// The protected folder that contains `path`, if any.
    pub fn root_for(&self, path: &Path) -> Option<Root> {
        root_of(&self.config.roots, path)
    }

    fn need_root(&self, dir: &Path) -> Result<Root> {
        match self.root_for(dir) {
            Some(root) => Ok(root),
            None => fail(format!(
                "{} is not inside a protected folder",
                dir.display()
            )),
        }
    }

    pub fn sandbox(&self) -> Option<&Path> {
        self.sandbox.as_deref()
    }

    /// Fails if `path` is outside the sandbox folder (when one is set).
    pub fn check_allowed(&self, path: &Path) -> Result<()> {
        let absolute = resolve(path).map_err(|e| Error(format!("{}: {e}", path.display())))?;
        self.check_sandbox(&absolute, "that path")
    }

    pub fn status(&self) -> Result<Status> {
        let mut roots = Vec::new();
        for root in &self.config.roots {
            roots.push(RootStatus {
                path: display_path(&root.path),
                entries: self.load_state(&root.id)?.len(),
            });
        }
        let (stored_versions, stored_bytes) = self.store.usage();
        Ok(Status {
            data_dir: display_path(&self.dir.to_string_lossy()),
            sandbox: self
                .sandbox
                .as_ref()
                .map(|s| display_path(&s.to_string_lossy())),
            roots,
            points: (self.last_id + 1).saturating_sub(self.first_id),
            stored_versions,
            stored_bytes,
            excludes: self.config.excludes.clone(),
            max_file_bytes: self.config.max_file_bytes,
        })
    }
}
