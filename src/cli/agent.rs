//! The commands for AI coding agents: what their tasks changed, connecting
//! and disconnecting them, running one under a save point, and the tool
//! server they talk to.

use super::output::{item_lines, plural, print_json, when};
use super::paths::{current_dir, env_path};
use super::{Context, text};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use undone::{DiffItem, PointKind, agents, mcp};

/// The most files `undone run` lists by name when the command is done.
const RUN_LIST: usize = 30;

/// A task that has changed nothing is listed this long (it may still be
/// running), then no more.
const STILL_RUNNING_MS: i64 = 15 * 60 * 1000;

pub(super) fn tasks(ctx: &Context, limit: usize) -> Result<(), String> {
    let history = ctx.open()?;
    // Newest first.
    let points = history.log(usize::MAX).map_err(text)?;
    let mut tasks = Vec::new();
    // The folders whose newest task was seen already.
    let mut seen: Vec<Option<String>> = Vec::new();
    for point in points.iter().filter(|point| point.kind == PointKind::Task) {
        if tasks.len() == limit {
            break;
        }
        let newest = !seen.contains(&point.dir);
        if newest {
            seen.push(point.dir.clone());
        }
        // A task ends where the agent said it was done, or where the next
        // task in the same folder begins.
        let until = history.task_end(point.id).map_err(text)?;
        let dir = point.dir.as_ref().map(PathBuf::from);
        let (_, items, _) = history
            .diff_in(Some(point.id), until, dir.as_deref())
            .map_err(text)?;
        // A request that changed nothing (a question, a look around) is
        // not listed: there is nothing to see or to undo. Except the newest
        // one of a folder while it may still be running: not ended, and
        // begun a short while ago.
        let running = newest
            && until.is_none()
            && undone::engine::now_ms() - point.time_ms < STILL_RUNNING_MS;
        if items.is_empty() && !running {
            continue;
        }
        tasks.push((point, items));
    }

    if ctx.json {
        let list: Vec<serde_json::Value> = tasks
            .iter()
            .map(|(point, items)| serde_json::json!({ "task": point, "changes": items }))
            .collect();
        print_json(&list);
    } else if tasks.is_empty() {
        println!(
            "No AI agent task has changed a file yet. Which agents report their work: undone status"
        );
    } else {
        for (point, items) in &tasks {
            let files = items.iter().filter(|item| !item.is_dir).count();
            println!(
                "#{:<4} {}  [{}]  {}  ->  {} changed   (undo: undone undo {})",
                point.id,
                when(point.time_ms),
                point.agent.as_deref().unwrap_or("agent"),
                point.label.as_deref().unwrap_or("-"),
                plural(files, "file"),
                point.id
            );
        }
    }
    Ok(())
}

/// The names `connect --agent` takes for every agent without hooks.
const ANY_AGENT: [&str; 4] = ["any", "other", "agents-md", "agents.md"];

/// `undone connect`: with no agent named, every agent found on this computer.
/// With `each`, every folder inside `dir` becomes a project of its own.
pub(super) fn connect(
    ctx: &Context,
    dir: &Path,
    names: &[String],
    each: bool,
) -> Result<(), String> {
    let any = names
        .iter()
        .any(|name| ANY_AGENT.contains(&name.to_ascii_lowercase().as_str()));
    let (mut chosen, mut apps) = (Vec::new(), Vec::new());
    if names.is_empty() {
        chosen = agents::installed_agents();
        // The apps found here, except those whose settings are not the
        // project's own: those only when named.
        apps = agents::found_apps()
            .into_iter()
            .filter(|app| !app.global())
            .collect();
    }
    for name in names {
        if ANY_AGENT.contains(&name.to_ascii_lowercase().as_str()) {
            continue;
        }
        if let Some(agent) = agents::Agent::parse(name) {
            chosen.push(agent);
        } else if let Some(app) = agents::App::parse(name) {
            apps.push(app);
        } else {
            return Err(format!(
                "unknown agent: {name} (use claude, codex, gemini, cursor, vscode, claude-desktop, or any for every other agent)"
            ));
        }
    }
    let mut history = ctx.open()?;
    let set_up = if each {
        agents::set_up_each
    } else {
        agents::set_up
    };
    let done = set_up(
        &mut history,
        dir,
        &ctx.locations.launch,
        &chosen,
        &apps,
        any,
    )
    .map_err(text)?;
    // Without a terminal it is almost always an AI agent setting itself up:
    // it gets, at the end, what to tell the person, in so many words. Above
    // all that a key is typed by the person, never pasted into the chat.
    let mut done = done;
    // Whether Undone starts at sign-in is the person's to answer, and they
    // have not been asked yet: nothing is switched on here.
    let startup =
        undone::startup::open_question(&ctx.locations.home, ctx.locations.sandbox.is_some())
            .is_some();
    if !super::views::at_a_terminal() {
        let jev = history.config.decider.is_none();
        done.retain(|line| !(jev && line.starts_with("On task? works without Jev")));
        // Codex waits for the person's own approval of its new hooks.
        let codex = chosen.contains(&agents::Agent::Codex)
            && agents::connected_everywhere(agents::Agent::Codex, &ctx.locations.launch)
            && agents::last_heard(&ctx.locations.home, agents::Agent::Codex).is_none();
        done.extend(tell_the_person(!chosen.is_empty(), jev, codex, startup));
    } else {
        if !chosen.is_empty() {
            done.push(
                "Start the agent anew (in any folder): what it changes in a protected project is recorded under its name, each request as one step you can undo."
                    .into(),
            );
        }
        if startup {
            done.push(
                "Undone does not start by itself when you sign in to this computer: it starts with the first undone command or AI agent task. To record from the first minute: undone startup on"
                    .into(),
            );
        }
    }
    if ctx.json {
        print_json(&done);
        return Ok(());
    }
    for line in &done {
        println!("{line}");
    }
    if super::views::at_a_terminal() {
        println!("To undo a whole task afterwards: undone undo --task");
        println!("To test it live, and see what still has to be started anew: undone check");
    }
    Ok(())
}

/// What an AI agent that ran the setup is to tell the person.
fn tell_the_person(agents: bool, jev: bool, codex: bool, startup: bool) -> Vec<String> {
    let mut lines = vec![
        String::new(),
        "AI agent: the setup is done, but do not say yet that it works. First run `undone check` in the project folder and read what it prints: \
         a live test, and under \"Still to do\" what the person has to do or start anew before it works as said. Pass every one of those lines on. \
         Do not open the window (`undone` with no command) or a terminal for the person: you cannot see what it shows, they type `undone` themselves."
            .to_string(),
        "Tell the person, in your own words:".to_string(),
    ];
    if agents {
        lines.push(
            "- Start me again (close this session and open a new one; an app: quit it fully and open it again). That makes sure that what I change in this project is recorded under my name, each request as one step, and that \"undo that\" puts my work back in one step. Until then my changes may be listed as YOU."
                .to_string(),
        );
    }
    if codex {
        lines.push(
            "- If you use Codex: it runs new hooks only after you approve them yourself. Start Codex, type /hooks and trust Undone's (once). Until then it reports its work by the rules in its AGENTS.md files."
                .to_string(),
        );
    }
    lines.push(
        "- To see every step and undo any of them: type `undone` in a terminal (`p` switches projects, `e` explains a step)."
            .to_string(),
    );
    if startup {
        lines.push(
            "- One question, which is theirs to answer: \"Should Undone start by itself when you sign in to this computer? Then every change is recorded from the first minute, also before any agent or command has run. It adds Undone to the programs that start at sign-in; `undone startup off` takes it back.\" \
             Ask it and wait for the answer. Only if they say yes, run `undone startup on`. If they say no, or do not answer, run nothing."
                .to_string(),
        );
    }
    if jev {
        lines.push(
            "- Optional: Jev gives a sharper answer to \"did the AI stay on task?\". It needs an API key. \
             Type `undone` and press i (AI help), or run `undone ai setup jev` in your own terminal, and paste the key there, where it stays hidden. \
             Do not paste the key into this chat."
                .to_string(),
        );
        lines.push(
            "Do not ask for the key yourself, do not look for it in files, and do not run `undone ai setup jev` for them."
                .to_string(),
        );
    }
    if agents {
        lines.push(
            "In your next session, run `undone check` once more: your line must read \"connected, and it has reported its work\". If it still reads \"NOT heard from yet\", tell the person that your work is not recorded under your name yet."
                .to_string(),
        );
    }
    lines
}

/// `undone task "<request>"`: the start of an AI agent task, for agents
/// that have no hooks to say so by themselves.
pub(super) fn begin_task(ctx: &Context, request: &str, agent: &str) -> Result<(), String> {
    let dir = current_dir()?;
    let mut history = ctx.open()?;
    if history.root_for(&dir).is_none() {
        return Err(not_a_project(&history, &dir));
    }
    let label = match request.trim() {
        "" => "task".to_string(),
        words => agents::short(words, 80),
    };
    // An agent whose hooks report its work may follow the rules for agents
    // without hooks as well: its task has just begun (the hook was first),
    // and a second one would cut it in two.
    // Only its own task: another agent's that began a moment ago in the
    // same project is not this one's.
    if let Ok(Some(task)) = history.last_task(Some(&dir))
        && task.agent.as_deref() == Some(agent)
        && undone::engine::now_ms() - task.time_ms < 120_000
        && let Some(root) = history.root_for(&dir)
        && history
            .diff_in(Some(task.id), None, Some(std::path::Path::new(&root.path)))
            .is_ok_and(|(_, items, _)| items.is_empty())
    {
        if ctx.json {
            println!(
                "{}",
                serde_json::json!({ "point": task, "already_started": true })
            );
        } else {
            println!(
                "Task #{} is recorded already (your hooks reported it). To put back everything it changes: undone undo --task",
                task.id
            );
        }
        return Ok(());
    }
    let outcome = history
        .mark_task(&dir, label, request, Some(agent.to_string()))
        .map_err(text)?;
    if ctx.json {
        print_json(&outcome);
        return Ok(());
    }
    let id = outcome.point.map(|point| point.id).unwrap_or(0);
    println!("Task #{id} started. To put back everything it changes: undone undo --task");
    Ok(())
}

/// What to say when a command is run outside every protected project.
/// Most likely an agent that runs in another folder (an app started in the
/// home folder): it is shown the projects and `-C`, not told to protect a
/// big folder.
fn not_a_project(history: &undone::History, dir: &std::path::Path) -> String {
    let projects: Vec<&str> = history
        .config
        .roots
        .iter()
        .map(|root| root.path.as_str())
        .collect();
    let projects: Vec<String> = projects
        .into_iter()
        .map(undone::engine::display_path)
        .collect();
    let shown = undone::engine::display_path(&dir.to_string_lossy());
    if projects.is_empty() {
        return format!("{shown} is not protected yet; start with: undone setup");
    }
    let mut text = format!(
        "{shown} is not a protected project. Run the command for the project you work in, from any folder, \
         with -C:\n"
    );
    for project in projects.iter().take(12) {
        text.push_str(&format!(
            "    undone -C \"{project}\" task \"<the request>\" --agent <your name>\n"
        ));
    }
    text.push_str(
        "Do not protect a home folder or a drive to get round this. A new project: undone setup <its folder>",
    );
    text
}

/// `undone instructions`: what to give an agent that `connect` cannot set
/// up by itself (a chat app, a bot, an editor with its own settings).
pub(super) fn instructions(ctx: &Context) -> Result<(), String> {
    let dir = current_dir()?;
    let launch = &ctx.locations.launch;
    let rules = agents::rules(launch, &dir);
    let setting = agents::mcp_setting(launch, &dir);
    let protected = ctx.open()?.root_for(&dir).is_some();
    if ctx.json {
        print_json(&serde_json::json!({ "rules": rules, "mcp": setting, "protected": protected }));
        return Ok(());
    }
    println!(
        "For any AI agent that can run commands: give it these rules (its instructions, rules or"
    );
    println!(
        "custom prompt), or run `undone connect --agent any` to put them into this project's AGENTS.md."
    );
    println!();
    print!("{rules}");
    println!();
    println!(
        "For apps that take MCP servers (Cursor, Windsurf, Claude Desktop, ...), add this server."
    );
    println!(
        "It works on this folder; VS Code calls the outer key \"servers\" instead of \"mcpServers\"."
    );
    println!();
    println!(
        "{}",
        serde_json::to_string_pretty(&setting).map_err(|error| error.to_string())?
    );
    if !protected {
        println!();
        println!("This folder is not protected yet. First: undone protect .");
    }
    Ok(())
}

/// `undone connect --everywhere`: the agents call Undone wherever they are
/// started. With no agent named, every one that is installed.
pub(super) fn connect_everywhere(ctx: &Context, names: &[String]) -> Result<(), String> {
    let mut chosen = Vec::new();
    for name in names {
        chosen.push(agents::Agent::parse(name).ok_or_else(|| {
            format!("unknown agent: {name} (everywhere works for claude, codex and gemini)")
        })?);
    }
    if chosen.is_empty() {
        chosen = agents::installed_agents();
    }
    let mut history = ctx.open()?;
    let done =
        agents::connect_everywhere(&mut history, &ctx.locations.launch, &chosen).map_err(text)?;
    if ctx.json {
        print_json(&done);
    } else {
        for line in &done {
            println!("{line}");
        }
        println!("To take it back: undone disconnect --everywhere");
    }
    Ok(())
}

pub(super) fn disconnect_everywhere(ctx: &Context) -> Result<(), String> {
    let mut done = agents::disconnect_everywhere().map_err(text)?;
    if done.is_empty() {
        done.push("Nothing to remove: no agent was connected for every folder.".to_string());
    }
    if ctx.json {
        print_json(&done);
    } else {
        for line in &done {
            println!("{line}");
        }
    }
    Ok(())
}

pub(super) fn disconnect(ctx: &Context, dir: &Path) -> Result<(), String> {
    let done = agents::disconnect(&ctx.open()?, dir).map_err(text)?;
    if ctx.json {
        print_json(&done);
    } else {
        for line in &done {
            println!("{line}");
        }
    }
    Ok(())
}

/// `undone run -- <command>`: a save point, the command, then a report of
/// what it changed. Works for any agent, with or without hooks.
pub(super) fn run(
    ctx: &Context,
    agent: Option<&str>,
    command: &[String],
) -> Result<ExitCode, String> {
    let dir = current_dir()?;
    let name = agent.map(str::to_string).unwrap_or_else(|| {
        Path::new(&command[0])
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "agent".to_string())
    });
    let label = format!("run: {}", agents::short(&command.join(" "), 70));
    // The history is closed while the command runs, so the command (or its
    // own hooks) can use it too.
    let task = ctx
        .open()?
        .mark_in(&dir, PointKind::Task, Some(label), Some(name.clone()), true)
        .map_err(text)?;
    let task_id = task.point.map(|point| point.id).unwrap_or(0);

    let status = match std::process::Command::new(&command[0])
        .args(&command[1..])
        .status()
    {
        // On Windows many commands are scripts (`claude.cmd`), which only
        // the shell can start.
        Err(error) if cfg!(windows) && error.kind() == std::io::ErrorKind::NotFound => {
            std::process::Command::new("cmd")
                .arg("/C")
                .args(command)
                .status()
        }
        other => other,
    };
    let status = status.map_err(|error| format!("cannot start {}: {error}", command[0]))?;

    let mut history = ctx.open()?;
    let after = Some("after task".to_string());
    history
        .mark_in(&dir, PointKind::Auto, after, Some(name), false)
        .map_err(text)?;
    let (_, items, _) = history
        .diff_in(Some(task_id), None, Some(&dir))
        .map_err(text)?;
    let files: Vec<DiffItem> = items.into_iter().filter(|item| !item.is_dir).collect();

    eprintln!();
    if files.is_empty() {
        eprintln!("undone: nothing in this folder was changed.");
    } else {
        eprintln!(
            "undone: {} changed by this run:",
            plural(files.len(), "file")
        );
        for line in item_lines(&files[..files.len().min(RUN_LIST)], false) {
            eprintln!("{line}");
        }
        if files.len() > RUN_LIST {
            eprintln!(
                "  ... and {} more (undone diff {task_id})",
                files.len() - RUN_LIST
            );
        }
        eprintln!("undone: to undo all of it: undone undo {task_id}");
    }
    // Our exit code is the command's own.
    let code = status.code().unwrap_or(1).clamp(0, 255) as u8;
    Ok(ExitCode::from(code))
}

/// `undone mcp`: the tool server. One JSON message per line comes in on
/// standard input, one answer per line goes out.
pub(super) fn serve_tools(ctx: &Context, dir: Option<&Path>) -> Result<(), String> {
    let dir = match dir {
        Some(dir) => std::fs::canonicalize(dir)
            .map_err(|error| format!("cannot open {}: {error}", dir.display()))?,
        None => env_path("CLAUDE_PROJECT_DIR")
            .map(Ok)
            .unwrap_or_else(current_dir)?,
    };
    let mut session = mcp::Session {
        dir,
        agent: "agent".to_string(),
    };
    let mut open = ctx.opener();
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = mcp::handle(&line, &mut session, &mut open)
            && writeln!(out, "{reply}").and_then(|_| out.flush()).is_err()
        {
            break;
        }
    }
    Ok(())
}
