//! The command line: reads the arguments, finds where the history is kept
//! and runs one command.

mod agent;
mod ai;
mod args;
mod check;
mod output;
mod paths;
mod relay;
mod save_points;
mod update;
mod views;

use args::*;
use clap::Parser;
use output::*;
use paths::*;
use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;
use undone::agents::{self};
use undone::{History, PointInfo};

/// `undone log | head -3`: the reader goes away and the rest of the output
/// has nowhere to go. That is the end of the work, not an error: without
/// this the program would stop with a long message of its own.
fn end_quietly_when_nobody_reads() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        // What `println!` says when its output is closed.
        if panic
            .payload_as_str()
            .is_some_and(|said| said.starts_with("failed printing to stdout"))
        {
            std::process::exit(0);
        }
        usual(panic);
    }));
}

pub fn main() -> ExitCode {
    end_quietly_when_nobody_reads();
    let cli = Cli::parse();
    let started_in = std::env::current_dir().ok();
    // -C <project>: as if started there (like git -C).
    if let Some(project) = &cli.project
        && let Err(error) = std::env::set_current_dir(project)
    {
        eprintln!("undone: cannot go to {}: {error}", project.display());
        return ExitCode::from(1);
    }
    let Some(command) = &cli.command else {
        // An agent that starts us without a command (an old hook format)
        // must never be blocked by it; a person gets the window.
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            keep_watching(&cli, None);
            let ui = Command::Ui {
                snapshot: None,
                size: String::new(),
                keys: String::new(),
                ticks: 0,
                frames: 1,
                setup: false,
            };
            if let Err(message) = run(&cli, &ui) {
                eprintln!("undone: {message}");
                return ExitCode::from(1);
            }
        }
        return ExitCode::SUCCESS;
    };
    // Run in an agent's sandbox, the history cannot be written: the command
    // is handed to the watcher outside it (see `relay`).
    if relay::passes(command)
        && let Ok(locations) = locations(&cli)
        && relay::shut_out(&locations.home)
    {
        return relay::ask(&locations, started_in);
    }
    keep_watching(&cli, Some(command));
    if let Command::Hook { agent } = command {
        return hook(&cli, agent);
    }
    // A person waiting at a terminal sees how far a long job is.
    // UNDONE_PROGRESS=1 or 0 switches that on or off whatever the output is.
    let quiet = cli.json
        || matches!(
            command,
            Command::Ui { .. }
                | Command::Setup { .. }
                | Command::Check
                | Command::Web { .. }
                | Command::Mcp { .. }
                | Command::Watch { .. }
        );
    let progress = match std::env::var("UNDONE_PROGRESS").as_deref() {
        Ok("1") => !quiet,
        Ok("0") => false,
        _ => !quiet && std::io::stderr().is_terminal(),
    };
    undone::engine::show_progress(progress);
    match run(&cli, command) {
        Ok(code) => code,
        Err(message) => {
            if cli.json {
                println!("{}", serde_json::json!({ "error": message }));
            } else {
                eprintln!("undone: {message}");
            }
            ExitCode::from(1)
        }
    }
}

/// What every command needs: where the history is kept, and whether to
/// answer in JSON.
struct Context {
    locations: Locations,
    json: bool,
}

impl Context {
    fn open(&self) -> Result<History, String> {
        self.opener()().map_err(text)
    }

    /// For the parts that open the history again and again and close it in
    /// between: the watcher, the web page, the tool server.
    fn opener(&self) -> impl Fn() -> undone::Result<History> + '_ {
        || History::open(&self.locations.home, self.locations.sandbox.as_deref())
    }
}

fn run(cli: &Cli, command: &Command) -> Result<ExitCode, String> {
    let ctx = Context {
        locations: locations(cli)?,
        json: cli.json,
    };
    match command {
        Command::Setup {
            dir,
            agents: names,
            yes,
            each,
        } => {
            let dir = match dir {
                Some(dir) => dir.clone(),
                None => current_dir()?,
            };
            // Everything was said already, or there is nobody to ask: an
            // AI agent that sets itself up gets it done in one go.
            if *yes || *each || ctx.json || !names.is_empty() || !views::at_a_terminal() {
                agent::connect(&ctx, &dir, names, *each)?
            } else {
                views::window(&ctx, Some(&dir))?
            }
        }
        Command::Protect {
            dir,
            excludes,
            anyway,
        } => save_points::protect(&ctx, dir, excludes, *anyway)?,
        Command::Status => save_points::status(&ctx)?,
        Command::Check => return check::check(&ctx),
        Command::Mark { name, label, agent } => save_points::mark(
            &ctx,
            name.clone().or_else(|| label.clone()),
            agent.as_deref().map(agents::Agent::written),
        )?,
        Command::Log { limit } => save_points::log(&ctx, *limit)?,
        Command::Diff { point, task } => save_points::diff(&ctx, *point, *task)?,
        Command::Undo {
            point,
            task,
            paths,
            dry_run,
        } => return save_points::undo(&ctx, *point, *task, paths, *dry_run),
        Command::Redo => return save_points::redo(&ctx),
        Command::History { file } => save_points::file_history(&ctx, file)?,
        Command::Clean {
            keep_days,
            keep_last,
            yes,
        } => save_points::clean(&ctx, *keep_days, *keep_last, *yes)?,
        Command::Forget { dir } => save_points::forget(&ctx, dir)?,

        Command::Watch { mode, background } => views::watch(&ctx, mode.as_deref(), *background)?,
        Command::Startup { mode, now } => views::startup(&ctx, mode.as_deref(), *now)?,
        Command::Ui { snapshot: None, .. } => views::window(&ctx, None)?,
        Command::Ui {
            snapshot: Some(out),
            size,
            keys,
            ticks,
            frames,
            setup,
        } => views::snapshot(&ctx, out, size, keys, *ticks, *frames, *setup)?,
        Command::Web { port, no_open } => views::web(&ctx, *port, !*no_open)?,

        Command::Ai { action } => ai::configure(&ctx, action)?,
        Command::Explain { point } => ai::explain(&ctx, *point)?,
        Command::Ontask { task, fresh } => ai::ontask(&ctx, *task, *fresh)?,
        Command::Update { mode, check } => update::update(&ctx, mode.as_deref(), *check)?,

        Command::Tasks { limit } => agent::tasks(&ctx, *limit)?,
        Command::Task { request, agent } => {
            agent::begin_task(&ctx, request, &agents::Agent::written(agent))?
        }
        Command::Connect {
            agents: names,
            everywhere: true,
            ..
        } => agent::connect_everywhere(&ctx, names)?,
        Command::Connect {
            dir, agents: names, ..
        } => agent::connect(&ctx, dir, names, false)?,
        Command::Disconnect {
            everywhere: true, ..
        } => agent::disconnect_everywhere(&ctx)?,
        Command::Disconnect { dir, .. } => agent::disconnect(&ctx, dir)?,
        Command::Instructions => agent::instructions(&ctx)?,
        Command::Run {
            agent: name,
            command,
        } => return agent::run(&ctx, name.as_deref(), command),
        Command::Mcp { dir } => agent::serve_tools(&ctx, dir.as_deref())?,
        // Handled in `main`: a hook answers in its own format.
        Command::Hook { .. } => {}
    }
    Ok(ExitCode::SUCCESS)
}

fn text(error: undone::Error) -> String {
    error.to_string()
}

/// The agent's last task in the current folder.
fn last_task(history: &History) -> Result<PointInfo, String> {
    let dir = current_dir()?;
    history
        .last_task(Some(&dir))
        .map_err(text)?
        .ok_or_else(|| "no AI agent task has been recorded in this folder yet".to_string())
}

/// A hook must never stop the agent: whatever goes wrong, exit quietly.
/// Undone watches all the time: whatever runs it (the window, a command,
/// an agent's hook) starts the background watcher when it does not run.
/// Not for the watcher itself, nor for a picture of the window.
fn keep_watching(cli: &Cli, command: Option<&Command>) {
    if matches!(
        command,
        Some(Command::Watch { .. })
            | Some(Command::Ui {
                snapshot: Some(_),
                ..
            })
    ) {
        return;
    }
    if let Ok(locations) = locations(cli) {
        let ctx = Context {
            locations,
            json: cli.json,
        };
        views::start_watching(&ctx, false);
    }
}

/// What was piped to a hook, as text. Agents send plain UTF-8; a shell
/// that pipes text to a program (Windows PowerShell) may put a byte order
/// mark in front, or send UTF-16.
fn piped_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

fn hook(cli: &Cli, agent: &str) -> ExitCode {
    let mut bytes = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut bytes);
    let input = piped_text(&bytes);
    // For finding out what an agent really sends: every call is written
    // to the file `UNDONE_HOOK_TRACE` names.
    if let Some(trace) = std::env::var_os("UNDONE_HOOK_TRACE").filter(|path| !path.is_empty())
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(trace)
    {
        let _ = writeln!(file, "{agent}\t{}", input.trim().replace('\n', " "));
    }
    let mut home = None;
    let outcome = (|| -> Result<Option<String>, String> {
        let input: serde_json::Value = serde_json::from_str(&input)
            .map_err(|error| format!("the hook input is not JSON: {error}"))?;
        let locations = locations(cli)?;
        home = Some(locations.home.clone());
        // The moment this call is about, as the agent names it.
        let event = input
            .get("hook_event_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("SessionStart");
        // Most calls are not about a protected folder (an agent connected
        // for every folder calls from all of its sessions): those are
        // answered without opening the history, so they never wait for it.
        if let Some(done) = agents::hook_quick(
            &locations.home,
            agent,
            &input,
            &current_dir()?,
            &locations.launch,
        ) {
            return Ok(done
                .note
                .map(|note| agents::format_note(agent, event, &note)));
        }
        let mut history =
            History::open(&locations.home, locations.sandbox.as_deref()).map_err(text)?;
        let done = agents::hook_event(
            &mut history,
            agent,
            &input,
            &current_dir()?,
            &locations.launch,
        )
        .map_err(text)?;
        let note = done.note;
        // The check is for the project the task was in, which need not be
        // the folder the agent runs in.
        let mut check = None;
        for dir in &done.ended {
            check = agents::guard_check_in(&history, agent, &input, dir, &locations.launch)
                .map_err(text)?;
            if check.is_some() {
                break;
            }
        }
        // The history is free again while the model thinks.
        drop(history);
        Ok(match check {
            Some(check) => check.run(),
            None => note.map(|note| agents::format_note(agent, event, &note)),
        })
    })();
    match outcome {
        Ok(Some(output)) => println!("{output}"),
        Ok(None) => {}
        Err(message) => {
            eprintln!("undone hook: {message}");
            if let Some(home) = home.filter(|home| home.is_dir())
                && let Ok(mut log) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(home.join("hook-errors.log"))
            {
                let _ = writeln!(log, "{} {message}", when(undone::engine::now_ms()));
            }
        }
    }
    ExitCode::SUCCESS
}
