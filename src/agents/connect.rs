//! `undone connect` and `disconnect`: writing our hooks and our tool server
//! into each agent's own settings files, and taking them out again.

use super::apps::{ALL_APPS, App, add_app, remove_app};
use super::{ALL_AGENTS, Agent, Launch, rules, text_of};
use crate::engine::{Error, History, Result, display_path};
use crate::model::PointKind;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::{fs, io};

fn shown(path: &Path) -> String {
    display_path(&path.to_string_lossy())
}

fn read_object(path: &Path) -> Result<Map<String, Value>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(Error(format!("{}: {error}", shown(path)))),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(Error(format!(
            "{} is not a valid JSON settings file; it was left untouched",
            shown(path)
        ))),
    }
}

fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("undone-tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn write_object(path: &Path, object: &Map<String, Value>) -> Result<()> {
    let mut text = serde_json::to_string_pretty(object)?;
    text.push('\n');
    write_text(path, &text)
}

/// True for a hook entry that an earlier `connect` wrote.
fn is_ours(handler: &Value) -> bool {
    let command = text_of(handler, &["command"]).unwrap_or("");
    match handler.get("args").and_then(Value::as_array) {
        Some(args) => {
            let name = command
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            (name == "undone" || name == "undone.exe")
                && args.iter().any(|arg| arg.as_str() == Some("hook"))
        }
        None => {
            let lower = command.to_ascii_lowercase();
            lower.contains("undone") && lower.split_whitespace().any(|word| word == "hook")
        }
    }
}

/// Takes our hook entries out of an agent's settings. Everything else stays.
pub fn remove_hooks(settings: &mut Map<String, Value>) -> bool {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut removed = false;
    for groups in hooks.values_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let mut touched = false;
        for group in groups.iter_mut() {
            if let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                let before = handlers.len();
                handlers.retain(|handler| !is_ours(handler));
                touched |= handlers.len() != before;
            }
        }
        if touched {
            groups.retain(|group| {
                group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .is_none_or(|handlers| !handlers.is_empty())
            });
            removed = true;
        }
    }
    if removed {
        hooks.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
        if hooks.is_empty() {
            settings.shift_remove("hooks");
        }
    }
    removed
}

/// Adds our hook entries to an agent's settings, next to whatever is there.
pub fn add_hooks(settings: &mut Map<String, Value>, launch: &Launch, agent: Agent) -> Result<()> {
    let handler = agent.handler(launch);
    let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().ok_or_else(|| {
        Error("the \"hooks\" setting is not a JSON object; it was left untouched".into())
    })?;
    for (event, matcher) in agent.events() {
        let groups = hooks.entry(*event).or_insert_with(|| json!([]));
        let groups = groups.as_array_mut().ok_or_else(|| {
            Error(format!(
                "the \"{event}\" hooks setting is not a list; it was left untouched"
            ))
        })?;
        let mut group = Map::new();
        if let Some(matcher) = matcher {
            group.insert("matcher".into(), (*matcher).into());
        }
        group.insert("hooks".into(), json!([handler.clone()]));
        groups.push(Value::Object(group));
    }
    Ok(())
}

/// Adds (or replaces) the `undone` server in a JSON file with an `mcpServers` object.
fn add_mcp_json(path: &Path, launch: &Launch) -> Result<()> {
    let mut object = read_object(path)?;
    let servers = object.entry("mcpServers").or_insert_with(|| json!({}));
    let servers = servers.as_object_mut().ok_or_else(|| {
        Error(format!(
            "\"mcpServers\" in {} is not a JSON object; it was left untouched",
            shown(path)
        ))
    })?;
    servers.insert(
        "undone".into(),
        json!({ "command": launch.exe, "args": launch.args_with(&["mcp"]) }),
    );
    write_object(path, &object)
}

fn remove_mcp_json(path: &Path) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let mut object = read_object(path)?;
    let removed = object
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .is_some_and(|servers| servers.shift_remove("undone").is_some());
    if removed {
        write_object(path, &object)?;
    }
    Ok(removed)
}

const TOML_TABLE: &str = "[mcp_servers.undone]";

/// Takes the `[mcp_servers.undone]` table out of TOML text. Everything else stays as it is.
fn strip_toml_table(text: &str) -> (String, bool) {
    let mut out = Vec::new();
    let mut inside = false;
    let mut found = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == TOML_TABLE || trimmed.starts_with("[mcp_servers.undone.");
            found |= inside;
        }
        if !inside {
            out.push(line);
        }
    }
    while out.last().is_some_and(|line| line.trim().is_empty()) {
        out.pop();
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    (text, found)
}

/// Adds (or replaces) the `undone` server in Codex's TOML settings.
fn add_mcp_toml(path: &Path, launch: &Launch) -> Result<()> {
    let current = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Error(format!("{}: {error}", shown(path)))),
    };
    let (mut text, _) = strip_toml_table(&current);
    if !text.is_empty() {
        text.push('\n');
    }
    // A JSON string is also a valid TOML basic string.
    let command = serde_json::to_string(&launch.exe)?;
    let args = serde_json::to_string(&launch.args_with(&["mcp"]))?;
    text.push_str(&format!(
        "{TOML_TABLE}\ncommand = {command}\nargs = {args}\n"
    ));
    write_text(path, &text)
}

fn remove_mcp_toml(path: &Path) -> Result<bool> {
    let Ok(current) = fs::read_to_string(path) else {
        return Ok(false);
    };
    let (text, found) = strip_toml_table(&current);
    if found {
        write_text(path, &text)?;
    }
    Ok(found)
}

fn mcp_file(agent: Agent, dir: &Path) -> PathBuf {
    match agent {
        Agent::Claude => dir.join(".mcp.json"),
        Agent::Codex => dir.join(".codex").join("config.toml"),
        Agent::Gemini => dir.join(".gemini").join("settings.json"),
    }
}

fn protect_if_needed(history: &mut History, dir: &Path) -> Result<Option<String>> {
    if history.root_for(dir).is_some() {
        return Ok(None);
    }
    let (root, outcome) = history.protect(dir, &[])?;
    let files = outcome.point.map(|point| point.counts.added).unwrap_or(0);
    Ok(Some(format!(
        "Now protecting {} (first copy saved: {files} files).",
        display_path(&root.path)
    )))
}

/// For every agent without hooks: protects the folder and writes the rules
/// into its AGENTS.md (see `rules`).
pub fn connect_rules(history: &mut History, dir: &Path, launch: &Launch) -> Result<Vec<String>> {
    let dir = fs::canonicalize(dir)
        .map_err(|error| Error(format!("cannot open {}: {error}", dir.display())))?;
    history.check_allowed(&dir)?;
    let mut done = Vec::new();
    done.extend(protect_if_needed(history, &dir)?);
    done.push(write_rules(&dir, launch)?);
    sync_everywhere(history, launch);
    Ok(done)
}

/// Writes the rules into the project's AGENTS.md; says what was done.
fn write_rules(dir: &Path, launch: &Launch) -> Result<String> {
    let path = rules::add_rules(dir, launch)?;
    Ok(format!(
        "Any other agent (Grok, Cursor, Aider, Copilot, ...): the rules in {} tell it which commands to run. \
         Agents that do not read that file by themselves can be given the same rules: undone instructions",
        shown(&path)
    ))
}

/// Every settings file of these agents can be read: a broken one stops
/// everything before anything is written.
fn check_agents(dir: &Path, agents: &[Agent]) -> Result<()> {
    for agent in agents {
        read_object(&agent.hooks_file(dir))?;
        if *agent != Agent::Codex {
            read_object(&mcp_file(*agent, dir))?;
        }
    }
    Ok(())
}

/// Codex does not run a hook it has not been shown: the person approves
/// every new one, once, inside Codex. Nothing can do that for them.
const CODEX_APPROVAL: &str = " One step is yours: Codex runs new hooks only after you approve them, so start Codex, type /hooks and trust Undone's. \
     Until then Codex goes by the rules Undone wrote into its AGENTS.md files (its own, read in every folder, and each project's).";

/// True when the settings hold hooks of ours already.
fn has_our_hooks(settings: &Map<String, Value>) -> bool {
    remove_hooks(&mut settings.clone())
}

/// Copies a settings file of an agent once, before Undone first changes it.
fn backup_once(path: &Path) -> Result<()> {
    if path.is_file() {
        let mut backup = path.to_path_buf().into_os_string();
        backup.push(".before-undone");
        let backup = PathBuf::from(backup);
        if !backup.exists() {
            fs::copy(path, &backup)?;
        }
    }
    Ok(())
}

/// For an agent that reads an instructions file of its own in every folder
/// (Codex): the rules that make it report its work in the protected
/// folders, for as long as its hooks do not run. Returns the file.
fn write_rules_everywhere(
    history: &History,
    launch: &Launch,
    home: &Path,
    agent: Agent,
) -> Result<Option<PathBuf>> {
    let Some(path) = agent.user_rules_file(home) else {
        return Ok(None);
    };
    let dirs: Vec<PathBuf> = history
        .config
        .roots
        .iter()
        .map(|root| PathBuf::from(&root.path))
        .collect();
    if !rules::has_rules(&path) {
        backup_once(&path)?;
    }
    rules::add_rules_everywhere(&path, launch, &dirs, agent.id())?;
    Ok(Some(path))
}

/// Keeps those rules in step with the folders that are protected now.
/// Called after a folder was protected or forgotten; does nothing for an
/// agent that is not connected for every folder to this very history.
pub fn sync_everywhere(history: &History, launch: &Launch) {
    if std::env::var("UNDONE_EVERYWHERE").is_ok_and(|value| value.eq_ignore_ascii_case("off"))
        || !agents_home_allowed(history)
    {
        return;
    }
    let Some(home) = agents_home() else {
        return;
    };
    for agent in ALL_AGENTS {
        if connected_everywhere(agent, launch) {
            // Never in the way of what was asked for: the rules are a help.
            let _ = write_rules_everywhere(history, launch, &home, agent);
        }
    }
}

/// The save point after a project's own hooks were taken out (they are in
/// the agent's settings for every folder now). The window shows save
/// points that begin with "Undone " as Undone's own, not as the person's.
const HOOKS_MOVED: &str = "Undone moved its hooks into the agent's own settings";

/// The home folder the agents keep their own settings in. `UNDONE_AGENT_HOME`
/// names another one (tests).
fn agents_home() -> Option<PathBuf> {
    ["UNDONE_AGENT_HOME", "USERPROFILE", "HOME"]
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// A run held to a sandbox folder may write the agents' own settings only
/// when those are inside the sandbox too (a pretend home, in a test).
fn agents_home_allowed(history: &History) -> bool {
    match history.sandbox() {
        None => true,
        Some(sandbox) => agents_home()
            .and_then(|home| fs::canonicalize(home).ok())
            .is_some_and(|home| home.starts_with(sandbox)),
    }
}

/// True when the setup of a project may also write an agent's hooks into
/// the agent's own settings, the ones for every folder. Not:
/// - with `UNDONE_EVERYWHERE=off`;
/// - in a run held to a sandbox folder (unless the agents' settings are in
///   it too): a try-out must not change how the agents behave everywhere;
/// - for a history kept somewhere else than the usual place (`--home`):
///   the agents' own settings belong to the usual one. Such a history
///   connects its projects one by one, as before.
fn everywhere_allowed(history: &History, launch: &Launch) -> bool {
    if std::env::var("UNDONE_EVERYWHERE").is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return false;
    }
    let pretend = std::env::var_os("UNDONE_AGENT_HOME").is_some_and(|home| !home.is_empty());
    match history.sandbox() {
        Some(_) => agents_home_allowed(history),
        None => pretend || launch.args.is_empty(),
    }
}

/// True when the settings in `path` hold exactly the hook `handler`.
fn has_hook(path: &Path, handler: &Value) -> bool {
    let Ok(settings) = read_object(path) else {
        return false;
    };
    settings
        .get("hooks")
        .and_then(Value::as_object)
        .is_some_and(|hooks| {
            hooks
                .values()
                .filter_map(Value::as_array)
                .flatten()
                .filter_map(|group| group.get("hooks").and_then(Value::as_array))
                .flatten()
                .any(|found| found == handler)
        })
}

/// True when `agent` calls this Undone (this program, this history)
/// wherever it is started (see `connect_everywhere`). Hooks that start
/// another copy (an older install in another place) do not count: the
/// setup writes them anew.
pub fn connected_everywhere(agent: Agent, launch: &Launch) -> bool {
    agents_home()
        .is_some_and(|home| has_hook(&agent.user_hooks_file(&home), &agent.handler(launch)))
}

/// Makes each agent call Undone wherever it is started, not only inside a
/// project: the hooks go into the agent's own settings. An agent opened in
/// the home folder (or anywhere else) that changes a protected project is
/// then seen as the agent, not as the person. The hook does nothing for
/// folders that are not protected. The settings file is copied once
/// (`.before-undone`) before its first change. The same hooks in the
/// protected projects themselves are taken out: they would call twice.
pub fn connect_everywhere(
    history: &mut History,
    launch: &Launch,
    agents: &[Agent],
) -> Result<Vec<String>> {
    let Some(home) = agents_home() else {
        return Err(Error("cannot find your home folder".into()));
    };
    if !agents_home_allowed(history) {
        return Err(Error(
            "this run is held to a sandbox folder, and the agents' own settings are outside it: they are left alone"
                .into(),
        ));
    }
    let mut done = Vec::new();
    for agent in agents {
        let path = agent.user_hooks_file(&home);
        let mut settings = read_object(&path)?;
        // Our own file from an earlier run is no "before".
        if !has_our_hooks(&settings) {
            backup_once(&path)?;
        }
        remove_hooks(&mut settings);
        add_hooks(&mut settings, launch, *agent)?;
        write_object(&path, &settings)?;
        write_rules_everywhere(history, launch, &home, *agent)?;
        let mut line = format!(
            "{}: tells Undone about its work wherever you start it (hooks in {}). Start it anew to switch that on.",
            agent.title(),
            shown(&path)
        );
        if *agent == Agent::Codex {
            line.push_str(CODEX_APPROVAL);
        }
        done.push(line);
        let dirs: Vec<PathBuf> = history
            .config
            .roots
            .iter()
            .map(|root| PathBuf::from(&root.path))
            .collect();
        for dir in dirs {
            let hooks_path = agent.hooks_file(&dir);
            if !hooks_path.is_file() {
                continue;
            }
            let Ok(mut settings) = read_object(&hooks_path) else {
                continue;
            };
            if remove_hooks(&mut settings) {
                // What the person changed and nobody saved yet stays theirs;
                // the file that goes now is Undone's own doing, and says so.
                history.mark_in(
                    &dir,
                    PointKind::Auto,
                    Some("changed".to_string()),
                    None,
                    false,
                )?;
                write_object(&hooks_path, &settings)?;
                tidy(&dir, &hooks_path)?;
                history.mark_in(
                    &dir,
                    PointKind::Mark,
                    Some(HOOKS_MOVED.to_string()),
                    None,
                    false,
                )?;
            }
        }
    }
    Ok(done)
}

/// Takes back what `connect_everywhere` wrote.
pub fn disconnect_everywhere() -> Result<Vec<String>> {
    let Some(home) = agents_home() else {
        return Ok(Vec::new());
    };
    let mut done = Vec::new();
    for agent in ALL_AGENTS {
        let path = agent.user_hooks_file(&home);
        if !path.is_file() {
            continue;
        }
        let mut settings = read_object(&path)?;
        if remove_hooks(&mut settings) {
            if settings.is_empty() {
                // The file was ours alone (Codex keeps hooks in one of
                // their own): it goes, as if it had never been there.
                fs::remove_file(&path)?;
            } else {
                write_object(&path, &settings)?;
            }
            done.push(format!(
                "{}: hooks removed from {}.",
                agent.title(),
                shown(&path)
            ));
        }
    }
    for agent in ALL_AGENTS {
        if let Some(path) = agent.user_rules_file(&home)
            && rules::remove_rules_everywhere(&path)?
        {
            done.push(format!(
                "{}: rules removed from {}.",
                agent.title(),
                shown(&path)
            ));
        }
    }
    Ok(done)
}

/// Writes the hooks and the tool server of each agent into the project's
/// settings files; says what was done, a line per agent.
fn write_agents(
    history: &mut History,
    dir: &Path,
    launch: &Launch,
    agents: &[Agent],
) -> Result<Vec<String>> {
    let mut done = Vec::new();
    let everywhere = everywhere_allowed(history, launch);
    for agent in agents {
        // First choice: the agent's own settings, so that it is seen
        // wherever it is started. If those cannot be written, the project's.
        if everywhere && !connected_everywhere(*agent, launch) {
            match connect_everywhere(history, launch, std::slice::from_ref(agent)) {
                Ok(lines) => done.extend(lines),
                Err(error) => done.push(format!(
                    "{}: could not be connected for every folder ({error}); connected for this project only.",
                    agent.title()
                )),
            }
        }
        // Codex runs hooks only once the person has approved them, and it
        // reads AGENTS.md by itself: with the rules there it reports its
        // work in this project from the first minute, approved or not.
        if *agent == Agent::Codex {
            rules::add_rules(dir, launch)?;
        }
        let hooks_path = agent.hooks_file(dir);
        // An agent that calls Undone everywhere needs no hooks here as well.
        if everywhere && connected_everywhere(*agent, launch) {
            let mcp_path = mcp_file(*agent, dir);
            if *agent == Agent::Codex {
                add_mcp_toml(&mcp_path, launch)?
            } else {
                add_mcp_json(&mcp_path, launch)?
            }
            let mut line = format!(
                "{}: calls Undone by itself wherever it is started, and can use the Undone tools here ({}).",
                agent.title(),
                shown(&mcp_path)
            );
            // Said until Codex has called once: then it was approved.
            if *agent == Agent::Codex
                && super::last_heard(history.data_dir(), Agent::Codex).is_none()
                && !done.iter().any(|line| line.contains(CODEX_APPROVAL))
            {
                line.push_str(CODEX_APPROVAL);
            }
            done.push(line);
            continue;
        }
        let mut settings = read_object(&hooks_path)?;
        remove_hooks(&mut settings);
        add_hooks(&mut settings, launch, *agent)?;
        write_object(&hooks_path, &settings)?;
        let mcp_path = mcp_file(*agent, dir);
        if *agent == Agent::Codex {
            add_mcp_toml(&mcp_path, launch)?
        } else {
            add_mcp_json(&mcp_path, launch)?
        }
        let mut line = format!(
            "{}: calls Undone by itself (hooks in {}) and can use the Undone tools ({}).",
            agent.title(),
            shown(&hooks_path),
            shown(&mcp_path)
        );
        if *agent == Agent::Codex {
            line.push_str(" Codex asks you once to trust this project and its hooks.");
        }
        done.push(line);
    }
    Ok(done)
}

/// Connects AI agents to Undone for the project in `dir`: protects the
/// folder, makes each agent call us by itself (hooks), and gives it tools
/// it can call (an MCP server). Returns what was done, in plain words.
pub fn connect(
    history: &mut History,
    dir: &Path,
    launch: &Launch,
    agents: &[Agent],
) -> Result<Vec<String>> {
    let dir = fs::canonicalize(dir)
        .map_err(|error| Error(format!("cannot open {}: {error}", dir.display())))?;
    history.check_allowed(&dir)?;
    check_agents(&dir, agents)?;
    let mut done = Vec::new();
    done.extend(protect_if_needed(history, &dir)?);
    done.extend(write_agents(history, &dir, launch, agents)?);
    sync_everywhere(history, launch);
    Ok(done)
}

/// Everything a project needs in one go: protects the folder, connects the
/// agents that have hooks, and with `rules` writes the rules for every other
/// agent. With no agent at all the folder is only protected.
pub fn set_up(
    history: &mut History,
    dir: &Path,
    launch: &Launch,
    agents: &[Agent],
    apps: &[App],
    rules: bool,
) -> Result<Vec<String>> {
    let dir = fs::canonicalize(dir)
        .map_err(|error| Error(format!("cannot open {}: {error}", dir.display())))?;
    history.check_allowed(&dir)?;
    // Everything that can stop the setup is asked first: nothing is written
    // into a folder that then turns out not to be protected.
    let fresh = history.root_for(&dir).is_none();
    if fresh {
        history.can_protect(&dir)?;
    }
    check_agents(&dir, agents)?;
    // Cursor and Copilot read the rules too.
    let rules = rules || apps.iter().any(|app| app.reads_rules());
    let mut done = Vec::new();
    done.extend(write_agents(history, &dir, launch, agents)?);
    if rules {
        done.push(write_rules(&dir, launch)?);
    }
    for app in apps {
        let path = add_app(history, *app, &dir, launch)?;
        let mut line = format!(
            "{}: can use the Undone tools ({}).",
            app.title(),
            shown(&path)
        );
        if app.global() {
            line.push_str(" Restart the app to see them.");
        }
        done.push(line);
    }
    // A new project: the first copy is taken now, with what was just
    // written already in it, so the window opens on a clean first step.
    // One that was protected before: what was written becomes a step of
    // its own, not "changes that are not saved yet".
    if fresh {
        done.splice(0..0, protect_if_needed(history, &dir)?);
    } else if done.is_empty() {
        done.push(format!("{} was protected already.", shown(&dir)));
    } else {
        history.mark_in(
            &dir,
            PointKind::Mark,
            Some("Undone was connected to your AI agents".to_string()),
            None,
            false,
        )?;
    }
    // Explain and the on-task check need a model. With none chosen yet, the
    // plan this computer already has is used: Claude Code first, then Codex.
    if history.config.ai.is_none()
        && let Some(settings) = crate::ai::plan_found()
    {
        done.push(format!(
            "Explain uses {} (no API key needed).",
            crate::ai::where_it_runs(&settings)
        ));
        history.config.ai = Some(settings);
        history.save_config()?;
    }
    // The on-task check is sharper with Jev. Its key cannot be guessed:
    // when one is there, Jev is connected; when not, say how.
    if history.config.decider.is_none() {
        if crate::ai::key_for(crate::ai::JEV_KEY).is_some()
            && let Ok(settings) = crate::ai::settings_for(crate::ai::JEV, None, None, None)
        {
            done.push("On task? uses Jev (its key was found).".to_string());
            history.config.decider = Some(settings);
            history.save_config()?;
        } else {
            done.push(
                "On task? works without Jev, with the Explain model. Jev needs an API key, which the person types \
                 themselves (never into an AI chat), in their own terminal: undone ai setup jev"
                    .to_string(),
            );
        }
    }
    sync_everywhere(history, launch);
    Ok(done)
}

/// Sets up every folder inside `dir` as a project of its own: for a folder
/// that holds several projects. If `dir` itself was protected as one, it is
/// not any more (its save points stay until a clean-up), and what was
/// connected to it is taken back out.
pub fn set_up_each(
    history: &mut History,
    dir: &Path,
    launch: &Launch,
    agents: &[Agent],
    apps: &[App],
    rules: bool,
) -> Result<Vec<String>> {
    let dir = fs::canonicalize(dir)
        .map_err(|error| Error(format!("cannot open {}: {error}", dir.display())))?;
    history.check_allowed(&dir)?;
    let mut folders: Vec<PathBuf> = fs::read_dir(&dir)?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with(['.', '$']))
        .map(|entry| entry.path())
        .filter(|path| !path.starts_with(history.data_dir()))
        .collect();
    folders.sort();
    if folders.is_empty() {
        return Err(Error(format!(
            "{} has no folders in it to set up",
            shown(&dir)
        )));
    }
    let mut done = Vec::new();
    if let Some(root) = history.root_for(&dir) {
        if Path::new(&root.path) != dir {
            return Err(Error(format!(
                "{} is inside the protected folder {}; set that one up instead",
                shown(&dir),
                display_path(&root.path)
            )));
        }
        history.forget(&dir)?;
        disconnect(history, &dir)?;
        done.push(format!(
            "{} is no longer protected as one folder (its save points stay until: undone clean).",
            shown(&dir)
        ));
    }
    for folder in folders {
        match set_up(history, &folder, launch, agents, apps, rules) {
            // What is said about the computer, not about the folder, once.
            Ok(lines) => {
                for line in lines {
                    if !done.contains(&line) {
                        done.push(line);
                    }
                }
            }
            Err(error) => done.push(format!("{}: not set up: {error}", shown(&folder))),
        }
    }
    sync_everywhere(history, launch);
    Ok(done)
}

/// Takes back what `connect` wrote, for every agent. The history stays.
/// A settings file left with nothing but the empty places Undone wrote into
/// goes away again, and so does its folder when that is empty now: the
/// project looks as it did before `connect`. Anything else in it, and it
/// stays.
fn tidy(dir: &Path, path: &Path) -> Result<()> {
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(());
    };
    let empty = match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(object)) => object.iter().all(|(key, value)| {
            ["hooks", "mcpServers", "servers"].contains(&key.as_str())
                && matches!(value, Value::Object(inner) if inner.is_empty())
        }),
        Ok(_) => false,
        Err(_) => text.trim().is_empty(),
    };
    if !empty {
        return Ok(());
    }
    fs::remove_file(path)?;
    if let Some(parent) = path.parent()
        && parent != dir
        && parent.starts_with(dir)
    {
        // Only goes when nothing else is in it.
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

pub fn disconnect(history: &History, dir: &Path) -> Result<Vec<String>> {
    let dir = fs::canonicalize(dir)
        .map_err(|error| Error(format!("cannot open {}: {error}", dir.display())))?;
    history.check_allowed(&dir)?;
    let mut done = Vec::new();
    let mut touched = Vec::new();
    for agent in ALL_AGENTS {
        let hooks_path = agent.hooks_file(&dir);
        if hooks_path.is_file() {
            let mut settings = read_object(&hooks_path)?;
            if remove_hooks(&mut settings) {
                write_object(&hooks_path, &settings)?;
                touched.push(hooks_path.clone());
                done.push(format!(
                    "{}: hooks removed from {}.",
                    agent.title(),
                    shown(&hooks_path)
                ));
            }
        }
        let mcp_path = mcp_file(agent, &dir);
        let removed = if agent == Agent::Codex {
            remove_mcp_toml(&mcp_path)?
        } else {
            remove_mcp_json(&mcp_path)?
        };
        if removed {
            done.push(format!(
                "{}: tools removed from {}.",
                agent.title(),
                shown(&mcp_path)
            ));
            touched.push(mcp_path);
        }
    }
    for app in ALL_APPS {
        if let Some(path) = remove_app(history, app, &dir)? {
            done.push(format!(
                "{}: tools removed from {}.",
                app.title(),
                shown(&path)
            ));
            touched.push(path);
        }
    }
    if rules::remove_rules(&dir)? {
        done.push(format!(
            "Other agents: rules removed from {}.",
            shown(&dir.join(rules::RULES_FILE))
        ));
    }
    for path in touched.iter().filter(|path| path.starts_with(&dir)) {
        tidy(&dir, path)?;
    }
    if done.is_empty() {
        done.push("Nothing to remove: this folder was not connected.".to_string());
    }
    Ok(done)
}
