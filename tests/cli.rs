//! The command line itself: these tests start the real program, the way a
//! person or an agent's hook does, and read what it prints.

mod common;

use common::Fixture;
use std::io::Write;
use std::process::{Command, Stdio};

struct Run {
    code: i32,
    out: String,
    err: String,
}

/// Runs `undone` in the fixture's work folder, locked into its sandbox.
fn undone(fx: &Fixture, args: &[&str]) -> Run {
    undone_with_input(fx, args, "")
}

fn undone_with_input(fx: &Fixture, args: &[&str], input: &str) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_undone"))
        .arg("--sandbox")
        .arg(&fx.sandbox)
        .arg("--home")
        .arg(&fx.data)
        .args(args)
        .current_dir(&fx.work)
        // Whatever the person running the tests has set must not leak in.
        .env_remove("UNDONE_SANDBOX")
        .env_remove("UNDONE_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    Run {
        code: output.status.code().unwrap_or(-1),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Like `undone`, but the command has to succeed.
fn ok(fx: &Fixture, args: &[&str]) -> String {
    let run = undone(fx, args);
    assert_eq!(run.code, 0, "undone {args:?} failed: {}", run.err);
    run.out
}

#[test]
fn undone_watches_by_itself_in_the_background() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);
    // As people run it: the background watcher is allowed.
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_undone"))
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .args(args)
            .current_dir(&fx.work)
            .env("UNDONE_WATCH", "on")
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let wait_for = |what: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if what() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    };

    // Any command starts it; it keeps running after the command ends.
    run(&["status"]);
    assert!(
        wait_for(&|| run(&["watch", "status"]).contains("on, in the background")),
        "the watcher did not start"
    );
    // A saved file is kept without anyone asking.
    std::thread::sleep(std::time::Duration::from_millis(500));
    fx.write("a.txt", "two\n");
    assert!(
        wait_for(&|| run(&["log"]).contains("changed: a.txt")),
        "{}",
        run(&["log"])
    );

    // Off: it stops within seconds and is not started again.
    assert!(run(&["watch", "off"]).contains("Watching is off"));
    assert!(wait_for(
        &|| run(&["watch", "status"]).contains("off (on again")
    ));
    assert!(
        wait_for(&|| !undone_watch_running(&fx)),
        "the watcher did not stop"
    );
    run(&["status"]);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!undone_watch_running(&fx));
}

/// Whether a background watcher holds the history of `fx`.
fn undone_watch_running(fx: &Fixture) -> bool {
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(fx.data.join("watcher.lock"))
        .unwrap();
    match lock.try_lock() {
        Ok(()) => {
            lock.unlock().unwrap();
            false
        }
        Err(_) => true,
    }
}

#[test]
fn protect_change_undo_and_redo() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    fx.write("src/main.rs", "fn main() {}\n");

    let out = ok(&fx, &["protect", "."]);
    assert!(out.contains("Now protecting"), "{out}");
    assert!(
        out.contains("Saved a first copy: 2 files (save point #1)."),
        "{out}"
    );

    fx.write("a.txt", "one\ntwo\n");
    std::fs::remove_file(fx.work.join("src/main.rs")).unwrap();
    let out = ok(&fx, &["mark", "-m", "second"]);
    assert!(
        out.contains("Saved as \"second\": save point #2") && out.contains("undone undo 2"),
        "{out}"
    );
    let out = ok(&fx, &["mark"]);
    assert!(
        out.contains("Nothing has changed since save point #2."),
        "{out}"
    );

    let log = ok(&fx, &["log"]);
    assert!(
        log.contains("second") && log.contains("first copy"),
        "{log}"
    );
    let diff = ok(&fx, &["diff", "1"]);
    assert!(
        diff.contains("src/main.rs") && diff.contains("a.txt"),
        "{diff}"
    );

    // A dry run says what would happen and touches nothing.
    let plan = ok(&fx, &["undo", "1", "--dry-run"]);
    assert!(plan.contains("nothing was changed"), "{plan}");
    assert_eq!(fx.read("a.txt"), "one\ntwo\n");

    let out = ok(&fx, &["undo", "1"]);
    assert!(out.contains("Back at save point #1"), "{out}");
    assert_eq!(fx.read("a.txt"), "one\n");
    assert!(fx.exists("src/main.rs"));

    ok(&fx, &["redo"]);
    assert_eq!(fx.read("a.txt"), "one\ntwo\n");
    assert!(!fx.exists("src/main.rs"));

    // The undo and the redo each wrote the file, so they are versions too.
    let history = ok(&fx, &["history", "a.txt"]);
    assert!(
        history.contains("History of a.txt: 4 versions"),
        "{history}"
    );
}

#[test]
fn json_for_scripts_and_exit_code_1_for_errors() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);

    let status: serde_json::Value = serde_json::from_str(&ok(&fx, &["--json", "status"])).unwrap();
    assert_eq!(status["points"], 1);
    assert_eq!(status["roots"].as_array().unwrap().len(), 1);

    let run = undone(&fx, &["undo", "99"]);
    assert_eq!(run.code, 1);
    assert!(run.err.starts_with("undone: "), "{}", run.err);
    assert!(run.out.is_empty(), "{}", run.out);

    // With --json the error is JSON too, on the normal output.
    let run = undone(&fx, &["--json", "undo", "99"]);
    assert_eq!(run.code, 1);
    let error: serde_json::Value = serde_json::from_str(&run.out).unwrap();
    assert!(error["error"].is_string(), "{}", run.out);
}

#[test]
fn clean_only_shows_what_would_go_until_it_is_told_yes() {
    let fx = Fixture::new();
    fx.write("a.txt", "1\n");
    ok(&fx, &["protect", "."]);
    for round in 2..=4 {
        fx.write("a.txt", &format!("{round}\n"));
        ok(&fx, &["mark"]);
    }

    let out = ok(&fx, &["clean", "--keep-last", "2"]);
    assert!(out.contains("Would remove 2 save points"), "{out}");
    assert!(out.contains("Nothing was removed."), "{out}");
    assert!(ok(&fx, &["log"]).contains("#1 "));

    let out = ok(&fx, &["clean", "--keep-last", "2", "--yes"]);
    assert!(out.contains("Removed 2 save points"), "{out}");
    let log = ok(&fx, &["log"]);
    assert!(log.contains("#3 ") && !log.contains("#2 "), "{log}");
}

#[test]
fn run_takes_a_save_point_first_and_passes_the_exit_code_on() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);

    let shell: &[&str] = if cfg!(windows) {
        &["cmd", "/C", "echo hi> made.txt & exit 7"]
    } else {
        &["sh", "-c", "echo hi > made.txt; exit 7"]
    };
    let mut args = vec!["run", "--agent", "tester", "--"];
    args.extend(shell);
    let run = undone(&fx, &args);
    assert_eq!(run.code, 7, "{}", run.err);
    assert!(
        run.err.contains("1 file changed by this run"),
        "{}",
        run.err
    );
    assert!(run.err.contains("made.txt"), "{}", run.err);

    let tasks = ok(&fx, &["tasks"]);
    assert!(
        tasks.contains("[tester]") && tasks.contains("1 file changed"),
        "{tasks}"
    );

    ok(&fx, &["undo", "--task"]);
    assert!(!fx.exists("made.txt"));
    assert_eq!(fx.read("a.txt"), "one\n");

    // Asked a second time, it does not bring the file back.
    let again = undone(&fx, &["undo", "--task"]);
    assert_ne!(again.code, 0);
    assert!(again.err.contains("nothing to undo"), "{}", again.err);
    assert!(!fx.exists("made.txt"));
}

#[test]
fn any_agent_that_can_run_commands_can_undo_its_task() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    let house_rules = "# House rules\n\nUse tabs.\n";
    fx.write("AGENTS.md", house_rules);

    let out = ok(&fx, &["connect", "--agent", "any"]);
    assert!(out.contains("Now protecting"), "{out}");
    let rules = fx.read("AGENTS.md");
    assert!(
        rules.starts_with("# House rules\n\nUse tabs.\n\n<!-- undone: start -->\n"),
        "{rules}"
    );
    assert!(rules.contains("undo --task`"), "{rules}");
    // Connecting again renews the rules instead of adding them twice.
    ok(&fx, &["connect", "--agent", "any"]);
    assert_eq!(fx.read("AGENTS.md").matches("undone: start").count(), 1);

    // What an agent without hooks (a Grok bot, say) does by those rules.
    let out = ok(
        &fx,
        &["task", "Raise the tax and add notes", "--agent", "grok"],
    );
    assert!(out.contains("Task #"), "{out}");
    fx.write("a.txt", "two\n");
    fx.write("notes.md", "notes\n");
    let tasks = ok(&fx, &["tasks"]);
    assert!(
        tasks.contains("[grok]") && tasks.contains("2 files changed"),
        "{tasks}"
    );
    ok(&fx, &["task", "Undo that.", "--agent", "grok"]);
    let out = ok(&fx, &["undo", "--task"]);
    assert!(out.contains("Raise the tax and add notes"), "{out}");
    assert_eq!(fx.read("a.txt"), "one\n");
    assert!(!fx.exists("notes.md"));
    // The request to undo changed nothing itself: it is no task to list.
    assert!(!ok(&fx, &["tasks"]).contains("Undo that."));

    // For apps that take MCP servers: the setting names this project.
    let out = ok(&fx, &["--json", "instructions"]);
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    let args = answer["mcp"]["mcpServers"]["undone"]["args"]
        .as_array()
        .unwrap();
    assert!(args.iter().any(|arg| arg == "--dir"), "{answer}");
    assert_eq!(answer["protected"], true);

    // Disconnect takes out exactly what connect put in.
    let out = ok(&fx, &["disconnect"]);
    assert!(out.contains("rules removed"), "{out}");
    assert_eq!(fx.read("AGENTS.md"), house_rules);
}

#[test]
fn a_hook_records_the_task_and_never_fails() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);

    let prompt = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "cwd": fx.work,
        "prompt": "Fix the tax calculation",
    });
    // With a byte order mark in front, as a shell that pipes text to a
    // program may send it (Windows PowerShell): read all the same.
    let run = undone_with_input(&fx, &["hook", "claude-code"], &format!("\u{feff}{prompt}"));
    assert_eq!(run.code, 0, "{}", run.err);
    assert!(run.out.is_empty(), "{}", run.out);
    assert!(run.err.is_empty(), "{}", run.err);
    assert!(ok(&fx, &["tasks"]).contains("Fix the tax calculation"));

    // Whatever an agent sends, its hook must not stop it.
    let run = undone_with_input(&fx, &["hook", "claude-code"], "this is not JSON");
    assert_eq!(run.code, 0);
    assert!(run.out.is_empty(), "{}", run.out);

    // An agent with hooks that also follows the rules for agents without
    // them (it read the project's AGENTS.md) does not get a second task.
    let again = ok(
        &fx,
        &["task", "Fix the tax calculation", "--agent", "claude"],
    );
    assert!(again.contains("recorded already"), "{again}");
    let tasks = ok(&fx, &["tasks"]);
    assert_eq!(
        tasks.matches("Fix the tax calculation").count(),
        1,
        "{tasks}"
    );

    // Another agent that starts in the same project a moment later is not
    // taken for the first one: its task is its own, under its own name.
    let other = ok(&fx, &["task", "Add a receipt", "--agent", "Codex"]);
    assert!(other.contains("started"), "{other}");
    fx.write("a.txt", "two\n");
    let tasks = ok(&fx, &["tasks"]);
    assert!(
        tasks.contains("[codex]  Add a receipt  ->  1 file changed"),
        "{tasks}"
    );
}

/// Agents that run their commands in a sandbox (Codex does) may not write
/// the history. Their commands are handed to the watcher, which runs
/// outside the sandbox. (`UNDONE_SHUT_OUT` stands in for the sandbox.)
#[test]
fn an_agent_in_a_sandbox_is_served_by_the_watcher() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);
    let run = |shut_out: bool, args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_undone"));
        command
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .args(args)
            .current_dir(&fx.work)
            .env("UNDONE_WATCH", "on")
            .env("UNDONE_RELAY_WAIT_MS", "3000")
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .stdin(Stdio::null());
        if shut_out {
            command.env("UNDONE_SHUT_OUT", "1");
        }
        let output = command.output().unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    };
    let wait_for = |what: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if what() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    };

    // Nobody outside to ask: it says what to tell the person, and stops.
    ok(&fx, &["watch", "off"]);
    let alone = run(true, &["task", "make it two", "--agent", "codex"]);
    assert_eq!(alone.code, 1, "{}", alone.out);
    assert!(alone.err.contains("undone watch on"), "{}", alone.err);
    assert!(!fx.work.join(".undone-tmp-relay").exists());

    // With the watcher running, the agent's commands work as usual.
    assert_eq!(run(false, &["watch", "on"]).code, 0);
    assert!(wait_for(&|| undone_watch_running(&fx)), "no watcher");
    let task = run(true, &["task", "make it two", "--agent", "codex"]);
    assert_eq!(task.code, 0, "{}", task.err);
    assert!(task.out.contains("started"), "{}", task.out);
    fx.write("a.txt", "two\n");
    assert!(
        wait_for(&|| run(true, &["log"]).out.contains("changed: a.txt")),
        "{}",
        run(true, &["log"]).out
    );
    let tasks = run(true, &["tasks"]).out;
    assert!(
        tasks.contains("[codex]") && tasks.contains("make it two") && tasks.contains("1 file"),
        "{tasks}"
    );
    let undo = run(true, &["undo", "--task"]);
    assert_eq!(undo.code, 0, "{}", undo.err);
    assert_eq!(fx.read("a.txt"), "one\n");
    // Nothing is left behind in the project.
    assert!(wait_for(&|| !fx.work.join(".undone-tmp-relay").exists()));

    // A sandbox that may not even look into the history (Codex's on
    // Windows) cannot ask which folders are protected. The request is left
    // where the command was typed, here deep inside the project, and the
    // watcher finds it there.
    let deep = fx.work.join("src").join("lib");
    std::fs::create_dir_all(&deep).unwrap();
    let blind = Command::new(env!("CARGO_BIN_EXE_undone"))
        .arg("--sandbox")
        .arg(&fx.sandbox)
        .arg("--home")
        .arg(&fx.data)
        .args(["task", "from deep inside", "--agent", "Codex"])
        .current_dir(&deep)
        .env("UNDONE_SHUT_OUT", "blind")
        .env("UNDONE_RELAY_WAIT_MS", "10000")
        .env_remove("UNDONE_SANDBOX")
        .env_remove("UNDONE_HOME")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&blind.stdout);
    assert_eq!(
        blind.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&blind.stderr)
    );
    assert!(said.contains("started"), "{said}");
    // However the agent spells its name, it is one agent in the history.
    let tasks = run(false, &["tasks"]).out;
    assert!(tasks.contains("[codex]  from deep inside"), "{tasks}");
    assert!(wait_for(&|| !deep.join(".undone-tmp-relay").exists()));

    assert_eq!(run(false, &["watch", "off"]).code, 0);
    assert!(wait_for(&|| !undone_watch_running(&fx)));
}

/// Straight after the setup an agent is known wherever it is started: its
/// hooks are in its own settings (here a pretend home folder inside the
/// sandbox), not only in the project.
#[test]
fn setup_connects_the_agents_for_every_folder() {
    let fx = Fixture::new();
    fx.write("index.html", "cafe\n");
    let home = fx.sandbox.join("agent-home");
    let claude = home.join(".claude").join("settings.json");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, "{\n  \"model\": \"mine\"\n}\n").unwrap();
    // Codex's own instructions, with something of the person's in them.
    let codex_rules = home.join(".codex").join("AGENTS.md");
    std::fs::create_dir_all(codex_rules.parent().unwrap()).unwrap();
    std::fs::write(&codex_rules, "Be brief.\n").unwrap();
    let run = |args: &[&str], input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_undone"))
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .args(args)
            .current_dir(&fx.work)
            .env("UNDONE_EVERYWHERE", "on")
            .env("UNDONE_AGENT_HOME", &home)
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        Run {
            code: output.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&output.stdout).into_owned(),
            err: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    };

    // The project was connected the old way before (hooks in the project).
    ok(&fx, &["setup", "--yes", "--agent", "claude"]);
    let in_project = fx.work.join(".claude").join("settings.local.json");
    assert!(in_project.is_file());

    let set = run(
        &["setup", "--yes", "--agent", "claude", "--agent", "codex"],
        "",
    );
    assert_eq!(set.code, 0, "{}", set.err);
    // The project's own hooks went (they would call twice), and that is
    // recorded as Undone's doing, not as the person's.
    assert!(!in_project.exists());
    let log = run(&["log"], "").out;
    assert!(log.contains("Undone moved its hooks"), "{log}");
    // Claude Code: hooks next to what was there, and a copy of the old file.
    let settings = std::fs::read_to_string(&claude).unwrap();
    assert!(
        settings.contains("\"model\": \"mine\"") && settings.contains("claude-code"),
        "{settings}"
    );
    let copy = std::fs::read_to_string(home.join(".claude").join("settings.json.before-undone"));
    assert_eq!(copy.unwrap(), "{\n  \"model\": \"mine\"\n}\n");
    // Codex: its hooks file, and the one step that is the person's.
    let codex = home.join(".codex").join("hooks.json");
    assert!(codex.is_file());
    assert!(set.out.contains("/hooks"), "{}", set.out);
    // Until that step is taken, Codex goes by the rules in the project,
    // and by the ones in its own instructions, which it reads in every
    // folder: they name the protected project. What the person had written
    // there stays, and is copied once.
    assert!(fx.read("AGENTS.md").contains("undo --task"));
    let own_rules = std::fs::read_to_string(&codex_rules).unwrap();
    let project = fx
        .work
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    assert!(own_rules.starts_with("Be brief.\n"), "{own_rules}");
    assert!(
        own_rules.contains(&format!("- {project}\n"))
            && own_rules.contains("task \"<the request, in the user's words>\" --agent codex")
            && own_rules.contains("-C \"<that folder>\" undo --task"),
        "{own_rules}"
    );
    let copy = home.join(".codex").join("AGENTS.md.before-undone");
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "Be brief.\n");
    // Not in the project as well: they would call twice.
    assert!(!fx.work.join(".claude").join("settings.local.json").exists());
    assert!(!fx.work.join(".codex").join("hooks.json").exists());
    let status = run(&["status"], "").out;
    assert!(
        status.contains("Claude Code: connected, not heard from yet")
            && status.contains("Codex: connected, but its hooks have not reported yet"),
        "{status}"
    );

    // The agent is started in the folder above the project and asked to
    // change its home page: recorded under its name, with the request.
    let call = |event: &str, extra: serde_json::Value| {
        let mut input = serde_json::json!({
            "session_id": "s1", "hook_event_name": event, "cwd": fx.sandbox,
        });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let done = run(&["hook", "claude-code"], &input.to_string());
        assert_eq!(done.code, 0, "{}", done.err);
    };
    let edit = serde_json::json!({ "tool_name": "Edit", "tool_input": { "file_path": fx.work.join("index.html") } });
    call(
        "UserPromptSubmit",
        serde_json::json!({ "prompt": "New name on the home page" }),
    );
    call("PreToolUse", edit.clone());
    fx.write("index.html", "bakery\n");
    call("PostToolUse", edit);
    call("Stop", serde_json::json!({}));
    let tasks = run(&["tasks"], "").out;
    assert!(
        tasks.contains("[claude-code]") && tasks.contains("New name on the home page"),
        "{tasks}"
    );
    let status = run(&["status"], "").out;
    assert!(
        status.contains("Claude Code: reports its work in every folder"),
        "{status}"
    );

    // Setting up a second project leaves the agents' settings as they are.
    let before = std::fs::read_to_string(&claude).unwrap();
    let other = fx.sandbox.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("a.txt"), "a\n").unwrap();
    let set = run(
        &[
            "setup",
            other.to_str().unwrap(),
            "--yes",
            "--agent",
            "claude",
        ],
        "",
    );
    assert_eq!(set.code, 0, "{}", set.err);
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), before);
    // Codex's own rules name the new project too, and no longer one that
    // is forgotten.
    let own_rules = std::fs::read_to_string(&codex_rules).unwrap();
    assert!(
        own_rules.contains("/other\n") && own_rules.contains("/work\n"),
        "{own_rules}"
    );
    assert_eq!(run(&["forget", other.to_str().unwrap()], "").code, 0);
    let own_rules = std::fs::read_to_string(&codex_rules).unwrap();
    assert!(
        !own_rules.contains("/other\n") && own_rules.contains("/work\n"),
        "{own_rules}"
    );

    // Taken back: the person's own settings are as they were.
    let off = run(&["disconnect", "--everywhere"], "");
    assert_eq!(off.code, 0, "{}", off.err);
    let settings = std::fs::read_to_string(&claude).unwrap();
    assert!(
        settings.contains("\"model\": \"mine\"") && !settings.contains("hook"),
        "{settings}"
    );
    assert!(!codex.exists(), "the file that was only ours is gone");
    assert_eq!(
        std::fs::read_to_string(&codex_rules).unwrap(),
        "Be brief.\n"
    );
}

/// A try-out held to a sandbox folder never changes the agents' own
/// settings (they are outside it), also when it is asked to.
#[test]
fn a_sandbox_run_leaves_the_agents_own_settings_alone() {
    let fx = Fixture::new();
    fx.write("a.txt", "a\n");
    ok(&fx, &["protect", "."]);
    let run = Command::new(env!("CARGO_BIN_EXE_undone"))
        .arg("--sandbox")
        .arg(&fx.sandbox)
        .arg("--home")
        .arg(&fx.data)
        .args(["connect", "--everywhere", "--agent", "claude"])
        .current_dir(&fx.work)
        .env("UNDONE_EVERYWHERE", "on")
        .env_remove("UNDONE_AGENT_HOME")
        .env_remove("UNDONE_SANDBOX")
        .env_remove("UNDONE_HOME")
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(1));
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.contains("left alone"), "{err}");
}

/// `undone log | head -1`: the reader goes away before everything is
/// written. That is the end of the work, not an error of the program.
#[test]
fn a_reader_that_goes_away_is_not_an_error() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);
    for command in ["status", "log"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_undone"))
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .arg(command)
            .current_dir(&fx.work)
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Nobody reads: the reading end is closed before the first line.
        drop(child.stdout.take());
        let output = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(err.is_empty(), "undone {command}: {err}");
        assert_eq!(output.status.code(), Some(0), "undone {command}");
    }
}

#[test]
fn without_a_command_and_without_a_terminal_nothing_happens() {
    let fx = Fixture::new();
    let run = undone(&fx, &[]);
    assert_eq!(run.code, 0, "{}", run.err);
    assert!(run.out.is_empty(), "{}", run.out);
}

#[test]
fn an_agent_that_runs_in_another_folder_still_records_its_task() {
    // An app started in the home folder works on a project below it: the
    // rules name the project, so its task and its name are recorded.
    let fx = Fixture::new();
    let project = fx.work.join("mini-site");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("index.html"), "cafe\n").unwrap();
    let dir = project.to_str().unwrap();
    let set = undone(&fx, &["setup", dir, "--agent", "any"]);
    assert_eq!(set.code, 0, "{}", set.err);
    let rules = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    assert!(
        rules.contains(" -C ") && rules.contains("from whatever folder"),
        "{rules}"
    );

    // Without -C, from the folder above: no task, and it is told what to
    // run instead, not to protect the big folder.
    let lost = undone(&fx, &["task", "make a site", "--agent", "codex"]);
    assert_eq!(lost.code, 1);
    assert!(
        lost.err.contains("is not a protected project")
            && lost.err.contains("-C")
            && lost.err.contains("mini-site")
            && lost.err.contains("Do not protect a home folder"),
        "{}",
        lost.err
    );

    // With -C, from the same folder: recorded, with the agent's name.
    let task = undone(
        &fx,
        &["-C", dir, "task", "make a random site", "--agent", "codex"],
    );
    assert_eq!(task.code, 0, "{}", task.err);
    std::fs::write(project.join("random-site.html"), "<h1>Fernway Bikes</h1>\n").unwrap();
    let tasks = undone(&fx, &["-C", dir, "tasks"]);
    assert!(
        tasks.out.contains("make a random site") && tasks.out.contains("codex"),
        "{}",
        tasks.out
    );
    let undo = undone(&fx, &["-C", dir, "undo", "--task"]);
    assert_eq!(undo.code, 0, "{}", undo.err);
    assert!(!project.join("random-site.html").exists());
    assert_eq!(
        std::fs::read_to_string(project.join("index.html")).unwrap(),
        "cafe\n"
    );
}

#[test]
fn setup_without_a_terminal_does_everything_in_one_go() {
    // The way an AI agent sets a project up for itself: nobody can be
    // asked, so the folder is protected and the agents are connected.
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    let run = undone(&fx, &["setup"]);
    assert_eq!(run.code, 0, "{}", run.err);
    assert!(run.out.contains("Now protecting"), "{}", run.out);
    assert!(run.out.contains("Claude Code: calls Undone by itself"));
    assert!(fx.exists(".claude/settings.local.json"));
    assert!(fx.open().root_for(&fx.work).is_some());

    // An API key never goes through an agent: it is told to send the
    // person to their own terminal, in the setup's answer and when it tries.
    if std::env::var_os("TYPESAFE_API_KEY").is_none() {
        assert!(
            run.out.contains("Tell the person")
                && run.out.contains("First run `undone check`")
                && run
                    .out
                    .contains("run `undone ai setup jev` in your own terminal")
                && run.out.contains("Do not paste the key into this chat")
                && !run.out.contains("On task? works without Jev"),
            "{}",
            run.out
        );
        let asked = undone(&fx, &["ai", "setup", "jev"]);
        assert_eq!(asked.code, 1);
        assert!(
            asked.err.contains("do not ask for the key")
                && asked.err.contains("undone ai setup jev"),
            "{}",
            asked.err
        );
        assert!(fx.open().config.decider.is_none());
    }

    // A folder and the agents can be named, and the answer can be JSON.
    let other = fx.sandbox.join("other");
    std::fs::create_dir(&other).unwrap();
    let named = undone(
        &fx,
        &["setup", other.to_str().unwrap(), "--agent", "any", "--json"],
    );
    assert_eq!(named.code, 0, "{}", named.err);
    let lines: Vec<String> = serde_json::from_str(&named.out).unwrap();
    assert!(lines[0].starts_with("Now protecting"), "{lines:?}");
    assert!(other.join("AGENTS.md").is_file());
    assert!(!other.join(".claude").exists());
}

#[test]
fn apps_get_the_tools_and_give_them_back() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    let desktop = fx.sandbox.join("claude-app");
    let run = |args: &[&str], desktop_dir: &std::path::Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_undone"))
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .args(args)
            .current_dir(&fx.work)
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .env("UNDONE_CLAUDE_DESKTOP_DIR", desktop_dir)
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (code, out, err) = run(
        &[
            "connect",
            "--agent",
            "cursor",
            "--agent",
            "vscode",
            "--agent",
            "claude-desktop",
        ],
        &desktop,
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Cursor: can use the Undone tools"), "{out}");
    assert!(out.contains("Restart the app"), "{out}");

    // Cursor and VS Code in the project, each in its own format, started
    // with the project folder named; both read the rules too.
    let cursor: serde_json::Value = serde_json::from_str(&fx.read(".cursor/mcp.json")).unwrap();
    let args = cursor["mcpServers"]["undone"]["args"].to_string();
    assert!(
        args.contains("\"mcp\"") && args.contains("\"--dir\""),
        "{args}"
    );
    let vscode: serde_json::Value = serde_json::from_str(&fx.read(".vscode/mcp.json")).unwrap();
    assert_eq!(vscode["servers"]["undone"]["type"], "stdio");
    assert!(fx.read("AGENTS.md").contains("undone: start"));
    // The Claude app: one entry per project, named after its folder.
    let app: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(desktop.join("claude_desktop_config.json")).unwrap(),
    )
    .unwrap();
    assert!(app["mcpServers"]["undone-work"].is_object(), "{app}");

    let (code, out, _) = run(&["disconnect"], &desktop);
    assert_eq!(code, 0);
    assert!(out.contains("Claude desktop app: tools removed"), "{out}");
    // Files that held only our entry go, with their folder.
    assert!(!fx.exists(".cursor"));
    assert!(!fx.exists(".vscode"));

    // A locked build changes nothing outside its sandbox, not even an app's settings.
    let outside = fx.sandbox.parent().unwrap().join("not-the-sandbox");
    let (code, _, err) = run(&["connect", "--agent", "claude-desktop"], &outside);
    assert_eq!(code, 1);
    assert!(err.contains("outside the sandbox"), "{err}");
    assert!(!outside.exists());
}

#[test]
fn the_window_says_that_it_needs_a_terminal() {
    // Asked for by name where there is no terminal (an agent, a pipe), it
    // used to draw into nothing and wait for keys forever.
    let fx = Fixture::new();
    let run = undone(&fx, &["ui"]);
    assert_eq!(run.code, 1, "{}", run.out);
    assert!(run.err.contains("needs a terminal"), "{}", run.err);
    assert!(run.out.is_empty(), "{}", run.out);
}

/// A request that sounds like "undo that" gets one line back for the
/// agent, at the moment it matters: the way that puts every file back in
/// one step.
#[test]
fn a_request_to_undo_reminds_the_agent_of_the_one_step_way() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);
    let ask = |agent: &str, event: &str, prompt: &str| {
        let call = serde_json::json!({
            "session_id": agent,
            "hook_event_name": event,
            "cwd": fx.work,
            "prompt": prompt,
        });
        let run = undone_with_input(&fx, &["hook", agent], &call.to_string());
        assert_eq!(run.code, 0, "{}", run.err);
        run.out
    };
    assert!(ask("claude-code", "UserPromptSubmit", "Make the title bigger").is_empty());
    let note = ask("claude-code", "UserPromptSubmit", "Undo that, please.");
    assert!(
        note.contains("undo_changes") && note.contains("undo --task"),
        "{note}"
    );
    // In other languages too.
    assert!(ask("codex", "UserPromptSubmit", "cofnij to").contains("undo --task"));
    // Gemini CLI reads JSON, under the name of the moment.
    let note = ask("gemini-cli", "BeforeAgent", "revert it");
    let note: serde_json::Value = serde_json::from_str(&note).unwrap();
    assert_eq!(note["hookSpecificOutput"]["hookEventName"], "BeforeAgent");
    // A long description that only has the word in it is no such request.
    let long = format!(
        "Add an undo button to the editor. {}",
        "It sits next to the save button. ".repeat(10)
    );
    assert!(ask("claude-code", "UserPromptSubmit", &long).is_empty());
    // Nor is the program's own name, which holds the word: people ask their
    // agent about it, or paste its address.
    for about in [
        "Is Undone recording what you change?",
        "what do you think of https://github.com/waldoodev/undone",
    ] {
        assert!(
            ask("claude-code", "UserPromptSubmit", about).is_empty(),
            "{about}"
        );
    }
    assert!(
        ask(
            "claude-code",
            "UserPromptSubmit",
            "Use Undone to undo that."
        )
        .contains("undo --task")
    );
}

/// Versions, made plain for a person: every saved version of one file can
/// be listed and brought back, and a moment can be given a name to go back
/// to.
#[test]
fn the_window_lists_every_version_of_a_file_and_keeps_named_versions() {
    let fx = Fixture::new();
    let read = || std::fs::read_to_string(fx.work.join("index.html")).unwrap();
    fx.write("index.html", "one\n");
    fx.write("style.css", "body {}\n");
    ok(&fx, &["protect", "."]);
    fx.write("index.html", "one\ntwo\n");
    ok(&fx, &["mark"]);
    fx.write("index.html", "one\ntwo\nthree\n");
    fx.write("style.css", "body { margin: 0 }\n");
    ok(&fx, &["mark"]);
    let said = ok(&fx, &["mark", "before the redesign"]);
    assert!(said.contains("Saved as \"before the redesign\""), "{said}");
    fx.write("index.html", "one\ntwo\nthree\nfour\n");
    ok(&fx, &["mark"]);
    let screen = |keys: &str| {
        undone::tui::snapshot_text(fx.data.clone(), Some(fx.sandbox.clone()), 130, 36, keys, 5)
    };
    let place = |screen: &str, needle: &str| -> String {
        for (row, line) in screen.lines().enumerate() {
            if let Some(column) = line.find(needle) {
                return format!("{{{},{row}}}", column + 2);
            }
        }
        panic!("{needle:?} is not on the screen:\n{screen}");
    };

    // The named moment has a row of its own.
    let list = screen("");
    assert!(
        list.contains("PIN  before the redesign") && list.contains("a version you named"),
        "{list}"
    );

    // v on a file: every version of it, newest first.
    let versions = screen("\nv");
    for expected in [
        "EVERY SAVED VERSION OF INDEX.HTML",
        "4 versions of index.html are kept, newest first.",
        "first copy",
        "(newest)",
    ] {
        assert!(
            versions.contains(expected),
            "{expected:?} is missing:\n{versions}"
        );
    }

    // The third line is the version with two lines. Only that file changes.
    screen("\nvJJ\ny");
    assert_eq!(read(), "one\ntwo\n");
    assert_eq!(
        std::fs::read_to_string(fx.work.join("style.css")).unwrap(),
        "body { margin: 0 }\n"
    );

    // Back to the named moment: every file as it was then.
    let list = screen("");
    let click = place(&list, "PIN  before the redesign");
    let asked = screen(&click);
    assert!(asked.contains("[ << Go back"), "{asked}");
    let done = screen(&format!("{click}uy"));
    assert_eq!(read(), "one\ntwo\nthree\n");
    assert!(done.contains("Went back to: before the redesign"), "{done}");

    // m names the moment from the window.
    let named = screen("mrelease 1\n");
    assert!(named.contains("PIN  release 1"), "{named}");
    let log = ok(&fx, &["log"]);
    assert!(log.contains("release 1"), "{log}");
}

/// Undone is started at sign-in only when the person says so: off until
/// `undone startup on`, taken back by `off`. The setup that an AI agent
/// runs switches nothing on: it passes the question on to the person.
#[test]
fn starting_at_sign_in_is_the_persons_choice() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    // A place of the test's own, never the system's: a registry key on
    // Windows, a folder elsewhere.
    let place = if cfg!(windows) {
        format!("Software\\Undone-test-cli-{}", std::process::id())
    } else {
        fx.sandbox.join("at sign-in").to_string_lossy().into_owned()
    };
    let run = |args: &[&str], at: Option<&str>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_undone"));
        command
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .args(args)
            .current_dir(&fx.work)
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .env_remove("UNDONE_STARTUP_AT")
            .stdin(Stdio::null());
        if let Some(at) = at {
            command.env("UNDONE_STARTUP_AT", at);
        }
        let output = command.output().unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };

    // A run that is held to a sandbox changes nothing else on the computer.
    let (code, _, err) = run(&["startup", "on"], None);
    assert_eq!(code, Some(1));
    assert!(err.contains("cannot be started at sign-in"), "{err}");
    let (_, status, _) = run(&["status"], None);
    assert!(!status.contains("At sign-in"), "{status}");
    let (code, _, _) = run(&["startup", "on"], Some("off"));
    assert_eq!(code, Some(1));

    // The setup an AI agent runs: nothing is switched on, the question is
    // handed to the person.
    let (code, out, err) = run(&["setup", "--agent", "any"], Some(&place));
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.contains("Should Undone start by itself when you sign in")
            && out.contains("Only if they say yes, run `undone startup on`"),
        "{out}"
    );
    let (_, said, _) = run(&["startup"], Some(&place));
    assert!(said.contains("does not start by itself"), "{said}");
    let (_, status, _) = run(&["status"], Some(&place));
    assert!(
        status.contains("At sign-in:     the watcher does not start by itself"),
        "{status}"
    );

    // The person says yes.
    let (code, said, err) = run(&["startup", "on"], Some(&place));
    assert_eq!(code, Some(0), "{err}");
    assert!(
        said.contains("now starts by itself when you sign in")
            && said.contains("undone startup off"),
        "{said}"
    );
    let (_, status, _) = run(&["status"], Some(&place));
    assert!(
        status.contains("At sign-in:     the watcher starts by itself"),
        "{status}"
    );
    let (_, json, _) = run(&["status", "--json"], Some(&place));
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["starts_at_sign_in"], true, "{json}");
    if !cfg!(windows) {
        let entry = std::fs::read_dir(&place).unwrap().next().unwrap().unwrap();
        let text = std::fs::read_to_string(entry.path()).unwrap();
        assert!(text.contains("startup") && text.contains("--now"), "{text}");
    }
    // What the system runs at sign-in says nothing and never fails.
    let (code, out, err) = run(&["startup", "--now"], Some(&place));
    assert_eq!((code, out.as_str(), err.as_str()), (Some(0), "", ""));
    // Answered: the setup does not bring it up again.
    let (_, out, _) = run(&["setup", "--agent", "any"], Some(&place));
    assert!(!out.contains("when you sign in"), "{out}");

    // And takes it back.
    let (code, said, _) = run(&["startup", "off"], Some(&place));
    assert_eq!(code, Some(0));
    assert!(said.contains("no longer starts when you sign in"), "{said}");
    let (_, said, _) = run(&["startup", "off"], Some(&place));
    assert!(said.contains("Nothing was changed"), "{said}");
    let (_, json, _) = run(&["status", "--json"], Some(&place));
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["starts_at_sign_in"], false, "{json}");
    if cfg!(windows) {
        // The test's own key goes too.
        let _ = Command::new("reg")
            .args(["delete", &format!("HKCU\\{place}"), "/f"])
            .output();
    }
}

/// `undone update --check` says whether a newer version is out, the
/// status and the window say so afterwards, and the person decides whether
/// Undone looks at all.
#[test]
fn a_newer_version_is_announced_and_never_installed_unasked() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    ok(&fx, &["protect", "."]);
    let from = fx.sandbox.join("release");
    std::fs::create_dir_all(&from).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_undone"))
            .arg("--sandbox")
            .arg(&fx.sandbox)
            .arg("--home")
            .arg(&fx.data)
            .args(args)
            .current_dir(&fx.work)
            .env("UNDONE_FROM", &from)
            .env_remove("UNDONE_SANDBOX")
            .env_remove("UNDONE_HOME")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let current = env!("CARGO_PKG_VERSION");

    // Nothing published there: said plainly, and nothing is remembered.
    let (code, _, err) = run(&["update", "--check"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("VERSION.txt"), "{err}");

    // The same version: nothing to do.
    std::fs::write(from.join("VERSION.txt"), format!("{current}\n")).unwrap();
    let (code, out, _) = run(&["update", "--check"]);
    assert_eq!(code, Some(0));
    assert!(out.contains("You have the newest version"), "{out}");
    let (_, status, _) = run(&["status"]);
    assert!(
        status.contains(&format!(
            "Version:        {current} (looks for a newer one once a day and tells you)"
        )),
        "{status}"
    );

    // A newer one: announced, with the command that installs it.
    std::fs::write(from.join("VERSION.txt"), "v99.2.0\n").unwrap();
    let (_, out, _) = run(&["update", "--check"]);
    assert!(
        out.contains(&format!(
            "A newer version is out: 99.2.0 (you have {current})."
        )) && out.contains("undone update"),
        "{out}"
    );
    let (_, status, _) = run(&["status"]);
    assert!(
        status.contains("(newer: 99.2.0. To install it: undone update)"),
        "{status}"
    );
    let (_, json, _) = run(&["--json", "update", "--check"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["latest"], "99.2.0");
    assert_eq!(json["newer"], true);
    // The window says it too.
    let shot = fx.sandbox.join("window.txt");
    run(&[
        "ui",
        "--snapshot",
        shot.to_str().unwrap(),
        "--size",
        "140x40",
    ]);
    let window = std::fs::read_to_string(&shot).unwrap();
    assert!(
        window.contains("Undone 99.2.0 is out. To get it, run: undone update"),
        "{window}"
    );

    // In a sandbox the program itself is never replaced.
    let (code, _, err) = run(&["update"]);
    assert_eq!(code, Some(1));
    assert!(err.contains("does not replace its own program"), "{err}");

    // The person decides: never look, tell me, or install by itself.
    let (_, out, _) = run(&["update", "off"]);
    assert!(out.contains("does not look for newer versions"), "{out}");
    let config = std::fs::read_to_string(fx.data.join("config.json")).unwrap();
    assert!(config.contains("\"updates\":\"off\""), "{config}");
    let (_, out, _) = run(&["update", "auto"]);
    assert!(out.contains("installs it by itself"), "{out}");
    let (_, out, _) = run(&["update", "tell"]);
    assert!(out.contains("It installs nothing by itself"), "{out}");
    let config = std::fs::read_to_string(fx.data.join("config.json")).unwrap();
    assert!(!config.contains("\"updates\""), "{config}");
}

#[cfg(feature = "sandbox-only")]
#[test]
fn a_development_build_refuses_to_start_without_a_sandbox() {
    let fx = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_undone"))
        .arg("--home")
        .arg(&fx.data)
        .arg("status")
        .current_dir(&fx.work)
        .env_remove("UNDONE_SANDBOX")
        .env_remove("UNDONE_HOME")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("only works inside a sandbox folder"), "{err}");
    assert!(!fx.data.exists(), "nothing may be created");
}

#[test]
fn check_is_a_live_test_and_says_what_is_still_to_do() {
    let fx = Fixture::new();
    fx.write("a.txt", "one\n");
    let scratch_left = || {
        std::fs::read_dir(&fx.sandbox).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("undone-check-")
        })
    };

    // Before any setup: the program itself is tried for real, and the
    // folder is named as not protected.
    let before = undone(&fx, &["check"]);
    assert_eq!(before.code, 0, "{}", before.err);
    assert!(
        before.out.contains("Live test:      passed")
            && before.out.contains("is NOT protected")
            && before.out.contains("Still to do")
            && before.out.contains("undone ai setup jev"),
        "{}",
        before.out
    );
    assert!(!scratch_left(), "the scratch folder must be gone again");

    // In a protected project: nothing about protecting is left to do, and
    // the live test added nothing to the project's own history.
    ok(&fx, &["protect", "."]);
    let report: serde_json::Value = serde_json::from_str(&ok(&fx, &["--json", "check"])).unwrap();
    assert_eq!(report["live_test"], true, "{report}");
    assert_eq!(report["protected"], true, "{report}");
    assert!(
        report["to_do"]
            .as_array()
            .unwrap()
            .iter()
            .all(|line| !line.as_str().unwrap().contains("is not protected")),
        "{report}"
    );
    let status: serde_json::Value = serde_json::from_str(&ok(&fx, &["--json", "status"])).unwrap();
    assert_eq!(status["points"], 1);
    assert_eq!(fx.read("a.txt"), "one\n");
    assert!(!scratch_left());
}
