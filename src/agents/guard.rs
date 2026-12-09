//! The on-task check that runs by itself when an agent ends a task.

use super::{Agent, Launch, text_of};
use crate::engine::{Asked, History, Result};
use crate::model::{AiSettings, Guard};
use crate::ontask;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The on-task check that runs by itself when an agent ends a task (see
/// `Config::guard`). It is made while the history is open and run after it
/// is closed, so nothing waits for the model's answer but the agent.
pub struct GuardJob {
    agent: Option<Agent>,
    guard: Guard,
    task: u64,
    settings: AiSettings,
    asked: Asked,
    items: Vec<ontask::Item>,
    not_checked: usize,
    signs: ontask::Signs,
    options: ontask::Options,
    launch: Launch,
}

/// The on-task check to run now: when this hook call ends an agent's task,
/// the check is switched on (`undone ai guard`), a model is set up, and the
/// task changed something.
pub fn guard_check(
    history: &History,
    agent: &str,
    input: &Value,
    fallback_dir: &Path,
    launch: &Launch,
) -> Result<Option<GuardJob>> {
    let dir = text_of(input, &["cwd"])
        .map(PathBuf::from)
        .unwrap_or_else(|| fallback_dir.to_path_buf());
    guard_check_in(history, agent, input, &dir, launch)
}

/// The same for the project in `dir`, wherever the agent itself runs.
pub fn guard_check_in(
    history: &History,
    agent: &str,
    input: &Value,
    dir: &Path,
    launch: &Launch,
) -> Result<Option<GuardJob>> {
    let Some(guard) = history.config.guard else {
        return Ok(None);
    };
    if !matches!(
        text_of(input, &["hook_event_name"]),
        Some("Stop" | "AfterAgent")
    ) {
        return Ok(None);
    }
    // After a "fix" request Claude Code goes on and then stops again. That
    // second stop is not checked, so the two never go round in circles.
    if input.get("stop_hook_active").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    let Some(settings) = history
        .config
        .decider
        .clone()
        .or_else(|| history.config.ai.clone())
    else {
        return Ok(None);
    };
    if history.root_for(dir).is_none() {
        return Ok(None);
    }
    let Some(task) = history.last_task(Some(dir))? else {
        return Ok(None);
    };
    let (asked, report) = ontask::task_changes(history, task.id)?;
    let (items, not_checked) = ontask::items(history, &report);
    if items.is_empty() {
        return Ok(None);
    }
    let signs = ontask::signs(history, task.id, &report);
    // Kept like every other answer: the window and `undone ontask` show it
    // afterwards without asking again.
    let options = ontask::Options {
        keep_in: Some(history.data_dir().join("answers")),
        fresh: false,
        waiting: true,
        kept_only: false,
    };
    Ok(Some(GuardJob {
        agent: Agent::parse(agent),
        guard,
        task: task.id,
        settings,
        asked,
        items,
        not_checked,
        signs,
        options,
        launch: launch.clone(),
    }))
}

impl GuardJob {
    /// Asks the model. Returns what the agent prints for the person, and in
    /// "fix" mode what it reads itself; for an agent that cannot show it,
    /// nothing (the answer is kept for the window). Never fails: a check
    /// that cannot be made becomes a note, and the agent goes on.
    pub fn run(self) -> Option<String> {
        let outcome = ontask::check(
            &self.settings,
            &self.asked,
            &self.items,
            self.not_checked,
            &self.options,
        )
        .map(|mut outcome| {
            ontask::good_faith(
                &mut outcome,
                &self.settings,
                &self.asked,
                &self.items,
                &self.signs,
                &self.options,
            );
            outcome
        });
        // Only Claude Code shows what a stop hook prints. For the others the
        // answer is kept, and the window shows it without asking again.
        if self.agent != Some(Agent::Claude) {
            return None;
        }
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                return Some(note(format!("Undone could not check this task: {error}")));
            }
        };
        let checked = outcome
            .changes
            .iter()
            .filter(|change| change.on_task.is_some())
            .count();
        let doubtful = ontask::doubtful(&outcome);
        let model = &outcome.model;
        let mut found = if doubtful.is_empty() {
            format!(
                "Undone: {model} checked {}, and all of them look like part of what you asked for.",
                count(checked, "change")
            )
        } else {
            let width = doubtful
                .iter()
                .map(|change| change.path.chars().count())
                .max()
                .unwrap_or(0)
                .min(46);
            let rows: Vec<String> = doubtful
                .iter()
                .map(|change| {
                    format!(
                        "  {:>3.0}%  {:<width$}  {}",
                        change.on_task.unwrap_or(0.0) * 100.0,
                        change.path,
                        change.what
                    )
                })
                .collect();
            format!(
                "Undone: {model} thinks {} of {checked} changes {} not part of what you asked for:\n{}",
                doubtful.len(),
                if doubtful.len() == 1 { "was" } else { "were" },
                rows.join("\n")
            )
        };
        // The work as a whole gets a sentence only when the model is worried.
        let faith = outcome.good_faith.as_ref();
        if let Some(worry) = faith.and_then(ontask::worry) {
            found.push_str(&format!("\n{model} also thinks {worry}."));
        }
        // Too much work cannot be taken back; work that did harm can.
        let harm = faith.filter(|faith| faith.harm_worry());
        if doubtful.is_empty() && harm.is_none() {
            return Some(note(found));
        }
        let undo = self
            .launch
            .command_line(&format!("undo {} --path <file>", self.task));
        match self.guard {
            Guard::Warn if doubtful.is_empty() => {
                Some(note(format!("{found}\nTo take a file back: {undo}")))
            }
            Guard::Warn => Some(note(format!("{found}\nTo take one back: {undo}"))),
            Guard::Fix => {
                let reason = self.fix_request(&outcome, &doubtful, harm, &undo);
                let shown = if doubtful.is_empty() {
                    format!(
                        "{found}\nThe agent was asked to put that right, or to say why the task needed it."
                    )
                } else {
                    format!(
                        "{found}\nThe agent was asked to take them back, or to say why the task needed them."
                    )
                };
                // "block" keeps Claude Code from stopping: it reads the
                // reason and goes on.
                Some(
                    json!({ "decision": "block", "reason": reason, "systemMessage": shown })
                        .to_string(),
                )
            }
        }
    }

    /// What the agent itself reads in "fix" mode: the doubtful changes and
    /// what to do about each, and what may have made the project worse.
    fn fix_request(
        &self,
        outcome: &ontask::Outcome,
        doubtful: &[&ontask::Verdict],
        harm: Option<&ontask::GoodFaith>,
        undo: &str,
    ) -> String {
        let mut request = format!(
            "Undone's on-task check ({}) compared your changes with what the user asked for (\"{}\").",
            outcome.model, outcome.task
        );
        if !doubtful.is_empty() {
            // Many files deleted in the top folder are one row, "(top
            // folder)", which is not a path the undo tool could take.
            let paths: Vec<&str> = doubtful
                .iter()
                .map(|change| change.path.as_str())
                .filter(|path| !path.starts_with('('))
                .collect();
            let list: Vec<String> = doubtful
                .iter()
                .map(|change| {
                    format!(
                        "- {}: {} (chance it belongs to the task: {:.0}%)",
                        change.path,
                        change.what,
                        change.on_task.unwrap_or(0.0) * 100.0
                    )
                })
                .collect();
            request.push_str(&format!(
                " These look like they were NOT part of it:\n{}\n\n\
                 For each one: if the task really needed it, keep it and tell the user why in one sentence. If not, put it back exactly as it was before the task: \
                 use the undo_changes tool with to={} and paths={}, or run `{undo}` (one --path per file). For a moved or renamed file, give the old and the new path. \
                 Do not touch the other changes, and do not repair files by hand.",
                list.join("\n"),
                self.task,
                json!(paths),
            ));
        }
        if let Some(faith) = harm {
            let signs: Vec<String> = faith
                .harm_signs
                .iter()
                .take(8)
                .map(|sign| format!("- {sign}"))
                .collect();
            request.push_str(&format!(
                "\n\nIt also sees a chance of {:.0}% that your work made the project worse or hid a problem instead of solving it.{}\n\
                 If the task really needed that, tell the user why in one sentence. If not, put it right: bring back the checks and tests you removed or switched off, and finish what you left unfinished.",
                faith.harm.unwrap_or(0.0) * 100.0,
                if signs.is_empty() {
                    String::new()
                } else {
                    format!(" What it found:\n{}", signs.join("\n"))
                },
            ));
        }
        request
            .push_str(" The check is an opinion, not a fact: when you are unsure, ask the user.");
        request
    }
}

/// A line Claude Code shows to the person. The model does not read it.
fn note(text: String) -> String {
    json!({ "systemMessage": text }).to_string()
}

/// "1 change", "3 changes".
pub(super) fn count(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}
