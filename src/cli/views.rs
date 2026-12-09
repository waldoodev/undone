//! The commands that stay open: the watcher, the window in the terminal and
//! the timeline in the browser.

use super::output::{print_json, print_point};
use super::paths::current_dir;
use super::{Context, text};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use undone::PointInfo;
use undone::tui::Start;

pub(super) fn watch(ctx: &Context, mode: Option<&str>, background: bool) -> Result<(), String> {
    let home = &ctx.locations.home;
    if background {
        // Once a day it looks for a newer version. Never in a sandbox:
        // nothing outside it is read there, and no program is replaced.
        if ctx.locations.sandbox.is_none() {
            undone::update::in_background(home.clone());
        }
        // While it watches it also runs the commands of agents whose
        // sandbox keeps them from the history.
        return undone::watch::watch_in_background(
            &ctx.opener(),
            home,
            &ctx.locations.launch,
            &|| super::relay::serve(&ctx.locations),
        )
        .map_err(text);
    }
    match mode {
        Some("off") => {
            std::fs::create_dir_all(home).map_err(|error| error.to_string())?;
            std::fs::write(home.join(undone::watch::OFF), "").map_err(|error| error.to_string())?;
            println!(
                "Watching is off: from now on only save points (agent tasks, marks) are kept, not every saved version. On again: undone watch on"
            );
            return Ok(());
        }
        Some("on") => {
            let _ = std::fs::remove_file(home.join(undone::watch::OFF));
            if !start_watching(ctx, true) && !undone::watch::running(home) {
                return Err(
                    "nothing is protected yet, so there is nothing to watch: undone setup".into(),
                );
            }
            println!(
                "Watching in the background: every saved version of every protected file is kept."
            );
            return Ok(());
        }
        Some(_) => {
            let state = if undone::watch::switched_off(home) {
                "off (on again: undone watch on)"
            } else if undone::watch::running(home) {
                "on, in the background: every saved version is kept"
            } else {
                "on, but not running right now: it starts with the next undone command or AI agent task"
            };
            println!("Watching: {state}");
            return Ok(());
        }
        None => {}
    }
    println!("Watching. Every saved version of every file is recorded. Stop with Ctrl+C.");
    let alarm_files = ctx.open()?.config.alarm_files;
    let stop = AtomicBool::new(false);
    let mut on_point = |point: &PointInfo| {
        print_point(point);
        if point.is_mass_change(alarm_files) {
            mass_change_alarm(point);
        }
    };
    undone::watch::watch(&ctx.opener(), &Default::default(), &stop, &mut on_point).map_err(text)
}

/// `undone startup`: whether the system starts the watcher when the person
/// signs in. Only ever switched on by the person: here, or by their answer
/// in the setup.
pub(super) fn startup(ctx: &Context, mode: Option<&str>, now: bool) -> Result<(), String> {
    // At sign-in: the watcher was started on the way here (`keep_watching`
    // runs before every command), and there is nobody to tell.
    if now {
        return Ok(());
    }
    let home = &ctx.locations.home;
    let Some(place) = undone::startup::Place::here(ctx.locations.sandbox.is_some()) else {
        return Err(
            "this run changes nothing on the computer outside its own folders (a sandbox, or UNDONE_STARTUP_AT=off), so it cannot be started at sign-in"
                .into(),
        );
    };
    let said = match mode {
        Some("on") => {
            place.switch_on(&ctx.locations.launch).map_err(text)?;
            undone::startup::remember(home, true);
            let mut said = format!(
                "Undone now starts by itself when you sign in to this computer, so changes are recorded from the first minute. {}. Take it back: undone startup off",
                sentence(&place.words())
            );
            if undone::watch::switched_off(home) {
                said.push_str("\nWatching is switched off right now, so nothing is started until you switch it on: undone watch on");
            }
            said
        }
        Some("off") => {
            let was = place.switch_off().map_err(text)?;
            undone::startup::remember(home, false);
            if was {
                "Undone no longer starts when you sign in. It starts with the first undone command or AI agent task. On again: undone startup on".to_string()
            } else {
                "Undone was not set to start when you sign in. Nothing was changed.".to_string()
            }
        }
        _ if place.is_on() => format!(
            "At sign-in: Undone starts by itself. {}. Take it back: undone startup off",
            sentence(&place.words())
        ),
        _ => "At sign-in: Undone does not start by itself. It starts with the first undone command or AI agent task. Switch it on: undone startup on".to_string(),
    };
    if ctx.json {
        print_json(&serde_json::json!({ "starts_at_sign_in": place.is_on(), "said": said }));
    } else {
        println!("{said}");
    }
    Ok(())
}

/// With a capital letter in front.
fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// Starts the background watcher, unless it runs already, was switched
/// off, or nothing is protected. Returns whether one was started. It runs
/// on after this command ends, without a window.
///
/// `asked`: the person said `undone watch on`. Otherwise it starts by
/// itself, but not for a run held to a sandbox folder (tests and try-outs
/// would leave watchers behind), unless `UNDONE_WATCH=on`.
/// `UNDONE_WATCH=off` keeps it from starting by itself at all.
pub(super) fn start_watching(ctx: &Context, asked: bool) -> bool {
    let home = &ctx.locations.home;
    let wanted = std::env::var("UNDONE_WATCH");
    let by_itself = match wanted.as_deref() {
        Ok("off") => false,
        Ok("on") => true,
        _ => ctx.locations.sandbox.is_none(),
    };
    if !(asked || by_itself)
        || !home.join("config.json").is_file()
        || undone::watch::switched_off(home)
        || undone::watch::running(home)
    {
        return false;
    }
    // Read without opening the history: this runs before every command and
    // every agent hook, and must not wait for whoever is using it.
    if undone::engine::protected_folders(home).is_none_or(|roots| roots.is_empty()) {
        return false;
    }
    undone::watch::start_background(&ctx.locations.launch, home)
}

/// Many files changed or disappeared in one go: say so loudly, with the one
/// command that puts them back.
fn mass_change_alarm(point: &PointInfo) {
    eprintln!();
    eprintln!(
        "!!! MASS CHANGE: {} files changed or deleted at once (save point #{}).",
        point.counts.modified + point.counts.deleted,
        point.id
    );
    eprintln!(
        "!!! If this was not you, put everything back the way it was just before:  undone undo {}",
        point.id - 1
    );
    eprintln!();
    // The terminal bell.
    print!("\x07");
    let _ = std::io::stdout().flush();
}

/// Whether a person can be shown the window and asked for keys.
pub(super) fn at_a_terminal() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// What the window is told when it opens: where it was started, how an
/// agent starts this program, and which agents this computer has. With
/// `setup_at`, the first-time setup opens at that folder in any case.
fn start(ctx: &Context, setup_at: Option<&Path>) -> Result<Start, String> {
    let dir = match setup_at {
        Some(dir) => std::path::absolute(dir).map_err(|error| error.to_string())?,
        None => current_dir()?,
    };
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    Ok(Start {
        dir,
        launch: ctx.locations.launch.clone(),
        found: undone::agents::found_agents(),
        apps: undone::agents::found_apps(),
        plan: undone::ai::plan_found().map(|settings| undone::ai::where_it_runs(&settings)),
        jev_key: undone::ai::key_for(undone::ai::JEV_KEY).is_some(),
        startup: undone::startup::open_question(
            &ctx.locations.home,
            ctx.locations.sandbox.is_some(),
        ),
        setup: setup_at.is_some(),
    })
}

/// The window. With nothing protected yet it begins with the first-time
/// setup; with `setup_at` it begins with it in any case, at that folder.
pub(super) fn window(ctx: &Context, setup_at: Option<&Path>) -> Result<(), String> {
    // Without a terminal the window would draw into nothing and wait for
    // keys that never come: an agent that starts it would hang forever.
    if !at_a_terminal() {
        return Err(
            "the window needs a terminal to draw in. Open one (Windows Terminal, PowerShell, cmd, \
             or any terminal on Linux and macOS) and run `undone` there; in Git Bash on Windows \
             run `winpty undone`.\n\
             Everything in the window is also there as commands: undone tasks, undone diff --task, \
             undone undo --task"
                .into(),
        );
    }
    // Fail early, with a plain message, if the history cannot be opened.
    drop(ctx.open()?);
    let start = start(ctx, setup_at)?;
    undone::tui::run(
        ctx.locations.home.clone(),
        ctx.locations.sandbox.clone(),
        start,
    )
    .map_err(|error| format!("the window failed: {error}"))
}

/// Draws the window into HTML files instead of the terminal. This is how the
/// screenshots and the demo in the README are made.
pub(super) fn snapshot(
    ctx: &Context,
    out: &Path,
    size: &str,
    keys: &str,
    ticks: u64,
    frames: usize,
    setup: bool,
) -> Result<(), String> {
    drop(ctx.open()?);
    let here = current_dir()?;
    let start = start(ctx, setup.then_some(here.as_path()))?;
    let (width, height) = size
        .split_once('x')
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .ok_or("--size must look like 150x46")?;
    let keys = keys
        .replace("\\n", "\n")
        .replace("\\t", "\t")
        .replace("\\e", "\x1b");
    let (home, sandbox) = (ctx.locations.home.clone(), ctx.locations.sandbox.clone());
    let failed = |error: std::io::Error| error.to_string();

    // A name that ends in .txt: the screen as plain text (for checks).
    if out.extension().is_some_and(|ext| ext == "txt") {
        let screen =
            undone::tui::snapshot_text_from(home, sandbox, start, width, height, &keys, ticks);
        return std::fs::write(out, screen).map_err(failed);
    }

    let mut pages = undone::tui::snapshot_frames_from(
        home,
        sandbox,
        start,
        width,
        height,
        &keys,
        ticks,
        frames.max(1),
    );
    if frames > 1 {
        // An animation: out-000.html, out-001.html, ...
        let stem = out.with_extension("");
        for (number, html) in pages.into_iter().enumerate() {
            std::fs::write(format!("{}-{number:03}.html", stem.display()), html).map_err(failed)?;
        }
    } else if let Some(html) = pages.pop() {
        std::fs::write(out, html).map_err(failed)?;
    }
    Ok(())
}

pub(super) fn web(ctx: &Context, port: u16, open: bool) -> Result<(), String> {
    let server = undone::web::bind(port).map_err(text)?;
    let url = server.url();
    println!("Timeline: {url}  (only this computer can open it; stop with Ctrl+C)");
    if open {
        open_browser(&url);
    }
    server.serve(&ctx.opener()).map_err(text)
}

fn open_browser(url: &str) {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", ""]);
        command
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    let _ = command.arg(url).spawn();
}
