# Undone in detail

The [README](../README.md) is the short version. This page is the long one: what exactly is kept, what an undo does, every command, and the AI help.

## What it does

**Save points.** `undone protect <folder>` saves a first copy. After that a save point only stores what changed, and each version of a file is stored once, compressed. A watcher also runs in the background the whole time: every saved version of every file is kept, a moment after it's written, also while the window is closed. Whatever runs Undone (the window, a command, an agent's hook) starts the watcher when it isn't running, so after a restart it's back with the first use, and what changed in between is kept as one version. `undone watch off` switches it off, `undone watch status` tells you.

**From the first minute, if you want.** The watcher can start by itself when you sign in to the computer. That's your call: the setup asks once, and nothing is added to the computer unless you say yes. `undone startup on` and `undone startup off` change it later. On Windows it's one entry under *Startup apps*, on macOS one file in `~/Library/LaunchAgents`, on Linux one file in `~/.config/autostart`.

**Undo, and undo the undo.** `undone undo` puts back the whole folder, one file (`--path`) or the state before an agent's task (`--task`). `--dry-run` shows what would happen first. Before an undo the current state is saved too, so `undone redo` brings it back. History is never rewritten.

**It doesn't lose data.** This is the rule I care about most. Undone won't delete or overwrite a file unless the file's current content is already saved, and every file it puts back is checked against its hash.

**Changes are sorted, not dumped.** `undone diff` shows files that were renamed, moved, added, deleted or changed, and inside them the functions that were added, deleted, renamed or changed (Rust, JS/TS, Python, Go, C/C++/C#/Java, PHP, Ruby, Lua, Kotlin, Swift, shell). When a hundred files of one folder are deleted, that's one line, not a hundred.

**Risky changes come first**, and each one says why it's there:

- `!!` a passwords or keys file was touched (`.env`, `*.pem`, `id_rsa`, ...), a file was emptied, a database file or the whole `.git` folder was deleted, or very many files changed in one go
- `!` a file or a function was deleted, most of a file was removed, git threw work away (`reset`, `rebase`, a deleted branch), or dependencies, build setup or AI agent settings changed

**Named versions.** `undone mark "before the redesign"` (or `m` in the window) gives the moment a name. `undone undo <its number>` goes back to it, however much happened since.

**It works next to git.** Git's own data (the `.git` folder) is saved and put back like everything else, so `git reset --hard`, `git clean -fdx` and even a deleted `.git` folder can be undone. In the list, git's hundreds of internal files are one line that says what git did (`commit: fix tax`, `reset: moving to HEAD~1`). Undone never writes into `.git` by itself, and it keeps its own history outside the project. But an undo of the whole folder or of a task puts `.git` back too: commits made after that moment are off the branch again until you `undone redo`. An undo with `--path` leaves git's own data alone.

**Mass-change alarm.** If 25 or more files are changed or deleted at once (a runaway agent, or ransomware encrypting files), `undone watch` warns right away, and the window marks the step `!!`. One click puts everything back to just before it happened.

**The history stays as small as you want.** `undone clean --keep-days 30` removes older save points and the copies only they needed. It shows what would go before it removes anything. `undone forget <folder>` stops protecting a folder.

**Not for your whole disk.** Undone is made for the folders you work in. A whole drive, your home folder (or a folder above it) and the folders of the system and of installed programs are protected only when you say so twice: the setup shows what the folder is and asks, and on the command line it takes `undone protect <dir> --anyway`.

## The first-time setup

```
cd my-project
undone
```

The first time, the window starts with a short setup:

1. **Which project?** The folder you're in is offered first, but any folder on any drive works. A folder that holds several projects can be split into one project per folder.
2. **Which AI agents?** The ones found on your computer are already ticked.
3. **AI help (optional).** Explain uses the Claude or ChatGPT plan you already have, no key needed. For Jev, the sharper on-task check, there's a field to paste its key into. The key is never shown and goes to your computer's key store.
4. **Start at sign-in?** One question, asked once: should the watcher start by itself when you sign in, so changes are recorded from the first minute? Nothing is added to your computer unless you say yes.

Then it saves a first copy and connects the agents. That's three times Enter and one answer, or four clicks. Later, `p` in the window switches between your projects, and `i` (AI help) brings the AI step back. That's where the Jev key goes when an agent did the setup for you.

The same without the window, for scripts and for an agent that sets itself up:

```
undone setup --yes           # protect this folder and connect the agents found here
undone setup ~/code --each   # every folder in ~/code becomes a project of its own
```

An agent never handles an API key. When one is needed, Undone tells it to send you to your own terminal (`undone ai setup jev`), where you type the key unseen.

## The window

Every time a file in a protected folder is saved, that version is kept, and nothing is thrown away until you clean up yourself. The list on the left is that history, newest on top, one row per step:

| Row | What it is | Undo on it |
|---|---|---|
| `AI` | One task of an AI agent: its name, what you asked for, everything it changed | Puts every file back to just before the task |
| `YOU` | A stretch of your own edits | Puts every file back to just before them |
| `PIN` | A moment you gave a name to (`m`, or `undone mark "v1, works"`) | Goes back to exactly that moment |
| `<<` | An undo you made | Takes that undo back |
| `NOW` | Changes that are not saved as a step yet | Throws them away (they are kept first, so Redo brings them back) |
| `NEW` | The first copy of the folder | Nothing: there is no earlier moment |

For a single file, pick it and press `v` (or click **All versions**). You get every saved version of that file, with the time, who saved it (you, or which agent) and its size. Click one to bring just that file back; the rest of the project stays as it is.

The window is built on crossterm, so it runs in the terminals of Windows, macOS and Linux, also over SSH and inside tmux (for the mouse there: `set -g mouse on`). Where a terminal has no 24-bit colour (Terminal on older macOS, the Linux console), it draws itself in the 256 or 16 colours that are there; `UNDONE_COLORS=truecolor`, `256` or `16` overrides the guess. In most terminals, holding Shift lets you select text with the mouse as usual.

Rather use a browser? `undone web` serves the same history as a page on your own computer only. It refuses requests from other sites, and every change needs a secret token.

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

## Every command

| Command | What it does |
|---|---|
| `undone setup [dir] [--agent a] [--yes] [--each]` | Set a project up: in a terminal step by step, otherwise (or with `--yes` or `--agent`) in one go. `--each`: every folder inside `dir` becomes a project of its own |
| `undone protect <dir> [--anyway]` | Start protecting a folder (`--anyway`: also a whole drive, the home folder or a system folder) |
| `undone check` | A live test: it records, undoes and redoes changes in a scratch folder, then says what works on this computer and what is still to do, above all what has to be started anew |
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

Add `--json` to any command for output that scripts and agents can read. If something is slow for you, set `UNDONE_TIMING=1` and Undone says where the time goes.

## Building from source

```
cargo test                                      # the tests
cargo build --release                           # the program
cargo build --release --features sandbox-only   # with the safety lock
```

You need a recent stable Rust (it is developed with Rust 1.100) and a C compiler (gcc, clang or MSVC).

When you change the code, you can build with a safety lock: `cargo build --features sandbox-only`. That build refuses to start without a sandbox folder, and it refuses to read or change anything outside it, so a bug in a build you are working on can't touch your real files.

```
export UNDONE_SANDBOX=/path/to/sandbox     # or --sandbox <folder>
undone protect /path/to/sandbox/project
```

A plain `cargo build` and the downloads on the Releases page have no such lock.

[how-it-works.md](how-it-works.md) explains how the history is stored and where things are in the code. [CONTRIBUTING.md](../CONTRIBUTING.md) has the few rules for changes.
