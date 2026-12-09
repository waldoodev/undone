//! Explains changes in plain words with any AI model that speaks the
//! OpenAI-style chat API: local ones (Ollama, LM Studio, llama.cpp, vLLM,
//! Jan, LocalAI) and hosted ones (DeepSeek, OpenAI, OpenRouter, Groq, ...).
//!
//! It can also use the Claude or ChatGPT plan you already pay for: with the
//! providers `claude` and `codex` the question goes to the Claude Code or
//! Codex program on this computer, which is logged in with that plan. No API
//! key is needed for those two.

use crate::analyze::{self, Category, FnKind, Report};
use crate::engine::{Error, History, Result};
use crate::model::AiSettings;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Preset {
    pub name: &'static str,
    pub url: &'static str,
    pub key_env: Option<&'static str>,
    pub model: &'static str,
    pub local: bool,
}

pub const PRESETS: &[Preset] = &[
    // The plans you already have: Claude Code and Codex on this computer.
    Preset {
        name: CLAUDE,
        url: "",
        key_env: None,
        model: CLAUDE_MODEL,
        local: false,
    },
    Preset {
        name: CODEX,
        url: "",
        key_env: None,
        model: "",
        local: false,
    },
    Preset {
        name: "ollama",
        url: "http://localhost:11434/v1",
        key_env: None,
        model: "",
        local: true,
    },
    Preset {
        name: "lmstudio",
        url: "http://localhost:1234/v1",
        key_env: None,
        model: "",
        local: true,
    },
    Preset {
        name: "llamacpp",
        url: "http://localhost:8080/v1",
        key_env: None,
        model: "",
        local: true,
    },
    Preset {
        name: "vllm",
        url: "http://localhost:8000/v1",
        key_env: None,
        model: "",
        local: true,
    },
    Preset {
        name: "jan",
        url: "http://localhost:1337/v1",
        key_env: None,
        model: "",
        local: true,
    },
    Preset {
        name: "localai",
        url: "http://localhost:8080/v1",
        key_env: None,
        model: "",
        local: true,
    },
    Preset {
        name: "deepseek",
        url: "https://api.deepseek.com/v1",
        key_env: Some("DEEPSEEK_API_KEY"),
        model: "deepseek-chat",
        local: false,
    },
    Preset {
        name: "openai",
        url: "https://api.openai.com/v1",
        key_env: Some("OPENAI_API_KEY"),
        model: "",
        local: false,
    },
    Preset {
        name: "openrouter",
        url: "https://openrouter.ai/api/v1",
        key_env: Some("OPENROUTER_API_KEY"),
        model: "",
        local: false,
    },
    Preset {
        name: "groq",
        url: "https://api.groq.com/openai/v1",
        key_env: Some("GROQ_API_KEY"),
        model: "",
        local: false,
    },
    Preset {
        name: "mistral",
        url: "https://api.mistral.ai/v1",
        key_env: Some("MISTRAL_API_KEY"),
        model: "",
        local: false,
    },
    Preset {
        name: "together",
        url: "https://api.together.xyz/v1",
        key_env: Some("TOGETHER_API_KEY"),
        model: "",
        local: false,
    },
    Preset {
        name: "moonshot",
        url: "https://api.moonshot.ai/v1",
        key_env: Some("MOONSHOT_API_KEY"),
        model: "",
        local: false,
    },
    Preset {
        name: "qwen",
        url: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        key_env: Some("DASHSCOPE_API_KEY"),
        model: "",
        local: false,
    },
    // Not a chat model: a decision model, used by `ontask` only.
    Preset {
        name: JEV,
        url: "https://api.typesafe.ai/v1",
        key_env: Some(JEV_KEY),
        model: JEV_MODEL,
        local: false,
    },
];

/// The Jev version asked for when none is named.
pub const JEV_MODEL: &str = "jev-1.13.0";

/// The provider name of the decision model Jev (TypeSafe's System One). It
/// answers yes-or-no questions with a probability and writes no text, so
/// it can say whether a change belongs to a task but cannot explain one.
pub const JEV: &str = "jev";

/// The name Jev's key goes by: the environment variable, and the entry in
/// the key store.
pub const JEV_KEY: &str = "TYPESAFE_API_KEY";

/// True for a decision model, false for a chat model.
pub fn is_decider(settings: &AiSettings) -> bool {
    settings.provider == JEV
}

/// Claude Code with the Claude plan it is logged in with.
pub const CLAUDE: &str = "claude";

/// Codex with the ChatGPT plan it is logged in with.
pub const CODEX: &str = "codex";

/// The Claude model asked for when none is named: quick, and light on the
/// plan's limits. Any name Claude Code knows works (sonnet, opus, haiku, ...).
pub const CLAUDE_MODEL: &str = "sonnet";

/// True when the question goes to a program on this computer (Claude Code or
/// Codex) that uses the plan it is logged in with, not to a server with a key.
pub fn uses_plan(settings: &AiSettings) -> bool {
    settings.provider == CLAUDE || settings.provider == CODEX
}

/// How to call a model's home in a message: the server's address, or the
/// program and plan it goes through.
pub fn where_it_runs(settings: &AiSettings) -> String {
    match settings.provider.as_str() {
        CLAUDE => "Claude Code, with your Claude plan".to_string(),
        CODEX => "Codex, with your ChatGPT plan".to_string(),
        _ => settings.url.clone(),
    }
}

/// The plan-based model to use when nothing is set up yet: Claude Code if
/// this computer has it, else Codex, else none.
pub fn plan_found() -> Option<AiSettings> {
    [CLAUDE, CODEX]
        .into_iter()
        .find(|name| find_program(name).is_some())
        .and_then(|name| settings_for(name, None, None, None).ok())
}

/// The full path of a program: on PATH (with .exe, .cmd or .bat on Windows),
/// else where the apps put it without adding it to PATH (the Codex app,
/// Claude Code's own installer, npm).
pub fn find_program(name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    let on_path = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).find_map(|dir| {
            endings
                .iter()
                .map(|ending| dir.join(format!("{name}{ending}")))
                .find(|file| file.is_file())
        })
    });
    on_path.or_else(|| known_places(name).into_iter().find(|file| file.is_file()))
}

/// Where Claude Code and Codex are often installed without being on PATH.
fn known_places(name: &str) -> Vec<PathBuf> {
    let env = |key: &str| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let home = env("USERPROFILE").or_else(|| env("HOME"));
    let mut places = Vec::new();
    if cfg!(windows) {
        let local = env("LOCALAPPDATA");
        let roaming = env("APPDATA");
        match name {
            CODEX => {
                // The Codex app for Windows.
                places.extend(local.map(|dir| dir.join("Programs/OpenAI/Codex/bin/codex.exe")));
                places.extend(roaming.map(|dir| dir.join("npm/codex.cmd")));
            }
            CLAUDE => {
                places.extend(home.map(|dir| dir.join(".local/bin/claude.exe")));
                places.extend(roaming.map(|dir| dir.join("npm/claude.cmd")));
            }
            _ => {}
        }
    } else {
        if let Some(home) = &home {
            places.push(home.join(".local/bin").join(name));
            places.push(home.join(".claude/local").join(name));
            places.push(home.join(".npm-global/bin").join(name));
        }
        places.push(PathBuf::from("/opt/homebrew/bin").join(name));
        places.push(PathBuf::from("/usr/local/bin").join(name));
        if name == CODEX {
            // The Codex app for macOS.
            places.push(PathBuf::from(
                "/Applications/Codex.app/Contents/Resources/codex",
            ));
        }
    }
    places
}

/// Settings for a known provider name, or for `custom` with a given address.
pub fn settings_for(
    provider: &str,
    url: Option<&str>,
    model: Option<&str>,
    key_env: Option<&str>,
) -> Result<AiSettings> {
    let preset = PRESETS
        .iter()
        .find(|preset| preset.name.eq_ignore_ascii_case(provider));
    let (url, default_key, default_model) = match (preset, url) {
        (_, Some(url)) => (
            url.trim_end_matches('/').to_string(),
            preset.and_then(|p| p.key_env),
            preset.map(|p| p.model).unwrap_or(""),
        ),
        (Some(preset), None) => (preset.url.to_string(), preset.key_env, preset.model),
        (None, None) => {
            let names: Vec<&str> = PRESETS.iter().map(|preset| preset.name).collect();
            return Err(Error(format!(
                "unknown provider \"{provider}\"; use one of: {}, or custom with --url",
                names.join(", ")
            )));
        }
    };
    Ok(AiSettings {
        provider: provider.to_ascii_lowercase(),
        url,
        model: model.unwrap_or(default_model).to_string(),
        key_env: key_env
            .map(str::to_string)
            .or(default_key.map(str::to_string)),
    })
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(600))
        .user_agent(concat!("undone/", env!("CARGO_PKG_VERSION")))
        .build()
}

pub(crate) fn with_key(request: ureq::Request, settings: &AiSettings) -> Result<ureq::Request> {
    match &settings.key_env {
        Some(name) => match key_for(name) {
            Some((key, _)) => Ok(request.set("Authorization", &format!("Bearer {key}"))),
            None => Err(Error(format!(
                "the API key is missing: run `undone ai setup {}` and paste it, or set the environment variable {name}",
                settings.provider
            ))),
        },
        None => Ok(request),
    }
}

/// Where a key was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyFrom {
    /// An environment variable of that name.
    Environment,
    /// The system's key store (saved by `undone ai setup`).
    KeyStore,
}

/// The key named `name` (the name of its environment variable): from the
/// environment first, else from the system's key store. Never printed.
pub fn key_for(name: &str) -> Option<(String, KeyFrom)> {
    if let Ok(key) = std::env::var(name)
        && !key.trim().is_empty()
    {
        return Some((key.trim().to_string(), KeyFrom::Environment));
    }
    let key = key_entry(name).ok()?.get_password().ok()?;
    let key = key.trim().to_string();
    (!key.is_empty()).then_some((key, KeyFrom::KeyStore))
}

/// Saves a key in the system's key store (Windows Credential Manager, the
/// macOS Keychain, the Linux kernel keyring), under its variable's name.
pub fn save_key(name: &str, key: &str) -> Result<()> {
    key_entry(name)?
        .set_password(key.trim())
        .map_err(|error| Error(format!("cannot save the key in the key store: {error}")))
}

fn key_entry(name: &str) -> Result<keyring::Entry> {
    // `UNDONE_KEY_STORE=off`: keys come from the environment only (the
    // tests run that way, and so can a machine without a key store).
    if std::env::var("UNDONE_KEY_STORE").is_ok_and(|value| value.eq_ignore_ascii_case("off")) {
        return Err(Error(
            "the key store is switched off (UNDONE_KEY_STORE=off): set the key as an environment variable".into(),
        ));
    }
    keyring::Entry::new("undone", name)
        .map_err(|error| Error(format!("cannot open the key store: {error}")))
}

pub(crate) fn http_error(settings: &AiSettings, error: ureq::Error) -> Error {
    match error {
        ureq::Error::Status(code, response) => {
            let body = response.into_string().unwrap_or_default();
            Error(format!(
                "{} answered {code}: {}",
                settings.url,
                body.chars().take(300).collect::<String>()
            ))
        }
        ureq::Error::Transport(transport) => Error(format!(
            "cannot reach {} ({transport}). Is the model server running?",
            settings.url
        )),
    }
}

/// The models the server offers.
pub fn list_models(settings: &AiSettings) -> Result<Vec<String>> {
    match settings.provider.as_str() {
        CLAUDE => return Ok(["sonnet", "opus", "haiku"].map(str::to_string).to_vec()),
        CODEX => {
            return Err(Error(
                "Codex picks the model of your ChatGPT plan by itself; to choose one: undone ai setup codex --model <name>".into(),
            ));
        }
        _ => {}
    }
    let request = with_key(agent().get(&format!("{}/models", settings.url)), settings)?;
    let reply: Value = request
        .call()
        .map_err(|error| http_error(settings, error))?
        .into_json()
        .map_err(|error| Error(format!("unexpected answer: {error}")))?;
    let models = reply
        .get("data")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|model| model.get("id").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(models)
}

/// The model to use: the configured one, or the first one the server has.
pub fn model_for(settings: &AiSettings) -> Result<String> {
    // An empty name is fine for a plan: the program then uses its own default.
    if !settings.model.is_empty() || uses_plan(settings) {
        return Ok(settings.model.clone());
    }
    list_models(settings)?.into_iter().next().ok_or_else(|| {
        Error(format!(
            "{} has no models; download one first (for Ollama: ollama pull qwen2.5-coder)",
            settings.url
        ))
    })
}

/// Removes the hidden reasoning some models print (DeepSeek R1, Qwen and others).
pub fn strip_thinking(text: &str) -> String {
    let mut out = text.to_string();
    while let Some(start) = out.find("<think>") {
        match out[start..].find("</think>") {
            Some(end) => out.replace_range(start..start + end + "</think>".len(), ""),
            None => out.truncate(start),
        }
    }
    out.trim().to_string()
}

/// Sends one question and returns the answer.
pub fn chat(settings: &AiSettings, model: &str, system: &str, user: &str) -> Result<String> {
    if uses_plan(settings) {
        return ask_program(settings, model, system, user).map(|text| strip_thinking(&text));
    }
    let body = json!({
        "model": model,
        "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }],
        "temperature": 0.2,
        "stream": false
    });
    let request = with_key(
        agent().post(&format!("{}/chat/completions", settings.url)),
        settings,
    )?;
    let reply: Value = request
        .send_json(body)
        .map_err(|error| http_error(settings, error))?
        .into_json()
        .map_err(|error| Error(format!("unexpected answer: {error}")))?;
    let text = reply
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Error(format!(
                "unexpected answer: {}",
                reply.to_string().chars().take(300).collect::<String>()
            ))
        })?;
    Ok(strip_thinking(text))
}

/// How long a plan-based program may take for one answer.
const PROGRAM_LIMIT: Duration = Duration::from_secs(300);

/// Asks Claude Code or Codex one question, with the plan they are logged in
/// with. They run in an empty folder of their own, with no tools and nothing
/// saved, so they can only read the question and answer it: they cannot touch
/// your files, and the hooks of your projects do not fire.
fn ask_program(settings: &AiSettings, model: &str, system: &str, user: &str) -> Result<String> {
    let name = settings.provider.as_str();
    let program = find_program(name).ok_or_else(|| {
        Error(match name {
            CLAUDE => {
                "Claude Code is not installed (or not on PATH); see https://claude.com/claude-code"
                    .into()
            }
            _ => "Codex is not installed (or not on PATH); see https://developers.openai.com/codex"
                .into(),
        })
    })?;
    let quiet = std::env::temp_dir().join("undone-ask");
    std::fs::create_dir_all(&quiet)
        .map_err(|error| Error(format!("cannot make {}: {error}", quiet.display())))?;

    let mut command = program_command(&program);
    command.current_dir(&quiet);
    // Started from inside an agent (a hook), the program must not think it
    // is a part of that agent's session.
    for name in [
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CODEX_SANDBOX",
        "CODEX_THREAD_ID",
    ] {
        command.env_remove(name);
    }
    let (input, answer_file) = if name == CLAUDE {
        command.args([
            "-p",
            "--output-format",
            "text",
            "--tools",
            "",
            "--no-session-persistence",
        ]);
        command.args(["--system-prompt", system]);
        if !model.is_empty() {
            command.args(["--model", model]);
        }
        (user.to_string(), None)
    } else {
        let answer = quiet.join(format!("answer-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&answer);
        command.args([
            "exec",
            "--skip-git-repo-check",
            "--ephemeral",
            "--sandbox",
            "read-only",
            "--color",
            "never",
        ]);
        command.arg("--output-last-message").arg(&answer);
        if !model.is_empty() {
            command.args(["--model", model]);
        }
        command.arg("-");
        // Codex has no separate place for instructions: they go first.
        (format!("{system}\n\n{user}"), Some(answer))
    };

    let output = run_with_limit(command, &input, PROGRAM_LIMIT)?;
    let text = match &answer_file {
        Some(file) => {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            let _ = std::fs::remove_file(file);
            text
        }
        None => output.stdout.clone(),
    };
    if !output.ok || text.trim().is_empty() {
        let said = if output.stderr.trim().is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        let said: String = said.trim().chars().take(300).collect();
        let login = match name {
            CLAUDE => "Is Claude Code logged in? Run `claude` once and log in.",
            _ => "Is Codex logged in? Run `codex login` once.",
        };
        return Err(Error(format!(
            "{name} gave no answer. {login} It said: {said}"
        )));
    }
    Ok(text.trim().to_string())
}

/// A command for a program, also when it is a .cmd or .bat script (Windows
/// starts those only through cmd).
fn program_command(program: &Path) -> Command {
    let script = program
        .extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| {
            ending.eq_ignore_ascii_case("cmd") || ending.eq_ignore_ascii_case("bat")
        });
    if script {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(program);
        command
    } else {
        Command::new(program)
    }
}

struct ProgramOutput {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Runs `command` with `input` on its standard input, and stops it if it
/// takes longer than `limit`.
fn run_with_limit(mut command: Command, input: &str, limit: Duration) -> Result<ProgramOutput> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window pops up when the window or a hook asks.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| Error(format!("cannot start the program: {error}")))?;
    // Both outputs are read while the program runs, so a long answer never
    // fills a pipe and stalls it.
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        })
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
        // Dropping it closes it: the program sees the end of the question.
    }
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error(format!(
                    "no answer after {} seconds; stopped it",
                    limit.as_secs()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => return Err(Error(format!("the program failed: {error}"))),
        }
    };
    Ok(ProgramOutput {
        ok: status.success(),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

pub const SYSTEM: &str = "You explain changes to a folder of files to the person who owns it. \
Answer in short, plain sentences: first one line saying what this change does as a whole, then a few bullet points with the important details. \
Point out anything risky (deleted work, secrets, settings, mass changes) at the end under 'Watch out:'. If nothing is risky, leave that out. \
Do not repeat the file list and do not invent anything that is not in the changes. \
When you are told what the person asked an AI agent for, say plainly in your first line whether the changes do that, and name anything that goes beyond it or is missing. \
When an on-task check looked at the task, take its findings into account: say where you agree, and where you do not, why. \
For every change the check gave less than 50%, add a bullet: the file, the check's percentage, whether the change was needed for what the person asked, and why the agent most likely made it. \
If every change got 50% or more, say so in one line.";

/// The question for the model: what changed, sorted, with the line changes.
pub fn prompt(history: &History, report: &Report, title: &str) -> String {
    const BUDGET: usize = 14_000;
    let mut text = format!("Task: {title}\n\n");
    let sections = [
        (Category::Renamed, "Renamed or moved"),
        (Category::Added, "New files"),
        (Category::Deleted, "Deleted files"),
        (Category::Modified, "Changed files"),
    ];
    for (category, name) in sections {
        let files: Vec<String> = report
            .files_in(category)
            .map(|(_, file)| match &file.from {
                Some(from) => format!("- {from} -> {}", file.path),
                None => format!(
                    "- {} (+{} -{} lines)",
                    file.path, file.lines_added, file.lines_removed
                ),
            })
            .collect();
        if !files.is_empty() {
            text.push_str(&format!("{name}:\n{}\n\n", files.join("\n")));
        }
    }
    let functions: Vec<String> = report
        .files
        .iter()
        .flat_map(|file| file.functions.iter().map(move |function| (file, function)))
        .map(|(file, function)| {
            let what = match function.kind {
                FnKind::Added => "added",
                FnKind::Removed => "removed",
                FnKind::Changed => "changed",
                FnKind::Renamed => "renamed",
            };
            match &function.from {
                Some(from) => format!("- {what}: {from} -> {} ({})", function.name, file.path),
                None => format!("- {what}: {} ({})", function.name, file.path),
            }
        })
        .collect();
    if !functions.is_empty() {
        text.push_str(&format!("Functions:\n{}\n\n", functions.join("\n")));
    }
    text.push_str("Line changes:\n");
    for file in &report.files {
        if text.len() > BUDGET {
            text.push_str("(more changes left out)\n");
            break;
        }
        // Passwords and keys never leave this computer: only the file's name is sent.
        if analyze::stays_here(&file.path) || file.from.as_deref().is_some_and(analyze::stays_here)
        {
            text.push_str(&format!(
                "--- {}\n(contents left out: this file may hold passwords or keys)\n\n",
                file.path
            ));
            continue;
        }
        let old = analyze::read_text(history, file.before.as_deref()).unwrap_or_default();
        let new = analyze::read_text(history, file.after.as_deref()).unwrap_or_default();
        if old == new {
            continue;
        }
        let diff = similar::TextDiff::from_lines(&old, &new);
        let mut unified = diff.unified_diff();
        let patch = unified
            .context_radius(2)
            .header(file.from.as_deref().unwrap_or(&file.path), &file.path)
            .to_string();
        let room = BUDGET.saturating_sub(text.len()).min(4000);
        text.push_str(&patch.chars().take(room).collect::<String>());
        text.push('\n');
    }
    text
}

/// Asks the configured model what a set of changes does.
pub fn explain(settings: &AiSettings, question: &str) -> Result<String> {
    let model = model_for(settings)?;
    chat(settings, &model, SYSTEM, question)
}
