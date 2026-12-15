# Changelog

## 0.1.1 (2026-12-15)

- The "undo that" reminder an agent gets with a short request no longer comes up because the request names Undone itself ("is undone on?", a link to this page): the name holds the word "undo".
- What Undone says about agents that were open during the setup is now right for each of them. Claude Code picks up its hooks in a running session by itself, so the setup and `undone check` no longer say its work is listed as YOU until it is started again; they still advise a new start, which also gives it Undone's tools. Codex is recorded by the rules in its AGENTS.md files until its hooks are approved, and `undone check` says so instead of "listed as YOU".
- README: what to do about an agent that was already open.

## 0.1.0 (2026-12-09)

The first version.

### Getting started

- One-line installers, `install.sh` (macOS, Linux) and `install.ps1` (Windows): they take the program from the releases, check it against the published checksum, start it once, and put it on the PATH. They ask GitHub's API nothing (the newest release has a fixed address), and can be pointed at a folder or a web address that holds the download (`UNDONE_FROM`).
- Run again, the installer puts a newer version over one that is in use. The watcher in the background notices that its program file was replaced and hands over to the new one by itself; on Windows the old file is moved aside and removed once nothing runs it.
- Newer versions: Undone looks once a day whether one is out (one small file from the release page, nothing about you is sent) and says so in the window and in `undone status`. `undone update` installs it, with the same checks as the installer; `undone update auto` lets it install by itself, `undone update off` stops the looking.
- The Windows program needs nothing else installed (the C runtime is built in).
- A Windows user name with a space in it ("Ann Lee"): the command lines Undone writes for agents name the program by the short path Windows keeps for it, so they run in PowerShell, cmd and bash alike. PowerShell does not run a line that begins with a quoted path.
- `undone check`: a live test (it records, undoes and redoes changes in a scratch folder, never in a project) and a list of what is still to do before everything works as said: an agent session to start anew, an app to quit and open again, a new terminal for the PATH, Codex hooks to approve, the optional Jev key. The setup tells an AI agent to run it before it says "done", and again in its next session.
- The first time, `undone` begins with a setup inside the window: pick the project folder, tick the AI agents (the ones found on the computer are ticked already), and it protects the folder and connects them. `undone setup [dir]` opens it again for one more project.
- Undone watches all the time, in the background: every saved version is kept, also with the window closed. The window, any command and every AI agent hook start the watcher when it is not running (not for runs held to a sandbox). `undone watch on|off|status`.
- The watcher can start when you sign in to the computer, so changes are recorded from the first minute. It is your choice: the first-time setup asks once, in a step of its own that only a yes or a no gets past, and an AI agent that runs the setup is told to ask you and to switch nothing on by itself. `undone startup on|off|status` changes it later. A yes writes one entry: among the current user's startup programs on Windows, a launch agent on macOS, an autostart file on Linux. `undone watch off` still wins: with watching switched off, nothing is started.
- A calmer window: the arrow timeline is gone, the list is called VERSIONS, one row per version with its time first, then who and what; your own saves are versions of their own (one per burst of saving), and Undone's own save points say "Undone".
- The rules in AGENTS.md name the project (`undone -C <project> ...`), so an agent that runs in another folder (an app started in the home folder) still records its task. Outside every project, `task` lists the projects instead of suggesting to protect a big folder.
- An agent is known wherever it is started: `connect` and `setup` write the hooks of Claude Code, Codex and Gemini CLI into the agent's own settings (a copy of the file is kept), not into the project. Started in the home folder and asked to change a project, the agent's step is `AI` with its name and the request, not `YOU`. `connect --everywhere` / `disconnect --everywhere` write and remove just those hooks; `undone status` lists the agents and when each was last heard from.
- Codex: its file edits (`apply_patch`) are recorded per file; `connect` and `status` say that its hooks need approving once (`/hooks`), and the rules in AGENTS.md cover it until then. Its commands run in a sandbox that may not touch the history: they are handed to the background watcher, which runs them outside it.
- Codex is recorded wherever it is started, also before its hooks are approved: `connect` writes the list of protected folders and the two commands into Codex's own `~/.codex/AGENTS.md` (between two marker lines, a copy of the file is kept, renewed when a folder is protected or forgotten, taken out by `disconnect --everywhere`).
- Two agents at work in one project a moment apart each get their own task: `undone task` no longer takes another agent's fresh task for its own.
- A hook reads its input also when a shell put a byte order mark in front of it or sent it as UTF-16 (Windows PowerShell does, depending on its settings).
- Hook calls that are not about a protected folder are answered without opening the history. What an agent's own program writes into the conversation starts no task, and a request that changed nothing is no row in the window and not listed by `undone tasks`.
- The window shows an undo only in the project it was done in, and Undone's own changes to settings files as `SET`.
- `undone explain <task number>` explains the whole task in its own project.
- With Jev connected, the On task? button stays; on a step that is not an AI task it says why there is nothing to check.
- Explain on an AI agent's step asks Jev first (when it is connected and has not answered yet), shows its percentage per change above the explanation, and the explanation says for each change under 50% whether it was needed and why the agent made it.
- The setup has a third step for the AI help: what Explain and the on-task check are for, which model Explain will use, and a field for Jev's key (never shown, kept in the computer's key store). The window has the same as "AI help" (`i`), for when an AI agent did the setup.
- `disconnect` removes the settings files it emptied, and their folders when nothing else is in them.
- The folder picker goes anywhere: up to the top of a drive and, on Windows, on to the list of drives. A whole drive, the home folder and system folders are no longer refused; they are protected after a second yes (`protect --anyway`).
- A folder that holds several projects: `undone setup <dir> --each`, or the button "One project per folder in it" in the picker.
- An AI agent is never given an API key: `undone ai setup <provider>` run without a terminal tells it to send the person to their own terminal, and so do the rules in AGENTS.md.
- The buttons of the window go on to a second row in a narrow terminal, so every key stays visible.
- Several projects: `p` in the window lists them; pick one (only its steps are shown, and undoing a step leaves the other projects alone), all of them, or add one more.
- Cursor, VS Code (Copilot) and the Claude desktop app get the Undone tools (`connect --agent cursor|vscode|claude-desktop`); the setup lists them too.
- Explain uses the Claude or ChatGPT plan you already have, through Claude Code or Codex on the computer; no API key needed.
- Where nobody can be asked, `undone setup` does the same in one go (`--yes`, `--agent`, `--json`), so an AI agent can set a project up for itself.

### Files

- `protect`, `mark`, `log`, `diff`, `undo`, `redo`: save points for whole folders, and going back to any of them. An undo can be undone.
- `undo --path` for one file or folder, `undo --dry-run` to look first.
- `history <file>`: every saved version of one file. In the window: `v` on a file lists them (when, by whom, how big), and a click brings one back.
- Named versions: `undone mark "before the redesign"` (or `m` in the window) gives the moment a name. It has a row of its own in the list (`PIN`), and undo on that row puts every file back the way it was then.
- `watch`: records every saved version while it runs, and raises an alarm when 25 or more files change or disappear at once.
- `clean` and `forget`: remove old save points, stop protecting a folder.
- Whole drives, home folders and system folders are refused.

### Reading changes

- Changes sorted into renamed, moved, new, deleted and changed files, with changed functions for about a dozen languages.
- Risky changes first, each with a reason: passwords and keys files, emptied files, deleted databases, dependencies, build and agent settings.
- Git's internal files shown as one line that says what git did.
- The window in the terminal (`undone`), with mouse and keys, and the same history as a local web page (`undone web`).
- The window fits its colours to the terminal: 24-bit where there is, else 256 or 16 (`UNDONE_COLORS` overrides). Started without a terminal it says so instead of waiting forever.

### AI agents

- `connect` / `disconnect` for Claude Code, OpenAI Codex CLI and Gemini CLI: save points before each task and each shell command, file versions after each edit.
- Six tools for the agent over MCP: `list_changes`, `undo_changes`, `redo_changes`, `save_point`, `list_save_points`, and `check_my_work`, with which an agent asks the on-task check about its own task before it says it is done (the rules in AGENTS.md name `undone ontask` for agents without the tools).
- A prompt that sounds like "undo that" (in English, Polish, German, French, Spanish, Portuguese or Russian) gets one line back for the agent, at that moment: the tool or the command that puts every file back in one step. So an agent deep in a long session does not start repairing files by hand.
- Every other agent that can run commands (Grok, Cursor, Aider, Copilot, ...): `connect --agent any` writes rules into the project's AGENTS.md, `instructions` prints them (and the MCP setting) to paste in by hand, and `task "<request>"` starts a task from the command line.
- `run -- <command>` for everything else.
- `undo --task` and `diff --task`. "Undo that" means the last task that changed something, not the request to undo itself, and a second "undo that" right after an undo is refused instead of bringing the work back.
- The undo tool answers with the task it undid and whether every file now matches, in short JSON.
- `mcp --dir <project>` for apps that start the tool server outside the project.
- [docs/install.md](docs/install.md): installing and setting up by hand, step by step.
- [bench/](bench): "undo that", measured. The same agent and task with Undone and without, with the script to run it again and every round's numbers.

### AI models

- `explain`: any chat model with the OpenAI-style API, local or hosted, says what a step did.
- `ontask` (experimental): a decision model (Jev) or a chat model says which changes of a task were not part of what was asked for. Answers are kept, so asking again is free.
- The same check gives one more line about the task as a whole: how likely it is that the agent made the project worse to get done (checks taken out of tests, tests switched off, work left as a stub), and that it did clearly more than was asked for. Undone finds the signs itself; the model weighs them.
- `ai guard warn|fix`: run that check by itself when an agent ends a task.
