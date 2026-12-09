//! Where the history is kept, and how an agent has to start this program
//! to reach the same history.

use super::args::Cli;
use std::path::{Path, PathBuf};
use undone::agents::Launch;
use undone::engine::display_path;

pub(super) struct Locations {
    pub(super) home: PathBuf,
    pub(super) sandbox: Option<PathBuf>,
    pub(super) launch: Launch,
}

pub(super) fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn default_data_dir() -> Result<PathBuf, String> {
    let dir = if cfg!(windows) {
        env_path("LOCALAPPDATA").map(|dir| dir.join("Undone"))
    } else if cfg!(target_os = "macos") {
        env_path("HOME").map(|dir| dir.join("Library/Application Support/Undone"))
    } else {
        env_path("XDG_DATA_HOME")
            .map(|dir| dir.join("undone"))
            .or_else(|| env_path("HOME").map(|dir| dir.join(".local/share/undone")))
    };
    dir.ok_or_else(|| "cannot find a place to keep the history; set UNDONE_HOME".to_string())
}

fn absolute(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Where the history is kept, the sandbox folder if one is set, and how an
/// agent has to start us to get the same two.
pub(super) fn locations(cli: &Cli) -> Result<Locations, String> {
    // A locked build can carry its sandbox folder from the build itself
    // (UNDONE_BUILT_SANDBOX when it is compiled), so that it starts with
    // nothing else set. What is given at run time comes first.
    let sandbox = cli
        .sandbox
        .clone()
        .or_else(|| env_path("UNDONE_SANDBOX"))
        .or_else(|| {
            option_env!("UNDONE_BUILT_SANDBOX")
                .filter(|dir| cfg!(feature = "sandbox-only") && !dir.is_empty())
                .map(PathBuf::from)
        });
    if cfg!(feature = "sandbox-only") && sandbox.is_none() {
        return Err("this is a development build that only works inside a sandbox folder.\nSet UNDONE_SANDBOX to that folder first (or pass --sandbox); nothing outside it will be touched.".into());
    }
    let chosen_home = cli.home.clone().or_else(|| env_path("UNDONE_HOME"));
    let home = match (&chosen_home, &sandbox) {
        (Some(home), _) => home.clone(),
        (None, Some(sandbox)) => sandbox.join(".undone-data"),
        (None, None) => default_data_dir()?,
    };
    let exe = std::env::current_exe()
        .map_err(|error| format!("cannot find this program's own path: {error}"))?;
    let mut args = Vec::new();
    if let Some(sandbox) = &sandbox {
        args.extend(["--sandbox".to_string(), absolute(sandbox)]);
    }
    if let Some(home) = &chosen_home {
        args.extend(["--home".to_string(), absolute(home)]);
    }
    Ok(Locations {
        home,
        sandbox,
        launch: Launch {
            exe: display_path(&exe.to_string_lossy()),
            args,
        },
    })
}

pub(super) fn current_dir() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|error| format!("cannot find the current folder: {error}"))
}
