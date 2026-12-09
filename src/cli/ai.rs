//! The commands that use an AI model: choosing one, asking it what a step
//! changed, and asking whether an agent stayed on task.

use super::args::AiAction;
use super::output::{plural, print_json};
use super::{Context, last_task, text};
use undone::model::AiSettings;
use undone::{Guard, History};

const NO_MODEL: &str = "no AI model is set up; try: undone ai setup claude   (uses your Claude plan; or codex, ollama, ...)";
const NO_CHECKER: &str =
    "no AI model is set up; try: undone ai setup claude   (or jev, codex, ollama, ...)";

pub(super) fn configure(ctx: &Context, action: &AiAction) -> Result<(), String> {
    match action {
        AiAction::Setup {
            provider,
            url,
            model,
            key_env,
        } => setup(
            ctx,
            provider,
            url.as_deref(),
            model.as_deref(),
            key_env.as_deref(),
        ),
        AiAction::Guard { mode } => guard(ctx, mode),
        AiAction::Status => status(ctx),
        AiAction::Models => models(ctx),
        AiAction::Off => off(ctx),
    }
}

fn setup(
    ctx: &Context,
    provider: &str,
    url: Option<&str>,
    model: Option<&str>,
    key_env: Option<&str>,
) -> Result<(), String> {
    let mut history = ctx.open()?;
    let settings = undone::ai::settings_for(provider, url, model, key_env).map_err(text)?;
    // A model that needs a key and has none yet: ask for it here, so nobody
    // has to learn about environment variables.
    if let Some(name) = &settings.key_env
        && undone::ai::key_for(name).is_none()
    {
        if !super::views::at_a_terminal() {
            // Most likely an AI agent ran this. A key must not pass
            // through a chat: the person types it themselves.
            return Err(format!(
                "{provider} needs an API key, and the key has to be typed by the person, not passed through an AI chat.\n\
                 If you are an AI agent: do not ask for the key. Tell the person to run this in their own terminal:\n\
                 \n    undone ai setup {provider}\n\n\
                 It asks for the key there (nothing is shown while it is typed or pasted) and keeps it in this computer's key store.\n\
                 Scripts can set the environment variable {name} instead.",
                provider = settings.provider
            ));
        }
        let key = read_hidden(&format!(
            "Paste your {} API key and press Enter (nothing is shown while you type): ",
            settings.provider
        ))?;
        if key.trim().is_empty() {
            return Err("no key was given; nothing changed".into());
        }
        undone::ai::save_key(name, &key).map_err(text)?;
        println!("Key saved in this computer's key store (never in a file, never shown).");
    }
    let model = match settings.model.as_str() {
        "" if undone::ai::uses_plan(&settings) => "its default model",
        "" => "first model the server lists",
        name => name,
    };
    let key = match &settings.key_env {
        Some(name) => format!(" (key from {name})"),
        None => String::new(),
    };
    let about = format!(
        "{model} through {}{key}",
        undone::ai::where_it_runs(&settings)
    );

    if undone::ai::is_decider(&settings) {
        // A decision model cannot explain, so it does not take the place of
        // the model that does.
        history.config.decider = Some(settings);
        history.save_config().map_err(text)?;
        println!("Decision model: {about}");
        println!(
            "It answers one question: did the agent stay on task? After an agent's task, run: undone ontask"
        );
    } else {
        history.config.ai = Some(settings);
        history.save_config().map_err(text)?;
        println!("AI model: {about}");
        println!("Test it with: undone ai status");
    }
    Ok(())
}

/// `undone ai guard warn|fix|off`: whether the on-task check runs by itself
/// each time an agent ends a task.
fn guard(ctx: &Context, mode: &str) -> Result<(), String> {
    let guard = match mode {
        "warn" => Some(Guard::Warn),
        "fix" => Some(Guard::Fix),
        _ => None,
    };
    let mut history = ctx.open()?;
    let model = checker(&history).map(|settings| name_of(&settings).to_string());
    if guard.is_some() && model.is_none() {
        return Err(NO_CHECKER.to_string());
    }
    history.config.guard = guard;
    history.save_config().map_err(text)?;

    let (Some(guard), Some(model)) = (guard, &model) else {
        let still = match model {
            Some(_) => " You can still run it: undone ontask",
            None => "",
        };
        println!("The on-task check no longer runs by itself.{still}");
        return Ok(());
    };
    match guard {
        Guard::Warn => println!(
            "When an AI agent ends a task, {model} checks it, and you see which changes you did not ask for."
        ),
        Guard::Fix => println!(
            "When an AI agent ends a task, {model} checks it. Claude Code is then asked to take back what you did not ask for, or to say why the task needed it."
        ),
    }
    println!(
        "Shown right away in Claude Code. For other agents the answer is ready in the window (t) and in: undone ontask"
    );
    println!("Every task is one check, and a check costs a little. To stop: undone ai guard off");
    Ok(())
}

fn status(ctx: &Context) -> Result<(), String> {
    let history = ctx.open()?;
    let (chat, decider, guard) = (
        history.config.ai.clone(),
        history.config.decider.clone(),
        history.config.guard,
    );
    // Nothing below needs the history, and the model may take a while.
    drop(history);
    if chat.is_none() && decider.is_none() {
        return Err(NO_MODEL.to_string());
    }

    match guard {
        Some(Guard::Warn) => {
            println!("After each agent task: checked by itself, and you are told (undone ai guard)")
        }
        Some(Guard::Fix) => println!(
            "After each agent task: checked by itself, and the agent is asked to fix (undone ai guard)"
        ),
        None => println!(
            "After each agent task: no check by itself (undone ai guard warn switches it on)"
        ),
    }
    match &decider {
        // Not asked here: every question to it costs a little.
        Some(settings) => println!(
            "On-task check: {}  ({}; {}; not tested here, a question to it costs a little)",
            settings.model,
            settings.url,
            key_state(settings)
        ),
        None => println!("On-task check: the model below (undone ontask)"),
    }
    let Some(settings) = chat else {
        println!(
            "Explain:  no chat model is set up; try: undone ai setup claude   (or codex, ollama, ...)"
        );
        return Ok(());
    };
    let model = undone::ai::model_for(&settings).map_err(text)?;
    println!(
        "Provider: {}  ({})",
        settings.provider,
        undone::ai::where_it_runs(&settings)
    );
    println!(
        "Model:    {}",
        if model.is_empty() {
            "the program's default"
        } else {
            &model
        }
    );
    let answer = undone::ai::chat(
        &settings,
        &model,
        "Answer with one short sentence.",
        "Say hello to the user of Undone.",
    )
    .map_err(text)?;
    println!("Answer:   {answer}");
    Ok(())
}

fn models(ctx: &Context) -> Result<(), String> {
    let settings = ctx.open()?.config.ai.clone().ok_or(NO_MODEL)?;
    for model in undone::ai::list_models(&settings).map_err(text)? {
        println!("{model}");
    }
    Ok(())
}

fn off(ctx: &Context) -> Result<(), String> {
    let mut history = ctx.open()?;
    history.config.ai = None;
    history.config.decider = None;
    history.config.guard = None;
    history.save_config().map_err(text)?;
    println!("No AI model is used any more.");
    Ok(())
}

/// `undone explain [point]`: one save point, or the agent's last task in
/// this folder.
pub(super) fn explain(ctx: &Context, point: Option<u64>) -> Result<(), String> {
    let history = ctx.open()?;
    let settings = history.config.ai.clone().ok_or(NO_MODEL)?;
    // An agent's task (named by its number as `undone tasks` lists it, or
    // the last one in this folder): all it changed in its project, up to
    // where it ended. Any other save point: what that one point changed.
    let (report, title, task) = match point {
        Some(point) => {
            let info = history
                .log(usize::MAX)
                .map_err(text)?
                .into_iter()
                .find(|info| info.id == point)
                .ok_or_else(|| format!("there is no save point #{point}"))?;
            let title = info.label.unwrap_or_else(|| format!("save point #{point}"));
            if info.kind == undone::PointKind::Task {
                let (_, report) = undone::ontask::task_changes(&history, point).map_err(text)?;
                (report, title, Some(point))
            } else {
                let diffs = history.compare(point - 1, Some(point)).map_err(text)?;
                (undone::analyze::analyze(&history, &diffs), title, None)
            }
        }
        None => {
            let task = last_task(&history)?;
            let title = task.label.unwrap_or_else(|| "agent task".into());
            let (_, report) = undone::ontask::task_changes(&history, task.id).map_err(text)?;
            (report, title, Some(task.id))
        }
    };
    if report.is_empty() {
        println!("Nothing changed in that step.");
        return Ok(());
    }
    let mut question = undone::ai::prompt(&history, &report, &title);
    // For a task: what was asked, and what the on-task check finds (Jev is
    // asked now if it has not answered yet).
    let agent = task.and_then(|id| {
        undone::ontask::for_explain(&history, id, Some(&report), checker(&history).as_ref())
    });
    let jev = history.config.decider.is_some();
    drop(history);
    let mut check = None;
    if let Some(agent) = agent {
        if jev {
            eprintln!("Asking Jev about each change...");
        }
        let found = agent.run();
        question = format!("{}\n{question}", found.context);
        check = found.check;
    }

    eprintln!("Asking {}...", name_of(&settings));
    let answer = undone::ai::explain(&settings, &question).map_err(text)?;
    match check {
        Some(check) => println!("ON TASK?\n{check}\n\nEXPLANATION\n{answer}"),
        None => println!("{answer}"),
    }
    Ok(())
}

/// `undone ontask [task]`: which of a task's changes were not part of what
/// was asked for.
pub(super) fn ontask(ctx: &Context, task: Option<u64>, fresh: bool) -> Result<(), String> {
    let history = ctx.open()?;
    let settings = checker(&history).ok_or(NO_CHECKER)?;
    let id = match task {
        Some(id) => id,
        None => last_task(&history)?.id,
    };
    let (asked, report) = undone::ontask::task_changes(&history, id).map_err(text)?;
    let (items, left_out) = undone::ontask::items(&history, &report);
    let signs = undone::ontask::signs(&history, id, &report);
    let options = undone::ontask::Options {
        keep_in: Some(history.data_dir().join("answers")),
        fresh,
        waiting: false,
        kept_only: false,
    };
    drop(history);
    if items.is_empty() {
        println!("That task changed nothing.");
        return Ok(());
    }

    eprintln!(
        "Checking {} with {}...",
        plural(items.len(), "change"),
        name_of(&settings)
    );
    let mut outcome =
        undone::ontask::check(&settings, &asked, &items, left_out, &options).map_err(text)?;
    undone::ontask::good_faith(&mut outcome, &settings, &asked, &items, &signs, &options);
    if ctx.json {
        print_json(&outcome);
        return Ok(());
    }
    println!("{}", undone::ontask::as_text(&outcome));
    if !undone::ontask::doubtful(&outcome).is_empty() {
        println!("To take one of them back: undone undo {id} --path <file>");
    }
    if outcome.reused {
        println!("To ask again: undone ontask {id} --fresh");
    }
    Ok(())
}

/// The model that does the on-task check: a decision model if one is set
/// up, else the model that explains.
fn checker(history: &History) -> Option<AiSettings> {
    let config = &history.config;
    config.decider.clone().or_else(|| config.ai.clone())
}

/// What to call a model in a message. With no model name the server picks
/// one, so the provider's name has to do.
fn name_of(settings: &AiSettings) -> &str {
    if settings.model.is_empty() {
        &settings.provider
    } else {
        &settings.model
    }
}

/// Says whether a model's key is there. The key itself is never shown.
fn key_state(settings: &AiSettings) -> String {
    use undone::ai::KeyFrom;
    match &settings.key_env {
        Some(name) => match undone::ai::key_for(name) {
            Some((_, KeyFrom::Environment)) => format!("key: from the environment variable {name}"),
            Some((_, KeyFrom::KeyStore)) => "key: saved in this computer's key store".to_string(),
            None => format!("key: MISSING (undone ai setup {})", settings.provider),
        },
        None => "no key needed".to_string(),
    }
}

/// Reads a line without showing it: for API keys. Pasting works too.
fn read_hidden(prompt: &str) -> Result<String, String> {
    use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    use ratatui::crossterm::terminal;
    use std::io::Write;

    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    terminal::enable_raw_mode().map_err(|error| error.to_string())?;
    let mut key = String::new();
    let outcome = loop {
        match event::read() {
            Ok(Event::Key(press)) if press.kind != KeyEventKind::Release => match press.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Esc => break Err("stopped; nothing changed".to_string()),
                KeyCode::Char('c') if press.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err("stopped; nothing changed".to_string());
                }
                KeyCode::Backspace => {
                    key.pop();
                }
                KeyCode::Char(character) => key.push(character),
                _ => {}
            },
            Ok(Event::Paste(text)) => key.push_str(&text),
            Ok(_) => {}
            Err(error) => break Err(error.to_string()),
        }
    };
    let _ = terminal::disable_raw_mode();
    eprintln!();
    outcome.map(|()| key)
}
