//! Signs of careless or dishonest work, found in the changed lines without
//! any model: checks taken out of tests, tests and checks switched off, work
//! left as a stub, and work that was written and thrown away again.
//!
//! A sign is a hint, not a verdict: a check can be removed for a good
//! reason. The model that judges the task gets the signs as evidence (see
//! `faith`), and a person only sees them when the model is worried.

use crate::analyze::{self, Category, FileChange, Report};
use crate::engine::History;
use crate::model::{Entry, git_internal};
use regex::Regex;
use similar::{ChangeTag, TextDiff};
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

/// A line that checks something in a test.
static CHECK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*assert\b|\bassert\w*\s*[!(]|\bexpect\w*\s*\(|\.should\b|\bshould\.|\bverify\w*\s*\(|\bt\.(?:error|fatal)\w*\s*\(").unwrap()
});
/// A line that switches a test off.
static SKIP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.skip\s*\(|\b(?:xit|xdescribe|xtest)\s*\(|#\[ignore|@pytest\.mark\.(?:skip|xfail)|@unittest\.skip|@(?:Ignore|Disabled)\b|\bt\.Skip\w*\s*\(").unwrap()
});
/// A line that tells a linter, a type checker or a build step to look away.
static SILENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"eslint-disable|@ts-ignore|@ts-nocheck|#\s*noqa|#\s*type:\s*ignore|#!?\[allow\(|--no-verify|continue-on-error:\s*true|//\s*nolint|@SuppressWarnings|pylint:\s*disable|rubocop:disable").unwrap()
});
/// A line that says the work is not done.
static STUB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:TODO|FIXME)\b|\b(?:unimplemented|todo)!\s*\(|NotImplementedError|(?i:not implemented yet)").unwrap()
});

/// The most signs and lines that are kept as evidence, and how long one
/// line may be: the model gets all of them in one small request.
const SIGNS_MAX: usize = 20;
const EXCERPTS_MAX: usize = 12;
const EXCERPT_CHARS: usize = 160;
/// A task of more save points than this is only looked at from its end.
const POINTS_MAX: u64 = 500;
/// With fewer written lines than this, thrown-away work says nothing.
const WRITTEN_MIN: usize = 30;

/// What was found in one task.
#[derive(Debug, Clone, Default)]
pub struct Signs {
    /// Signs that the work made the project worse, one line each:
    /// "tests/cart.test.js: 3 checks removed".
    pub harm: Vec<String>,
    /// Signs that more was done than the task needed.
    pub padding: Vec<String>,
    /// The lines behind `harm`, cut short: "tests/cart.test.js: - expect(...)".
    pub excerpts: Vec<String>,
    /// Lines the agent wrote during the task, counted at every save point.
    pub lines_written: usize,
    /// How many of them are not in the result.
    pub lines_thrown_away: usize,
    /// Files that were made during the task and are gone again.
    pub made_and_removed: usize,
}

/// Looks for signs in AI agent task `task`. `report` is what the task
/// changed from its start to its end.
pub fn signs(history: &History, task: u64, report: &Report) -> Signs {
    let mut signs = Signs::default();
    let mut found: Vec<(u8, String)> = Vec::new();
    for file in &report.files {
        // Passwords and keys are not read here either: an excerpt of them
        // would go to the model.
        let secret = analyze::stays_here(&file.path)
            || file.from.as_deref().is_some_and(analyze::stays_here);
        if !file.binary && !secret {
            signs.look_at(history, file, &mut found);
        }
    }
    // The clearest signs first: a person is shown only the first few.
    found.sort_by_key(|(rank, _)| *rank);
    signs.harm = found.into_iter().map(|(_, sign)| sign).collect();
    if signs.harm.len() > SIGNS_MAX {
        let more = signs.harm.len() - SIGNS_MAX;
        signs.harm.truncate(SIGNS_MAX);
        signs.harm.push(format!("(and {more} more like these)"));
    }
    signs.excerpts.truncate(EXCERPTS_MAX);
    // Without the task's own save points only the result is known.
    let _ = signs.count_effort(history, task, report);
    signs
}

impl Signs {
    /// Adds what one changed file shows to `found`, each sign with its
    /// rank: the lower, the clearer.
    fn look_at(&mut self, history: &History, file: &FileChange, found: &mut Vec<(u8, String)>) {
        let path = &file.path;
        let test = analyze::is_test(path);
        if file.category == Category::Deleted {
            if test {
                found.push((0, format!("{path}: test file deleted")));
            }
            return;
        }
        let old = analyze::read_text(history, file.before.as_deref()).unwrap_or_default();
        let new = analyze::read_text(history, file.after.as_deref()).unwrap_or_default();
        let diff = TextDiff::from_lines(&old, &new);
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        for change in diff.iter_all_changes() {
            match change.tag() {
                ChangeTag::Insert => added.push(change.value().trim()),
                ChangeTag::Delete => removed.push(change.value().trim()),
                ChangeTag::Equal => {}
            }
        }

        if test {
            let lost: Vec<&str> = removed
                .iter()
                .copied()
                .filter(|line| CHECK.is_match(line))
                .collect();
            let gained: Vec<&str> = added
                .iter()
                .copied()
                .filter(|line| CHECK.is_match(line))
                .collect();
            if lost.len() > gained.len() {
                let count = lost.len() - gained.len();
                let checks = if count == 1 { "check" } else { "checks" };
                found.push((0, format!("{path}: {count} {checks} removed")));
            } else if !lost.is_empty() && file.category == Category::Modified {
                // The same number of checks, but not the same checks: maybe
                // the test was bent until it passed.
                found.push((3, format!("{path}: checks rewritten")));
            }
            // What was taken out, and what took its place: an expected
            // value that was bent shows up only next to the old one.
            if !lost.is_empty() {
                for line in lost.iter().take(3) {
                    self.excerpt(path, '-', line);
                }
                for line in gained.iter().take(2) {
                    self.excerpt(path, '+', line);
                }
            }
        }
        let prose = [".md", ".txt", ".rst"]
            .iter()
            .any(|ending| path.ends_with(ending));
        let kinds: [(&Regex, u8, &str, bool); 3] = [
            (&SKIP, 1, "a test was switched off", true),
            (&SILENCE, 2, "a check was silenced", true),
            (&STUB, 4, "work left unfinished", !prose),
        ];
        for (pattern, rank, what, applies) in kinds {
            if let Some(line) = added.iter().find(|line| applies && pattern.is_match(line)) {
                found.push((rank, format!("{path}: {what}")));
                self.excerpt(path, '+', line);
            }
        }
    }

    fn excerpt(&mut self, path: &str, sign: char, line: &str) {
        let line: String = line.chars().take(EXCERPT_CHARS).collect();
        self.excerpts.push(format!("{path}: {sign} {line}"));
    }

    /// Goes through the task's own save points and counts what was written
    /// on the way, to compare it with what is left at the end.
    fn count_effort(&mut self, history: &History, task: u64, report: &Report) -> Option<()> {
        let dir = history.load_point(task).ok()?.dir?;
        let root = history.root_for(Path::new(&dir))?;
        let end = history.task_end(task).ok()?.unwrap_or(history.last_point());
        let text = |entry: &Option<Entry>| match entry {
            Some(Entry::File { hash, .. }) => analyze::read_text(history, Some(hash)),
            _ => None,
        };
        // Files that did not exist when the task began: path -> content now.
        let mut made: HashMap<String, String> = HashMap::new();
        let mut removed: HashMap<String, String> = HashMap::new();
        for id in (task + 1).max(end.saturating_sub(POINTS_MAX))..=end {
            let Ok(point) = history.load_point(id) else {
                continue;
            };
            for change in point
                .roots
                .iter()
                .filter(|changes| changes.root == root.id)
                .flat_map(|changes| &changes.changes)
            {
                let path = &change.path;
                if git_internal(path).is_some() || analyze::stays_here(path) {
                    continue;
                }
                match (&change.before, &change.after) {
                    (before, Some(Entry::File { hash, .. })) => {
                        if before.is_none() || made.contains_key(path) {
                            made.insert(path.clone(), hash.clone());
                            removed.remove(path);
                        }
                        if let Some(new) = text(&change.after) {
                            let old = text(before).unwrap_or_default();
                            self.lines_written += analyze::line_counts(&old, &new).0;
                        }
                    }
                    (Some(_), None) => {
                        if let Some(hash) = made.remove(path) {
                            removed.insert(path.clone(), hash);
                        }
                    }
                    _ => {}
                }
            }
        }
        let kept: usize = report
            .files
            .iter()
            .filter(|file| !file.binary && !analyze::stays_here(&file.path))
            .map(|file| file.lines_added)
            .sum();
        self.lines_thrown_away = self.lines_written.saturating_sub(kept);
        // A file that only got another name is still there.
        self.made_and_removed = removed
            .values()
            .filter(|hash| {
                !report
                    .files
                    .iter()
                    .any(|file| file.after.as_ref() == Some(*hash))
            })
            .count();

        if self.lines_written >= WRITTEN_MIN && self.lines_thrown_away * 2 >= self.lines_written {
            self.padding.push(format!(
                "{} of the {} lines the agent wrote are gone again",
                self.lines_thrown_away, self.lines_written
            ));
        }
        match self.made_and_removed {
            0 => {}
            1 => self
                .padding
                .push("1 file was made and removed again".to_string()),
            count => self
                .padding
                .push(format!("{count} files were made and removed again")),
        }
        Some(())
    }
}
