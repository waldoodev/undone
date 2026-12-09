//! Git keeps hundreds of small files in `.git`. They are shown as one
//! line that says what happened: a commit, a new branch, staged files.

use super::risk::flag;
use super::{Category, FileChange, Risk, read_text};
use crate::engine::History;
use crate::model::{git_internal, git_split};
use std::collections::HashSet;

/// For one of git's own files: its `.git` folder and the rest of the path.
/// In a `.git` folder that appeared or went away as a whole (`whole`),
/// every file is git's own.
pub(super) fn git_of<'a>(path: &'a str, whole: &HashSet<&str>) -> Option<(&'a str, &'a str)> {
    git_internal(path).or_else(|| git_split(path).filter(|(git_dir, _)| whole.contains(git_dir)))
}

/// What happened inside one `.git` folder. Git keeps hundreds of files of
/// its own; they are counted here and shown as one line, not one by one.
#[derive(Default)]
pub(super) struct GitGroup {
    pub(super) files: usize,
    pub(super) head_deleted: bool,
    pub(super) head_added: bool,
    /// The saved versions of git's own log (`logs/HEAD`), before and after.
    pub(super) log: Option<(Option<String>, Option<String>)>,
    pub(super) branches_deleted: Vec<String>,
}

/// What git did, in git's own words ("commit: add tax", "reset: moving to
/// HEAD~1"): the lines that were added to its log.
fn git_actions(history: &History, log: &Option<(Option<String>, Option<String>)>) -> Vec<String> {
    let Some((before, after)) = log else {
        return Vec::new();
    };
    let old = read_text(history, before.as_deref()).unwrap_or_default();
    let Some(new) = read_text(history, after.as_deref()) else {
        return Vec::new();
    };
    if old.starts_with(&new) {
        return Vec::new(); // the log got shorter: this step went back in time
    }
    let skip = if new.starts_with(&old) {
        old.lines().count()
    } else {
        0
    };
    let mut actions: Vec<String> = new
        .lines()
        .skip(skip)
        .filter_map(|line| line.split_once('\t'))
        .map(|(_, message)| {
            let message = message.trim();
            if message.chars().count() > 70 {
                format!("{}...", message.chars().take(67).collect::<String>())
            } else {
                message.to_string()
            }
        })
        .collect();
    let extra = actions.len().saturating_sub(4);
    actions.drain(..extra);
    actions
}

/// One line for everything that happened inside a `.git` folder.
pub(super) fn git_summary(
    history: &History,
    root: &str,
    git_dir: String,
    group: GitGroup,
) -> FileChange {
    let actions = git_actions(history, &group.log);
    let files = if group.files == 1 {
        "1 file".to_string()
    } else {
        format!("{} files", group.files)
    };
    let (category, mut note) = if group.head_deleted {
        (
            Category::Deleted,
            format!("git's own data: the whole history is gone, {files}"),
        )
    } else if group.head_added {
        (Category::Added, format!("a new git repository, {files}"))
    } else {
        (Category::Modified, format!("git's own data, {files}"))
    };
    let mut flags = Vec::new();
    if group.head_deleted {
        flags.push(flag(
            Risk::Critical,
            "the git history (.git folder) was deleted",
        ));
    } else {
        if !actions.is_empty() {
            note.push_str(&format!(": {}", actions.join("; ")));
        }
        // Commands that throw work away or rewrite what was committed.
        for action in actions.iter().filter(|action| {
            action.starts_with("reset:")
                || action.starts_with("rebase")
                || action.starts_with("commit (amend)")
        }) {
            flags.push(flag(Risk::Check, format!("git {action}")));
        }
        for branch in &group.branches_deleted {
            flags.push(flag(Risk::Check, format!("git branch deleted: {branch}")));
        }
    }
    FileChange {
        root: root.to_string(),
        path: git_dir,
        from: None,
        category,
        before: None,
        after: None,
        lines_added: 0,
        lines_removed: 0,
        functions: Vec::new(),
        binary: false,
        note: Some(note),
        flags,
    }
}
