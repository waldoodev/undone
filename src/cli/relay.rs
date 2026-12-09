//! A way in for agents that run their commands in a sandbox.
//!
//! Some agents (Codex does) run every command in a sandbox that may only
//! write inside the project. Undone's history is kept outside it, so
//! `undone task`, `undone undo --task` and the like would fail there with
//! "access is denied", and the agent's work would be recorded as if the
//! person had done it.
//!
//! So a command that finds the history shut asks for it to be run on its
//! behalf: it leaves the request as a small file in the project (which the
//! sandbox may write), the background watcher (which runs outside the
//! sandbox, as the person) runs the same command and leaves the answer
//! next to it. Only commands that work on the project's own history and
//! files are passed on; the folder's name keeps it out of the history.

use super::args::{Cli, Command};
use super::paths::Locations;
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use undone::engine::{display_path, now_ms, protected_folders, root_of};

/// In the protected folder. The `.undone-tmp-` start keeps it out of every
/// save point.
const DIR: &str = ".undone-tmp-relay";
/// How long a command waits for its answer.
const WAIT: Duration = Duration::from_secs(60);
/// Requests and answers nobody came for are thrown away after this long.
const STALE: Duration = Duration::from_secs(300);
/// Set for the command that is run on someone's behalf: it never asks again.
const RELAYED: &str = "UNDONE_RELAYED";

#[derive(Serialize, Deserialize)]
struct Ask {
    /// The command line as it was typed, without the program's name.
    args: Vec<String>,
    /// The folder it was typed in.
    cwd: String,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    code: i32,
    stdout: String,
    stderr: String,
}

/// The commands that are passed on: those that record or put back work in
/// the project and those that only read. Nothing that changes what is
/// protected, deletes history, or sets up a key.
pub(super) fn passes(command: &Command) -> bool {
    matches!(
        command,
        Command::Task { .. }
            | Command::Mark { .. }
            | Command::Diff { .. }
            | Command::Log { .. }
            | Command::Tasks { .. }
            | Command::History { .. }
            | Command::Status
            | Command::Undo { .. }
            | Command::Redo
    )
}

/// True when there is a history in `home` that this run may not write
/// (it runs in an agent's sandbox).
pub(super) fn shut_out(home: &Path) -> bool {
    if std::env::var_os(RELAYED).is_some() {
        return false;
    }
    let denied = |error: &std::io::Error| error.kind() == std::io::ErrorKind::PermissionDenied;
    match fs::metadata(home.join("config.json")) {
        // Some sandboxes may not even look into the history's folder
        // (Codex's on Windows).
        Err(error) if denied(&error) => return true,
        // No history here at all.
        Err(_) => return false,
        Ok(_) => {}
    }
    if pretended().is_some() {
        return true;
    }
    matches!(
        fs::OpenOptions::new().write(true).open(home.join("lock")),
        Err(error) if denied(&error)
    )
}

/// `UNDONE_SHUT_OUT`: for trying this out without a sandbox (the tests do).
/// Any value: the history may be read, not written. `blind`: not even read.
fn pretended() -> Option<String> {
    std::env::var("UNDONE_SHUT_OUT").ok()
}

fn write_whole(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    let tmp = path.with_extension("part");
    fs::write(&tmp, serde_json::to_vec(value).unwrap_or_default())?;
    fs::rename(&tmp, path)
}

/// Asks for this very command to be run outside the sandbox, waits for the
/// answer and gives it as its own. `started_in`: the folder the command
/// was typed in (before any `-C`).
pub(super) fn ask(locations: &Locations, started_in: Option<PathBuf>) -> ExitCode {
    let here = std::env::current_dir().unwrap_or_default();
    let roots = match pretended().as_deref() {
        Some("blind") => None,
        _ => protected_folders(&locations.home),
    };
    let dir = match &roots {
        Some(roots) => match root_of(roots, &here) {
            Some(root) => Path::new(&root.path).join(DIR),
            None => {
                eprintln!(
                    "undone: {} is not a protected project. Name the project you work in with -C, from any folder:",
                    display_path(&here.to_string_lossy())
                );
                for root in roots.iter().take(12) {
                    eprintln!("    undone -C \"{}\" ...", display_path(&root.path));
                }
                return ExitCode::from(1);
            }
        },
        // The history may not even be looked at from here, so nobody can
        // say which folders are protected. The request is left right here:
        // inside a protected project, the watcher sees it appear.
        None => here.join(DIR),
    };
    let id = format!("{}-{}", std::process::id(), now_ms());
    let request = dir.join(format!("ask-{id}.json"));
    let answer = dir.join(format!("answer-{id}.json"));
    let ask = Ask {
        args: std::env::args().skip(1).collect(),
        cwd: started_in
            .unwrap_or_else(|| here.clone())
            .to_string_lossy()
            .into_owned(),
    };
    if let Err(error) = fs::create_dir_all(&dir).and_then(|_| write_whole(&request, &ask)) {
        eprintln!(
            "undone: this command runs where it may not write Undone's history, nor the project ({error}). \
             Ask the person to run it in their own terminal."
        );
        return ExitCode::from(1);
    }
    // `UNDONE_RELAY_WAIT_MS`: another patience (the tests have less).
    let wait = std::env::var("UNDONE_RELAY_WAIT_MS")
        .ok()
        .and_then(|text| text.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(WAIT);
    let asked = Instant::now();
    while asked.elapsed() < wait {
        if let Ok(bytes) = fs::read(&answer)
            && let Ok(reply) = serde_json::from_slice::<Answer>(&bytes)
        {
            let _ = fs::remove_file(&answer);
            let _ = fs::remove_dir(&dir);
            print!("{}", reply.stdout);
            eprint!("{}", reply.stderr);
            return ExitCode::from(reply.code.clamp(0, 255) as u8);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = fs::remove_file(&request);
    let _ = fs::remove_dir(&dir);
    if roots.is_none() {
        eprintln!(
            "undone: this command runs in a sandbox that may not use Undone's history, and nothing outside the sandbox answered for it. \
             Either {} is not inside a project Undone protects (then name the project: undone -C \"<project folder>\" ...), \
             or Undone's background watcher is not running. Do not try again and do not look for another way. \
             Tell the person: `undone watch on`, typed in their own terminal, starts the watcher; `undone status` lists the protected projects; \
             `undone startup on` makes the watcher start at every sign-in, if they want that. \
             Their files are safe either way.",
            display_path(&here.to_string_lossy())
        );
        return ExitCode::from(1);
    }
    eprintln!(
        "undone: this command runs in a sandbox that may not write Undone's history, and nothing outside the sandbox answered for it. \
         Do not try again and do not look for another way. Tell the person: Undone's background watcher is not running; \
         `undone watch on`, typed in their own terminal, starts it, and `undone startup on` makes it start at every sign-in, if they want that. \
         Their files are safe either way: every version is still on their disk."
    );
    ExitCode::from(1)
}

/// Runs what was asked for in the protected folders (see `ask`) and leaves
/// the answers. Called by the background watcher, a few times a second.
pub(super) fn serve(locations: &Locations) {
    /// Request folders deeper inside a project, which the watcher saw
    /// appear (a command that could not ask which folders are protected
    /// leaves its request where it was typed). Kept while they exist.
    static DEEPER: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

    let Some(roots) = protected_folders(&locations.home) else {
        return;
    };
    let mut places: Vec<(PathBuf, PathBuf)> = roots
        .iter()
        .map(|root| (PathBuf::from(&root.path), Path::new(&root.path).join(DIR)))
        .collect();
    if let Ok(mut deeper) = DEEPER.lock() {
        deeper.extend(
            undone::watch::take_own_seen()
                .into_iter()
                .filter(|dir| dir.file_name().is_some_and(|name| name == DIR)),
        );
        deeper.retain(|dir| dir.is_dir());
        for dir in deeper.iter() {
            // Only ever inside a protected folder.
            if let Some(root) = root_of(&roots, dir)
                && !places.iter().any(|(_, place)| place == dir)
            {
                places.push((PathBuf::from(&root.path), dir.clone()));
            }
        }
    }
    for (root_dir, dir) in places {
        // Nearly always: no such folder.
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.elapsed().ok())
                .is_some_and(|age| age > STALE);
            let id = name
                .strip_prefix("ask-")
                .and_then(|name| name.strip_suffix(".json"));
            let Some(id) = id else {
                if old {
                    let _ = fs::remove_file(&path);
                }
                continue;
            };
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            // Taken away first: a request is never run twice.
            if fs::remove_file(&path).is_err() || old {
                continue;
            }
            let reply = match serde_json::from_slice::<Ask>(&bytes) {
                Ok(ask) => run(locations, &ask, &root_dir),
                Err(error) => refuse(&format!("the request could not be read: {error}")),
            };
            let _ = write_whole(&dir.join(format!("answer-{id}.json")), &reply);
        }
        // Goes only when it is empty.
        let _ = fs::remove_dir(&dir);
    }
}

fn refuse(why: &str) -> Answer {
    Answer {
        code: 1,
        stdout: String::new(),
        stderr: format!("undone: {why}\n"),
    }
}

fn same_folder(one: &Path, other: &Path) -> bool {
    let plain = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    plain(one) == plain(other)
}

/// Runs one request: this program again with the same words, outside the
/// sandbox, for this history only.
fn run(locations: &Locations, ask: &Ask, root: &Path) -> Answer {
    let words = std::iter::once("undone".to_string()).chain(ask.args.iter().cloned());
    let cli = match Cli::try_parse_from(words) {
        Ok(cli) => cli,
        Err(error) => return refuse(&format!("the request is not a command: {error}")),
    };
    let allowed = cli.command.as_ref().is_some_and(passes);
    if !allowed {
        return refuse(
            "this command is not run on behalf of a sandbox. Ask the person to run it in their own terminal",
        );
    }
    let other_history = cli
        .home
        .as_ref()
        .is_some_and(|home| !same_folder(home, &locations.home))
        || match (&cli.sandbox, &locations.sandbox) {
            (Some(theirs), Some(ours)) => !same_folder(theirs, ours),
            (Some(_), None) => true,
            _ => false,
        };
    if other_history {
        return refuse("the request names another history than the one that is watched here");
    }
    let Ok(exe) = std::env::current_exe() else {
        return refuse("cannot find this program's own path");
    };
    let cwd = Path::new(&ask.cwd);
    let mut command = std::process::Command::new(exe);
    command
        .args(&ask.args)
        .current_dir(if cwd.is_dir() { cwd } else { root })
        .env(RELAYED, "1")
        .env("UNDONE_WATCH", "off")
        .env("UNDONE_HOME", &locations.home)
        .stdin(std::process::Stdio::null());
    match &locations.sandbox {
        Some(sandbox) => command.env("UNDONE_SANDBOX", sandbox),
        None => command.env_remove("UNDONE_SANDBOX"),
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The watcher has no console: without this, Windows would open one
        // (a window flashing up) for every command it runs.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    match command.output() {
        Ok(output) => Answer {
            code: output.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Err(error) => refuse(&format!("the command could not be started: {error}")),
    }
}
