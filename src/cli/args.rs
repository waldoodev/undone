//! The commands and their options, the way `clap` reads them.

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "undone",
    version,
    about = "An undo button for your files: save points you can always go back to."
)]
pub(super) struct Cli {
    /// Print JSON instead of text (for scripts and AI agents).
    #[arg(long, global = true)]
    pub(super) json: bool,
    /// Only work inside this folder; refuse everything outside it.
    #[arg(long, global = true, value_name = "FOLDER")]
    pub(super) sandbox: Option<PathBuf>,
    /// Where the history is kept.
    #[arg(long, global = true, value_name = "FOLDER")]
    pub(super) home: Option<PathBuf>,
    /// Work as if started in this folder (the project), wherever the
    /// command is run from. For AI agents that run in another folder.
    #[arg(short = 'C', long, global = true, value_name = "FOLDER")]
    pub(super) project: Option<PathBuf>,
    #[command(subcommand)]
    pub(super) command: Option<Command>,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Set up a project step by step: pick the folder, connect your AI agents. Where nobody can be asked (an AI agent runs it, or with --yes) it does the same in one go.
    Setup {
        /// The project folder (default: the folder you are in).
        dir: Option<PathBuf>,
        /// Connect this agent without asking: claude, codex, gemini, or any for every other agent (can be given more than once).
        #[arg(long = "agent")]
        agents: Vec<String>,
        /// Ask nothing: protect the folder and connect the agents found on this computer.
        #[arg(long)]
        yes: bool,
        /// Every folder inside it becomes a project of its own (for a folder that holds several).
        #[arg(long)]
        each: bool,
    },
    /// Start protecting a folder and save a first copy of it.
    Protect {
        dir: PathBuf,
        /// A file or folder name to leave alone (can be given more than once).
        #[arg(long = "exclude")]
        excludes: Vec<String>,
        /// Also a whole drive, the home folder or a folder of the system.
        #[arg(long)]
        anyway: bool,
    },
    /// A live test: records, undoes and redoes changes in a scratch folder, then says what works here and what is still to do (what to start anew included).
    Check,
    /// Show what is protected and how much space the history uses.
    Status,
    /// Record a save point now. With a name it is a version you can find and go back to: undone mark "before the redesign"
    Mark {
        /// A name for this version.
        name: Option<String>,
        /// The same, as an option.
        #[arg(short = 'm', long, conflicts_with = "name")]
        label: Option<String>,
        /// The AI agent this save point belongs to.
        #[arg(long)]
        agent: Option<String>,
    },
    /// List save points, newest first.
    Log {
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Show what changed since a save point (default: the last one).
    Diff {
        point: Option<u64>,
        /// Since the start of the AI agent's last task that changed something, in this folder.
        #[arg(long, conflicts_with = "point")]
        task: bool,
    },
    /// Put everything back the way it was at a save point (default: the last one).
    Undo {
        point: Option<u64>,
        /// Go back to the start of the AI agent's last task that changed something, in this folder.
        #[arg(long, conflicts_with = "point")]
        task: bool,
        /// Only put back this file or folder (can be given more than once).
        #[arg(long = "path")]
        paths: Vec<PathBuf>,
        /// Only show what would happen.
        #[arg(long)]
        dry_run: bool,
    },
    /// Take the last undo back.
    Redo,
    /// List every saved version of one file, newest first.
    History { file: PathBuf },
    /// Remove old save points and saved copies nobody needs any more (shows what would go; add --yes to do it).
    Clean {
        /// Keep the save points of the last N days.
        #[arg(long, conflicts_with = "keep_last")]
        keep_days: Option<u32>,
        /// Keep the newest N save points.
        #[arg(long)]
        keep_last: Option<u64>,
        /// Really remove. This cannot be undone.
        #[arg(long)]
        yes: bool,
    },
    /// Stop protecting a folder. The folder itself is not touched.
    Forget { dir: PathBuf },
    /// Undone watches by itself, in the background: every saved version of every file is kept. `on`, `off` or `status`; with nothing, it watches here in the terminal (stop with Ctrl+C).
    Watch {
        #[arg(value_parser = ["on", "off", "status"])]
        mode: Option<String>,
        /// Run as the background watcher (started by Undone itself).
        #[arg(long, hide = true)]
        background: bool,
    },
    /// Start the watcher by itself when you sign in to this computer, so changes are recorded from the first minute: `on`, `off` or `status`. It is off until you switch it on.
    Startup {
        #[arg(value_parser = ["on", "off", "status"])]
        mode: Option<String>,
        /// What the system runs at sign-in: starts the watcher and ends.
        #[arg(long, hide = true, conflicts_with = "mode")]
        now: bool,
    },
    /// Open the Undone window in this terminal (also what `undone` alone does).
    Ui {
        /// Write one frame as an HTML file instead (for screenshots).
        #[arg(long, hide = true)]
        snapshot: Option<PathBuf>,
        #[arg(long, hide = true, default_value = "150x46")]
        size: String,
        /// Keys to press before the snapshot (J/K = down/up, \n = enter).
        #[arg(long, hide = true, default_value = "")]
        keys: String,
        #[arg(long, hide = true, default_value_t = 12)]
        ticks: u64,
        /// Write this many frames in a row (for an animation).
        #[arg(long, hide = true, default_value_t = 1)]
        frames: usize,
        /// Show the first-time setup in the snapshot.
        #[arg(long, hide = true)]
        setup: bool,
    },
    /// Open the timeline in the browser instead (this computer only).
    Web {
        #[arg(long, default_value_t = 7777)]
        port: u16,
        /// Do not open the browser, only print the address.
        #[arg(long)]
        no_open: bool,
    },
    /// Set up the AI model that explains changes (local or hosted).
    Ai {
        #[command(subcommand)]
        action: AiAction,
    },
    /// Ask the AI model what a step changed, in plain words.
    Explain {
        /// Save point to explain (default: the last AI agent task in this folder).
        point: Option<u64>,
    },
    /// Did the agent stay on task? A model says which changes were not part of what you asked for, and whether the work cut corners or did more than needed.
    Ontask {
        /// The task to check, by its number in `undone tasks` (default: the last one in this folder).
        task: Option<u64>,
        /// Ask the model again, even when an earlier answer to the same question is kept.
        #[arg(long)]
        fresh: bool,
    },
    /// Install the newest version of Undone. `--check` only says whether there is one. `off`, `tell` or `auto`: never look, tell me (the default), or install by itself.
    Update {
        #[arg(value_parser = ["off", "tell", "auto"])]
        mode: Option<String>,
        /// Only say whether there is a newer version.
        #[arg(long, conflicts_with = "mode")]
        check: bool,
    },
    /// List the AI agent tasks and what each one changed.
    Tasks {
        #[arg(short = 'n', long, default_value_t = 10)]
        limit: usize,
    },
    /// Start an AI agent task: a save point that keeps what was asked for. For agents without hooks; `undo --task` goes back to it.
    Task {
        /// What was asked for, in the person's words.
        request: String,
        /// The agent's name in the history.
        #[arg(long, default_value = "agent")]
        agent: String,
    },
    /// Connect AI coding agents in this folder, so they take save points by themselves.
    Connect {
        /// The project folder (default: the current one).
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// claude, codex, gemini, or any: rules in AGENTS.md for every other agent (can be given more than once; default: every one of the first three that is installed).
        #[arg(long = "agent")]
        agents: Vec<String>,
        /// Not for one folder: make the agents (claude, codex, gemini) tell Undone about their work wherever they are started, so an agent opened in another folder is still seen as the agent. Setup does this by itself.
        #[arg(long)]
        everywhere: bool,
    },
    /// Print the rules that teach any AI agent to use Undone, and the setting for apps that take MCP servers.
    Instructions,
    /// Take back what `connect` did. The history stays.
    Disconnect {
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Take back `connect --everywhere` instead.
        #[arg(long)]
        everywhere: bool,
    },
    /// Run any command (for example an AI agent) with a save point before and a report after.
    Run {
        /// A name for the agent in the history (default: the command's name).
        #[arg(long)]
        agent: Option<String>,
        #[arg(required = true, last = true)]
        command: Vec<String>,
    },
    /// Called by an AI agent's hooks; reads the hook's JSON from standard input.
    Hook { agent: String },
    /// Serve the Undone tools to an AI agent (MCP, over standard input/output).
    Mcp {
        /// The project the tools work on (default: the agent's project, or the current folder).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub(super) enum AiAction {
    /// Use a model: ollama, lmstudio, llamacpp, vllm, jan, localai, deepseek, openai, openrouter, groq, mistral, together, moonshot, qwen, or custom. Or jev: a decision model that only does the on-task check (undone ontask), next to whichever model explains.
    Setup {
        provider: String,
        /// Server address, e.g. http://localhost:11434/v1 (needed for custom).
        #[arg(long)]
        url: Option<String>,
        /// Model name (default: the provider's usual one, or the first the server lists).
        #[arg(long)]
        model: Option<String>,
        /// Environment variable that holds the API key (the key itself is never saved).
        #[arg(long)]
        key_env: Option<String>,
    },
    /// Check every AI agent task by itself when the agent stops: warn (tell you which changes you did not ask for), fix (also ask the agent to take them back or say why; Claude Code), or off.
    Guard {
        #[arg(value_parser = ["warn", "fix", "off"])]
        mode: String,
    },
    /// Show the model in use and test that it answers.
    Status,
    /// List the models the server offers.
    Models,
    /// Stop using an AI model.
    Off,
}
