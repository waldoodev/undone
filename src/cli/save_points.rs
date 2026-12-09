//! The everyday commands: protect a folder, list the save points, see what
//! changed, go back, and tidy the history.

use super::output::{
    counts, plural, print_json, print_point, print_undo, print_warnings, size, when,
};
use super::paths::current_dir;
use super::{Context, last_task, text};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use undone::ChangeKind;
use undone::agents;
use undone::engine::display_path;

pub(super) fn protect(
    ctx: &Context,
    dir: &Path,
    excludes: &[String],
    anyway: bool,
) -> Result<(), String> {
    let mut history = ctx.open()?;
    history.anyway = anyway;
    let (root, outcome) = history.protect(dir, excludes).map_err(text)?;
    // An agent that goes by rules in its own instructions learns of the
    // new folder.
    agents::sync_everywhere(&history, &ctx.locations.launch);
    if ctx.json {
        print_json(&serde_json::json!({
            "folder": display_path(&root.path),
            "point": outcome.point,
            "warnings": outcome.warnings,
        }));
        return Ok(());
    }
    println!("Now protecting {}", display_path(&root.path));
    if let Some(point) = &outcome.point {
        println!(
            "Saved a first copy: {} (save point #{}).",
            plural(point.counts.added, "file"),
            point.id
        );
    }
    print_warnings(&outcome.warnings);
    Ok(())
}

pub(super) fn status(ctx: &Context) -> Result<(), String> {
    let status = ctx.open()?.status().map_err(text)?;
    let home = &ctx.locations.home;
    let now = undone::engine::now_ms();
    // The agents on this computer: whether they tell Undone about their
    // work wherever they are started, and when one last did.
    let reports: Vec<(agents::Agent, bool, Option<i64>)> = agents::found_agents()
        .into_iter()
        .map(|agent| {
            (
                agent,
                agents::connected_everywhere(agent, &ctx.locations.launch),
                agents::last_heard(home, agent),
            )
        })
        .collect();
    // Not for a run that is held to a sandbox: it starts nothing at sign-in.
    let startup = undone::startup::Place::here(ctx.locations.sandbox.is_some());
    if ctx.json {
        let mut value = serde_json::to_value(&status).map_err(|error| error.to_string())?;
        if let Some(object) = value.as_object_mut() {
            let list: Vec<serde_json::Value> = reports
                .iter()
                .map(|(agent, everywhere, heard)| {
                    serde_json::json!({
                        "agent": agent.id(),
                        "connected_everywhere": everywhere,
                        "last_heard_ms": heard,
                    })
                })
                .collect();
            object.insert("agents".into(), list.into());
            object.insert("watching".into(), undone::watch::running(home).into());
            if let Some(place) = &startup {
                object.insert("starts_at_sign_in".into(), place.is_on().into());
            }
        }
        print_json(&value);
        return Ok(());
    }
    if let Some(sandbox) = &status.sandbox {
        println!("Sandbox:        {sandbox}  (nothing outside this folder is touched)");
    }
    println!("History:        {}", status.data_dir);
    if status.roots.is_empty() {
        println!("Protected:      nothing yet. Start with: undone setup");
    }
    for root in &status.roots {
        println!(
            "Protected:      {}  ({})",
            root.path,
            plural(root.entries, "item")
        );
    }
    println!("Save points:    {}", status.points);
    println!(
        "Saved versions: {}, using {}",
        status.stored_versions,
        size(status.stored_bytes)
    );
    println!(
        "Left alone:     {}; files over {}",
        status.excludes.join(", "),
        size(status.max_file_bytes)
    );
    println!(
        "Watching:       {}",
        if undone::watch::running(home) {
            "on, in the background"
        } else if undone::watch::switched_off(home) {
            "off (on again: undone watch on)"
        } else {
            "not running right now (the next undone command starts it)"
        }
    );
    if let Some(place) = &startup {
        println!(
            "At sign-in:     {}",
            if place.is_on() {
                "the watcher starts by itself (take it back: undone startup off)"
            } else {
                "the watcher does not start by itself (switch it on: undone startup on)"
            }
        );
    }
    use undone::update::{self, Updates};
    let updates = update::mode(home);
    let version = match (update::known_newer(home), update::problem(home)) {
        (Some(latest), Some(problem)) => format!(
            "{} (newer: {latest}; installing it by itself did not work: {problem}. Try: undone update)",
            update::VERSION
        ),
        (Some(latest), None) => format!(
            "{} (newer: {latest}. To install it: undone update)",
            update::VERSION
        ),
        // A copy built by hand from the code, before the project had a
        // release page: it has nowhere to look.
        (None, _) if update::source().is_none() => format!(
            "{} (this copy does not know where new versions are published, so it does not look for them)",
            update::VERSION
        ),
        (None, _) => format!(
            "{} ({})",
            update::VERSION,
            match updates {
                Updates::Off => "never looks for a newer one; look yourself: undone update --check",
                Updates::Tell => "looks for a newer one once a day and tells you",
                Updates::Auto => "looks for a newer one once a day and installs it by itself",
            }
        ),
    };
    println!("Version:        {version}");
    for (number, (agent, everywhere, heard)) in reports.iter().enumerate() {
        let head = if number == 0 { "AI agents:" } else { "" };
        let ago = heard.map(|heard| {
            let minutes = (now - heard).max(0) / 60_000;
            match minutes {
                0 => "a moment ago".to_string(),
                1..=119 => format!("{minutes} min ago"),
                120..=2879 => format!("{} hours ago", minutes / 60),
                _ => format!("{} days ago", minutes / 1440),
            }
        });
        let state = match (everywhere, ago) {
            (true, Some(ago)) => format!(
                "reports its work in every folder (last heard from it {ago})"
            ),
            (true, None) if *agent == agents::Agent::Codex => {
                "connected, but its hooks have not reported yet. Codex runs new hooks only after you approve them: start Codex, type /hooks and trust Undone's. (Meanwhile it goes by the rules in its AGENTS.md files and reports its work by a command.)".to_string()
            }
            (true, None) => {
                "connected, not heard from yet: start it anew and ask it for something".to_string()
            }
            (false, Some(ago)) => format!(
                "reports its work inside connected projects only (last heard from it {ago}). Every folder: undone connect --everywhere"
            ),
            (false, None) => "not connected. Connect it: undone connect --everywhere".to_string(),
        };
        println!("{head:<15} {}: {state}", agent.title());
    }
    Ok(())
}

pub(super) fn mark(
    ctx: &Context,
    label: Option<String>,
    agent: Option<String>,
) -> Result<(), String> {
    let mut history = ctx.open()?;
    let outcome = history.mark(label, agent).map_err(text)?;
    if ctx.json {
        print_json(&outcome);
        return Ok(());
    }
    match &outcome.point {
        // A version with a name: say how to get back to it.
        Some(point) if point.agent.is_none() && point.label.is_some() => println!(
            "Saved as \"{}\": save point #{}{}.\nTo go back to it: undone undo {}",
            point.label.as_deref().unwrap_or_default(),
            point.id,
            counts(point),
            point.id
        ),
        Some(point) => println!("Save point #{} recorded{}.", point.id, counts(point)),
        None => println!(
            "Nothing has changed since save point #{}.",
            history.last_point()
        ),
    }
    print_warnings(&outcome.warnings);
    Ok(())
}

pub(super) fn log(ctx: &Context, limit: usize) -> Result<(), String> {
    let points = ctx.open()?.log(limit).map_err(text)?;
    if ctx.json {
        print_json(&points);
    } else if points.is_empty() {
        println!("No save points yet. Start with: undone protect <folder>");
    } else {
        for point in &points {
            print_point(point);
        }
    }
    Ok(())
}

/// `undone diff [point]`, or with `--task`: since the start of the agent's
/// last task that changed something in the current folder.
pub(super) fn diff(ctx: &Context, point: Option<u64>, task: bool) -> Result<(), String> {
    let history = ctx.open()?;
    let (since, dir) = if task {
        let dir = current_dir()?;
        let shown = match history.task_to_show(&dir).map_err(text)? {
            Some(task) => task,
            None => last_task(&history)?,
        };
        (Some(shown.id), Some(dir))
    } else {
        (point, None)
    };
    let (since, items, warnings) = history.diff_in(since, None, dir.as_deref()).map_err(text)?;
    if ctx.json {
        print_json(&serde_json::json!({
            "since": since,
            "changes": items,
            "warnings": warnings,
        }));
        return Ok(());
    }
    // Sorted the way the window sorts it: renames, moves and functions,
    // with the risky changes first.
    let mut diffs = history.compare(since, None).map_err(text)?;
    if let Some(root) = dir.as_deref().and_then(|dir| history.root_for(dir)) {
        diffs.retain(|diff| diff.root_path == root.path);
    }
    let report = undone::analyze::analyze(&history, &diffs);
    if items.is_empty() || report.is_empty() {
        println!("Nothing has changed since save point #{since}.");
    } else {
        println!("Changed since save point #{since}:");
        println!();
        for line in undone::analyze::as_text(&report) {
            println!("{line}");
        }
    }
    print_warnings(&warnings);
    Ok(())
}

pub(super) fn undo(
    ctx: &Context,
    point: Option<u64>,
    task: bool,
    paths: &[PathBuf],
    dry_run: bool,
) -> Result<ExitCode, String> {
    let mut history = ctx.open()?;
    let mut only = paths.to_vec();
    let mut target = point;
    if task {
        // A task is undone in the folder it ran in, not everywhere. And it
        // is the last task that changed something: an agent that is asked
        // to "undo that" is already in a new task when it runs this.
        let dir = current_dir()?;
        let meant = history
            .undo_that(&dir)
            .and_then(|that| that.task())
            .map_err(|error| {
                format!("{error} (undone redo, or undone undo <number>; see undone log)")
            })?;
        if !ctx.json {
            println!(
                "Going back to the start of task #{}: {}",
                meant.id,
                meant.label.as_deref().unwrap_or("(no words recorded)")
            );
        }
        target = Some(meant.id);
        if only.is_empty() {
            only.push(dir);
        }
    }
    let report = history.undo(target, &only, dry_run).map_err(text)?;
    Ok(print_undo(&report, ctx.json))
}

pub(super) fn redo(ctx: &Context) -> Result<ExitCode, String> {
    let report = ctx.open()?.redo().map_err(text)?;
    Ok(print_undo(&report, ctx.json))
}

/// `undone history <file>`: every saved version of one file.
pub(super) fn file_history(ctx: &Context, file: &Path) -> Result<(), String> {
    let (path, versions) = ctx.open()?.file_history(file).map_err(text)?;
    if ctx.json {
        print_json(&serde_json::json!({ "path": path, "versions": versions }));
        return Ok(());
    }
    if versions.is_empty() {
        println!("No saved version of {path} yet.");
        return Ok(());
    }
    println!(
        "History of {path}: {} (newest first)",
        plural(versions.len(), "version")
    );
    println!();
    for version in &versions {
        let what = match version.what {
            ChangeKind::Added => "added",
            ChangeKind::Deleted => "deleted",
            _ => "changed",
        };
        let agent = version
            .point
            .agent
            .as_ref()
            .map(|agent| format!("  [{agent}]"))
            .unwrap_or_default();
        let bytes = version.size.map(size).unwrap_or_default();
        println!(
            "#{:<4} {}  {what:<8} {bytes:>10}   {}{agent}",
            version.point.id,
            when(version.point.time_ms),
            version.point.label.as_deref().unwrap_or("-")
        );
    }
    println!();
    println!(
        "To bring a version back:  undone undo <number> --path {}",
        file.display()
    );
    Ok(())
}

const DAY_MS: i64 = 86_400_000;

/// `undone clean`: only says what would go unless `yes` is set.
pub(super) fn clean(
    ctx: &Context,
    keep_days: Option<u32>,
    keep_last: Option<u64>,
    yes: bool,
) -> Result<(), String> {
    let mut history = ctx.open()?;
    let before = history.status().map_err(text)?;
    let keep_from = match (keep_days, keep_last) {
        (Some(days), _) => history
            .first_point_since(undone::engine::now_ms() - i64::from(days) * DAY_MS)
            .map_err(text)?,
        (None, Some(count)) => (history.last_point() + 1).saturating_sub(count.max(1)),
        // Neither: every save point stays, only leftovers go.
        (None, None) => history.first_point(),
    };
    let report = history.clean(keep_from, !yes).map_err(text)?;
    if ctx.json {
        print_json(&report);
        return Ok(());
    }

    println!(
        "History: {}, {}, using {}.",
        plural(before.points as usize, "save point"),
        plural(before.stored_versions as usize, "saved version"),
        size(before.stored_bytes)
    );
    let what = format!(
        "{} and {}",
        plural(report.points_removed as usize, "save point"),
        plural(report.versions_removed as usize, "saved version")
    );
    if report.points_removed == 0 && report.versions_removed == 0 {
        println!("Nothing to remove.");
    } else if report.dry_run {
        println!("Would remove {what}, freeing {}.", size(report.bytes_freed));
        if report.points_left > 0 {
            println!(
                "The oldest save point left would be #{}.",
                report.oldest_kept
            );
        } else {
            println!("No save point would be left.");
        }
        println!(
            "Nothing was removed. To do it, run the same command with --yes. It cannot be undone."
        );
    } else {
        println!("Removed {what}. Freed {}.", size(report.bytes_freed));
        if report.points_left > 0 {
            println!("The oldest save point is now #{}.", report.oldest_kept);
        } else {
            println!("No save points are left.");
        }
    }
    if keep_days.is_none() && keep_last.is_none() && report.points_left > 1 {
        println!();
        println!("To remove old save points too:");
        println!("  undone clean --keep-days 30     keep the last 30 days");
        println!("  undone clean --keep-last 100    keep the newest 100 save points");
    }
    Ok(())
}

pub(super) fn forget(ctx: &Context, dir: &Path) -> Result<(), String> {
    let mut history = ctx.open()?;
    let root = history.forget(dir).map_err(text)?;
    agents::sync_everywhere(&history, &ctx.locations.launch);
    drop(history);
    if ctx.json {
        print_json(&serde_json::json!({ "folder": display_path(&root.path) }));
        return Ok(());
    }
    println!(
        "Stopped protecting {}. The folder itself was not touched.",
        display_path(&root.path)
    );
    println!("Its saved copies are removed the next time you run: undone clean --yes");
    Ok(())
}
