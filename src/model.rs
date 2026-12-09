//! What is written to disk: entries, states, changes, save points and the
//! settings. Plain data that serde reads and writes; the engine does the work.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn is_false(value: &bool) -> bool {
    !*value
}

/// What was at one path at one moment.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(tag = "t")]
pub enum Entry {
    #[serde(rename = "f")]
    File {
        size: u64,
        /// Modification time, nanoseconds since 1970.
        mtime: i64,
        /// BLAKE3 of the content; the key of the saved copy.
        hash: String,
        #[serde(default, skip_serializing_if = "is_false")]
        ro: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
    },
    #[serde(rename = "d")]
    Dir,
    #[serde(rename = "l")]
    Link { target: String },
    /// A file whose content could not be saved (too large, locked, ...).
    /// Undone never deletes or overwrites such a file.
    #[serde(rename = "s")]
    Skipped { size: u64, mtime: i64, why: String },
}

/// Path inside a protected folder ("a/b/c.txt") -> what is there.
pub type State = BTreeMap<String, Entry>;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Change {
    pub path: String,
    pub before: Option<Entry>,
    pub after: Option<Entry>,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    /// Same content, only the time or the permissions differ.
    Touched,
}

/// For a path inside a `.git` folder (or that folder itself): the folder's
/// path and the rest of the path.
pub fn git_split(path: &str) -> Option<(&str, &str)> {
    let mut start = 0;
    for part in path.split('/') {
        let end = start + part.len();
        if part == ".git" {
            return Some((&path[..end], path.get(end + 1..).unwrap_or("")));
        }
        start = end + 1;
    }
    None
}

/// Like `git_split`, but only for git's own files. Git keeps hundreds of
/// them; they are saved and put back like every other file, but shown and
/// counted as one thing. `.git/config` and the hooks (not git's samples)
/// are files that people and agents edit, so they are ordinary files here
/// (`None`).
pub fn git_internal(path: &str) -> Option<(&str, &str)> {
    let (git_dir, rest) = git_split(path)?;
    let shown = rest == "config" || (rest.starts_with("hooks/") && !rest.ends_with(".sample"));
    (!shown).then_some((git_dir, rest))
}

impl Change {
    pub fn kind(&self) -> ChangeKind {
        match (&self.before, &self.after) {
            (None, _) => ChangeKind::Added,
            (_, None) => ChangeKind::Deleted,
            (Some(Entry::File { hash: a, .. }), Some(Entry::File { hash: b, .. })) if a == b => {
                ChangeKind::Touched
            }
            _ => ChangeKind::Modified,
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(
            self.after.as_ref().or(self.before.as_ref()),
            Some(Entry::Dir)
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum PointKind {
    /// First copy of a newly protected folder.
    Baseline,
    /// A save point made by hand.
    Mark,
    /// The start of an AI agent's task: the state right before it began.
    Task,
    /// Recorded automatically (after an edit, before a command, by the watcher).
    Auto,
    /// The state right before an undo, so the undo can be taken back.
    PreUndo,
    /// The state right after an undo.
    Undo,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RootChanges {
    pub root: String,
    pub changes: Vec<Change>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Point {
    pub id: u64,
    pub time_ms: i64,
    pub kind: PointKind,
    pub label: Option<String>,
    pub agent: Option<String>,
    /// The protected folder this point was taken for, when it covers only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// For the start of an AI agent's task: what the person asked for, in
    /// their words (`label` is only its first line, cut short).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    pub roots: Vec<RootChanges>,
}

/// A protected folder.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Root {
    pub id: String,
    pub path: String,
    pub added_ms: i64,
    #[serde(default)]
    pub excludes: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub version: u32,
    pub roots: Vec<Root>,
    /// How many folders were ever protected. A folder's id is never used
    /// again, so a folder that is protected a second time starts a fresh
    /// history.
    #[serde(default)]
    pub roots_made: u64,
    /// Folders that are no longer protected (see `History::forget`). A
    /// clean-up removes what was saved for these, and for nothing else it
    /// does not know: after a lost settings file nothing is thrown away.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forgotten: Vec<Root>,
    /// The highest save point number ever used. Numbers are never used a
    /// second time, also after a clean-up removed every save point.
    #[serde(default)]
    pub points_made: u64,
    /// The oldest save point that the last clean-up left (0: there never
    /// was a clean-up, so it is number 1). Only a shortcut for opening a
    /// long history fast; it is checked against the files every time.
    #[serde(default)]
    pub first_point: u64,
    /// Files larger than this are tracked by name only and never touched.
    pub max_file_bytes: u64,
    /// File or folder names that are never tracked and never touched.
    pub excludes: Vec<String>,
    /// An automatic save point that changes or deletes at least this many
    /// files at once raises the mass-change alarm.
    #[serde(default = "default_alarm_files")]
    pub alarm_files: usize,
    /// The AI model that explains changes, if one is set up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiSettings>,
    /// The decision model that says whether a change belongs to the task
    /// (see `ontask`), if one is set up. Without one, `ai` is asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decider: Option<AiSettings>,
    /// Check every AI agent task by itself when the agent stops (see
    /// `agents::guard_check`). Off unless it is switched on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<Guard>,
    /// What Undone does about newer versions of itself (see `update`).
    #[serde(default, skip_serializing_if = "Updates::is_default")]
    pub updates: Updates,
}

/// What Undone does about newer versions of itself.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Updates {
    /// It never looks.
    Off,
    /// It looks once a day and says when there is one.
    #[default]
    Tell,
    /// It looks once a day and installs a newer version by itself.
    Auto,
}

impl Updates {
    fn is_default(&self) -> bool {
        *self == Updates::default()
    }
}

/// What happens when an AI agent ends a task and the on-task check runs by
/// itself.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Guard {
    /// The person is told which changes were probably not asked for.
    Warn,
    /// The agent is told too, and asked to take those changes back or to
    /// say why the task needed them.
    Fix,
}

/// An AI model: one reachable through the OpenAI-style chat API (Ollama, LM
/// Studio, llama.cpp, vLLM, DeepSeek, OpenRouter and many more), or the
/// decision model Jev (provider `jev`), which answers yes-or-no questions
/// with a probability and writes no text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AiSettings {
    pub provider: String,
    /// Base address, e.g. `http://localhost:11434/v1`.
    pub url: String,
    /// Model name; empty = the first model the server lists.
    #[serde(default)]
    pub model: String,
    /// The name of the environment variable holding the API key. The key
    /// itself is never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_env: Option<String>,
}

fn default_alarm_files() -> usize {
    25
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: 1,
            roots: Vec::new(),
            roots_made: 0,
            forgotten: Vec::new(),
            points_made: 0,
            first_point: 0,
            max_file_bytes: 256 * 1024 * 1024,
            excludes: ["node_modules", ".venv", "__pycache__", "target"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            alarm_files: default_alarm_files(),
            ai: None,
            decider: None,
            guard: None,
            updates: Updates::default(),
        }
    }
}

/// The state of one protected folder as of point `at_point`.
#[derive(Serialize, Deserialize, Default)]
pub struct StateFile {
    pub at_point: u64,
    /// When the scan that produced `entries` started (ns since 1970); 0 = unknown.
    #[serde(default)]
    pub scan_ns: i64,
    /// The first copy of a folder is not forced onto the disk file by file
    /// (that takes minutes for a large folder), so a power cut in the
    /// seconds after it can damage saved copies. The first scan after this
    /// moment (ns since 1970) reads every saved copy back and saves again
    /// what was damaged. 0 = nothing to check.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub check_after_ns: i64,
    pub entries: State,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}
