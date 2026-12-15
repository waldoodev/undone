//! `undone check`: a live test, and what is still to do.
//!
//! It records, undoes and redoes real changes in a scratch folder (never in
//! a project), then says what works on this computer and what does not yet:
//! above all what has to be started anew before it does. Made to be read by
//! a person or by the AI agent that just ran the setup.

use super::*;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

/// One AI agent on this computer.
#[derive(serde::Serialize)]
struct AgentLine {
    name: &'static str,
    connected: bool,
    /// It has reported its work at least once.
    heard: bool,
}

#[derive(serde::Serialize)]
struct Report {
    /// The live test passed.
    live_test: bool,
    live_test_seconds: f64,
    /// What went wrong in the live test.
    problem: Option<String>,
    version: &'static str,
    program: String,
    /// Typing `undone` in a new command of this terminal finds this program.
    on_path: bool,
    folder: String,
    protected: bool,
    watching: bool,
    agents: Vec<AgentLine>,
    jev: bool,
    /// What the person still has to do, restarts included.
    to_do: Vec<String>,
}

pub(super) fn check(ctx: &Context) -> Result<ExitCode, String> {
    let home = &ctx.locations.home;
    let sandbox = ctx.locations.sandbox.as_deref();
    let live = live_test(sandbox);
    let mut to_do = Vec::new();

    let program = ctx.locations.launch.exe.clone();
    let on_path = on_path();
    if !on_path {
        to_do.push(format!(
            "This terminal does not find `undone` by its name: it was opened before the install, or the folder is not on the PATH. Open a new terminal; until then the full path works: {program}"
        ));
    }

    let dir = current_dir()?;
    let folder = undone::engine::display_path(&dir.to_string_lossy());
    let history = ctx.open()?;
    let protected = history.root_for(&dir).is_some();
    if !protected {
        to_do.push(format!(
            "{folder} is not protected, so nothing in it is recorded. In the project folder: undone setup"
        ));
    }

    let watching = undone::watch::running(home);
    if !watching {
        to_do.push(if undone::watch::switched_off(home) {
            "Watching is switched off: only AI agent tasks are recorded, not what you or other programs save. On again: undone watch on".to_string()
        } else {
            "The watcher is not running right now. It starts with the next undone command; if this line is still here then, run: undone watch on".to_string()
        });
    }

    let mut lines = Vec::new();
    for agent in agents::found_agents() {
        let connected = agents::connected_everywhere(agent, &ctx.locations.launch);
        let heard = agents::last_heard(home, agent).is_some();
        let name = agent.title();
        match (connected, heard) {
            (true, true) => {}
            (true, false) if agent == agents::Agent::Codex => to_do.push(
                "Codex is connected but its hooks have not reported yet. It runs new hooks only after you approve them: start Codex anew, type /hooks and trust Undone's. Until then it goes by the rules in its AGENTS.md files and reports its work by a command; if it skips them, its work is listed as YOU.".to_string(),
            ),
            (true, false) => to_do.push(format!(
                "{name} is connected but has not reported yet. A session that was open before the setup may not know Undone yet: close it, start {name} anew and ask it for something. Until it reports, its work is listed as YOU, not under its name."
            )),
            // Connected in single projects only, and it does report.
            (false, true) => {}
            (false, false) => to_do.push(format!(
                "{name} is on this computer, but Undone has not heard from it and it is not connected for every folder. In the project folder: undone connect"
            )),
        }
        lines.push(AgentLine {
            name,
            connected,
            heard,
        });
    }
    // An app reads its tools when it starts, and tells nobody that it did:
    // whether it was started anew since cannot be seen from here.
    for app in agents::ALL_APPS {
        if agents::app_connected(app, &dir) {
            let mut line = format!(
                "{} has Undone's tools for this project, but loads them only when it starts. If it was open during the setup: quit it fully and open it again.",
                app.title()
            );
            if !app.reads_rules() {
                line.push_str(
                    " What its chat changes is recorded, but listed as YOU: it has no way to say when a task starts.",
                );
            }
            to_do.push(line);
        }
    }

    let jev =
        history.config.decider.is_some() || undone::ai::key_for(undone::ai::JEV_KEY).is_some();

    let report = Report {
        live_test: live.is_ok(),
        live_test_seconds: live.as_ref().map(Duration::as_secs_f64).unwrap_or(0.0),
        problem: live.as_ref().err().cloned(),
        version: undone::update::VERSION,
        program,
        on_path,
        folder,
        protected,
        watching,
        agents: lines,
        jev,
        to_do,
    };
    let code = if report.live_test {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    };
    if ctx.json {
        print_json(&report);
        return Ok(code);
    }
    print(&report);
    Ok(code)
}

fn print(report: &Report) {
    match &report.problem {
        None => println!(
            "Live test:      passed. A changed, a deleted and a new file were recorded, undone and redone, each exactly ({:.2} s, in a scratch folder that is gone again).",
            report.live_test_seconds
        ),
        Some(problem) => println!(
            "Live test:      FAILED: {problem}\n                Undone does not work on this computer as it is. Do not rely on it; please report this."
        ),
    }
    println!(
        "Program:        undone {}  {}",
        report.version, report.program
    );
    println!(
        "This folder:    {}",
        if report.protected {
            format!("{} is protected", report.folder)
        } else {
            format!("{} is NOT protected", report.folder)
        }
    );
    println!(
        "Watching:       {}",
        if report.watching {
            "on, in the background"
        } else {
            "NOT running"
        }
    );
    for (number, agent) in report.agents.iter().enumerate() {
        let head = if number == 0 { "AI agents:" } else { "" };
        let state = match (agent.connected, agent.heard) {
            (true, true) => "connected, and it has reported its work",
            (true, false) => "connected, NOT heard from yet",
            (false, true) => {
                "it has reported its work (connected in single projects, not for every folder)"
            }
            (false, false) => "NOT heard from yet, and not connected for every folder",
        };
        println!("{head:<15} {}: {state}", agent.name);
    }
    if report.agents.is_empty() {
        println!(
            "AI agents:      none of Claude Code, Codex CLI or Gemini CLI found on this computer"
        );
    }
    println!(
        "Jev:            {}",
        if report.jev {
            "set up (the sharper on-task check)"
        } else {
            "no key (optional). To use it, type in your own terminal: undone ai setup jev"
        }
    );
    println!();
    if report.to_do.is_empty() {
        println!("Nothing is left to do.");
    } else {
        println!("Still to do, or it does not work as said:");
        for line in &report.to_do {
            println!("- {line}");
        }
    }
}

/// Whether the `undone` a terminal finds by name is this program.
fn on_path() -> bool {
    let same = |a: &Path, b: &Path| match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    match (undone::ai::find_program("undone"), std::env::current_exe()) {
        (Some(found), Ok(this)) => same(&found, &this),
        _ => false,
    }
}

/// Records, undoes and redoes changes in a scratch project with a scratch
/// history of its own. Says how long it took, or what went wrong.
fn live_test(sandbox: Option<&Path>) -> Result<Duration, String> {
    let base = match sandbox {
        Some(sandbox) => sandbox.to_path_buf(),
        None => std::env::temp_dir(),
    };
    let scratch = base.join(format!("undone-check-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let outcome = round_trip(&scratch, sandbox);
    let _ = fs::remove_dir_all(&scratch);
    outcome
}

fn round_trip(scratch: &Path, sandbox: Option<&Path>) -> Result<Duration, String> {
    let io = |error: std::io::Error| format!("the scratch folder could not be written: {error}");
    let started = Instant::now();
    let project = scratch.join("project");
    let changed = project.join("changed.txt");
    let deleted = project.join("docs").join("deleted.txt");
    let added = project.join("new.txt");
    fs::create_dir_all(project.join("docs")).map_err(io)?;
    fs::write(&changed, "first\n").map_err(io)?;
    fs::write(&deleted, "keep me\n").map_err(io)?;

    let mut history = History::open(&scratch.join("history"), sandbox).map_err(text)?;
    let (_, first) = history.protect(&project, &[]).map_err(text)?;
    let first = first.point.ok_or("the first copy made no save point")?.id;

    fs::write(&changed, "second\n").map_err(io)?;
    fs::remove_file(&deleted).map_err(io)?;
    fs::write(&added, "new\n").map_err(io)?;
    history
        .mark(Some("check".to_string()), None)
        .map_err(text)?
        .point
        .ok_or("the changes were not noticed")?;

    let read = |path: &Path| fs::read_to_string(path).ok();
    history.undo(Some(first), &[], false).map_err(text)?;
    if read(&changed).as_deref() != Some("first\n")
        || read(&deleted).as_deref() != Some("keep me\n")
        || added.exists()
    {
        return Err("after the undo the files were not as they had been".to_string());
    }
    history.redo().map_err(text)?;
    if read(&changed).as_deref() != Some("second\n")
        || deleted.exists()
        || read(&added).as_deref() != Some("new\n")
    {
        return Err("after the redo the files were not as they had been".to_string());
    }
    Ok(started.elapsed())
}
