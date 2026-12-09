//! Tests of the AI agent side: hooks, `connect`, targeted save points and the
//! tool server. Like every test, these only work inside the sandbox folder.

mod common;

use common::Fixture;
use serde_json::{Value, json};
use std::fs;
use undone::agents::{self, Agent, Launch};
use undone::{History, PointKind, mcp};

fn launch() -> Launch {
    Launch {
        exe: r"C:\Tools\undone.exe".to_string(),
        args: vec![
            "--sandbox".to_string(),
            r"C:\Some Folder\sandbox".to_string(),
        ],
    }
}

/// Calls the hook entry point the way an agent does.
fn hook(history: &mut History, fx: &Fixture, event: &str, extra: Value) -> Option<String> {
    let mut input =
        json!({ "session_id": "s1", "cwd": fx.work.to_string_lossy(), "hook_event_name": event });
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    agents::handle_hook(history, "claude-code", &input, &fx.work, &launch()).unwrap()
}

fn edited(fx: &Fixture, rel: &str) -> Value {
    json!({ "tool_name": "Edit", "tool_input": { "file_path": fx.work.join(rel).to_string_lossy() } })
}

#[test]
fn a_whole_agent_task_can_be_undone_and_every_edit_is_kept() {
    let fx = Fixture::new();
    fx.write("src/main.rs", "fn main() {}");
    fx.write("README.md", "# demo");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let before = fx.snapshot();

    let note = hook(
        &mut history,
        &fx,
        "SessionStart",
        json!({ "source": "startup" }),
    )
    .unwrap();
    assert!(note.contains("undo --task"), "{note}");
    assert!(note.contains("\"C:/Some Folder/sandbox\""), "{note}");
    assert_eq!(
        hook(
            &mut history,
            &fx,
            "UserPromptSubmit",
            json!({ "prompt": "refactor everything\nand more" })
        ),
        None
    );

    // The agent edits one file twice, then runs a command that deletes and creates files.
    fx.write("src/main.rs", "fn main() { v2 }");
    hook(&mut history, &fx, "PostToolUse", edited(&fx, "src/main.rs"));
    fx.write("src/main.rs", "fn main() { v3 }");
    hook(&mut history, &fx, "PostToolUse", edited(&fx, "src/main.rs"));
    hook(
        &mut history,
        &fx,
        "PreToolUse",
        json!({ "tool_name": "Bash", "tool_input": { "command": "rm README.md && make" } }),
    );
    fs::remove_file(fx.work.join("README.md")).unwrap();
    fx.write("build/out.log", "log");
    hook(&mut history, &fx, "Stop", json!({}));
    let after = fx.snapshot();

    let log = history.log(20).unwrap();
    let kinds: Vec<PointKind> = log.iter().rev().map(|point| point.kind).collect();
    assert_eq!(
        kinds,
        [
            PointKind::Baseline,
            PointKind::Task,
            PointKind::Auto,
            PointKind::Auto,
            PointKind::Auto
        ]
    );
    let labels: Vec<&str> = log
        .iter()
        .rev()
        .skip(1)
        .map(|point| point.label.as_deref().unwrap())
        .collect();
    assert_eq!(
        labels,
        [
            "refactor everything",
            "edit main.rs",
            "edit main.rs",
            "after task"
        ]
    );
    assert!(
        log.iter()
            .take(4)
            .all(|point| point.agent.as_deref() == Some("claude-code"))
    );

    let task = history.last_task(Some(&fx.work)).unwrap().unwrap();
    assert_eq!(task.id, 2);
    let report = history
        .undo(Some(task.id), std::slice::from_ref(&fx.work), false)
        .unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(fx.snapshot(), before);

    history.redo().unwrap();
    assert_eq!(fx.snapshot(), after);

    // The version in between the two edits is there too.
    history.undo(Some(3), &[], false).unwrap();
    assert_eq!(fx.read("src/main.rs"), "fn main() { v2 }");
}

/// An agent is often not started inside the project it works on (an app
/// opened in the home folder). Its work in the project is still its own.
#[test]
fn an_agent_started_outside_the_project_is_still_the_agent() {
    use undone::tui::{TaskKind, group_tasks};

    const ASKED: &str = "Change the headline on the home page";
    let fx = Fixture::new();
    fx.write("index.html", "<h1>old</h1>");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    // The agent runs in the folder above the project.
    let outside = |history: &mut History, event: &str, extra: Value| {
        let mut input = json!({ "session_id": "far", "cwd": fx.sandbox.to_string_lossy(), "hook_event_name": event });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        agents::hook_event(history, "claude-code", &input, &fx.sandbox, &launch()).unwrap()
    };

    let note = outside(&mut history, "SessionStart", json!({}))
        .note
        .unwrap();
    assert!(
        note.contains("undo --task") && note.contains("work"),
        "{note}"
    );
    // A prompt alone touches no project: nobody knows yet where it leads.
    let before = history.last_point();
    outside(&mut history, "UserPromptSubmit", json!({ "prompt": ASKED }));
    assert_eq!(history.last_point(), before);
    // A command that names no project does nothing either.
    outside(
        &mut history,
        "PreToolUse",
        json!({ "tool_name": "Bash", "tool_input": { "command": "git status" } }),
    );
    assert_eq!(history.last_point(), before);

    // The task begins in the project right before the agent's first edit there.
    outside(&mut history, "PreToolUse", edited(&fx, "index.html"));
    fx.write("index.html", "<h1>new</h1>");
    outside(&mut history, "PostToolUse", edited(&fx, "index.html"));
    // A shell command that names the project by its path from where the agent runs.
    outside(
        &mut history,
        "PreToolUse",
        json!({ "tool_name": "Bash", "tool_input": { "command": "cd work && echo x > note.txt" } }),
    );
    fx.write("note.txt", "x");
    let done = outside(&mut history, "Stop", json!({}));
    assert_eq!(done.ended.len(), 1, "the task ended in the one project");
    // The same stop arriving twice (hooks for the user and in the project) adds nothing.
    let end = history.last_point();
    outside(&mut history, "Stop", json!({}));
    assert_eq!(history.last_point(), end);

    // Afterwards the person changes the file by hand.
    fx.write("index.html", "<h1>mine</h1>");
    history
        .mark_auto(Some("changed: index.html".to_string()))
        .unwrap();

    let mut log = history.log(20).unwrap();
    log.reverse();
    let tasks: Vec<_> = log
        .iter()
        .filter(|point| point.kind == PointKind::Task)
        .collect();
    assert_eq!(tasks.len(), 1, "one request is one task");
    let task = tasks[0];
    assert_eq!(task.label.as_deref(), Some(ASKED));
    assert_eq!(task.agent.as_deref(), Some("claude-code"));
    assert_eq!(history.task_asked(task.id).unwrap().task, ASKED);

    // The task holds the agent's two changes, and not what the person did after it.
    assert_eq!(history.task_end(task.id).unwrap(), Some(end));
    let (_, report) = undone::ontask::task_changes(&history, task.id).unwrap();
    let mut files: Vec<&str> = report.files.iter().map(|file| file.path.as_str()).collect();
    files.sort();
    assert_eq!(files, ["index.html", "note.txt"]);

    // And the window shows it that way: the agent's step, then the person's.
    let steps = group_tasks(&log, 25);
    let kinds: Vec<TaskKind> = steps.iter().map(|step| step.kind).collect();
    assert_eq!(kinds, [TaskKind::Start, TaskKind::Agent, TaskKind::Yours]);
    assert_eq!(steps[1].title, ASKED);
    assert_eq!(steps[1].agent.as_deref(), Some("claude-code"));

    // Undoing the task puts the project back to before the agent touched it.
    history
        .undo(Some(task.id), std::slice::from_ref(&fx.work), false)
        .unwrap();
    assert_eq!(fx.read("index.html"), "<h1>old</h1>");
    assert!(!fx.exists("note.txt"));
}

/// Codex writes its file edits as a patch (`apply_patch`), whose text names
/// the files; it is started in the folder above the project here.
#[test]
fn codex_edits_arrive_as_a_patch_and_are_still_its_work() {
    use undone::tui::{TaskKind, group_tasks};

    let fx = Fixture::new();
    fx.write("index.html", "<h1>old</h1>");
    fx.write("style.css", "h1 {}");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let codex = |history: &mut History, event: &str, extra: Value| {
        let mut input = json!({ "session_id": "c1", "turn_id": "t1", "cwd": fx.sandbox.to_string_lossy(), "hook_event_name": event });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        agents::hook_event(history, "codex", &input, &fx.sandbox, &launch()).unwrap()
    };
    let patch = json!({ "tool_name": "apply_patch", "tool_input": { "command":
        "*** Begin Patch\n*** Update File: work/index.html\n@@\n-<h1>old</h1>\n+<h1>new</h1>\n*** Add File: work/about.html\n+<p>about</p>\n*** End Patch" } });

    codex(
        &mut history,
        "UserPromptSubmit",
        json!({ "prompt": "New headline and an about page" }),
    );
    let before = history.last_point();
    codex(&mut history, "PreToolUse", patch.clone());
    assert_eq!(
        history.last_point(),
        before + 1,
        "the task begins before the patch"
    );
    fx.write("index.html", "<h1>new</h1>");
    fx.write("about.html", "<p>about</p>");
    codex(&mut history, "PostToolUse", patch);
    codex(&mut history, "Stop", json!({}));

    let mut log = history.log(20).unwrap();
    log.reverse();
    let labels: Vec<&str> = log
        .iter()
        .skip(1)
        .map(|point| point.label.as_deref().unwrap())
        .collect();
    assert_eq!(
        labels,
        [
            "New headline and an about page",
            "edit index.html and 1 more",
            "after task"
        ]
    );
    assert!(
        log.iter()
            .skip(1)
            .all(|point| point.agent.as_deref() == Some("codex"))
    );
    let steps = group_tasks(&log, 25);
    assert_eq!(steps.len(), 2);
    assert_eq!(
        (
            steps[1].kind,
            steps[1].agent.as_deref(),
            steps[1].added,
            steps[1].modified
        ),
        (TaskKind::Agent, Some("codex"), 1, 1)
    );
}

/// What the agent's own program writes into the conversation (a finished
/// background job, a reminder) arrives like a request. It is none.
#[test]
fn what_the_agents_program_writes_is_no_request() {
    let fx = Fixture::new();
    fx.write("a.txt", "a");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": "Rename the function" }),
    );
    let tasks = history.last_point();
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": "<task-notification>\n<task-id>b1</task-id>\n</task-notification>" }),
    );
    assert_eq!(history.last_point(), tasks, "no new task");
    fx.write("a.txt", "b");
    hook(&mut history, &fx, "PostToolUse", edited(&fx, "a.txt"));
    hook(&mut history, &fx, "Stop", json!({}));
    let task = history.last_task(Some(&fx.work)).unwrap().unwrap();
    assert_eq!(task.label.as_deref(), Some("Rename the function"));
}

/// An agent connected for every folder calls for all of its work. What is
/// not about a protected folder is answered without opening the history
/// (it never waits for it), and leaves nothing behind.
#[test]
fn calls_that_are_not_about_a_project_never_open_the_history() {
    let fx = Fixture::new();
    fx.write("a.txt", "a");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let points = history.last_point();
    // The history stays open (and locked) here: a quick answer cannot have
    // waited for it.
    let quick = |event: &str, extra: Value| {
        let mut input = json!({ "session_id": "q1", "cwd": fx.sandbox.to_string_lossy(), "hook_event_name": event });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        agents::hook_quick(&fx.data, "claude-code", &input, &fx.sandbox, &launch())
    };
    let note = quick("SessionStart", json!({})).unwrap().note.unwrap();
    assert!(
        note.contains("by itself") && note.contains("work"),
        "{note}"
    );
    assert!(quick("UserPromptSubmit", json!({ "prompt": "what time is it?" })).is_some());
    assert!(
        quick(
            "PreToolUse",
            json!({ "tool_name": "Bash", "tool_input": { "command": "ls D:/other" } })
        )
        .is_some()
    );
    assert!(quick("Stop", json!({})).is_some());
    // About the project: the history is needed.
    assert!(quick("PreToolUse", edited(&fx, "a.txt")).is_none());
    assert!(
        quick(
            "PreToolUse",
            json!({ "tool_name": "Bash", "tool_input": { "command": "rm work/a.txt" } })
        )
        .is_none()
    );
    assert_eq!(history.last_point(), points);
    // The agent was heard from: `undone status` can say so.
    assert!(agents::last_heard(&fx.data, Agent::Claude).is_some());
    assert!(agents::last_heard(&fx.data, Agent::Codex).is_none());
}

#[test]
fn hooks_do_nothing_outside_protected_folders() {
    let fx = Fixture::new();
    fx.write("a.txt", "a");
    let mut history = fx.open();
    assert_eq!(hook(&mut history, &fx, "SessionStart", json!({})), None);
    assert_eq!(
        hook(
            &mut history,
            &fx,
            "UserPromptSubmit",
            json!({ "prompt": "hello" })
        ),
        None
    );
    assert_eq!(hook(&mut history, &fx, "Stop", json!({})), None);
    assert_eq!(history.last_point(), 0);
    assert!(!fx.data.join("points").read_dir().unwrap().any(|_| true));
}

#[test]
fn one_file_can_be_recorded_without_looking_at_the_rest() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    fx.write("b.txt", "b1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();

    fx.write("a.txt", "a2");
    fx.write("b.txt", "b2");
    let outcome = history
        .mark_paths(&[fx.work.join("a.txt")], PointKind::Auto, None, None)
        .unwrap();
    assert_eq!(outcome.point.unwrap().counts.modified, 1);
    let (_, items, _) = history.diff(None).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.path.as_str())
            .collect::<Vec<_>>(),
        ["b.txt"]
    );

    // Unchanged file, or a file outside every protected folder: no new point.
    assert!(
        history
            .mark_paths(&[fx.work.join("a.txt")], PointKind::Auto, None, None)
            .unwrap()
            .point
            .is_none()
    );
    assert!(
        history
            .mark_paths(
                &[fx.sandbox.join("elsewhere.txt")],
                PointKind::Auto,
                None,
                None
            )
            .unwrap()
            .point
            .is_none()
    );

    // A deleted file.
    fs::remove_file(fx.work.join("a.txt")).unwrap();
    let outcome = history
        .mark_paths(&[fx.work.join("a.txt")], PointKind::Auto, None, None)
        .unwrap();
    assert_eq!(outcome.point.unwrap().counts.deleted, 1);

    // A file in a folder that is new: everything is looked at, so b.txt is seen too.
    fx.write("new/deep/c.txt", "c");
    let outcome = history
        .mark_paths(
            &[fx.work.join("new/deep/c.txt")],
            PointKind::Auto,
            None,
            None,
        )
        .unwrap();
    let counts = outcome.point.unwrap().counts;
    assert_eq!((counts.added, counts.modified), (1, 1));
    let (_, items, _) = history.diff(None).unwrap();
    assert!(items.is_empty(), "{items:?}");

    history.undo(Some(1), &[], false).unwrap();
    assert_eq!(
        (fx.read("a.txt"), fx.read("b.txt"), fx.exists("new")),
        ("a1".to_string(), "b1".to_string(), false)
    );
}

#[test]
fn connect_keeps_existing_settings_and_can_be_taken_back() {
    let fx = Fixture::new();
    fx.write("app.js", "v1");
    let settings = json!({
        "permissions": { "allow": ["Bash(ls:*)"] },
        "hooks": { "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "echo mine" }] }] }
    });
    let servers = json!({ "mcpServers": { "other": { "command": "other-server" } } });
    fx.write(".claude/settings.local.json", &settings.to_string());
    fx.write(".mcp.json", &servers.to_string());
    let read = |rel: &str| -> Value { serde_json::from_str(&fx.read(rel)).unwrap() };

    let mut history = fx.open();
    agents::connect(&mut history, &fx.work, &launch(), &[Agent::Claude]).unwrap();
    agents::connect(&mut history, &fx.work, &launch(), &[Agent::Claude]).unwrap();
    assert_eq!(history.config.roots.len(), 1);

    let now = read(".claude/settings.local.json");
    assert_eq!(now["permissions"], settings["permissions"]);
    assert_eq!(now["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
    assert_eq!(
        now["hooks"]["PreToolUse"][0],
        settings["hooks"]["PreToolUse"][0]
    );
    for event in ["SessionStart", "UserPromptSubmit", "PostToolUse", "Stop"] {
        let groups = now["hooks"][event].as_array().unwrap();
        assert_eq!(groups.len(), 1, "{event}");
        let handler = &groups[0]["hooks"][0];
        assert_eq!(handler["command"], r"C:\Tools\undone.exe");
        assert_eq!(
            handler["args"],
            json!([
                "--sandbox",
                r"C:\Some Folder\sandbox",
                "hook",
                "claude-code"
            ])
        );
    }
    let now = read(".mcp.json");
    assert_eq!(now["mcpServers"]["other"], servers["mcpServers"]["other"]);
    assert_eq!(
        now["mcpServers"]["undone"]["args"],
        json!(["--sandbox", r"C:\Some Folder\sandbox", "mcp"])
    );

    agents::disconnect(&history, &fx.work).unwrap();
    assert_eq!(read(".claude/settings.local.json"), settings);
    assert_eq!(read(".mcp.json"), servers);

    // A settings file that is not valid JSON is refused and left as it is,
    // and nothing else is written either.
    fx.write(".claude/settings.local.json", "{ not json");
    assert!(
        agents::connect(
            &mut history,
            &fx.work,
            &launch(),
            &[Agent::Codex, Agent::Claude]
        )
        .is_err()
    );
    assert_eq!(fx.read(".claude/settings.local.json"), "{ not json");
    assert!(!fx.exists(".codex"));
}

#[test]
fn codex_and_gemini_are_connected_in_their_own_formats() {
    let fx = Fixture::new();
    fx.write("app.py", "print(1)");
    let toml = "model = \"o5\"\n\n[mcp_servers.other]\ncommand = \"other\"\n";
    fx.write(".codex/config.toml", toml);
    let gemini = json!({ "theme": "dark", "mcpServers": { "other": { "command": "x" } } });
    fx.write(".gemini/settings.json", &gemini.to_string());
    let read = |rel: &str| -> Value { serde_json::from_str(&fx.read(rel)).unwrap() };

    let mut history = fx.open();
    let done = agents::connect(
        &mut history,
        &fx.work,
        &launch(),
        &[Agent::Codex, Agent::Gemini],
    )
    .unwrap();
    agents::connect(
        &mut history,
        &fx.work,
        &launch(),
        &[Agent::Codex, Agent::Gemini],
    )
    .unwrap();
    assert!(done.iter().any(|line| line.contains("trust")), "{done:?}");
    assert!(!fx.exists(".claude"));

    let codex = read(".codex/hooks.json");
    assert_eq!(
        codex["hooks"]["PreToolUse"][0]["matcher"],
        "Bash|apply_patch|Edit|Write"
    );
    let command = codex["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    assert_eq!(
        command,
        "C:/Tools/undone.exe --sandbox \"C:/Some Folder/sandbox\" hook codex"
    );
    assert_eq!(codex["hooks"].as_object().unwrap().len(), 5);
    let config = fx.read(".codex/config.toml");
    assert!(config.starts_with(toml), "{config}");
    assert_eq!(
        config.matches("[mcp_servers.undone]").count(),
        1,
        "{config}"
    );
    assert!(
        config.contains(r#"command = "C:\\Tools\\undone.exe""#),
        "{config}"
    );

    let settings = read(".gemini/settings.json");
    assert_eq!(settings["theme"], "dark");
    assert_eq!(
        settings["mcpServers"]["other"],
        gemini["mcpServers"]["other"]
    );
    assert_eq!(
        settings["mcpServers"]["undone"]["args"],
        json!(["--sandbox", r"C:\Some Folder\sandbox", "mcp"])
    );
    assert_eq!(
        settings["hooks"]["BeforeTool"][0]["matcher"],
        "run_shell_command|write_file|replace"
    );
    assert_eq!(
        settings["hooks"]["BeforeAgent"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        settings["hooks"]["AfterAgent"][0]["hooks"][0]["timeout"],
        120000
    );

    agents::disconnect(&history, &fx.work).unwrap();
    assert_eq!(fx.read(".codex/config.toml"), toml);
    // Undone wrote this one, and nothing else is in it now: it goes.
    assert!(!fx.exists(".codex/hooks.json"));
    assert_eq!(read(".gemini/settings.json"), gemini);
}

#[test]
fn disconnect_leaves_a_fresh_folder_as_it_was() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    let mut history = fx.open();
    agents::connect(&mut history, &fx.work, &launch(), &agents::ALL_AGENTS).unwrap();
    assert!(fx.exists(".claude/settings.local.json") && fx.exists(".codex/hooks.json"));

    agents::disconnect(&history, &fx.work).unwrap();
    for left in [".claude", ".codex", ".gemini", ".mcp.json"] {
        assert!(!fx.exists(left), "{left} was left behind");
    }
    assert_eq!(fx.read("a.txt"), "a1");
}

#[test]
fn gemini_moments_are_understood_and_its_note_is_json() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let call = |history: &mut History, event: &str, extra: Value| {
        let mut input = json!({ "cwd": fx.work.to_string_lossy(), "hook_event_name": event });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        agents::handle_hook(history, "gemini-cli", &input, &fx.work, &launch()).unwrap()
    };
    let note = call(&mut history, "SessionStart", json!({})).unwrap();
    let wrapped: Value =
        serde_json::from_str(&agents::format_note("gemini-cli", "SessionStart", &note)).unwrap();
    assert_eq!(wrapped["hookSpecificOutput"]["additionalContext"], note);
    assert_eq!(
        agents::format_note("codex", "SessionStart", "plain"),
        "plain"
    );

    call(
        &mut history,
        "BeforeAgent",
        json!({ "prompt": "rename things" }),
    );
    fx.write("a.txt", "a2");
    call(
        &mut history,
        "AfterTool",
        json!({ "tool_name": "write_file", "tool_input": { "file_path": "a.txt" } }),
    );
    fx.write("b.txt", "b");
    call(&mut history, "AfterAgent", json!({}));
    let kinds: Vec<PointKind> = history
        .log(10)
        .unwrap()
        .iter()
        .rev()
        .map(|point| point.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            PointKind::Baseline,
            PointKind::Task,
            PointKind::Auto,
            PointKind::Auto
        ]
    );
    assert_eq!(
        history.log(10).unwrap()[1].label.as_deref(),
        Some("edit a.txt")
    );

    let task = history.last_task(Some(&fx.work)).unwrap().unwrap();
    history.undo(Some(task.id), &[], false).unwrap();
    assert_eq!(fx.read("a.txt"), "a1");
    assert!(!fx.exists("b.txt"));
}

#[test]
fn an_agent_sees_moves_renames_and_functions() {
    let fx = Fixture::new();
    fx.write("notes.txt", "one\ntwo\nthree\n");
    fx.write(
        "code.js",
        "function keep() {\n  return 1;\n}\nfunction drop() {\n  return 2;\n}\n",
    );
    fx.write(".env", "KEY=1\n");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": "tidy up" }),
    );
    drop(history);
    fs::create_dir_all(fx.work.join("docs")).unwrap();
    fs::rename(fx.work.join("notes.txt"), fx.work.join("docs/notes.txt")).unwrap();
    fx.write(
        "code.js",
        "function keep() {\n  return 1;\n}\nfunction fresh() {\n  return 3;\n}\n",
    );
    fx.write(".env", "KEY=2\n");

    let mut session = mcp::Session {
        dir: fx.work.clone(),
        agent: "agent".to_string(),
    };
    let mut open = || History::open(&fx.data, Some(&fx.sandbox));
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_changes", "arguments": {} } });
    let reply: Value =
        serde_json::from_str(&mcp::handle(&message.to_string(), &mut session, &mut open).unwrap())
            .unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    let changes: Value = serde_json::from_str(text).unwrap();

    let file = |path: &str| {
        changes["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == path)
            .cloned()
            .unwrap_or_else(|| panic!("{path} missing: {changes}"))
    };
    assert_eq!(file("docs/notes.txt")["what"], "moved");
    assert_eq!(file("docs/notes.txt")["from"], "notes.txt");
    let functions = file("code.js")["functions"].clone();
    let has = |name: &str, what: &str| {
        functions
            .as_array()
            .unwrap()
            .iter()
            .any(|function| function["name"] == name && function["what"] == what)
    };
    assert!(
        has("drop", "deleted") && has("fresh", "added"),
        "{functions}"
    );
    assert_eq!(changes["look_at_first"][0]["path"], ".env");
    assert_eq!(changes["look_at_first"][0]["level"], "critical");
    assert_eq!(changes["folders_added"], json!(["docs"]));
    assert!(
        text.len() < 1200,
        "the answer stays short: {} bytes",
        text.len()
    );
}

#[test]
fn a_huge_change_still_gives_an_agent_a_short_answer() {
    let fx = Fixture::new();
    for folder in 0..45 {
        for file in 0..12 {
            fx.write(
                &format!("pkg{folder:02}/mod{file}.txt"),
                &format!("line one\nline two {folder} {file}\n"),
            );
        }
    }
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": "remove the old packages" }),
    );
    drop(history);
    // 540 files in 45 folders are deleted at once.
    for folder in 0..45 {
        fs::remove_dir_all(fx.work.join(format!("pkg{folder:02}"))).unwrap();
    }

    let mut session = mcp::Session {
        dir: fx.work.clone(),
        agent: "agent".to_string(),
    };
    let mut open = || History::open(&fx.data, Some(&fx.sandbox));
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_changes", "arguments": {} } });
    let reply: Value =
        serde_json::from_str(&mcp::handle(&message.to_string(), &mut session, &mut open).unwrap())
            .unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    let changes: Value = serde_json::from_str(text).unwrap();

    assert_eq!(changes["summary"]["deleted"], 540);
    // One line per folder, not per file, and never more than 40 of them.
    assert_eq!(
        changes["look_at_first"][0],
        json!({ "path": "pkg00/", "level": "check", "why": "folder deleted with all 12 files in it" })
    );
    assert_eq!(changes["look_at_first"].as_array().unwrap().len(), 40);
    assert_eq!(changes["more_to_look_at"], 5);
    // The 540 files are covered by their folders' lines, so they are not listed again.
    assert_eq!(changes["files"], json!([]));
    assert_eq!(changes["deleted_files_covered_by_look_at_first"], 540);
    assert_eq!(changes["folders_deleted"].as_array().unwrap().len(), 40);
    assert_eq!(changes["more_folders_deleted"], 5);
    assert!(
        text.len() < 5_000,
        "the answer stays short: {} bytes",
        text.len()
    );
}

#[test]
fn undo_that_means_the_task_before_the_request() {
    // Found in a live session: "undo that" is a prompt, so it starts a task
    // of its own. An undo to the start of *that* task would change nothing.
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    fx.write("b.txt", "b1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    let prompt = |history: &mut History, text: &str| {
        hook(history, &fx, "UserPromptSubmit", json!({ "prompt": text }));
        history.last_point()
    };
    let work = prompt(&mut history, "Add coupons to the shop");
    fx.write("a.txt", "a2");
    fx.write("c.txt", "new");
    fs::remove_file(fx.work.join("b.txt")).unwrap();
    hook(&mut history, &fx, "Stop", json!({}));
    prompt(&mut history, "What does a.txt do?");
    let request = prompt(&mut history, "Undo all of that.");
    assert_eq!(
        history.last_task(Some(&fx.work)).unwrap().unwrap().id,
        request
    );
    let undone::UndoThat::Task(meant) = history.undo_that(&fx.work).unwrap() else {
        panic!("the coupon task is the one to undo");
    };
    assert_eq!(
        (meant.id, meant.label.as_deref()),
        (work, Some("Add coupons to the shop"))
    );
    drop(history);

    let mut session = mcp::Session {
        dir: fx.work.clone(),
        agent: "agent".to_string(),
    };
    let mut open = || History::open(&fx.data, Some(&fx.sandbox));
    let mut call = |name: &str, arguments: Value| -> (bool, Value) {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
        let reply: Value = serde_json::from_str(
            &mcp::handle(&message.to_string(), &mut session, &mut open).unwrap(),
        )
        .unwrap();
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap();
        (
            result["isError"].as_bool().unwrap(),
            serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string())),
        )
    };
    let on_disk = || (fx.read("a.txt"), fx.exists("b.txt"), fx.exists("c.txt"));
    let before = ("a1".to_string(), true, false);
    let after = ("a2".to_string(), false, true);

    // Asked what changed, the agent hears about the work, not about nothing.
    let (failed, changes) = call("list_changes", json!({}));
    assert!(!failed, "{changes}");
    assert_eq!(
        (&changes["since_save_point"], &changes["since_task"]),
        (&json!(work), &json!("Add coupons to the shop"))
    );
    assert_eq!(changes["files"].as_array().unwrap().len(), 3, "{changes}");

    // One call with no arguments puts everything back, and says so.
    let (failed, report) = call("undo_changes", json!({}));
    assert!(!failed, "{report}");
    assert_eq!(report["target"], work, "{report}");
    assert_eq!(report["undid_task"], "Add coupons to the shop");
    assert_eq!(report["files_match_save_point"], true, "{report}");
    assert_eq!(
        report["files"],
        json!([
            { "path": "a.txt", "what": "put back" },
            { "path": "b.txt", "what": "brought back" },
            { "path": "c.txt", "what": "removed" }
        ]),
        "{report}"
    );
    assert_eq!(on_disk(), before);

    // An agent that calls it again "to be sure" must not get the work back.
    let (failed, why) = call("undo_changes", json!({}));
    assert!(failed, "{why}");
    assert!(why.as_str().unwrap().contains("nothing to undo"), "{why}");
    assert!(why.as_str().unwrap().contains("redo_changes"), "{why}");
    assert_eq!(on_disk(), before);

    // Nor does asking once more in a later request.
    prompt(&mut fx.open(), "Undo that too.");
    let (failed, why) = call("undo_changes", json!({}));
    assert!(failed, "{why}");
    assert_eq!(on_disk(), before);

    // "No, bring it back."
    let (failed, report) = call("redo_changes", json!({}));
    assert!(!failed, "{report}");
    assert_eq!(report["restored"], 2, "{report}");
    assert_eq!(on_disk(), after);
    assert_eq!(fx.read("c.txt"), "new");

    // Only some files: nothing is claimed about the rest.
    let (failed, report) = call("undo_changes", json!({ "to": work, "paths": ["a.txt"] }));
    assert!(!failed, "{report}");
    assert!(report.get("files_match_save_point").is_none(), "{report}");
    assert!(report.get("undid_task").is_none(), "{report}");
    assert_eq!(on_disk(), ("a1".to_string(), false, true));
}

#[test]
fn undo_that_without_any_work_changes_nothing() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    for text in ["What does a.txt do?", "Undo that."] {
        hook(
            &mut history,
            &fx,
            "UserPromptSubmit",
            json!({ "prompt": text }),
        );
    }
    let error = history.undo_that(&fx.work).unwrap().task().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("no AI agent task has changed a file"),
        "{error}"
    );
    // The last task is still the one shown when someone asks what changed.
    let shown = history.task_to_show(&fx.work).unwrap().unwrap();
    assert_eq!(shown.label.as_deref(), Some("Undo that."));
}

#[test]
fn an_agent_can_use_the_tools() {
    let fx = Fixture::new();
    fx.write("a.txt", "a1");
    fx.write("b.txt", "b1");
    let mut history = fx.open();
    history.protect(&fx.work, &[]).unwrap();
    hook(
        &mut history,
        &fx,
        "UserPromptSubmit",
        json!({ "prompt": "break things" }),
    );
    drop(history);
    fx.write("a.txt", "a2");
    fs::remove_file(fx.work.join("b.txt")).unwrap();

    let mut session = mcp::Session {
        dir: fx.work.clone(),
        agent: "agent".to_string(),
    };
    let mut open = || History::open(&fx.data, Some(&fx.sandbox));
    let mut send = |message: Value| -> Option<Value> {
        mcp::handle(&message.to_string(), &mut session, &mut open)
            .map(|reply| serde_json::from_str(&reply).unwrap())
    };
    let tool = |reply: Option<Value>| -> (bool, Value) {
        let result = &reply.unwrap()["result"];
        let text = result["content"][0]["text"].as_str().unwrap();
        (
            result["isError"].as_bool().unwrap(),
            serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string())),
        )
    };

    let reply = send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test-agent", "version": "1" } } })).unwrap();
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(reply["result"]["serverInfo"]["name"], "undone");
    assert!(send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    let reply = send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
    assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), 6);

    let call = |name: &str, arguments: Value| json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
    let (failed, changes) = tool(send(call("list_changes", json!({}))));
    assert!(!failed);
    assert_eq!(changes["since_save_point"], 2);
    assert_eq!(
        changes["files"],
        json!([{ "path": "a.txt", "what": "changed", "lines": "+1 -1" }, { "path": "b.txt", "what": "deleted", "lines": "+0 -1" }]),
        "{changes}"
    );
    assert_eq!(changes["summary"]["deleted"], 1);

    let (failed, report) = tool(send(call("undo_changes", json!({ "dry_run": true }))));
    assert!(!failed);
    assert_eq!(report["files"].as_array().unwrap().len(), 2);
    assert_eq!(report["dry_run"], true);
    assert_eq!(fx.read("a.txt"), "a2");

    let (failed, report) = tool(send(call("undo_changes", json!({}))));
    assert!(!failed, "{report}");
    assert_eq!(
        (fx.read("a.txt"), fx.read("b.txt")),
        ("a1".to_string(), "b1".to_string())
    );

    let (failed, _) = tool(send(call("redo_changes", json!({}))));
    assert!(!failed);
    assert_eq!(fx.read("a.txt"), "a2");
    assert!(!fx.exists("b.txt"));

    let (failed, saved) = tool(send(call(
        "save_point",
        json!({ "label": "before the big change" }),
    )));
    assert!(!failed);
    let (_, history) = tool(send(call("list_save_points", json!({ "limit": 1 }))));
    assert_eq!(history[0]["id"], saved["save_point"]);
    assert_eq!(history[0]["label"], "before the big change");
    assert_eq!(history[0]["agent"], "test-agent");

    let (failed, _) = tool(send(call("no_such_tool", json!({}))));
    assert!(failed);
    let reply = send(json!({ "jsonrpc": "2.0", "id": 3, "method": "no/such/method" })).unwrap();
    assert_eq!(reply["error"]["code"], -32601);
    let reply: Value = serde_json::from_str(
        &mcp::handle(
            "not json",
            &mut mcp::Session {
                dir: fx.work.clone(),
                agent: String::new(),
            },
            &mut || History::open(&fx.data, Some(&fx.sandbox)),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(reply["error"]["code"], -32700);
}
