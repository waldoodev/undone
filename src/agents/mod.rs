//! Everything that ties Undone to AI coding agents: the hook entry point the
//! agent calls by itself, and writing each agent's configuration.
//!
//! With hooks: Claude Code, OpenAI Codex CLI, Gemini CLI. Each one calls
//! `undone hook <agent>` at the same moments (session start, new prompt,
//! before a shell command, after a file edit, end of the task) and gets the
//! Undone tools through MCP. Every other agent that can run commands gets
//! rules in AGENTS.md that tell it which commands to run (see `rules`).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

mod apps;
mod connect;
mod guard;
mod hooks;
mod rules;

pub use apps::{ALL_APPS, App, app_connected, found_apps};
pub use connect::{
    connect, connect_everywhere, connect_rules, connected_everywhere, disconnect,
    disconnect_everywhere, set_up, set_up_each, sync_everywhere,
};
pub use guard::{GuardJob, guard_check, guard_check_in};
pub use hooks::{HookDone, format_note, handle_hook, hook_event, hook_quick, last_heard};
pub use rules::{RULES_FILE, mcp_setting, rules};

/// How an agent starts this program: the executable, and the options that
/// must come before the command (sandbox and history location).
#[derive(Clone, Debug)]
pub struct Launch {
    pub exe: String,
    pub args: Vec<String>,
}

impl Launch {
    /// A command line a person, an agent or a shell can run.
    pub fn command_line(&self, rest: &str) -> String {
        let quote = |text: &str| {
            let text = text.replace('\\', "/");
            if text.contains(' ') {
                format!("\"{text}\"")
            } else {
                text
            }
        };
        // The program comes first on the line, and PowerShell does not run
        // a line that begins with a quoted path (it takes it for a text).
        // So a path with a space in it (a Windows user called "Ann Lee")
        // is written in the short form Windows keeps for it, when it has
        // one: that runs in PowerShell, cmd and bash alike.
        let exe = match short_path(&self.exe) {
            Some(short) if self.exe.contains(' ') => short,
            _ => self.exe.clone(),
        };
        let mut parts = vec![quote(&exe)];
        parts.extend(self.args.iter().map(|arg| quote(arg)));
        parts.push(rest.to_string());
        parts.join(" ")
    }

    fn args_with(&self, rest: &[&str]) -> Vec<Value> {
        self.args
            .iter()
            .map(String::as_str)
            .chain(rest.iter().copied())
            .map(Value::from)
            .collect()
    }
}

/// The short form Windows keeps for a path with long names in it
/// (`C:\Users\ANNLEE~1\...`), when there is one without a space.
#[cfg(windows)]
fn short_path(path: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, size: u32) -> u32;
    }
    let long: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain([0])
        .collect();
    let mut short = vec![0u16; 1024];
    // SAFETY: `long` ends with a zero, and `short` is as long as it is said to be.
    let len = unsafe { GetShortPathNameW(long.as_ptr(), short.as_mut_ptr(), short.len() as u32) }
        as usize;
    if len == 0 || len >= short.len() {
        return None;
    }
    let short = String::from_utf16(&short[..len]).ok()?;
    (!short.contains(' ')).then_some(short)
}

#[cfg(not(windows))]
fn short_path(_path: &str) -> Option<String> {
    None
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
}

pub const ALL_AGENTS: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Gemini];

impl Agent {
    pub fn parse(name: &str) -> Option<Agent> {
        match name.to_ascii_lowercase().as_str() {
            "claude" | "claude-code" | "claudecode" => Some(Agent::Claude),
            "codex" | "codex-cli" | "openai-codex" => Some(Agent::Codex),
            "gemini" | "gemini-cli" => Some(Agent::Gemini),
            _ => None,
        }
    }

    /// The name an agent gave for itself (`--agent`), written the way the
    /// history writes it: "Codex", "codex-cli" and "codex" are one agent,
    /// "Claude Code" is "claude-code". A name that is not known stays as
    /// it is.
    pub fn written(name: &str) -> String {
        let plain = name.trim().to_ascii_lowercase().replace([' ', '_'], "-");
        match Agent::parse(&plain) {
            Some(agent) => agent.id().to_string(),
            None => name.trim().to_string(),
        }
    }

    /// The name used in the history and in `undone hook <name>`.
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude-code",
            Agent::Codex => "codex",
            Agent::Gemini => "gemini-cli",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Gemini => "Gemini CLI",
        }
    }

    /// The command that starts the agent.
    fn program(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Gemini => "gemini",
        }
    }

    /// The folder in the user's home that shows the agent is installed.
    fn home_dir(self) -> &'static str {
        match self {
            Agent::Claude => ".claude",
            Agent::Codex => ".codex",
            Agent::Gemini => ".gemini",
        }
    }

    /// The moments the agent calls us at, and which tools they apply to.
    fn events(self) -> &'static [(&'static str, Option<&'static str>)] {
        match self {
            // Before an edit too: an agent started outside the project
            // begins its task there right before its first change.
            Agent::Claude => &[
                ("SessionStart", None),
                ("UserPromptSubmit", None),
                (
                    "PreToolUse",
                    Some("Bash|PowerShell|Write|Edit|MultiEdit|NotebookEdit"),
                ),
                ("PostToolUse", Some("Write|Edit|MultiEdit|NotebookEdit")),
                ("Stop", None),
            ],
            Agent::Codex => &[
                ("SessionStart", None),
                ("UserPromptSubmit", None),
                ("PreToolUse", Some("Bash|apply_patch|Edit|Write")),
                ("PostToolUse", Some("apply_patch|Edit|Write")),
                ("Stop", None),
            ],
            Agent::Gemini => &[
                ("SessionStart", None),
                ("BeforeAgent", None),
                ("BeforeTool", Some("run_shell_command|write_file|replace")),
                ("AfterTool", Some("write_file|replace")),
                ("AfterAgent", None),
            ],
        }
    }

    /// The agent's own settings file, the one for every folder: hooks in it
    /// run wherever the agent is started.
    fn user_hooks_file(self, home: &Path) -> PathBuf {
        match self {
            Agent::Claude => home.join(".claude").join("settings.json"),
            Agent::Codex => home.join(".codex").join("hooks.json"),
            Agent::Gemini => home.join(".gemini").join("settings.json"),
        }
    }

    /// The agent's own instructions file, read in every folder, for agents
    /// whose hooks do not run by themselves: Codex runs a hook only after
    /// the person approved it, and reads `~/.codex/AGENTS.md` everywhere.
    fn user_rules_file(self, home: &Path) -> Option<PathBuf> {
        match self {
            Agent::Codex => Some(home.join(".codex").join(rules::RULES_FILE)),
            Agent::Claude | Agent::Gemini => None,
        }
    }

    /// The project file that holds the agent's hooks.
    fn hooks_file(self, dir: &Path) -> PathBuf {
        match self {
            Agent::Claude => dir.join(".claude").join("settings.local.json"),
            Agent::Codex => dir.join(".codex").join("hooks.json"),
            Agent::Gemini => dir.join(".gemini").join("settings.json"),
        }
    }

    /// One hook entry in the agent's own format.
    fn handler(self, launch: &Launch) -> Value {
        match self {
            // Claude Code starts the program directly, without a shell.
            Agent::Claude => {
                json!({ "type": "command", "command": launch.exe, "args": launch.args_with(&["hook", self.id()]), "timeout": 120 })
            }
            Agent::Codex => {
                json!({ "type": "command", "command": launch.command_line(&format!("hook {}", self.id())), "timeout": 120 })
            }
            Agent::Gemini => {
                json!({ "type": "command", "name": "undone", "command": launch.command_line(&format!("hook {}", self.id())), "timeout": 120000 })
            }
        }
    }
}

/// The agents that seem to be installed for this user: their settings
/// folder exists, or their program is on the PATH.
pub fn found_agents() -> Vec<Agent> {
    let home = ["UNDONE_AGENT_HOME", "USERPROFILE", "HOME"]
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from);
    ALL_AGENTS
        .into_iter()
        .filter(|agent| {
            home.as_ref()
                .is_some_and(|home| home.join(agent.home_dir()).is_dir())
                || on_path(agent.program())
        })
        .collect()
}

/// What `connect` connects when no agent is named: the agents found, and
/// Claude Code in any case.
pub fn installed_agents() -> Vec<Agent> {
    let found = found_agents();
    ALL_AGENTS
        .into_iter()
        .filter(|agent| *agent == Agent::Claude || found.contains(agent))
        .collect()
}

fn on_path(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    std::env::split_paths(&path).any(|dir| {
        endings
            .iter()
            .any(|ending| dir.join(format!("{program}{ending}")).is_file())
    })
}

/// The first line of `text`, cut to `max` characters.
pub fn short(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if line.chars().count() <= max {
        line.to_string()
    } else {
        format!("{}…", line.chars().take(max).collect::<String>())
    }
}

fn text_of<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    path.iter()
        .try_fold(value, |value, key| value.get(key))?
        .as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The program comes first on a command line an agent runs. With a
    /// space in its path (a Windows user called "Ann Lee") it is still one
    /// word that names the file, and it has quotes around it only when
    /// there is no way without: PowerShell does not run a line that begins
    /// with a quoted path.
    #[test]
    fn a_program_path_with_a_space_is_still_one_word() {
        let dir = std::env::temp_dir().join(format!("undone test {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("undone.exe");
        std::fs::write(&exe, "").unwrap();
        let launch = Launch {
            exe: exe.to_string_lossy().into_owned(),
            args: Vec::new(),
        };
        let line = launch.command_line("hook codex");
        let program = line.strip_suffix(" hook codex").unwrap();
        let plain = program.trim_matches('"');
        assert!(Path::new(plain).is_file(), "{line}");
        assert_eq!(program.starts_with('"'), plain.contains(' '), "{line}");
        // Where Windows keeps short names, the quotes are not needed.
        if cfg!(windows) && short_path(&launch.exe).is_some() {
            assert!(!program.starts_with('"'), "{line}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
