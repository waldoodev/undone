//! Did the agent stay on task?
//!
//! For each change of an AI agent's task, a model says how likely it is
//! that the change belongs to what the person asked for. The changes that
//! probably do not are the ones to look at, and to take back.
//!
//! Two kinds of model can answer:
//! - Jev, a decision model (TypeSafe's System One). It answers each
//!   yes-or-no question with a probability and writes no text, so there is
//!   nothing to parse, and one request holds many questions.
//! - Any chat model that is set up for Explain. It is asked for one number
//!   per change.
//!
//! What is sent: the task as the person wrote it, the paths of the changed
//! files and the start of the changed lines. Never the content of a
//! passwords or keys file.
//!
//! Every answer is kept (see `Options`), so looking at the same check again
//! sends nothing and costs nothing.
//!
//! A second, smaller question is about the task as a whole (see `faith`):
//! did the agent make the project worse, or do clearly more than needed?

use crate::agents::short;
use crate::ai;
use crate::analyze::{self, Category, FileChange, Report, Risk};
use crate::engine::{Asked, Error, History, Result};
use crate::model::AiSettings;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

mod cache;
mod chat;
mod faith;
mod jev;
mod report;
mod signs;

pub use chat::{chances_in, chat_question};
pub use faith::{
    GOOD_FAITH, GoodFaith, WORRY, faith_in, faith_question, faith_request, good_faith, worry,
};
pub use jev::jev_requests;
pub use report::as_text;
pub use signs::{Signs, signs};

use chat::*;
use jev::*;

/// The most changes one check asks about. Of a task that changed more, the
/// risky changes are asked about and the rest is counted as not checked,
/// so a check never gets expensive.
pub const MAX_ITEMS: usize = 48;
/// Below this chance, a change is listed as probably not part of the task.
pub const DOUBT: f64 = 0.5;
/// The most changed lines sent along with one change, in characters.
const LINES_MAX: usize = 900;
/// One request to Jev stays below this many bytes and questions. Larger
/// requests were seen to fail on its side.
const JEV_BYTES: usize = 30_000;
const JEV_QUESTIONS: usize = 16;
/// The most text a chat model gets in its one question, in characters.
/// Past it, the remaining changes go without their changed lines.
const CHAT_BUDGET: usize = 14_000;
/// How many times one request to Jev is sent at most, when Jev is busy or
/// cannot be reached.
const ATTEMPTS: u32 = 3;

/// How a check is made.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// A folder to keep the answers in. A question that was asked before
    /// (the same changes, the same model) is answered from there, so looking
    /// at a check again costs nothing.
    pub keep_in: Option<PathBuf>,
    /// Ask the model again, even when an answer is kept.
    pub fresh: bool,
    /// An agent waits for the answer (a hook): each request is sent once,
    /// with a shorter time limit, and never again when the model is busy.
    pub waiting: bool,
    /// Only answers kept from an earlier check: nothing is sent, and a
    /// question without a kept answer fails. Explain uses it to read what
    /// the check found without paying for a new one.
    pub kept_only: bool,
}

/// Fails when `options` allow no request to be sent.
pub(super) fn may_send(options: &Options) -> Result<()> {
    if options.kept_only {
        return Err(Error("this task has not been checked yet".to_string()));
    }
    Ok(())
}

/// What Explain needs to know about an AI agent's task, gathered from the
/// history so the asking can happen elsewhere (a thread of the window).
/// See `for_explain`.
#[derive(Debug, Clone)]
pub struct ForExplain {
    asked: Asked,
    /// The changes to check: the step the window shows first, then the
    /// whole task (a check may have been made on either).
    tries: Vec<(Vec<Item>, usize, Signs)>,
    checker: Option<(AiSettings, Options)>,
}

/// What Explain is told about an agent's task, and what it shows.
#[derive(Debug, Clone)]
pub struct Explained {
    /// For the model: what was asked, and what the on-task check found.
    pub context: String,
    /// For the person, above the explanation: the check's answer, a
    /// percentage per change. Or why the check could not be made.
    pub check: Option<String>,
}

/// For Explain: what the person asked the agent in task `id`, and what the
/// on-task check finds. `None` when `id` is not an agent's task. `report`
/// is the step the window shows.
///
/// With Jev as the checker the check is made now if it was not made before
/// (Jev costs little, and the answer is kept). A chat model's check is only
/// read when it was made before: Explain itself is the chat model's
/// question, and one is enough.
pub fn for_explain(
    history: &History,
    id: u64,
    report: Option<&Report>,
    checker: Option<&AiSettings>,
) -> Option<ForExplain> {
    let asked = history.task_asked(id).ok()?;
    let whole = task_changes(history, id).ok().map(|(_, whole)| whole);
    let tries = report
        .into_iter()
        .chain(whole.as_ref())
        .map(|report| {
            let (items, left_out) = items(history, report);
            (items, left_out, signs(history, id, report))
        })
        .filter(|(items, _, _)| !items.is_empty())
        .collect();
    let checker = checker.map(|settings| {
        let options = Options {
            keep_in: Some(history.data_dir().join("answers")),
            kept_only: !ai::is_decider(settings),
            ..Options::default()
        };
        (settings.clone(), options)
    });
    Some(ForExplain {
        asked,
        tries,
        checker,
    })
}

impl ForExplain {
    /// Makes (or reads) the check. May take a while: Jev is asked over the
    /// network when it has not answered before.
    pub fn run(&self) -> Explained {
        let mut context = format!(
            "What the person asked the agent: {}\n",
            short(&self.asked.task, 600)
        );
        if let Some(before) = self.asked.earlier.last() {
            context.push_str(&format!(
                "Their request just before: {}\n",
                short(before, 300)
            ));
        }
        let Some((settings, options)) = &self.checker else {
            return Explained {
                context,
                check: None,
            };
        };
        let mut found = None;
        let mut failed = None;
        for (items, left_out, signs) in &self.tries {
            match check(settings, &self.asked, items, *left_out, options) {
                Ok(mut outcome) => {
                    good_faith(&mut outcome, settings, &self.asked, items, signs, options);
                    found = Some(as_text(&outcome));
                    break;
                }
                // Only one real try: a model that cannot be reached is
                // not asked again for the whole task.
                Err(error) if !options.kept_only => {
                    failed = Some(error.to_string());
                    break;
                }
                Err(_) => {}
            }
        }
        match &found {
            Some(found) => context.push_str(&format!(
                "\nThe on-task check ({}) looked at this task. Its percentages are the chance that a change \
                 is part of what the person asked for. What it found:\n{found}\n",
                settings.provider
            )),
            None => context.push_str("\nNo on-task check has been made for this task yet.\n"),
        }
        let check = found.or_else(|| {
            failed.map(|error| {
                format!(
                    "The on-task check ({}) could not be made: {error}",
                    settings.provider
                )
            })
        });
        Explained { context, check }
    }
}

/// One change of the task, the way a model is asked about it.
#[derive(Debug, Clone)]
pub struct Item {
    /// The file (or the folder, for many deleted files) as it is shown.
    pub path: String,
    /// What happened to it, in a few words: "changed (+5 -8)", "deleted".
    pub what: String,
    /// More for the model: functions, reasons to look, changed lines.
    detail: Map<String, Value>,
}

/// What the model said about one change.
#[derive(Debug, Clone, Serialize)]
pub struct Verdict {
    pub path: String,
    pub what: String,
    /// The chance that the change belongs to the task, 0 to 1. `None`: the
    /// model gave no usable answer for this change.
    pub on_task: Option<f64>,
}

/// The answer to one check.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    /// The first line of what the person asked for.
    pub task: String,
    pub model: String,
    /// Every change that was asked about, the most doubtful first.
    pub changes: Vec<Verdict>,
    /// Changes that were not asked about (more than `MAX_ITEMS`).
    pub not_checked: usize,
    /// What the check used, when the model says so.
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Nothing was sent: every answer was kept from an earlier check.
    pub reused: bool,
    /// What the model thinks of the task as a whole, once `good_faith` has
    /// asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub good_faith: Option<GoodFaith>,
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// What AI agent task `id` was asked to do, and what it changed in its
/// folder: up to the next task or undo, or up to now for the last task.
pub fn task_changes(history: &History, id: u64) -> Result<(Asked, Report)> {
    let asked = history.task_asked(id)?;
    let dir = history.load_point(id)?.dir;
    let mut diffs = history.compare(id, history.task_end(id)?)?;
    if let Some(dir) = &dir {
        diffs.retain(|diff| diff.root_path == *dir);
    }
    Ok((asked, analyze::analyze(history, &diffs)))
}

/// The changes of `report` to ask about, the risky ones first, and how
/// many were left out because there are more than `MAX_ITEMS`.
pub fn items(history: &History, report: &Report) -> (Vec<Item>, usize) {
    let several_roots = report
        .files
        .iter()
        .any(|file| file.root != report.files[0].root);
    let shown = |root: &str, path: &str| {
        if several_roots {
            format!("{}/{path}", root.replace('\\', "/"))
        } else {
            path.to_string()
        }
    };
    let mut found: Vec<(u8, Item)> = Vec::new();
    // Many deleted files of one folder are one question, the way they are
    // one line in the list.
    for group in &report.groups {
        found.push((
            1,
            Item {
                path: shown(&group.root, &group.shown()),
                what: group.why(),
                detail: Map::new(),
            },
        ));
    }
    for file in &report.files {
        if file.category == Category::Deleted && file.flags.is_empty() && !report.groups.is_empty()
        {
            continue; // asked about with its folder
        }
        let rank = match file.risk() {
            Some(Risk::Critical) => 0,
            Some(Risk::Check) => 2,
            None => 3,
        };
        found.push((rank, item_of(history, file, shown(&file.root, &file.path))));
    }
    found.sort_by_key(|(rank, _)| *rank);
    let left_out = found.len().saturating_sub(MAX_ITEMS);
    (
        found
            .into_iter()
            .take(MAX_ITEMS)
            .map(|(_, item)| item)
            .collect(),
        left_out,
    )
}

fn item_of(history: &History, file: &FileChange, path: String) -> Item {
    let lines = |count: usize| {
        if count == 1 {
            "1 line".to_string()
        } else {
            format!("{count} lines")
        }
    };
    let mut what = file.what().to_string();
    if let Some(from) = &file.from {
        what = format!("{what} from {from}");
    }
    if !file.binary {
        match file.category {
            Category::Added if file.lines_added > 0 => {
                what = format!("{what}, {}", lines(file.lines_added))
            }
            Category::Deleted if file.lines_removed > 0 => {
                what = format!("{what}, {}", lines(file.lines_removed))
            }
            Category::Added | Category::Deleted => {}
            _ if file.lines_added > 0 || file.lines_removed > 0 => {
                what = format!("{what} (+{} -{})", file.lines_added, file.lines_removed)
            }
            _ => {}
        }
    }
    let mut detail = Map::new();
    if let Some(note) = &file.note {
        detail.insert("note".into(), json!(note));
    }
    if !file.flags.is_empty() {
        detail.insert(
            "worth_a_look".into(),
            json!(
                file.flags
                    .iter()
                    .take(4)
                    .map(|flag| flag.why.as_str())
                    .collect::<Vec<_>>()
            ),
        );
    }
    if !file.functions.is_empty() {
        let functions: Vec<String> = file
            .functions
            .iter()
            .take(12)
            .map(|function| match &function.from {
                Some(from) => format!("{} {from} -> {}", function.what(), function.name),
                None => format!("{} {}", function.what(), function.name),
            })
            .collect();
        detail.insert("functions".into(), json!(functions));
    }
    // Passwords and keys never leave this computer: only the file's name is sent.
    if analyze::stays_here(&file.path) || file.from.as_deref().is_some_and(analyze::stays_here) {
        detail.insert(
            "lines".into(),
            json!("(not sent: this file may hold passwords or keys)"),
        );
    } else if let Some(lines) = changed_lines(history, file) {
        detail.insert("lines".into(), json!(lines));
    }
    Item { path, what, detail }
}

/// The start of what changed inside the file, as "+" and "-" lines.
fn changed_lines(history: &History, file: &FileChange) -> Option<String> {
    if file.binary {
        return None;
    }
    let old = analyze::read_text(history, file.before.as_deref()).unwrap_or_default();
    let new = analyze::read_text(history, file.after.as_deref()).unwrap_or_default();
    if old == new {
        return None;
    }
    let patch = similar::TextDiff::from_lines(&old, &new)
        .unified_diff()
        .context_radius(1)
        .to_string();
    Some(match patch.char_indices().nth(LINES_MAX) {
        Some((end, _)) => format!("{}\n(more lines left out)", &patch[..end]),
        None => patch,
    })
}

/// Asks the model about every item. `not_checked` is how many changes
/// were left out (see `items`).
pub fn check(
    settings: &AiSettings,
    asked: &Asked,
    items: &[Item],
    not_checked: usize,
    options: &Options,
) -> Result<Outcome> {
    if items.is_empty() {
        return Err(Error(
            "that task changed nothing, so there is nothing to check".to_string(),
        ));
    }
    let changes = items
        .iter()
        .map(|item| Verdict {
            path: item.path.clone(),
            what: item.what.clone(),
            on_task: None,
        })
        .collect();
    let mut outcome = Outcome {
        task: short(&asked.task, 120),
        model: String::new(),
        changes,
        not_checked,
        input_tokens: 0,
        output_tokens: 0,
        reused: false,
        good_faith: None,
    };
    if ai::is_decider(settings) {
        by_jev(settings, asked, items, options, &mut outcome)?;
    } else {
        by_chat(settings, asked, items, options, &mut outcome)?;
    }
    if outcome
        .changes
        .iter()
        .all(|change| change.on_task.is_none())
    {
        return Err(Error(format!("{} gave no usable answer", outcome.model)));
    }
    // The most doubtful first; what got no answer last.
    outcome.changes.sort_by(|a, b| {
        a.on_task
            .unwrap_or(2.0)
            .total_cmp(&b.on_task.unwrap_or(2.0))
    });
    Ok(outcome)
}

/// The changes the model thinks were probably not part of the task, the
/// most doubtful first.
pub fn doubtful(outcome: &Outcome) -> Vec<&Verdict> {
    outcome
        .changes
        .iter()
        .filter(|change| change.on_task.is_some_and(|chance| chance < DOUBT))
        .collect()
}
