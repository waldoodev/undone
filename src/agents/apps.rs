//! Apps that take tools over MCP but have no hooks of our kind: Cursor,
//! VS Code (GitHub Copilot) and the Claude desktop app. They get the Undone
//! tools; Cursor and Copilot also read the rules in AGENTS.md, which tell
//! them when to take a save point.
//!
//! The Codex app needs nothing of its own: it reads the same project
//! settings as the Codex CLI. Claude Code in the desktop app and in an
//! editor is still Claude Code.

use super::Launch;
use crate::engine::{Error, History, Result, display_path};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum App {
    Cursor,
    VsCode,
    ClaudeDesktop,
}

pub const ALL_APPS: [App; 3] = [App::Cursor, App::VsCode, App::ClaudeDesktop];

impl App {
    pub fn parse(name: &str) -> Option<App> {
        match name.to_ascii_lowercase().as_str() {
            "cursor" => Some(App::Cursor),
            "vscode" | "vs-code" | "code" | "copilot" | "github-copilot" => Some(App::VsCode),
            "claude-desktop" | "claude-app" | "desktop" => Some(App::ClaudeDesktop),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            App::Cursor => "Cursor",
            App::VsCode => "VS Code (Copilot)",
            App::ClaudeDesktop => "Claude desktop app",
        }
    }

    /// True for the apps that read AGENTS.md: they also get the rules.
    pub fn reads_rules(self) -> bool {
        matches!(self, App::Cursor | App::VsCode)
    }

    /// True when the setting lives in the app, not in the project: it is
    /// changed only when asked for by name.
    pub fn global(self) -> bool {
        self == App::ClaudeDesktop
    }

    /// The file that gets the Undone tools.
    pub fn settings_file(self, dir: &Path) -> Option<PathBuf> {
        match self {
            App::Cursor => Some(dir.join(".cursor").join("mcp.json")),
            App::VsCode => Some(dir.join(".vscode").join("mcp.json")),
            App::ClaudeDesktop => {
                claude_desktop_dir().map(|dir| dir.join("claude_desktop_config.json"))
            }
        }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Where the Claude desktop app keeps its settings. `UNDONE_CLAUDE_DESKTOP_DIR`
/// points somewhere else (the tests use it).
fn claude_desktop_dir() -> Option<PathBuf> {
    if let Some(dir) = env_path("UNDONE_CLAUDE_DESKTOP_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        env_path("APPDATA").map(|dir| dir.join("Claude"))
    } else if cfg!(target_os = "macos") {
        env_path("HOME").map(|dir| dir.join("Library/Application Support/Claude"))
    } else {
        env_path("XDG_CONFIG_HOME")
            .or_else(|| env_path("HOME").map(|home| home.join(".config")))
            .map(|dir| dir.join("Claude"))
    }
}

/// The apps that seem to be on this computer.
pub fn found_apps() -> Vec<App> {
    let home = env_path("USERPROFILE").or_else(|| env_path("HOME"));
    let in_home = |name: &str| home.as_ref().is_some_and(|home| home.join(name).is_dir());
    ALL_APPS
        .into_iter()
        .filter(|app| match app {
            App::Cursor => in_home(".cursor") || crate::ai::find_program("cursor").is_some(),
            App::VsCode => in_home(".vscode") || crate::ai::find_program("code").is_some(),
            App::ClaudeDesktop => claude_desktop_dir().is_some_and(|dir| dir.is_dir()),
        })
        .collect()
}

fn read_object(path: &Path) -> Result<Map<String, Value>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => {
            return Err(Error(format!(
                "{}: {error}",
                display_path(&path.to_string_lossy())
            )));
        }
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(Error(format!(
            "{} is not a valid JSON settings file; it was left untouched",
            display_path(&path.to_string_lossy())
        ))),
    }
}

fn write_object(path: &Path, object: &Map<String, Value>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(object)?;
    text.push('\n');
    let tmp = path.with_extension("undone-tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// The name of our entry. In the Claude desktop app one entry serves one
/// project, so the project's folder name is part of it.
fn entry_name(app: App, dir: &Path) -> String {
    match app {
        App::ClaudeDesktop => {
            let folder: String = dir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .collect();
            format!("undone-{folder}")
        }
        _ => "undone".to_string(),
    }
}

/// The object that holds the servers, by the app's own name for it.
fn servers_key(app: App) -> &'static str {
    match app {
        App::VsCode => "servers",
        _ => "mcpServers",
    }
}

/// Gives the app the Undone tools for the project in `dir`. Returns the
/// file that was written.
pub fn add_app(history: &History, app: App, dir: &Path, launch: &Launch) -> Result<PathBuf> {
    let path = app.settings_file(dir).ok_or_else(|| {
        Error(format!(
            "cannot find where the {} keeps its settings",
            app.title()
        ))
    })?;
    // A locked development build writes nothing outside its sandbox.
    history.check_allowed(&path)?;
    let mut object = read_object(&path)?;
    let servers = object.entry(servers_key(app)).or_insert_with(|| json!({}));
    let servers = servers.as_object_mut().ok_or_else(|| {
        Error(format!(
            "\"{}\" in {} is not a JSON object; it was left untouched",
            servers_key(app),
            display_path(&path.to_string_lossy())
        ))
    })?;
    let folder = display_path(&dir.to_string_lossy());
    // Started by the app, not in the project: the folder is named.
    let args = launch.args_with(&["mcp", "--dir", &folder]);
    let mut server = json!({ "command": launch.exe, "args": args });
    if app == App::VsCode {
        server["type"] = "stdio".into();
    }
    servers.insert(entry_name(app, dir), server);
    write_object(&path, &object)?;
    Ok(path)
}

/// Whether the app has our entry for the project in `dir`.
pub fn app_connected(app: App, dir: &Path) -> bool {
    app.settings_file(dir)
        .filter(|path| path.is_file())
        .and_then(|path| read_object(&path).ok())
        .and_then(|object| {
            object
                .get(servers_key(app))
                .and_then(Value::as_object)
                .map(|servers| servers.contains_key(&entry_name(app, dir)))
        })
        .unwrap_or(false)
}

/// Takes our entry for the project in `dir` back out. True if there was one.
pub fn remove_app(history: &History, app: App, dir: &Path) -> Result<Option<PathBuf>> {
    let Some(path) = app.settings_file(dir) else {
        return Ok(None);
    };
    if !path.is_file() || history.check_allowed(&path).is_err() {
        return Ok(None);
    }
    let mut object = read_object(&path)?;
    let removed = object
        .get_mut(servers_key(app))
        .and_then(Value::as_object_mut)
        .is_some_and(|servers| servers.shift_remove(&entry_name(app, dir)).is_some());
    if removed {
        write_object(&path, &object)?;
        return Ok(Some(path));
    }
    Ok(None)
}
