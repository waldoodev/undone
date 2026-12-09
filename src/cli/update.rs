//! `undone update`: a newer version of Undone itself.

use super::output::print_json;
use super::{Context, text};
use undone::update::{self, Updates, VERSION};

const NO_SOURCE: &str = "this build does not know where Undone is published, so it cannot look for a newer version. Update it the way you installed it";

/// `undone update`: install the newest version now. With `--check` only
/// say whether there is one. With `off`, `tell` or `auto`: what Undone does
/// about newer versions from now on.
pub(super) fn update(ctx: &Context, mode: Option<&str>, check: bool) -> Result<(), String> {
    if let Some(mode) = mode {
        return set(ctx, mode);
    }
    let source = update::source().ok_or(NO_SOURCE)?;
    // In a sandbox nothing outside it is read, and no program is replaced.
    if let Some(sandbox) = &ctx.locations.sandbox {
        let inside = std::fs::canonicalize(&source)
            .ok()
            .zip(std::fs::canonicalize(sandbox).ok())
            .is_some_and(|(source, sandbox)| source.starts_with(sandbox));
        if !inside {
            return Err(
                "in a sandbox Undone only looks for a version in a folder inside it (UNDONE_FROM)"
                    .to_string(),
            );
        }
        if !check {
            return Err(
                "in a sandbox Undone does not replace its own program. (To look only: undone update --check)"
                    .to_string(),
            );
        }
    }
    let latest = update::look(&ctx.locations.home, &source).map_err(text)?;
    let newer = update::newer(&latest, VERSION);
    if !newer || check {
        if ctx.json {
            print_json(
                &serde_json::json!({ "current": VERSION, "latest": latest, "newer": newer }),
            );
        } else if newer {
            println!("A newer version is out: {latest} (you have {VERSION}).");
            println!("To install it: undone update");
        } else {
            println!("You have the newest version ({VERSION}).");
        }
        return Ok(());
    }

    eprintln!("Downloading Undone {latest}...");
    let said = update::install(&source).map_err(text)?;
    if ctx.json {
        print_json(
            &serde_json::json!({ "current": VERSION, "latest": latest, "newer": true, "installed": said }),
        );
        return Ok(());
    }
    println!("Undone is updated: {said} (it was {VERSION}).");
    println!(
        "The download was checked against its published checksum. The background watcher changes over by itself in a few seconds; a window that is open keeps the old version until you close it."
    );
    Ok(())
}

fn set(ctx: &Context, mode: &str) -> Result<(), String> {
    let updates = match mode {
        "off" => Updates::Off,
        "auto" => Updates::Auto,
        _ => Updates::Tell,
    };
    let mut history = ctx.open()?;
    history.config.updates = updates;
    history.save_config().map_err(text)?;
    if ctx.json {
        print_json(&serde_json::json!({ "updates": updates }));
        return Ok(());
    }
    println!("{}", describe(updates));
    Ok(())
}

/// What a mode means, in one or two sentences.
pub(super) fn describe(updates: Updates) -> &'static str {
    match updates {
        Updates::Off => {
            "Undone does not look for newer versions. (To look yourself: undone update --check)"
        }
        Updates::Tell => {
            "Undone looks for a newer version once a day and tells you, in the window and in `undone status`. It installs nothing by itself. (Never look: undone update off. Install by itself: undone update auto)"
        }
        Updates::Auto => {
            "Undone looks for a newer version once a day and installs it by itself. The download is checked against its published checksum and started once before it replaces anything. (Only tell me: undone update tell)"
        }
    }
}
