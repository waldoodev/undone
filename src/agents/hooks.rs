//! The hook entry point: what happens when an agent starts a session, gets
//! a prompt, runs a command, edits a file or stops.
//!
//! An agent is not always started inside the project it works on (an app
//! opened in the home folder, a terminal left somewhere else). So a task
//! does not belong to the folder the agent runs in but to the projects it
//! touches: the request is remembered per session, and the task begins in a
//! project right before the agent's first edit or command there.
//!
//! Hooks connected for every folder are called very often, by every session
//! of the agent on the computer, and mostly for work that has nothing to do
//! with a protected folder. Those calls are answered without opening the
//! history (`hook_quick`): they never wait for it and cost next to nothing.

use super::{Agent, Launch, short, text_of};
use crate::engine::{History, Result, TASK_END, display_path, now_ms, protected_folders, root_of};
use crate::model::{PointKind, Root};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// The text the agent reads at the start of a session, in the form that
/// agent expects on standard output.
pub fn format_note(agent: &str, event: &str, note: &str) -> String {
    if Agent::parse(agent) == Some(Agent::Gemini) {
        // Gemini CLI reads standard output as JSON.
        json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": note } })
            .to_string()
    } else {
        note.to_string()
    }
}

/// What one hook call did.
#[derive(Debug, Default)]
pub struct HookDone {
    /// Text for the agent to read, if any.
    pub note: Option<String>,
    /// The projects in which this call ended the agent's task.
    pub ended: Vec<PathBuf>,
}

/// What is remembered about one session of an agent between its hook calls.
#[derive(Serialize, Deserialize, Default)]
struct Session {
    /// The person's last request.
    prompt: String,
    time_ms: i64,
    /// The projects (ids of protected folders) the task has begun in.
    started: Vec<String>,
    /// The agent said it is done, and has not gone on since.
    ended: bool,
}

/// Sessions not heard of for this long are forgotten.
const SESSION_DAYS: i64 = 3;
/// The same prompt again within this time is the same hook call arriving a
/// second time (hooks connected both for the user and in the project).
const SAME_PROMPT_MS: i64 = 10_000;

fn safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect()
}

fn session_file(home: &Path, agent: &str, input: &Value) -> PathBuf {
    let id = text_of(input, &["session_id"]).unwrap_or("session");
    home.join("sessions")
        .join(format!("{}.json", safe(&format!("{agent}-{id}"))))
}

fn load(file: &Path) -> Option<Session> {
    let mut session: Session = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    // Written by an earlier version that took such a text for a request.
    if from_the_program(&session.prompt) {
        session.prompt.clear();
    }
    Some(session)
}

/// A session that cannot be remembered must not stop the agent.
fn save(file: &Path, session: &Session) {
    let Some(dir) = file.parent() else { return };
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let written = fs::create_dir_all(dir)
        .and_then(|_| fs::write(&tmp, serde_json::to_vec(session).unwrap_or_default()))
        .and_then(|_| fs::rename(&tmp, file));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

fn forget_old(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let old = std::time::Duration::from_secs(SESSION_DAYS as u64 * 24 * 3600);
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age > old);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Notes that `agent` called just now: `undone status` tells from it which
/// agents really report their work (hooks that were written but never
/// approved in the agent do not).
fn heard(home: &Path, agent: &str) {
    let dir = home.join("heard");
    if fs::create_dir_all(&dir).is_ok() {
        let _ = fs::write(dir.join(safe(agent)), now_ms().to_string());
    }
}

/// When `agent` last called one of its hooks (milliseconds), if ever.
pub fn last_heard(home: &Path, agent: Agent) -> Option<i64> {
    fs::read_to_string(home.join("heard").join(safe(agent.id())))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// True for a "prompt" the agent's own program wrote, not the person: a
/// finished background task, a reminder, the output of a local command.
/// Those arrive like prompts but are no request, so they start no task and
/// give none its name.
fn from_the_program(prompt: &str) -> bool {
    let Some(rest) = prompt.trim_start().strip_prefix('<') else {
        return false;
    };
    let tag: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    tag.ends_with("-notification")
        || tag.ends_with("-reminder")
        || tag.starts_with("local-command")
        || tag.starts_with("command-")
        || tag.starts_with("bash-")
        || matches!(
            tag.as_str(),
            "user-prompt-submit-hook" | "teammate-message" | "channel" | "tick"
        )
}

/// True when `text` names the path `name` (both with `/`, lower case on
/// Windows) and not a longer name that merely starts with it.
fn names_path(text: &str, name: &str) -> bool {
    let mut from = 0;
    while let Some(at) = text[from..].find(name) {
        let start = from + at;
        let end = start + name.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_');
        if !part(before) && !part(after) {
            return true;
        }
        from = end;
    }
    false
}

/// The projects a shell command names: by their full path (also the way
/// Git Bash and WSL write a Windows path), or by their path from `cwd`.
fn mentioned(roots: &[Root], command: &str, cwd: &Path) -> Vec<Root> {
    let plain = |text: &str| {
        let text = text.replace('\\', "/");
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    let text = plain(command);
    let here = plain(&display_path(&cwd.to_string_lossy()));
    let here = here.trim_end_matches('/');
    roots
        .iter()
        .filter(|root| {
            let full = plain(&display_path(&root.path));
            let full = full.trim_end_matches('/').to_string();
            let mut names = vec![full.clone()];
            if let Some((drive, rest)) = full.split_once(":/")
                && drive.len() == 1
            {
                names.push(format!("/{drive}/{rest}"));
                names.push(format!("/mnt/{drive}/{rest}"));
            }
            if let Some(rel) = full
                .strip_prefix(here)
                .and_then(|rel| rel.strip_prefix('/'))
                && rel.len() >= 3
            {
                names.push(rel.to_string());
            }
            names.iter().any(|name| names_path(&text, name))
        })
        .cloned()
        .collect()
}

/// The files a patch names (the way Codex writes its file edits):
/// `*** Update File: <path>`, `*** Add File:`, `*** Delete File:` and
/// `*** Move to:`, each from the folder the agent runs in.
fn patched(patch: &str, cwd: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    for line in patch.lines() {
        let Some(rest) = line.trim().strip_prefix("*** ") else {
            continue;
        };
        let path = ["Update File: ", "Add File: ", "Delete File: ", "Move to: "]
            .iter()
            .find_map(|head| rest.strip_prefix(head));
        if let Some(path) = path.map(str::trim).filter(|path| !path.is_empty()) {
            let path = cwd.join(path);
            if !files.contains(&path) {
                files.push(path);
            }
        }
    }
    files
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Event {
    /// A session of the agent began.
    Start,
    /// The person asked for something.
    Prompt,
    /// The agent is about to edit a file or run a command.
    Before,
    /// It has done so.
    After,
    /// It says it is done with the request.
    Done,
    /// Something of it ended (a helper agent, the session).
    Ended,
    Other,
}

/// What one hook call is about, read from what the agent sent.
struct Call {
    event: Event,
    cwd: PathBuf,
    tool: String,
    /// The shell command, if the tool is one.
    command: Option<String>,
    /// The files an edit is about to change, or has changed.
    files: Vec<PathBuf>,
    prompt: String,
}

impl Call {
    fn read(input: &Value, fallback_dir: &Path) -> Call {
        let event = match text_of(input, &["hook_event_name"]).unwrap_or("") {
            "SessionStart" => Event::Start,
            "UserPromptSubmit" | "BeforeAgent" => Event::Prompt,
            "PreToolUse" | "BeforeTool" => Event::Before,
            "PostToolUse" | "AfterTool" => Event::After,
            "Stop" | "AfterAgent" => Event::Done,
            "SubagentStop" | "SessionEnd" => Event::Ended,
            _ => Event::Other,
        };
        let cwd = text_of(input, &["cwd"])
            .map(PathBuf::from)
            .unwrap_or_else(|| fallback_dir.to_path_buf());
        let tool = text_of(input, &["tool_name"]).unwrap_or("tool").to_string();
        // A command is text, or a list of words.
        let command = match input.get("tool_input").and_then(|tool| tool.get("command")) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Array(words)) => Some(
                words
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        };
        let mut files: Vec<PathBuf> = ["file_path", "notebook_path", "path"]
            .iter()
            .find_map(|key| text_of(input, &["tool_input", key]))
            .map(|path| cwd.join(path))
            .into_iter()
            .collect();
        let mut command = command;
        if files.is_empty()
            && let Some(patch) = &command
            && (tool == "apply_patch" || patch.contains("*** Begin Patch"))
        {
            files = patched(patch, &cwd);
            if !files.is_empty() {
                // A patch, not a command to name in a save point.
                command = None;
            }
        }
        Call {
            event,
            cwd,
            tool,
            command,
            files,
            prompt: text_of(input, &["prompt"]).unwrap_or("").to_string(),
        }
    }

    /// The projects this call's edit or command is about.
    fn targets(&self, roots: &[Root]) -> Vec<Root> {
        let mut targets: Vec<Root> = Vec::new();
        let mut add = |root: Root| {
            if !targets.iter().any(|known| known.id == root.id) {
                targets.push(root);
            }
        };
        if self.files.is_empty() {
            root_of(roots, &self.cwd).into_iter().for_each(&mut add);
            mentioned(roots, self.command.as_deref().unwrap_or(""), &self.cwd)
                .into_iter()
                .for_each(&mut add);
        } else {
            self.files
                .iter()
                .filter_map(|file| root_of(roots, file))
                .for_each(&mut add);
        }
        targets
    }
}

/// What the agent is told when its session starts.
fn start_note(roots: &[Root], inside: bool, launch: &Launch) -> String {
    if inside {
        return format!(
            "Undone is recording this project by itself: a save point is taken before your first change of each task, before each shell command and after each file edit, so every change can be put back exactly. \
             You do not need to run any Undone command for that: skip the task and save-point commands an AGENTS.md here may list, they are for agents that are not connected like you are. \
             If the user asks to undo your work, or you want to throw away a failed attempt, use the Undone tools (list_changes, undo_changes, redo_changes, save_point, check_my_work) or run `{}` instead of repairing files by hand. \
             An undo can itself be undone, nothing is ever lost.",
            launch.command_line("undo --task")
        );
    }
    let projects: Vec<String> = roots
        .iter()
        .take(8)
        .map(|root| display_path(&root.path))
        .collect();
    format!(
        "Undone records what you change in these projects on this computer by itself, so every change can be put back exactly: {}. \
         You do not need to run any Undone command for that: skip the task and save-point commands an AGENTS.md there may list, they are for agents that are not connected like you are. \
         If the user asks to undo your work in one of them, run `{}` instead of repairing files by hand (`redo` in place of `undo --task` takes it back).",
        projects.join(", "),
        launch.command_line("-C \"<project folder>\" undo --task")
    )
}

/// Words that ask for work to be taken back, in a few languages.
const UNDO_WORDS: [&str; 24] = [
    "undo",
    "revert",
    "roll back",
    "rollback",
    "roll it back",
    "put it back",
    "put back",
    "bring it back",
    "bring back",
    "take it back",
    "take that back",
    "restore",
    "cofnij",
    "cofnąć",
    "wycofaj",
    "przywróć",
    "rückgängig",
    "annule",
    "deshaz",
    "deshacer",
    "desfaz",
    "отмени",
    "откати",
    "верни",
];

/// A short request that sounds like "undo that" gets one line back, at the
/// moment it matters: the way that puts every file back in one step. What
/// was said at the start of a long session is easily forgotten by then, and
/// an agent that repairs files by hand writes far more and misses things.
/// `inside`: the request was made in a protected folder.
fn undo_note(prompt: &str, inside: bool, launch: &Launch) -> Option<String> {
    if from_the_program(prompt) || prompt.chars().count() > 300 {
        return None;
    }
    // This program's own name holds "undo": "is undone on?" or a link to its
    // page asks for nothing to be taken back.
    let lower = prompt.to_lowercase().replace("undone", "");
    if !UNDO_WORDS.iter().any(|word| lower.contains(word)) {
        return None;
    }
    let command = match inside {
        true => launch.command_line("undo --task"),
        false => launch.command_line("-C \"<project folder>\" undo --task"),
    };
    Some(format!(
        "Undone: if this asks you to take back changes you made, do it in one step, not by hand: \
         the undo_changes tool, or `{command}`. It puts every file back exactly, and says so; \
         `redo` in place of `undo --task` takes it back."
    ))
}

/// Remembers what the person asked for, for the task that may follow.
/// Returns the session as it is now when this is a new request (not the
/// same call arriving twice, not something the agent's program wrote).
fn remember(file: &Path, prompt: &str) -> Option<Session> {
    if from_the_program(prompt) {
        return None;
    }
    let now = now_ms();
    if load(file).is_some_and(|session| {
        session.prompt == prompt && (now - session.time_ms).abs() < SAME_PROMPT_MS
    }) {
        return None;
    }
    let session = Session {
        prompt: prompt.to_string(),
        time_ms: now,
        started: Vec::new(),
        ended: false,
    };
    save(file, &session);
    if let Some(dir) = file.parent() {
        forget_old(dir);
    }
    Some(session)
}

/// Answers a hook call that needs nothing from the history. `None`: it is
/// about a protected folder, the history has to be opened.
fn without_history(
    roots: &[Root],
    home: &Path,
    agent: &str,
    input: &Value,
    call: &Call,
    launch: &Launch,
) -> Option<HookDone> {
    let mut done = HookDone::default();
    if roots.is_empty() {
        return Some(done);
    }
    let here = root_of(roots, &call.cwd);
    let file = session_file(home, agent, input);
    match call.event {
        Event::Start => {
            heard(home, agent);
            done.note = Some(start_note(roots, here.is_some(), launch));
        }
        Event::Prompt => {
            heard(home, agent);
            // Asked inside a project: the task begins with the request.
            if here.is_some() && !from_the_program(&call.prompt) {
                return None;
            }
            remember(&file, &call.prompt);
            done.note = undo_note(&call.prompt, false, launch);
        }
        Event::Before => {
            if !call.targets(roots).is_empty() {
                return None;
            }
        }
        Event::After => {
            let concerned = match call.files.is_empty() {
                true => here.is_some(),
                false => call.files.iter().any(|file| root_of(roots, file).is_some()),
            };
            if concerned {
                return None;
            }
        }
        Event::Done | Event::Ended => {
            if load(&file).is_some_and(|session| !session.started.is_empty()) {
                return None;
            }
        }
        Event::Other => {}
    }
    Some(done)
}

/// Handles a hook call without opening the history, when it can: one that
/// is not about a protected folder (most calls of an agent connected for
/// every folder), the start of a session, a new request. `None`: open the
/// history and call `hook_event`.
pub fn hook_quick(
    home: &Path,
    agent: &str,
    input: &Value,
    fallback_dir: &Path,
    launch: &Launch,
) -> Option<HookDone> {
    let roots = protected_folders(home)?;
    let call = Call::read(input, fallback_dir);
    without_history(&roots, home, agent, input, &call, launch)
}

/// Handles one hook call from an agent. `input` is the JSON the agent wrote
/// to our standard input. Returns text for the agent to read, if any.
pub fn handle_hook(
    history: &mut History,
    agent: &str,
    input: &Value,
    fallback_dir: &Path,
    launch: &Launch,
) -> Result<Option<String>> {
    Ok(hook_event(history, agent, input, fallback_dir, launch)?.note)
}

/// Handles one hook call from an agent (see `handle_hook`), and says in
/// which projects it ended the agent's task.
///
/// What each moment does:
/// - a new prompt: remembered; asked inside a project, the task begins there
///   (a save point of the state right before the agent starts);
/// - before an edit or a shell command in a project the task has not begun
///   in yet: the task begins there, with a save point of the state right
///   before the agent's first change; before a later shell command: a save
///   point if anything changed;
/// - after a file edit: that file's new version;
/// - when the agent stops: a save point that ends the task in every project
///   it began in.
pub fn hook_event(
    history: &mut History,
    agent: &str,
    input: &Value,
    fallback_dir: &Path,
    launch: &Launch,
) -> Result<HookDone> {
    let home = history.data_dir().to_path_buf();
    let roots = history.config.roots.clone();
    let call = Call::read(input, fallback_dir);
    if let Some(done) = without_history(&roots, &home, agent, input, &call, launch) {
        return Ok(done);
    }
    let mut done = HookDone::default();
    let name = Some(agent.to_string());
    let file = session_file(&home, agent, input);
    let label_of = |prompt: &str| match prompt.trim() {
        "" => "task".to_string(),
        _ => short(prompt, 80),
    };
    match call.event {
        Event::Before => {
            let mut session = load(&file).unwrap_or_default();
            let mut changed = std::mem::take(&mut session.ended);
            for root in call.targets(&roots) {
                let dir = PathBuf::from(&root.path);
                if !session.started.contains(&root.id) {
                    history.mark_task(
                        &dir,
                        label_of(&session.prompt),
                        &session.prompt,
                        name.clone(),
                    )?;
                    session.started.push(root.id.clone());
                    changed = true;
                } else if call.files.is_empty() {
                    let label = match &call.command {
                        Some(command) => format!("before: {}", short(command, 70)),
                        None => format!("before {}", call.tool),
                    };
                    history.mark_in(&dir, PointKind::Auto, Some(label), name.clone(), false)?;
                }
            }
            if changed {
                if session.time_ms == 0 {
                    session.time_ms = now_ms();
                }
                save(&file, &session);
            }
        }
        Event::After => {
            if call.files.is_empty() {
                history.mark_in(
                    &call.cwd,
                    PointKind::Auto,
                    Some(format!("after {}", call.tool)),
                    name,
                    false,
                )?;
            } else {
                let first = call.files[0]
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let label = match call.files.len() {
                    1 => format!("edit {first}"),
                    count => format!("edit {first} and {} more", count - 1),
                };
                history.mark_paths(&call.files, PointKind::Auto, Some(label), name)?;
            }
            if let Some(mut session) = load(&file)
                && session.ended
            {
                session.ended = false;
                save(&file, &session);
            }
        }
        Event::Done | Event::Ended => {
            // The end of the task in every project it began in: a save point
            // that is always made, so that what the person changes afterwards
            // is theirs. A second call for the same stop adds nothing.
            let Some(mut session) = load(&file) else {
                return Ok(done);
            };
            let force = !session.ended && call.event == Event::Done;
            for root in roots
                .iter()
                .filter(|root| session.started.contains(&root.id))
            {
                let dir = PathBuf::from(&root.path);
                history.mark_in(
                    &dir,
                    PointKind::Auto,
                    Some(TASK_END.to_string()),
                    name.clone(),
                    force,
                )?;
                done.ended.push(dir);
            }
            if force {
                session.ended = true;
                save(&file, &session);
            }
        }
        Event::Prompt => {
            // Asked inside a project: the task begins here and now, with
            // the state before anything the agent does, whichever of its
            // tools report to us afterwards. (A request that changes
            // nothing is not shown as a step.)
            if let Some(mut session) = remember(&file, &call.prompt)
                && let Some(root) = root_of(&roots, &call.cwd)
            {
                history.mark_task(&call.cwd, label_of(&call.prompt), &call.prompt, name)?;
                session.started.push(root.id);
                save(&file, &session);
            }
            done.note = undo_note(&call.prompt, true, launch);
        }
        Event::Start | Event::Other => {}
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_names_its_files() {
        let patch = "*** Begin Patch\n*** Update File: site/index.html\n@@\n-a\n+b\n*** Add File: C:/x/new.txt\n+hi\n*** Delete File: old.txt\n*** Update File: a.txt\n*** Move to: b.txt\n*** End Patch";
        let files = patched(patch, Path::new("/work"));
        let names: Vec<String> = files
            .iter()
            .map(|file| file.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(names.len(), 5, "{names:?}");
        assert!(names[0].ends_with("work/site/index.html"), "{names:?}");
        assert!(names[2].ends_with("work/old.txt"), "{names:?}");
        assert!(names[4].ends_with("work/b.txt"), "{names:?}");
    }

    #[test]
    fn what_the_program_wrote_is_no_request() {
        for text in [
            "<task-notification>\n<task-id>b1</task-id>",
            "  <system-reminder>note</system-reminder>",
            "<local-command-caveat>x</local-command-caveat>",
            "<command-name>/model</command-name>",
            "<bash-stdout>ok</bash-stdout>",
        ] {
            assert!(from_the_program(text), "{text}");
        }
        for text in ["change the heading", "<div> is broken, fix it", "", "a < b"] {
            assert!(!from_the_program(text), "{text}");
        }
    }
}
