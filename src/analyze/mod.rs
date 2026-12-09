//! Turns raw differences into something people can read: files sorted into
//! renamed / new / deleted / changed, line counts, and which functions were
//! added, removed, changed or renamed.

use crate::engine::{History, RootDiff};
use crate::model::{Entry, git_split};
use std::collections::{BTreeMap, HashMap, HashSet};

mod functions;
mod git;
mod risk;

pub use functions::compare_functions;
pub use risk::{holds_secrets, is_test, stays_here};

use git::*;
use risk::*;

/// Files larger than this are not compared line by line.
pub const MAX_TEXT: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Renamed,
    Added,
    Deleted,
    Modified,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FnKind {
    Added,
    Removed,
    Changed,
    Renamed,
}

#[derive(Clone, Debug)]
pub struct FnChange {
    pub kind: FnKind,
    pub name: String,
    /// The old name, for a renamed function.
    pub from: Option<String>,
    /// Line of the definition (in the new version; in the old one when removed).
    pub line: usize,
}

/// How much a change deserves a second look.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Risk {
    /// Worth a look.
    Check,
    /// Look at this first.
    Critical,
}

/// Why a change deserves a second look, in plain words.
#[derive(Clone, Debug)]
pub struct Flag {
    pub risk: Risk,
    pub why: String,
}

#[derive(Clone, Debug)]
pub struct FileChange {
    /// The protected folder as people write it.
    pub root: String,
    pub path: String,
    /// The old path, for a renamed or moved file.
    pub from: Option<String>,
    pub category: Category,
    pub before: Option<String>,
    pub after: Option<String>,
    pub lines_added: usize,
    pub lines_removed: usize,
    pub functions: Vec<FnChange>,
    pub binary: bool,
    /// Something worth saying about the file (a link, too large, not saved).
    pub note: Option<String>,
    /// Reasons to look at this change first, the most serious one first.
    pub flags: Vec<Flag>,
}

impl FileChange {
    /// The most serious reason to look at this change, if there is one.
    pub fn risk(&self) -> Option<Risk> {
        self.flags.iter().map(|flag| flag.risk).max()
    }

    /// What happened to the file, in a word or two. A file that only went
    /// to another folder is "moved"; one that kept its folder is "renamed".
    pub fn what(&self) -> &'static str {
        let folder = |path: &str| {
            path.rsplit_once('/')
                .map(|(folder, _)| folder.to_string())
                .unwrap_or_default()
        };
        match self.category {
            Category::Added => "added",
            Category::Deleted => "deleted",
            Category::Modified => "changed",
            Category::Renamed => {
                let from = self.from.as_deref().unwrap_or("");
                if folder(from) == folder(&self.path) {
                    "renamed"
                } else if base_name(from) == base_name(&self.path) {
                    "moved"
                } else {
                    "moved and renamed"
                }
            }
        }
    }
}

impl FnChange {
    /// What happened to the function, in one word.
    pub fn what(&self) -> &'static str {
        match self.kind {
            FnKind::Added => "added",
            FnKind::Removed => "deleted",
            FnKind::Changed => "changed",
            FnKind::Renamed => "renamed",
        }
    }
}

/// The most lines one part of the plain-text report lists; a longer part
/// ends with "... and N more".
const TEXT_LIMIT: usize = 40;

/// The report as plain text, sorted the way the Undone window sorts it:
/// what to look at first, then renamed or moved, new, deleted and changed
/// files, with the functions that changed inside them.
pub fn as_text(report: &Report) -> Vec<String> {
    let several_roots = report
        .files
        .iter()
        .any(|file| file.root != report.files[0].root);
    let shown = |file: &FileChange, path: &str| {
        if several_roots {
            format!("{}/{path}", file.root.replace('\\', "/"))
        } else {
            path.to_string()
        }
    };
    let mut lines = Vec::new();
    let more = |lines: &mut Vec<String>, total: usize| {
        if total > TEXT_LIMIT {
            lines.push(format!(
                "     ... and {} more (the Undone window and `undone diff --json` show all)",
                total - TEXT_LIMIT
            ));
        }
    };
    let first = report.look_at_first();
    if !first.is_empty() {
        lines.push("LOOK AT THESE FIRST".to_string());
        for (risk, path, why) in first.iter().take(TEXT_LIMIT) {
            lines.push(format!(
                "  {} {path}   {why}",
                if *risk == Risk::Critical { "!!" } else { "! " }
            ));
        }
        more(&mut lines, first.len());
        lines.push(String::new());
    }
    for (category, title, mark) in [
        (Category::Renamed, "RENAMED / MOVED", "=>"),
        (Category::Added, "NEW FILES", "+ "),
        (Category::Deleted, "DELETED FILES", "- "),
        (Category::Modified, "CHANGED FILES", "~ "),
    ] {
        let files: Vec<&FileChange> = report.files_in(category).map(|(_, file)| file).collect();
        if files.is_empty() {
            continue;
        }
        lines.push(format!("{title} ({})", files.len()));
        let total = files.len();
        for file in files.into_iter().take(TEXT_LIMIT) {
            let counts = if file.binary || file.lines_added + file.lines_removed == 0 {
                String::new()
            } else {
                format!("   +{} -{}", file.lines_added, file.lines_removed)
            };
            let note = file
                .note
                .as_ref()
                .map(|note| format!("   ({note})"))
                .unwrap_or_default();
            match &file.from {
                Some(from) => lines.push(format!(
                    "  {mark} {}  ->  {}   ({}){counts}{note}",
                    shown(file, from),
                    shown(file, &file.path),
                    file.what()
                )),
                None => lines.push(format!(
                    "  {mark} {}{counts}{note}",
                    shown(file, &file.path)
                )),
            }
            if matches!(category, Category::Added | Category::Deleted) {
                // Every function of a new or deleted file is new or deleted: say how many.
                if !file.functions.is_empty() {
                    let count = file.functions.len();
                    lines.push(format!(
                        "       {count} function{}",
                        if count == 1 { "" } else { "s" }
                    ));
                }
                continue;
            }
            for function in &file.functions {
                let name = match (&function.from, function.kind) {
                    (Some(from), FnKind::Renamed) => format!("{from}() -> {}()", function.name),
                    _ => format!("{}()", function.name),
                };
                lines.push(format!("       function {}: {name}", function.what()));
            }
        }
        more(&mut lines, total);
        lines.push(String::new());
    }
    for (folders, title) in [
        (&report.folders_added, "NEW FOLDERS"),
        (&report.folders_deleted, "DELETED FOLDERS"),
    ] {
        if !folders.is_empty() {
            lines.push(format!("{title} ({})", folders.len()));
            lines.extend(
                folders
                    .iter()
                    .take(TEXT_LIMIT)
                    .map(|folder| format!("     {folder}/")),
            );
            more(&mut lines, folders.len());
            lines.push(String::new());
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// Many deleted files of one folder, said once instead of file by file.
#[derive(Clone, Debug)]
pub struct DeletedGroup {
    /// The protected folder as people write it.
    pub root: String,
    /// The folder the files were in ("" is the protected folder itself).
    pub folder: String,
    /// How many files were deleted there.
    pub files: usize,
    /// The folder itself is gone too.
    pub folder_gone: bool,
}

impl DeletedGroup {
    /// The folder as it is shown.
    pub fn shown(&self) -> String {
        if self.folder.is_empty() {
            "(top folder)".to_string()
        } else {
            format!("{}/", self.folder)
        }
    }

    pub fn why(&self) -> String {
        if self.folder_gone {
            format!("folder deleted with all {} files in it", self.files)
        } else {
            format!("{} files deleted here", self.files)
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Report {
    pub files: Vec<FileChange>,
    pub folders_added: Vec<String>,
    pub folders_deleted: Vec<String>,
    /// Deleted files that are flagged per folder, not one by one.
    pub groups: Vec<DeletedGroup>,
}

impl Report {
    pub fn files_in(&self, category: Category) -> impl Iterator<Item = (usize, &FileChange)> {
        self.files
            .iter()
            .enumerate()
            .filter(move |(_, file)| file.category == category)
    }

    pub fn count(&self, category: Category) -> usize {
        self.files_in(category).count()
    }

    pub fn fn_count(&self, kind: FnKind) -> usize {
        self.files
            .iter()
            .flat_map(|file| &file.functions)
            .filter(|function| function.kind == kind)
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.folders_added.is_empty() && self.folders_deleted.is_empty()
    }

    /// The changes that deserve a second look, the most serious first.
    pub fn flagged(&self) -> Vec<(usize, &FileChange)> {
        let mut found: Vec<(usize, &FileChange)> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.flags.is_empty())
            .collect();
        found.sort_by_key(|(_, file)| std::cmp::Reverse(file.risk()));
        found
    }

    /// How many things have `risk` as their most serious reason.
    pub fn risk_count(&self, risk: Risk) -> usize {
        self.files
            .iter()
            .filter(|file| file.risk() == Some(risk))
            .count()
            + if risk == Risk::Check {
                self.groups.len()
            } else {
                0
            }
    }

    /// Everything to look at first as (level, where, why), the most serious
    /// first: critical files, then whole folders of deleted files, then the
    /// rest.
    pub fn look_at_first(&self) -> Vec<(Risk, String, String)> {
        let mut found = Vec::new();
        let flagged = self.flagged();
        let several_roots = self
            .files
            .iter()
            .any(|file| file.root != self.files[0].root);
        let shown = |root: &str, path: &str| {
            if several_roots {
                format!("{}/{path}", root.replace('\\', "/"))
            } else {
                path.to_string()
            }
        };
        let lines = |found: &mut Vec<(Risk, String, String)>, critical: bool| {
            for (_, file) in flagged
                .iter()
                .filter(|(_, file)| (file.risk() == Some(Risk::Critical)) == critical)
            {
                found.extend(
                    file.flags
                        .iter()
                        .map(|flag| (flag.risk, shown(&file.root, &file.path), flag.why.clone())),
                );
            }
        };
        lines(&mut found, true);
        found.extend(
            self.groups
                .iter()
                .map(|group| (Risk::Check, shown(&group.root, &group.shown()), group.why())),
        );
        lines(&mut found, false);
        found
    }
}

/// From this many plainly deleted files on, the "look at these first" list
/// names folders instead of every single file.
const MANY_DELETED: usize = 9;

/// A step that deletes very many files would fill the "look at these first"
/// list with one line per file. This says the files of one folder in one
/// line. Files with a more serious reason (passwords, databases) keep theirs.
fn group_deleted(report: &mut Report, first_file: usize, first_folder: usize, root: &str) {
    let plain = |file: &FileChange| {
        file.category == Category::Deleted
            && file.flags.len() == 1
            && file.flags[0].risk == Risk::Check
    };
    let candidates: Vec<usize> = (first_file..report.files.len())
        .filter(|index| plain(&report.files[*index]))
        .collect();
    if candidates.len() < MANY_DELETED {
        return;
    }
    // A file counts under the outermost folder that was deleted with it, or
    // else under the folder it was in.
    let gone: HashSet<&str> = report.folders_deleted[first_folder..]
        .iter()
        .map(String::as_str)
        .collect();
    let home = |path: &str| -> (String, bool) {
        let parent = path
            .rsplit_once('/')
            .map(|(folder, _)| folder)
            .unwrap_or("");
        let mut end = 0;
        for part in parent.split('/') {
            end += part.len();
            if gone.contains(&parent[..end]) {
                return (parent[..end].to_string(), true);
            }
            end += 1;
        }
        (parent.to_string(), false)
    };
    let mut groups: BTreeMap<(String, bool), Vec<usize>> = BTreeMap::new();
    for index in candidates {
        groups
            .entry(home(&report.files[index].path))
            .or_default()
            .push(index);
    }
    let mut totals: HashMap<(String, bool), usize> = HashMap::new();
    for file in report.files[first_file..]
        .iter()
        .filter(|file| file.category == Category::Deleted)
    {
        *totals.entry(home(&file.path)).or_default() += 1;
    }
    for (key, members) in groups {
        if members.len() < 2 {
            continue;
        }
        for index in members {
            report.files[index].flags.clear();
        }
        let files = totals.get(&key).copied().unwrap_or(0);
        report.groups.push(DeletedGroup {
            root: root.to_string(),
            folder: key.0,
            files,
            folder_gone: key.1,
        });
    }
}

fn file_hash(entry: &Option<Entry>) -> Option<(&str, u64)> {
    match entry {
        Some(Entry::File { hash, size, .. }) => Some((hash.as_str(), *size)),
        _ => None,
    }
}

fn describe(entry: &Option<Entry>) -> Option<String> {
    match entry {
        Some(Entry::Link { target }) => Some(format!("link to {target}")),
        Some(Entry::Skipped { why, .. }) => Some(format!("content not saved ({why})")),
        _ => None,
    }
}

/// Text of a saved version, if it is small enough and looks like text.
fn text_of(history: &History, entry: &Option<Entry>) -> (Option<String>, bool) {
    let Some((hash, size)) = file_hash(entry) else {
        return (None, false);
    };
    if size > MAX_TEXT {
        return (None, false);
    }
    let Ok(bytes) = history.read_blob(hash) else {
        return (None, false);
    };
    if bytes.iter().take(8000).any(|byte| *byte == 0) {
        return (None, true);
    }
    match decode(bytes) {
        Some(text) => (Some(text), false),
        None => (None, true),
    }
}

/// Bytes as text. Windows line endings are read as plain ones, so a file
/// whose line endings changed (git and formatters do that) is not shown as
/// if every line had changed.
fn decode(bytes: Vec<u8>) -> Option<String> {
    let text = String::from_utf8(bytes).ok()?;
    Some(if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text
    })
}

/// The text of a saved version, if it exists, is small enough and is text.
pub fn read_text(history: &History, hash: Option<&str>) -> Option<String> {
    let bytes = history.read_blob(hash?).ok()?;
    if bytes.len() as u64 > MAX_TEXT || bytes.iter().take(8000).any(|byte| *byte == 0) {
        return None;
    }
    decode(bytes)
}

pub fn line_counts(before: &str, after: &str) -> (usize, usize) {
    let diff = similar::TextDiff::from_lines(before, after);
    let (mut added, mut removed) = (0, 0);
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => added += 1,
            similar::ChangeTag::Delete => removed += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    (added, removed)
}

/// Sorts the differences into categories and looks inside text files.
pub fn analyze(history: &History, diffs: &[RootDiff]) -> Report {
    analyze_with(history, diffs, true)
}

/// Like `analyze`. Without `read_files` the files are only sorted and
/// listed, not read: no line counts, no functions and no warnings that
/// depend on a file's content. For a first copy of tens of thousands of
/// files that is the difference between at once and many seconds.
pub fn analyze_with(history: &History, diffs: &[RootDiff], read_files: bool) -> Report {
    let mut report = Report::default();
    for diff in diffs {
        let (first_file, first_folder) = (report.files.len(), report.folders_deleted.len());
        // A `.git` folder that appeared or went away as a whole is one
        // thing, its settings and hooks included.
        let whole_git: HashSet<&str> = diff
            .changes
            .iter()
            .filter_map(|change| {
                let (git_dir, rest) = git_split(&change.path)?;
                (rest == "HEAD" && (change.before.is_none() || change.after.is_none()))
                    .then_some(git_dir)
            })
            .collect();
        // A file that disappeared in one place and appeared with the same
        // content in another was renamed or moved.
        let mut gone: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, change) in diff.changes.iter().enumerate() {
            if change.after.is_none()
                && git_of(&change.path, &whole_git).is_none()
                && let Some((hash, size)) = file_hash(&change.before)
                && size > 0
            {
                gone.entry(hash).or_default().push(index);
            }
        }
        let mut renamed_from: HashMap<usize, usize> = HashMap::new();
        let mut used = vec![false; diff.changes.len()];
        for (index, change) in diff.changes.iter().enumerate() {
            if change.before.is_some() || git_of(&change.path, &whole_git).is_some() {
                continue;
            }
            let Some((hash, _)) = file_hash(&change.after) else {
                continue;
            };
            let Some(candidates) = gone.get(hash) else {
                continue;
            };
            let name = change.path.rsplit('/').next().unwrap_or("");
            let pick = candidates
                .iter()
                .filter(|candidate| !used[**candidate])
                .min_by_key(|candidate| {
                    diff.changes[**candidate].path.rsplit('/').next() != Some(name)
                });
            if let Some(&old) = pick {
                used[old] = true;
                used[index] = true;
                renamed_from.insert(index, old);
            }
        }

        let mut git: BTreeMap<String, GitGroup> = BTreeMap::new();
        for (index, change) in diff.changes.iter().enumerate() {
            let is_dir = |entry: &Option<Entry>| matches!(entry, Some(Entry::Dir));
            if let Some((git_dir, rest)) = git_of(&change.path, &whole_git) {
                // Git's own files: counted, not listed and not read.
                let group = git.entry(git_dir.to_string()).or_default();
                if is_dir(&change.before) || is_dir(&change.after) {
                    continue;
                }
                group.files += 1;
                let hash =
                    |entry: &Option<Entry>| file_hash(entry).map(|(hash, _)| hash.to_string());
                match rest {
                    "HEAD" => {
                        group.head_deleted = change.after.is_none();
                        group.head_added = change.before.is_none();
                    }
                    "logs/HEAD" => group.log = Some((hash(&change.before), hash(&change.after))),
                    _ => {
                        if let Some(branch) = rest
                            .strip_prefix("refs/heads/")
                            .filter(|_| change.after.is_none())
                        {
                            group.branches_deleted.push(branch.to_string());
                        }
                    }
                }
                continue;
            }
            match (is_dir(&change.before), is_dir(&change.after)) {
                (false, true) if change.before.is_none() => {
                    report.folders_added.push(change.path.clone());
                    continue;
                }
                (true, false) if change.after.is_none() => {
                    report.folders_deleted.push(change.path.clone());
                    continue;
                }
                (true, true) => continue,
                _ => {}
            }
            if used[index] && !renamed_from.contains_key(&index) {
                continue; // the old half of a rename
            }
            let (category, from) = match renamed_from.get(&index) {
                Some(old) => (Category::Renamed, Some(diff.changes[*old].path.clone())),
                None => match (&change.before, &change.after) {
                    (None, _) | (Some(Entry::Dir), _) => (Category::Added, None),
                    (_, None) | (_, Some(Entry::Dir)) => (Category::Deleted, None),
                    _ => (Category::Modified, None),
                },
            };
            let before = if is_dir(&change.before) {
                &None
            } else {
                &change.before
            };
            let after = if is_dir(&change.after) {
                &None
            } else {
                &change.after
            };
            let mut file = FileChange {
                root: diff.root.clone(),
                path: change.path.clone(),
                from,
                category,
                before: file_hash(before).map(|(hash, _)| hash.to_string()),
                after: file_hash(after).map(|(hash, _)| hash.to_string()),
                lines_added: 0,
                lines_removed: 0,
                functions: Vec::new(),
                binary: false,
                note: describe(after).or_else(|| describe(before)),
                flags: Vec::new(),
            };
            let (mut old_lines, mut emptied) = (0, false);
            if read_files && category != Category::Renamed {
                let (old_text, old_binary) = text_of(history, before);
                let (new_text, new_binary) = text_of(history, after);
                file.binary = old_binary || new_binary;
                if !file.binary {
                    let (old, new) = (
                        old_text.as_deref().unwrap_or(""),
                        new_text.as_deref().unwrap_or(""),
                    );
                    let readable = (before.is_none() || old_text.is_some())
                        && (after.is_none() || new_text.is_some());
                    if readable {
                        (file.lines_added, file.lines_removed) = line_counts(old, new);
                        file.functions = compare_functions(&change.path, old, new);
                        old_lines = old.lines().count();
                        emptied = category == Category::Modified
                            && !old.trim().is_empty()
                            && new.trim().is_empty();
                        if category == Category::Modified && old == new && file.note.is_none() {
                            file.note = Some("only the line endings changed".to_string());
                        }
                    }
                }
            }
            file.flags = assess(&file, old_lines, emptied);
            report.files.push(file);
        }
        for (git_dir, group) in git {
            if group.files > 0 {
                report
                    .files
                    .push(git_summary(history, &diff.root, git_dir, group));
            }
        }
        group_deleted(&mut report, first_file, first_folder, &diff.root);
    }
    report.files.sort_by(|a, b| {
        (a.root.as_str(), a.path.as_str()).cmp(&(b.root.as_str(), b.path.as_str()))
    });
    report
}
