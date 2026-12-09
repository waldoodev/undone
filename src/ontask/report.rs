//! The outcome of a check as plain text.

use super::faith::faith_lines;
use super::{DOUBT, MAX_ITEMS, Outcome, Verdict};

/// A long path cut from the left, so that the file name stays.
pub(super) fn shorter(path: &str, max: usize) -> String {
    let count = path.chars().count();
    if count <= max {
        path.to_string()
    } else {
        format!(
            "...{}",
            path.chars().skip(count - (max - 3)).collect::<String>()
        )
    }
}

/// The outcome in plain words: the changes that probably do not belong to
/// the task first.
pub fn as_text(outcome: &Outcome) -> String {
    const PATH_MAX: usize = 46;
    let group = |wanted: fn(Option<f64>) -> bool| {
        outcome
            .changes
            .iter()
            .filter(|change| wanted(change.on_task))
            .collect::<Vec<_>>()
    };
    let doubtful = group(|chance| chance.is_some_and(|chance| chance < DOUBT));
    let fine = group(|chance| chance.is_some_and(|chance| chance >= DOUBT));
    let unanswered = group(|chance| chance.is_none());
    let width = outcome
        .changes
        .iter()
        .map(|change| change.path.chars().count())
        .max()
        .unwrap_or(0)
        .min(PATH_MAX);
    let row = |change: &Verdict| {
        let chance = change
            .on_task
            .map(|chance| format!("{:>3.0}%", chance * 100.0))
            .unwrap_or_else(|| "   ?".to_string());
        format!(
            "  {chance}  {:<width$}  {}",
            shorter(&change.path, PATH_MAX),
            change.what
        )
    };

    let asked = doubtful.len() + fine.len();
    let tokens = outcome.input_tokens + outcome.output_tokens;
    let cost = if outcome.reused {
        " (an earlier answer, kept on this computer: nothing was sent now)".to_string()
    } else if tokens > 0 {
        format!(", using {tokens} tokens")
    } else {
        String::new()
    };
    let mut lines = vec![
        format!("Task: \"{}\"", outcome.task),
        format!(
            "{} judged {asked} change{}{cost}.",
            outcome.model,
            if asked == 1 { "" } else { "s" }
        ),
    ];
    if let Some(faith) = &outcome.good_faith {
        lines.extend(faith_lines(faith));
    }
    lines.push(String::new());
    if doubtful.is_empty() {
        lines.push("Every change looks like part of the task.".to_string());
    } else {
        lines.push("PROBABLY NOT PART OF THE TASK".to_string());
        lines.extend(doubtful.iter().map(|change| row(change)));
    }
    if !fine.is_empty() {
        lines.push(String::new());
        lines.push("PART OF THE TASK".to_string());
        lines.extend(fine.iter().map(|change| row(change)));
    }
    if !unanswered.is_empty() {
        lines.push(String::new());
        lines.push("NO ANSWER FOR".to_string());
        lines.extend(unanswered.iter().map(|change| row(change)));
    }
    lines.push(String::new());
    if outcome.not_checked > 0 {
        lines.push(format!("{} more changes were not asked about: one check asks about {MAX_ITEMS} at most, the risky ones first.", outcome.not_checked));
    }
    lines.push("The percentage is the model's chance that the change belongs to the task. It is an opinion, not a fact: look at a change before you take it back.".to_string());
    lines.join("\n")
}
