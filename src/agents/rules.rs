//! For every agent that has no hooks we can write (Grok, Cursor, Aider,
//! Copilot, ...): the rules that teach it to use Undone from the command
//! line, kept in the project's AGENTS.md, and the setting for apps that
//! take MCP servers.
//!
//! AGENTS.md is the file that most coding agents read by themselves. Our
//! rules sit between two marker lines, so `disconnect` can take out exactly
//! what `connect` put in and leave the rest of the file as it was.

use super::Launch;
use crate::engine::{Error, Result, display_path};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{fs, io};

pub const RULES_FILE: &str = "AGENTS.md";
const START: &str = "<!-- undone: start -->";
const END: &str = "<!-- undone: end -->";

/// The rules, in Markdown. Every command is written out in full, with the
/// program's own path, so they work even when `undone` is not on the PATH,
/// and with the project folder (`-C`), so they work when the agent runs in
/// another folder (an app started in the home folder, say).
pub fn rules(launch: &Launch, dir: &Path) -> String {
    let dir = display_path(&dir.to_string_lossy()).replace('\\', "/");
    let dir = if dir.contains(' ') {
        format!("\"{dir}\"")
    } else {
        dir
    };
    let run = |rest: &str| launch.command_line(&format!("-C {dir} {rest}"));
    format!(
        "## Undo for this project (Undone)\n\
         \n\
         Undone records save points of this project, so every change can be put back exactly. \
         Use it instead of making backups or repairing files by hand. \
         The commands below name this project (`-C`): run them as they are, from whatever folder you are in.\n\
         \n\
         If Undone told you at the start of this session that it records your work by itself, skip the first two commands: they are for agents it cannot hear from.\n\
         \n\
         - When you start on a new request from the user, first run: `{task}`\n\
         - Before a large or risky change: `{mark}`\n\
         - Before you say you are done, look at what you changed: `{diff}`. \
         If the user has set up the on-task check, `{ontask}` tells you which of your changes they did not ask for.\n\
         - When the user asks you to undo your work (\"undo that\", \"bring it back\"): `{undo}`. \
         It puts every file back in one go, so do not repair files by hand and do not run it twice. \
         `{redo}` takes the undo back.\n\
         - Only some files: add `--path <file>` to the undo. Every save point: `{log}`. \
         Add `--json` to any command for output made for programs.\n\
         - Undone's AI checks may need an API key. Never ask the user for one and never put one in a file \
         or a command: tell them to run `{key}` in their own terminal, where it is typed unseen.\n",
        task = run("task \"<the request, in the user's words>\" --agent <your name>"),
        mark = run("mark -m \"<what you are about to do>\" --agent <your name>"),
        diff = run("diff --task"),
        ontask = run("ontask"),
        undo = run("undo --task"),
        redo = run("redo"),
        log = run("log"),
        key = run("ai setup jev"),
    )
}

/// The setting that gives an app the Undone tools over MCP, for the
/// project in `dir`. Most apps (Cursor, Windsurf, Claude Desktop, ...) read
/// it in this form; some name the outer key differently (VS Code:
/// `servers`).
pub fn mcp_setting(launch: &Launch, dir: &Path) -> Value {
    let dir = display_path(&dir.to_string_lossy());
    let mut args = launch.args.clone();
    args.extend(["mcp".to_string(), "--dir".to_string(), dir]);
    json!({ "mcpServers": { "undone": { "command": launch.exe, "args": args } } })
}

fn newline_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Takes our block out of the text. Everything else stays as it was.
fn strip_rules(text: &str) -> (String, bool) {
    let newline = newline_of(text);
    let mut out = Vec::new();
    let (mut inside, mut found) = (false, false);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with(START) {
            (inside, found) = (true, true);
        } else if inside && trimmed.starts_with(END) {
            inside = false;
        } else if !inside {
            out.push(line);
        }
    }
    while out.last().is_some_and(|line| line.trim().is_empty()) {
        out.pop();
    }
    let mut text = out.join(newline);
    if !text.is_empty() {
        text.push_str(newline);
    }
    (text, found)
}

fn read(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(Error(format!(
            "{}: {error}",
            display_path(&path.to_string_lossy())
        ))),
    }
}

/// Writes (or renews) our block, holding `body`, at the end of the file.
fn write_block(path: &Path, body: &str) -> Result<()> {
    let (mut text, _) = strip_rules(&read(path)?);
    let newline = if text.is_empty() {
        "\n"
    } else {
        newline_of(&text)
    };
    if !text.is_empty() {
        text.push_str(newline);
    }
    text.push_str(START);
    text.push_str(newline);
    text.push_str(&body.replace('\n', newline));
    text.push_str(END);
    text.push_str(newline);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, text)?;
    Ok(())
}

/// Takes our block out of the file. A file that held nothing else is
/// removed.
fn remove_block(path: &Path) -> Result<bool> {
    let (text, found) = strip_rules(&read(path)?);
    if !found {
        return Ok(false);
    }
    if text.trim().is_empty() {
        fs::remove_file(path)?;
    } else {
        fs::write(path, text)?;
    }
    Ok(true)
}

/// Writes (or renews) our rules at the end of AGENTS.md in `dir`.
pub fn add_rules(dir: &Path, launch: &Launch) -> Result<PathBuf> {
    let path = dir.join(RULES_FILE);
    write_block(&path, &rules(launch, dir))?;
    Ok(path)
}

/// Takes our rules out of AGENTS.md in `dir`. A file that held nothing
/// else is removed.
pub fn remove_rules(dir: &Path) -> Result<bool> {
    remove_block(&dir.join(RULES_FILE))
}

/// The rules for an agent wherever it is started. They go into the agent's
/// own instructions (Codex: `~/.codex/AGENTS.md`, read in every folder), for
/// an agent whose hooks do not run yet: it is told which folders are
/// protected, what to run before it changes one, and how to undo.
pub fn rules_everywhere(launch: &Launch, dirs: &[PathBuf], agent: &str) -> String {
    let folders: String = dirs
        .iter()
        .map(|dir| {
            format!(
                "- {}\n",
                display_path(&dir.to_string_lossy()).replace('\\', "/")
            )
        })
        .collect();
    let run = |rest: &str| launch.command_line(&format!("-C \"<that folder>\" {rest}"));
    format!(
        "## Undo for the projects on this computer (Undone)\n\
         \n\
         Undone keeps every version of the files in these folders, so every change can be put back exactly:\n\
         \n\
         {folders}\
         \n\
         When a request has you change files in one of them, from whatever folder you run:\n\
         \n\
         - Before your first change there, run once: `{task}`\n\
         - When the user asks you to undo your work there (\"undo that\", \"bring it back\"): `{undo}`. \
         It puts every file back in one go, so do not repair files by hand and do not run it twice. \
         `{redo}` takes the undo back.\n\
         \n\
         If Undone told you at the start of this session that it records your work by itself, skip the first command. \
         For work in any other folder none of this applies.\n",
        task = run(&format!(
            "task \"<the request, in the user's words>\" --agent {agent}"
        )),
        undo = run("undo --task"),
        redo = run("redo"),
    )
}

/// True when the file holds our block.
pub fn has_rules(path: &Path) -> bool {
    read(path).is_ok_and(|text| strip_rules(&text).1)
}

/// Writes (or renews) the rules for every folder in the agent's own
/// instructions file. With no protected folder there is nothing to say:
/// the block goes.
pub fn add_rules_everywhere(
    path: &Path,
    launch: &Launch,
    dirs: &[PathBuf],
    agent: &str,
) -> Result<()> {
    if dirs.is_empty() {
        remove_block(path)?;
        return Ok(());
    }
    write_block(path, &rules_everywhere(launch, dirs, agent))
}

/// Takes the rules for every folder out again.
pub fn remove_rules_everywhere(path: &Path) -> Result<bool> {
    remove_block(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_comes_out_exactly() {
        let mine = "# Notes\r\n\r\nUse tabs.\r\n";
        let with = format!("{mine}\r\n{START}\r\nrules\r\n{END}\r\n");
        let (text, found) = strip_rules(&with);
        assert!(found);
        assert_eq!(text, mine);
        let (text, found) = strip_rules(mine);
        assert!(!found);
        assert_eq!(text, mine);
    }
}
