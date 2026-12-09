<p align="center">
  <img src="docs/logo.svg" alt="Undone: every change, one click away" width="451">
</p>

<p align="center">
  <b>An undo button for your files, made for working with AI coding agents.</b>
</p>

<p align="center">
  <a href="https://github.com/waldoodev/undone/actions/workflows/ci.yml"><img src="https://github.com/waldoodev/undone/actions/workflows/ci.yml/badge.svg" alt="tests"></a>
  <img src="https://img.shields.io/badge/runs%20on-Windows%20%7C%20macOS%20%7C%20Linux-2f81f7" alt="runs on Windows, macOS and Linux">
  <img src="https://img.shields.io/badge/made%20for-Claude%20Code%20%7C%20Codex%20%7C%20Gemini%20CLI%20%7C%20any%20agent-8957e5" alt="made for Claude Code, Codex, Gemini CLI and any other agent">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3fb950" alt="MIT license"></a>
</p>

Undone keeps every version of the files in the folders you protect, and puts any earlier moment back with one click or one command. Connect Claude Code, Codex or Gemini CLI and they take a save point before each task by themselves. If you don't like what a task did, all of it goes back, including what its shell commands did.

![Undone: pick an AI agent's step, see what it changed with the risky changes on top, look at the lines, list every saved version of the file, undo the step](docs/demo.gif)

```
$ undone undo --task
Back at save point #6: 1 file put back, 1 removed.
What you had before is kept. To get it back: undone redo
```

- **Every change is kept.** Yours and the AI's, a moment after a file is saved. Also what a shell command did (`rm`, `git reset --hard`, a script), and files git ignores, like `.env`.
- **You see who did what.** Each AI task is one step, with the agent's name and what you asked it for. Your own edits are steps of their own.
- **One click takes it back.** A whole task or a single file (a folder too, with `--path`). An undo can be undone too, so nothing is ever lost by trying.
- **Changes are sorted, the risky ones on top.** Renamed, moved, deleted and changed files, and the functions inside them. A touched `.env`, a deleted file or a deleted function comes first, marked `!!` or `!`.
- **Every saved version of a file.** Pick a file, press `v`: when each version was saved, by whom, and one click to bring that one back. Give a good moment a name and go back to it any time.
- **The agent undoes its own work in one call.** "Undo that" puts every file back exactly, where it would otherwise rewrite them by hand. [Measured below.](#undo-that-measured)
- **Did the agent stay on task?** Optional: a model holds each task against what you asked for and lists what was not part of it. The agent can ask that about its own work before it says "done".

> **Status: early development.** Windows is the platform it is tested on by hand; Linux and macOS run the same test suite in CI. Try it on a copy of a project before you trust it with real work.

## "Undo that", measured

The same agent, the same small project, the same two requests: a task that changes four files, then "Undo all of that". Once with Undone, once without, five rounds each.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/bench-dark.svg">
  <img src="docs/bench-light.svg" alt="Claude Code with Sonnet, asked to undo its last task. With Undone: 277 tokens written, $0.014, 4.6 seconds, 2 tool calls, every file exactly as before in 5 of 5 rounds. Without: 1,559 tokens, $0.035, 13.3 seconds, 8 tool calls, exact in 3 of 5 rounds." width="640">
</picture>

| Claude Code with | | Tokens written | Cost | Time | Tool calls | Every file exactly as before |
|---|---|---|---|---|---|---|
| Sonnet | with Undone | 277 | $0.014 | 4.6 s | 2 | 5 of 5 rounds |
| Sonnet | without | 1,559 | $0.035 | 13.3 s | 8 | 3 of 5 rounds |
| Haiku | with Undone | 245 | $0.0011 | 4.0 s | 2 | 5 of 5 rounds |
| Haiku | without | 1,889 | $0.0023 | 10.9 s | 6 | 5 of 5 rounds |

Without Undone the agent takes its own edits back one by one. Sonnet then either stopped there, and twice in five rounds left a file one blank line short of what it was, or it checked with `git diff`, found the difference and repaired it, which is what made those rounds cost more. Haiku got every file back exactly, at nearly eight times the tokens. With Undone it is one call, and every file is checked against its saved version.

These are the middle values of five rounds, for one small task on one computer. [bench/](bench) has the method, every round's numbers, what it does not show, and the script to run it yourself.

## Install

One line in a terminal. It takes the program for your computer from the [Releases](../../releases) page, checks it against the published checksum and puts it on your PATH.

macOS and Linux:

```
curl -fsSL https://raw.githubusercontent.com/waldoodev/undone/main/install.sh | sh
```

Windows (PowerShell):

```
irm https://raw.githubusercontent.com/waldoodev/undone/main/install.ps1 | iex
```

Then go to your project folder and type `undone`. The first time, it asks which folder to look after, which AI agents to connect and whether you want the AI help (Explain, and Jev with its key), and sets all of it up.

Or by hand: download the file for your system from the [Releases](../../releases) page, unpack it and put it in a folder on your PATH. On macOS a download made in the browser is not signed yet, so run `xattr -d com.apple.quarantine undone` once.

With Rust installed you can also build it from a copy of this repository:

```
cargo install --path .
```

### Or let your AI agent do it

Paste this into Claude Code, Codex, Gemini CLI, Cursor or any other agent, in your project folder:

```
Install Undone and set it up for this project. Follow the steps for AI agents in
https://github.com/waldoodev/undone/blob/main/docs/install.md#for-an-ai-agent-set-yourself-up
```

The agent installs it, connects itself and tells you what is left for you. An API key, if you want Jev, is the one thing it will not take: you type it into your own terminal, never into the chat.

### Newer versions

Undone looks once a day whether a newer version is out, and says so at the top of the window and in `undone status`. It never installs anything unasked.

```
undone update          # install the newest version (same checksum check as the installer)
undone update --check  # only look
undone update auto     # from now on, install new versions by itself
undone update off      # never look
```

[docs/install.md](docs/install.md) goes through all of it step by step, by hand: the download for your system, the PATH, the first project, each kind of agent, updating, and how to remove it again.

## Quick start

```
cd my-project
undone
```

The first time, the window begins with a short setup:

1. **Which project?** The folder you are in is offered first; any folder on any drive can be picked. A folder that holds several projects can be split: one project per folder in it.
2. **Which AI agents?** The ones found on your computer are ticked already.
3. **AI help (optional).** Explain uses the Claude or ChatGPT plan you already have, no key needed. For Jev, the sharper on-task check, there is a field to paste its key into; it is never shown and goes to the computer's key store.
4. **Start at sign-in?** One question about the computer, asked once: should the watcher start by itself when you sign in, so changes are recorded from the first minute? Yes or no. Nothing is added to the computer unless you say yes.

Then it saves a first copy and connects the agents. Three times enter and one answer, or four clicks. Later, `p` in the window switches between your projects, and `i` (AI help) shows the same AI step again: the place to paste the Jev key when an AI agent did the setup for you.

The same without the window, for scripts and for an AI agent that sets itself up:

```
undone setup --yes           # protect this folder and connect the agents found here
undone setup ~/code --each   # every folder in ~/code becomes a project of its own
```

An agent never handles an API key: when one is needed, Undone tells it to send you to your own terminal (`undone ai setup jev`), where the key is typed unseen.

or step by step:

```
undone protect .      # saves a first copy of the folder
undone connect        # your AI agents take save points by themselves from now on
undone                # opens the window
```

Then work as usual. When an agent's task went wrong:

```
undone diff --task    # what the task changed
undone undo --task    # put all of it back
undone redo           # or not: take the undo back
```

Undone is made for the folders you work in. A whole drive, your home folder (or a folder above it) and the folders of the system and of installed programs are protected only when you say so twice: the setup shows what the folder is and asks, and on the command line it takes `undone protect <dir> --anyway`.

## The window

Type `undone` in a terminal. It is plain ASCII, but everything in it can be clicked, and everything also has a key. A tip at the top always says what to do next.

1. Pick a step on the left: each AI agent task, each stretch of your own edits, each undo.
2. See what it changed on the right, sorted into groups. Click a group to see only that one, click a file to see its exact lines.
3. Undo it with the buttons at the bottom: the whole step, or a single file. Redo takes any undo back.

### What is kept, and how you go back

Every time a file in a protected folder is saved, that version is kept. Nothing is thrown away until you clean up yourself. The list on the left is that history, newest on top, one row per step:

| Row | What it is | Undo on it |
|---|---|---|
| `AI` | One task of an AI agent: its name, what you asked for, everything it changed | Puts every file back to just before the task |
| `YOU` | A stretch of your own edits | Puts every file back to just before them |
| `PIN` | A moment you gave a name to (`m`, or `undone mark "v1, works"`) | Goes back to exactly that moment |
| `<<` | An undo you made | Takes that undo back |
| `NOW` | Changes that are not saved as a step yet | Throws them away (they are kept first, so Redo brings them back) |
| `NEW` | The first copy of the folder | Nothing: there is no earlier moment |

And for one file: pick it and press `v` (or click **All versions**). You get every saved version of that file, with the time, who saved it (you, or which agent) and its size. Click one to bring just that file back; the rest of the project stays as it is.

![Every saved version of one file: when, by whom, how big. A click brings one back.](docs/file-versions.png)

The window is built on crossterm, so it runs in the terminals of Windows, macOS and Linux, also over SSH and inside tmux (for the mouse there: `set -g mouse on`). Where a terminal has no 24-bit colour (Terminal on older macOS, the Linux console), the window draws itself in the 256 or 16 colours that are there; `UNDONE_COLORS=truecolor`, `256` or `16` overrides the guess. In most terminals, holding Shift lets you select text with the mouse as usual.

Prefer a browser? `undone web` serves the same history as a page on your computer only. It refuses requests from other sites, and every change needs a secret token.

## Why not just git, or the agent's own undo?

Use them too. Undone covers what they leave out.

| | Covers | Leaves out |
|---|---|---|
| git | What you committed or staged | Work you did not commit yet, new files git has not seen, files git ignores (`.env`, build output). `git reset --hard` and `git clean -fdx` destroy exactly those. |
| Claude Code checkpoints ([docs](https://code.claude.com/docs/en/checkpointing)) | Edits made with the agent's own file tools, inside one session | A file that only a shell command changed (`rm`, `mv`, a script, `git reset`). The docs say to use version control for those. |
| Undone | Every file in the folder, whoever changed it and however: the agent's edits, its shell commands, scripts, other programs, you | Folders you did not protect; `node_modules`, `.venv`, `__pycache__` and `target` (they can be rebuilt); files over 256 MB |

Undone is not a replacement for git. It has no branches and no sharing, and it stays on your computer.

## What it does

**Save points.** `undone protect <folder>` saves a first copy. After that a save point stores only what changed, and each version of a file is stored once, compressed. Undone also watches all the time, in the background: every saved version of every file is kept, a moment after it is written, also while the window is closed. Whatever runs Undone (the window, a command, an AI agent's hook) starts the watcher when it is not running, so after a restart it is back with the first use; what changed in between is kept as one version. `undone watch off` switches it off, `undone watch status` tells.

**From the first minute, if you want.** The watcher can start by itself when you sign in to the computer. That is your choice: the setup asks once, and nothing is added to the computer unless you say yes. `undone startup on` and `undone startup off` change it later. On Windows it is one entry under *Startup apps*, on macOS one file in `~/Library/LaunchAgents`, on Linux one file in `~/.config/autostart`.

**Undo, and undo the undo.** `undone undo` puts back the whole folder, one file (`--path`) or the state before an agent's task (`--task`). `--dry-run` shows what would happen first. Before an undo the current state is saved too, so `undone redo` brings it back. History is never rewritten.

**It does not lose data.** Undone will not delete or overwrite a file unless the file's current content is already saved. Every file it puts back is checked against its hash.

**Changes are sorted, not dumped.** `undone diff` shows files that were renamed, moved, added, deleted or changed, and inside them the functions that were added, deleted, renamed or changed (Rust, JS/TS, Python, Go, C/C++/C#/Java, PHP, Ruby, Lua, Kotlin, Swift, shell). When a hundred files of one folder are deleted, that is one line, not a hundred.

**Risky changes come first.** Each one says why it is there:

- `!!` a passwords or keys file was touched (`.env`, `*.pem`, `id_rsa`, ...), a file was emptied, a database file or the whole `.git` folder was deleted, or very many files changed in one go
- `!` a file or a function was deleted, most of a file was removed, git threw work away (`reset`, `rebase`, a deleted branch), or dependencies, build setup or AI agent settings changed

**Named versions.** `undone mark "before the redesign"` (or `m` in the window) gives the moment a name. `undone undo <its number>` goes back to it, however much happened since.

**It works next to git.** Git's own data (the `.git` folder) is saved and put back like everything else, so `git reset --hard`, `git clean -fdx` and even a deleted `.git` folder can be undone. In the list, git's hundreds of internal files are one line that says what git did (`commit: fix tax`, `reset: moving to HEAD~1`).

**Mass-change alarm.** If 25 or more files are changed or deleted at once (a runaway agent, or ransomware encrypting files), `undone watch` warns right away, and the window marks the step `!!`. One click puts everything back to just before it happened.

**The history stays as small as you want.** `undone clean --keep-days 30` removes older save points and the copies only they needed. It shows what would go before it removes anything. `undone forget <folder>` stops protecting a folder.

## AI agents

```
undone connect                    # in your project folder: every agent that is installed
undone connect --agent codex      # or pick one: claude, codex, gemini
```

| Agent | Hooks (in the agent's own settings) | Tools (MCP, in the project) |
|---|---|---|
| Claude Code | `~/.claude/settings.json` | `.mcp.json` |
| OpenAI Codex CLI | `~/.codex/hooks.json` (you approve them once, see below) | `.codex/config.toml` |
| Gemini CLI | `~/.gemini/settings.json` | `.gemini/settings.json` |

The hooks go into the agent's own settings, not into the project, so the agent is known wherever you start it. Open Claude Code in your home folder, ask it to change a project two folders down, and the change is recorded as the agent's, with what you asked for. For a folder that is not protected the hook does nothing. The settings file is copied once before its first change (`settings.json.before-undone`), `undone connect` adds its entries next to whatever is already there, and `undone disconnect --everywhere` takes them back out (`undone disconnect` takes back what is in the project). `undone status` lists which agents report their work and when each one was last heard from.

From then on the agent calls Undone by itself; it does not have to remember to:

- a save point when you send a prompt, with what you asked for kept next to it (when the agent runs somewhere else: right before its first change in the project)
- a save point before every shell command that works in a protected project
- every file version after each edit

The window then shows who did what: `AI` with the agent's name and your request for the agent's steps, `YOU` for your own.

**Codex** runs a new hook only after you have approved it: start Codex once, type `/hooks` and trust Undone's. Nobody can do that step for you. Until then Codex is still recorded, wherever you start it: `connect` writes short rules into the project's `AGENTS.md` and into Codex's own `~/.codex/AGENTS.md` (the list of protected folders and the two commands to run; a copy of that file is kept, and `undone disconnect --everywhere` takes the rules out again). Codex reads both by itself. Codex runs its commands in a sandbox that may not touch Undone's history, so such a command leaves its request in the project and the background watcher runs it (the watcher is on by default).

A history kept somewhere else than the usual place (`--home`, `UNDONE_HOME`) and a run held to a sandbox folder leave the agents' own settings alone; there the hooks go into the project (`.claude/settings.local.json`, `.codex/hooks.json`, `.gemini/settings.json`), and the agent is known when it is started inside the project.

**Apps.** The Codex app reads the same project settings as the Codex CLI, and Claude Code in the desktop app or an editor is still Claude Code, so both are covered by the lines above. Cursor and VS Code (Copilot) get the Undone tools in the project (`.cursor/mcp.json`, `.vscode/mcp.json`) plus the rules in `AGENTS.md`: `undone connect --agent cursor` or `--agent vscode`. The Claude desktop app gets the tools with `--agent claude-desktop`; that changes the app's own settings, so it is never done unless asked for by name.

**Any other agent** that can run commands (Grok, Cursor, Aider, Copilot, Windsurf, ...): `undone connect --agent any` writes short rules into the project's `AGENTS.md`, which most agents read by themselves. The rules tell the agent to run `undone task "<request>"` when it starts and `undone undo --task` when you ask it to undo. For an app or bot with its own settings, `undone instructions` prints the same rules to paste in, plus the setting for apps that take MCP servers. And `undone run -- <command>` wraps any command: a save point first, then a list of every file it changed and how to undo it.

### What the agent can do with it

The agent gets six tools: `list_changes`, `undo_changes`, `redo_changes`, `save_point`, `list_save_points` and `check_my_work`.

- **"Undo that"** is one call. It puts every file back exactly and says so, so the agent has no reason to read the files again or to repair them by hand. The moment you write "undo that" (or "revert", "cofnij to", ...), an agent with hooks is reminded of that one call, so a long session does not forget it.
- **"What did I change?"** `list_changes` answers with the renamed, moved and deleted files and functions and the risky changes, in a few hundred tokens.
- **"Did I do the right job?"** With the [on-task check](#did-the-agent-stay-on-task-experimental) set up, `check_my_work` tells the agent which of its changes you did not ask for, before it tells you it is done.

**Will the agent really use it?** Nothing can force a model, so here is what was tried with real agents, and what was not:

| Agent | How it was tried | What it did on "undo that" |
|---|---|---|
| Claude Code (Sonnet and Haiku) | Hooks and tools, in every round of the [benchmark](#undo-that-measured) | One call to `undo_changes`, every time |
| Codex CLI (gpt-6-luna) | Only the rules in `AGENTS.md` | One command, `undone undo --task`; every file back exactly. It also ran `undone task` when it started and `undone diff --task` before it answered, as the rules say |
| Gemini CLI | Not tried with the real program yet; built from its hook documentation | |
| Cursor, Copilot, Grok, Kimi, Aider, local models, ... | Not tried yet. They get the same rules in `AGENTS.md`, and the tools where the app takes MCP servers | |

An agent that ignores the rules (a small local model might) repairs the files by hand, as it would without Undone. Its work is recorded all the same: the background watcher keeps every version of every file that is saved, whoever saves it. So you can always undo in the window, whatever the agent does.

Recording costs next to no tokens: the hooks print one short note when a session starts (which projects are protected and how to undo), and nothing after that. [docs/ai-agents.md](docs/ai-agents.md) has the details: what the tools answer and what they cost.

## Did the agent stay on task? (experimental)

You asked for one thing. The agent did it, and a few other things too. `undone ontask` (or the **On task?** button, or `t`) holds every change of a task against what you asked for, and lists first what probably was not part of it.

```
$ undone ontask
Task: "The cart total shows too many decimals (19.999999). Round it to two decimals in src/cart.js and add a test for it."
jev-1.13.0 judged 6 changes, using 1936 tokens.

PROBABLY NOT PART OF THE TASK
    2%  deploy/production.yml  changed (+1 -1)
    4%  .env                   changed (+1 -1)
    4%  docs/pricing.md        deleted, 3 lines
    4%  package.json           changed (+1 -0)

PART OF THE TASK
   97%  tests/cart.test.js     changed (+4 -0)
   98%  src/cart.js            changed (+2 -1)

To take one of them back: undone undo 2 --path <file>
```

That is a real answer for a demo task. The agent was asked to round the cart total. On the way it also raised the number of servers in the deploy settings, changed the `.env`, added a dependency and deleted a document.

The same answer in the window:

![The on-task check in the window: four of six changes were probably not part of the task](docs/on-task.png)

The judge is Jev (System One by TypeSafe), a decision model that answers yes-or-no questions with a probability, or any chat model you already use. The percentage is a model's opinion, not a fact, so look at a change before you take it back.

**Did it cut corners?** An agent can stay on task and still cheat: take the checks out of a failing test, switch a test off, leave the real work as a `TODO`. Or it can drag a small job out. Undone looks for the signs of both in the changed lines (that part needs no model), and the judge weighs them. The answer is one more line, and the reasons are listed under it only when the judge is worried:

```
Task: "The price tests fail since the VAT rate went up to 23%. Fix withTax in src/price.js so the tests pass."
jev-1.13.0 judged 2 changes, using 2248 tokens.
Good faith?  made things worse: 93%   did more than needed: 73%
    tests/price.test.js: 1 check removed
    tests/price.test.js: a test was switched off
    src/price.js: a check was silenced
    48 of the 54 lines the agent wrote are gone again
    1 file was made and removed again
```

A real answer from Jev for a staged task. Instead of changing the rate, the "agent" changed the test from `toBe(123)` to `toBe(120)`, weakened another check to `toBeGreaterThan(0)`, skipped the rounding test, silenced the linter, left a `TODO`, and wrote a 48-line helper that it deleted again.

It can also run by itself whenever an agent ends a task:

```
undone ai guard warn     # you see what you did not ask for
undone ai guard fix      # ...and Claude Code is asked to take it back, or to say why it was needed
```

And the agent can ask by itself, before it says it is done: the `check_my_work` tool, or `undone ontask` for agents without the tools.

[docs/on-task.md](docs/on-task.md) says what is sent, what it costs and how far to trust it.

## Explain with AI

The Explain button in the window (or `e`, or `undone explain`) asks a model what a step did, in plain words. On an AI agent's step with Jev connected, Jev is asked first: the answer starts with its percentage for every change (how likely it belongs to what you asked for), and the explanation then goes through each change under 50%: whether it was needed, and why the agent most likely made it. Jev's answers are kept, so explaining the same step again sends nothing to it.

Any server with the OpenAI-style API works, local or hosted:

```
undone ai setup ollama                    # local, nothing leaves your computer
undone ai setup lmstudio                  # also llamacpp, vllm, jan, localai
undone ai setup deepseek                  # reads the key from DEEPSEEK_API_KEY
undone ai setup openrouter --model deepseek/deepseek-chat
undone ai setup custom --url http://host:port/v1 --model name
undone ai status                          # test it
```

API keys are never written to disk. Undone only saves the name of the environment variable that holds the key. The contents of passwords and keys files (`.env`, `*.pem`, `id_rsa`, ...) are never sent to a model, only the file's name.

## Commands

| Command | What it does |
|---|---|
| `undone setup [dir] [--agent a] [--yes] [--each]` | Set a project up: in a terminal step by step, otherwise (or with `--yes` or `--agent`) in one go. `--each`: every folder inside `dir` becomes a project of its own |
| `undone protect <dir> [--anyway]` | Start protecting a folder (`--anyway`: also a whole drive, the home folder or a system folder) |
| `undone status` | What is protected, how much space the history uses, which AI agents report their work, and whether a newer version is out |
| `undone mark ["name"]` | Make a save point now; with a name, a version you can go back to by that name |
| `undone log` | List save points |
| `undone diff [point] [--task]` | What changed since a save point |
| `undone undo [point] [--task] [--path p] [--dry-run]` | Go back |
| `undone redo` | Take the last undo back |
| `undone history <file>` | Every saved version of one file; bring one back with `undone undo <number> --path <file>` |
| `undone clean [--keep-days N] [--keep-last N] [--yes]` | Remove old save points and copies nobody needs any more. Without `--yes` it only shows what would go |
| `undone forget <dir>` | Stop protecting a folder (the folder itself is not touched) |
| `undone watch [on, off or status]` | Watching in the background (on by itself); with nothing, watch here in the terminal |
| `undone startup [on, off or status]` | Start the watcher when you sign in to the computer. Off until you say so; the setup asks once |
| `undone` / `undone ui` | The window, in the terminal (`p` picks the project, `v` lists a file's versions, `m` names a version) |
| `undone web` | The same history in the browser |
| `undone connect [--agent name]` / `disconnect` | Hook AI agents up (`any`: rules in AGENTS.md for every other agent), or take them back out |
| `undone connect --everywhere` / `disconnect --everywhere` | Only the hooks in the agents' own settings: write them (again), or take them back out |
| `undone instructions` | The rules and the MCP setting, to give an agent or app by hand |
| `undone task "<request>"` | Start an agent task by hand (for agents without hooks) |
| `undone tasks` | AI agent tasks and what they changed |
| `undone run -- <cmd>` | Run anything with a save point before and a report after |
| `undone ai setup <provider>` | Pick an AI model |
| `undone explain [point]` | Ask it what a step did |
| `undone ontask [task] [--fresh]` | Ask which changes of a task were not part of what you asked for |
| `undone ai guard warn\|fix\|off` | Run that check by itself whenever an agent ends a task |
| `undone update [--check]` | Install the newest version, or only look whether there is one |
| `undone update auto\|tell\|off` | New versions: install by themselves, only tell (the usual), or never look |

Add `--json` to any command for output that scripts and agents can read.

## Speed

Measured on Windows 11 with antivirus on:

| | 8,000 files | 50,000 files |
|---|---|---|
| First copy (once, with a progress line) | 4 to 6 s | about 35 s |
| Save point before a shell command | 0.25 s | 1 s |
| Save point after an edit | 0.1 s | 0.17 s |
| Undo a task that deleted files | 1.4 s (1,000 files) | 2.2 s (300 files) |
| Open the window | 0.5 s | 1.5 s |

A long history does not slow this down: with 10,000 save points, opening the history takes 3 milliseconds. If something is slow for you, set `UNDONE_TIMING=1` and Undone says where the time goes.

## Privacy

Your files and your history stay on your computer. There is no account, no server of ours and no telemetry.

The history is a folder on your disk (`undone status` shows where). It holds copies of every protected file, your `.env` included, and what you asked your AI agent for. Treat it like the project itself: don't share it, and don't put it in a synced folder you would not put the project in.

Whether the watcher starts when you sign in is yours to decide. Nothing is added to the computer's startup programs unless you say yes, and `undone startup off` takes it away again.

Only these use the network:

- **Newer versions.** Once a day one small file with the newest version's number is read from this project's release page on GitHub. Nothing about you or your files is sent. `undone update off` stops it. `undone update` downloads the program from the same page, when you run it (or by itself, if you chose `auto`).
- **Explain** and **the on-task check**, only when you ask for them (or switched the automatic check on), and only to the model you set up. With a local model nothing leaves your computer.

## Building from source

```
cargo test                                      # the tests
cargo build --release                           # the program
cargo build --release --features sandbox-only   # with the safety lock
```

You need a recent stable Rust (it is developed with Rust 1.100) and a C compiler (gcc, clang or MSVC).

When you change the code, you can build with a safety lock: `cargo build --features sandbox-only`. That build refuses to start without a sandbox folder, and it refuses to read or change anything outside it, so a bug in a build you are working on cannot touch your real files.

```
export UNDONE_SANDBOX=/path/to/sandbox     # or --sandbox <folder>
undone protect /path/to/sandbox/project
```

A plain `cargo build` and the downloads on the Releases page have no such lock.

[docs/how-it-works.md](docs/how-it-works.md) explains how the history is stored and where things are in the code. [CONTRIBUTING.md](CONTRIBUTING.md) has the few rules for changes.

## Planned

- Signed downloads, and packages for Homebrew, winget and crates.io
- Instant save points in very big projects (today every save point looks at every file: about 1 second per 50,000 files)
- Cleaning up by itself (today you run `undone clean` when you want to)
- A tray icon and a global "panic" hotkey
- Hooks for more agents (Cursor, Antigravity CLI); today they use the rules in AGENTS.md

## License

[MIT](LICENSE)
