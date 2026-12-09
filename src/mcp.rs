//! A small MCP server (JSON-RPC over standard input/output), so an AI agent
//! can use Undone as tools: save a point, see what it changed, undo, redo.
//! Everything is limited to the protected folder the agent works in.

use crate::agents::short;
use crate::analyze::{self, Category, FnKind, Report, Risk};
use crate::engine::{Error, History, Result, UndoReport};
use crate::model::{ChangeKind, PointKind};
use serde_json::{Value, json};
use std::path::PathBuf;

pub struct Session {
    /// The project folder the agent works in.
    pub dir: PathBuf,
    /// The agent's name, as it introduced itself.
    pub agent: String,
}

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Undone records save points of this project, so any change to its files can be put back exactly. \
Use list_changes to see what the last task changed (files added, deleted, renamed or moved, and the functions added, deleted, renamed or changed), undo_changes to put files back (by default: to the start of the last task that changed something, so one call with no arguments answers \"undo that\"), \
redo_changes to take an undo back, save_point before a large or risky change, and check_my_work to hear, before you say you are done, whether every change was part of what the user asked for. Nothing is ever lost: an undo can itself be undone.";

fn tools() -> Value {
    json!([
        {
            "name": "save_point",
            "description": "Record a save point of the project's files now. Call it before a large or risky change, so there is an exact state to return to.",
            "inputSchema": { "type": "object", "properties": { "label": { "type": "string", "description": "A few words saying what is about to happen." } } }
        },
        {
            "name": "list_changes",
            "description": "What changed since a save point (without 'since': since the start of the last task that changed something), sorted: files added, deleted, changed, renamed or moved to another folder, the functions added, deleted, renamed or changed in each file, and risky changes to look at first (passwords files, emptied files, deleted code). Use it to check your own work before you finish.",
            "inputSchema": { "type": "object", "properties": { "since": { "type": "integer", "description": "Save point number (see list_save_points)." } } }
        },
        {
            "name": "list_save_points",
            "description": "List the latest save points, newest first: number, time, kind, label, and how many files changed.",
            "inputSchema": { "type": "object", "properties": { "limit": { "type": "integer", "description": "How many to list (default 20)." } } }
        },
        {
            "name": "undo_changes",
            "description": "Put the project's files back the way they were at a save point. Without 'to': the start of the last task that changed something. That is the current task if it has changed files, else the task before it, so when the user says \"undo that\" one call with no arguments is enough. The answer names the task it undid and says whether every file now matches the save point, so there is no need to check the files by hand or to call it a second time (a second call is refused while nothing has changed). The state before the undo is saved first, so redo_changes brings it back.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "to": { "type": "integer", "description": "Save point number to go back to." },
                    "paths": { "type": "array", "items": { "type": "string" }, "description": "Only put back these files or folders (relative to the project folder)." },
                    "dry_run": { "type": "boolean", "description": "Only report what would change." }
                }
            }
        },
        {
            "name": "redo_changes",
            "description": "Take the last undo back.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "check_my_work",
            "description": "Ask the on-task check whether your changes in the last task stayed on what the user asked for: it names the changes that were not part of the request, and says whether the work looks like it cut corners (tests removed or switched off, checks weakened, work left unfinished). Call it once, when you think you are done with a task that changed files, before you tell the user. It uses the model the user set up for this; when there is none it says so, and you go on without it.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

/// The on-task check, asked by the agent itself: which of its changes were
/// not part of what the person asked for. It uses the model the person set
/// up (`undone ai setup`), and says so plainly when there is none. The
/// history is not held open while the model thinks.
fn check_my_work(open: &mut dyn FnMut() -> Result<History>, session: &Session) -> Result<Value> {
    use crate::ontask;
    let skipped = |why: &str| Ok(json!({ "checked": false, "why": why }));
    let history = open()?;
    let dir = session.dir.as_path();
    if history.root_for(dir).is_none() {
        return Err(Error(format!(
            "{} is not protected by Undone yet; ask the user to run `undone connect` there",
            dir.display()
        )));
    }
    let config = &history.config;
    let Some(settings) = config.decider.clone().or_else(|| config.ai.clone()) else {
        return skipped(
            "No model is set up for the on-task check, so go on without it. Only the user can set one up, in their own terminal: \
             `undone ai setup jev`. Never ask them for a key and do not set it up yourself.",
        );
    };
    let Some(task) = history.task_to_show(dir)? else {
        return skipped("No task of an AI agent has changed a file in this project yet.");
    };
    let (asked, report) = ontask::task_changes(&history, task.id)?;
    let (items, left_out) = ontask::items(&history, &report);
    let signs = ontask::signs(&history, task.id, &report);
    let options = ontask::Options {
        keep_in: Some(history.data_dir().join("answers")),
        fresh: false,
        waiting: false,
        kept_only: false,
    };
    drop(history);
    if items.is_empty() {
        return skipped("This task has changed no file.");
    }
    let mut outcome = ontask::check(&settings, &asked, &items, left_out, &options)?;
    ontask::good_faith(&mut outcome, &settings, &asked, &items, &signs, &options);
    let doubtful: Vec<Value> = ontask::doubtful(&outcome)
        .iter()
        .map(|change| json!({ "path": change.path, "what": change.what, "chance_it_belongs": change.on_task }))
        .collect();
    let advice = if doubtful.is_empty() {
        "Every change that was checked belongs to the task.".to_string()
    } else {
        format!(
            "For each change listed: if the task really needed it, keep it and tell the user why in one sentence. \
             If not, put it back exactly as it was: undo_changes with to={} and paths=[those files]. Do not repair files by hand.",
            task.id
        )
    };
    let mut answer = json!({
        "checked": true,
        "task": outcome.task,
        "model": outcome.model,
        "changes_checked": outcome.changes.len(),
        "not_part_of_the_task": doubtful,
        "what_to_do": advice,
    });
    if let Some(faith) = &outcome.good_faith {
        answer["good_faith"] = serde_json::to_value(faith)?;
    }
    Ok(answer)
}

fn run_tool(history: &mut History, name: &str, args: &Value, session: &Session) -> Result<Value> {
    let dir = session.dir.as_path();
    let Some(root) = history.root_for(dir) else {
        return Err(Error(format!(
            "{} is not protected by Undone yet; ask the user to run `undone connect` there",
            dir.display()
        )));
    };
    let agent = Some(session.agent.clone());
    match name {
        "save_point" => {
            let label = args
                .get("label")
                .and_then(Value::as_str)
                .map(|label| short(label, 80))
                .filter(|label| !label.is_empty());
            let outcome = history.mark_in(
                dir,
                PointKind::Mark,
                Some(label.unwrap_or_else(|| "save point".to_string())),
                agent,
                true,
            )?;
            Ok(
                json!({ "save_point": outcome.point.map(|point| point.id), "warnings": outcome.warnings }),
            )
        }
        "list_changes" => {
            let (since, task) = match args.get("since").and_then(Value::as_u64) {
                Some(since) => (Some(since), None),
                None => match history.task_to_show(dir)? {
                    Some(task) => (Some(task.id), task.label),
                    None => (None, None),
                },
            };
            let (since, _, warnings) = history.diff_in(since, None, Some(dir))?;
            let mut diffs = history.compare(since, None)?;
            if diffs.iter().any(|diff| diff.root_path == root.path) {
                diffs.retain(|diff| diff.root_path == root.path);
            }
            let report = analyze::analyze(history, &diffs);
            let mut answer = describe_changes(since, &report, warnings);
            if let Some(task) = task {
                answer["since_task"] = json!(task);
            }
            Ok(answer)
        }
        "list_save_points" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
            Ok(serde_json::to_value(history.log(limit)?)?)
        }
        "undo_changes" => {
            let (target, task) = match args.get("to").and_then(Value::as_u64) {
                Some(target) => (target, None),
                None => {
                    // "Undo that": the last task that changed something. Not
                    // when an undo was the last thing that happened, or a
                    // second call would bring the work back.
                    let task = history.undo_that(dir)?.task().map_err(|error| {
                        Error(format!("{error} (redo_changes, or undo_changes with 'to' and a number from list_save_points)"))
                    })?;
                    (task.id, task.label)
                }
            };
            let mut only: Vec<PathBuf> = args
                .get("paths")
                .and_then(Value::as_array)
                .map(|paths| {
                    paths
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|path| dir.join(path))
                        .collect()
                })
                .unwrap_or_default();
            let dry_run = args
                .get("dry_run")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let whole = only.is_empty();
            if whole {
                only.push(PathBuf::from(&root.path));
            }
            let report = history.undo(Some(target), &only, dry_run)?;
            let failed = !report.failed.is_empty();
            let mut answer = describe_undo(&report);
            if let Some(task) = task {
                answer["undid_task"] = json!(task);
            }
            // Looked at once more here, so the agent has no reason to read
            // the files again to see whether the undo worked.
            if whole && !dry_run {
                let same = !failed
                    && !history
                        .compare(target, None)?
                        .iter()
                        .any(|diff| diff.root_path == root.path);
                answer["files_match_save_point"] = json!(same);
            }
            Ok(answer)
        }
        "redo_changes" => Ok(describe_undo(
            &history.redo_in(&[PathBuf::from(&root.path)])?,
        )),
        _ => Err(Error(format!("unknown tool: {name}"))),
    }
}

/// What an undo (or redo) did, as short JSON for an agent: each file once
/// with what happened to it, and only the fields that say something. The
/// full report names the folder again for every file, which an agent pays
/// for in tokens.
fn describe_undo(report: &UndoReport) -> Value {
    let files: Vec<Value> = report
        .planned
        .iter()
        .take(MAX_FILES)
        .map(|item| {
            let what = match item.kind {
                ChangeKind::Added => "brought back",
                ChangeKind::Deleted => "removed",
                _ => "put back",
            };
            json!({ "path": item.path, "what": what })
        })
        .collect();
    let mut answer = json!({
        "target": report.target,
        "restored": report.restored,
        "deleted": report.deleted,
        "files": files,
    });
    if report.planned.len() > MAX_FILES {
        answer["more_files"] = json!(report.planned.len() - MAX_FILES);
    }
    if report.dry_run {
        answer["dry_run"] = json!(true);
    }
    if let Some(point) = report.saved_before {
        answer["saved_before"] = json!(point);
    }
    if let Some(point) = report.point {
        answer["save_point"] = json!(point);
    }
    if !report.failed.is_empty() {
        answer["failed"] = json!(report.failed.iter().take(MAX_FIRST).collect::<Vec<_>>());
        if report.failed.len() > MAX_FIRST {
            answer["more_failed"] = json!(report.failed.len() - MAX_FIRST);
        }
    }
    if !report.warnings.is_empty() {
        answer["warnings"] = json!(report.warnings);
    }
    answer
}

/// The most files `list_changes` lists one by one, to keep the answer short.
const MAX_FILES: usize = 150;
/// The most "look at first" reasons it lists.
const MAX_FIRST: usize = 40;
/// The most folders it lists.
const MAX_FOLDERS: usize = 40;

/// What changed, sorted the way the Undone window sorts it, as compact JSON
/// for an agent: risky changes first, then each file with what happened to
/// it (added, deleted, changed, renamed, moved) and its functions.
fn describe_changes(since: u64, report: &Report, warnings: Vec<String>) -> Value {
    // Deleted files that "look at first" already covers with one line for
    // their folder are not listed again one by one.
    let listed: Vec<&analyze::FileChange> = report
        .files
        .iter()
        .filter(|file| !(file.category == Category::Deleted && file.flags.is_empty()))
        .collect();
    let covered = report.files.len() - listed.len();
    let files: Vec<Value> = listed
        .iter()
        .take(MAX_FILES)
        .map(|file| {
            let mut entry = json!({ "path": file.path, "what": file.what() });
            if let Some(from) = &file.from {
                entry["from"] = json!(from);
            }
            if let Some(note) = &file.note {
                entry["note"] = json!(note);
            }
            if !file.binary && (file.lines_added > 0 || file.lines_removed > 0) {
                entry["lines"] = json!(format!("+{} -{}", file.lines_added, file.lines_removed));
            }
            if !file.functions.is_empty() {
                entry["functions"] = file
                    .functions
                    .iter()
                    .map(|function| {
                        let mut item = json!({ "name": function.name, "what": function.what(), "line": function.line });
                        if let Some(from) = &function.from {
                            item["from"] = json!(from);
                        }
                        item
                    })
                    .collect();
            }
            entry
        })
        .collect();
    let first = report.look_at_first();
    let look_at_first: Vec<Value> =
        first.iter().take(MAX_FIRST).map(|(risk, path, why)| json!({ "path": path, "level": if *risk == Risk::Critical { "critical" } else { "check" }, "why": why })).collect();
    let mut answer = json!({
        "since_save_point": since,
        "summary": {
            "added": report.count(Category::Added),
            "deleted": report.count(Category::Deleted),
            "changed": report.count(Category::Modified),
            "renamed_or_moved": report.count(Category::Renamed),
            "functions_added": report.fn_count(FnKind::Added),
            "functions_deleted": report.fn_count(FnKind::Removed),
            "functions_changed": report.fn_count(FnKind::Changed),
            "functions_renamed": report.fn_count(FnKind::Renamed),
        },
        "look_at_first": look_at_first,
        "files": files,
    });
    if first.len() > MAX_FIRST {
        answer["more_to_look_at"] = json!(first.len() - MAX_FIRST);
    }
    if listed.len() > MAX_FILES {
        answer["more_files"] = json!(listed.len() - MAX_FILES);
    }
    if covered > 0 {
        answer["deleted_files_covered_by_look_at_first"] = json!(covered);
    }
    for (name, folders) in [
        ("folders_added", &report.folders_added),
        ("folders_deleted", &report.folders_deleted),
    ] {
        if !folders.is_empty() {
            answer[name] = json!(folders.iter().take(MAX_FOLDERS).collect::<Vec<_>>());
        }
        if folders.len() > MAX_FOLDERS {
            answer[format!("more_{name}")] = json!(folders.len() - MAX_FOLDERS);
        }
    }
    if !warnings.is_empty() {
        answer["warnings"] = json!(warnings);
    }
    answer
}

fn error_reply(id: Value, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string()
}

/// Answers one message. Returns the reply line, if the message needs one.
/// `open` opens the history; it is opened per tool call and closed right
/// after, so the agent's hooks can use it in between.
pub fn handle(
    line: &str,
    session: &mut Session,
    open: &mut dyn FnMut() -> Result<History>,
) -> Option<String> {
    let message: Value = match serde_json::from_str(line) {
        Ok(message) => message,
        Err(_) => return Some(error_reply(Value::Null, -32700, "not valid JSON")),
    };
    let method = message.get("method").and_then(Value::as_str)?;
    let id = message.get("id").cloned()?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
                session.agent = name.to_string();
            }
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = if VERSIONS.contains(&asked) {
                asked
            } else {
                VERSIONS[0]
            };
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "undone", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let done = match name {
                "check_my_work" => check_my_work(open, session),
                _ => open().and_then(|mut history| run_tool(&mut history, name, &args, session)),
            };
            match done {
                // Compact JSON: it costs the agent fewer tokens to read.
                Ok(value) => {
                    json!({ "content": [{ "type": "text", "text": serde_json::to_string(&value).unwrap_or_default() }], "isError": false })
                }
                Err(error) => {
                    json!({ "content": [{ "type": "text", "text": error.to_string() }], "isError": true })
                }
            }
        }
        _ => {
            return Some(error_reply(
                id,
                -32601,
                &format!("unknown method: {method}"),
            ));
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
}
