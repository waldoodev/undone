# Undone and AI agents

This page says what `undone connect` sets up, what an agent can ask Undone, and what that costs in tokens.

## What `connect` writes

```
undone connect                    # every agent that is installed
undone connect --agent claude     # or pick: claude, codex, gemini
undone disconnect                 # take it back out; the history stays
undone setup                      # the same with questions, in the window: which folder, which agents
```

| Agent | Hooks (the agent's own settings) | Tools (MCP, in the project) |
|---|---|---|
| Claude Code | `~/.claude/settings.json` | `.mcp.json` |
| OpenAI Codex CLI | `~/.codex/hooks.json` | `.codex/config.toml` |
| Gemini CLI | `~/.gemini/settings.json` | `.gemini/settings.json` |

### Why the hooks are in the agent's own settings

An agent is often not started inside the project it works on: an app opened in the home folder, a terminal one folder up. Hooks that live in the project are not loaded then, and the agent's changes would look like yours. So `connect` and `setup` write the hooks into the agent's own settings, the ones it reads in every folder:

- The hook answers at once, without opening the history, for everything that is not about a protected folder.
- When the agent works in a protected project (it edits a file there, or runs a command that names it or is started in it), its task begins in that project right before the first change, with your request as its title.
- The file is copied once before its first change (`settings.json.before-undone`). Entries that are already there stay as they are.
- Hooks an earlier `connect` wrote into the protected projects are taken out (they would call twice). That change is recorded as Undone's own (`SET` in the window), not as yours.
- `undone disconnect --everywhere` takes the hooks back out of the agents' settings. `undone connect --everywhere` writes them again, for every installed agent or for the ones you name.
- `undone status` says for each agent whether it is connected and when it was last heard from.

The agents' own settings are left alone when the history is kept somewhere else than the usual place (`--home`, `UNDONE_HOME`), when a run is held to a sandbox folder, and with `UNDONE_EVERYWHERE=off`. Then the hooks go into the project (`.claude/settings.local.json`, `.codex/hooks.json`, `.gemini/settings.json`), and the agent is known when it is started inside the project.

### Codex

Codex runs a new or changed hook only after the person has approved it: start Codex, type `/hooks` and trust Undone's. Until that is done the hooks are skipped without a word. Undone cannot do this step and does not try to; `connect`, `setup` and `undone status` say so until Codex has been heard from once.

Meanwhile Codex goes by rules it reads by itself: `undone task "<request>"` first, `undone undo --task` when asked to undo. `connect` writes them in two places:

- the project's `AGENTS.md`, read when Codex is started inside the project;
- Codex's own `~/.codex/AGENTS.md`, read in every folder. That block lists the protected folders and the two commands, between the lines `<!-- undone: start -->` and `<!-- undone: end -->`; what you wrote in the file stays, and the file is copied once (`AGENTS.md.before-undone`) before its first change. The list is renewed when a folder is protected or forgotten. `undone disconnect --everywhere` takes the block out (a file that held nothing else is removed).

With these rules a Codex whose hooks are not approved, started in the home folder and asked to change a project, is still recorded as Codex. Once the hooks run, Undone tells Codex at the start of a session that it records by itself, and the rules say to skip the `task` command then.

Codex runs its commands in a sandbox that may write the project and nothing else; on Windows it may not even look into Undone's history folder. A command that finds the history shut leaves its request as a small file in the project (`.undone-tmp-relay/`, never part of a save point), the background watcher runs the same command outside the sandbox and leaves the answer next to it. Only `task`, `mark`, `diff`, `log`, `tasks`, `history`, `status`, `undo` and `redo` are passed on this way, and only for the history that is watched. With the watcher off (`undone watch off`) the command says so and tells the agent to tell you.

That hand-over needs the watcher, and after the computer was switched on the watcher only runs once something has used Undone outside a sandbox: the window, a command of your own, an agent whose hooks run. A Codex whose hooks are not approved yet is not such a thing. If Codex is the first to work after you sign in, either type `undone` once, or let the watcher start at sign-in: `undone startup on` (the setup asks you once; it is off until you say yes).

### Apps and editors

The Codex app reads the same project settings as the Codex CLI, and Claude Code in the desktop app or an editor is still Claude Code, so both are covered by the lines above. Cursor and VS Code (Copilot) get the Undone tools in the project (`.cursor/mcp.json`, `.vscode/mcp.json`) plus the rules in `AGENTS.md`: `undone connect --agent cursor` or `--agent vscode`. The Claude desktop app gets the tools with `--agent claude-desktop`; that changes the app's own settings, so it is never done unless asked for by name.

## What the hooks do

Each agent runs `undone hook <agent>` at the same five moments:

| Moment | What Undone does |
|---|---|
| A session starts | Gives the agent a short note: which projects are protected, that its work is recorded by itself, and how to undo |
| You send a prompt | Inside a project: a save point (the start of a task). Elsewhere the prompt is only remembered. Your prompt is kept with the task, up to 2,000 characters. A short prompt that sounds like "undo that" (in English, Polish, German, French, Spanish, Portuguese or Russian) gets one line back for the agent: the one-step way to undo |
| Before a shell command or an edit | In a project the agent has not worked in yet during this request: the task begins there. Otherwise a save point, if anything changed |
| After a file edit | The new version of that file is saved (Codex's `apply_patch` names its files in the patch) |
| The agent stops | A last save point in every project it worked in: the end of the task. What changes after it without the agent's name is yours again. With `undone ai guard` on, the [on-task check](on-task.md) runs |

A hook must never get in the agent's way. Whatever goes wrong inside Undone, the hook exits quietly and writes the reason to `hook-errors.log` in the history folder. `UNDONE_HOOK_TRACE=<file>` makes every hook call add what it was given to that file, for finding out what an agent really sends.

What an agent's own program writes into the conversation (a finished background job, a reminder) arrives like a prompt; it starts no task. A request that changed no file (a question, a look around) is not listed as a task and is no row in the window.

## The tools

The agent gets six tools from a small MCP server (`undone mcp`):

| Tool | What it does |
|---|---|
| `list_changes` | What changed since a save point. Without a number: since the start of the last task that changed something |
| `undo_changes` | Put files back the way they were at a save point: all of them, or only some paths. Can be a dry run. Without a number: "undo that" (see below) |
| `redo_changes` | Take the last undo back |
| `save_point` | Record a save point now, with a label |
| `list_save_points` | The latest save points |
| `check_my_work` | Ask the on-task check about the agent's own last task, before it says it is done (see below) |

`list_changes` answers in short JSON, sorted the same way as the window:

```json
{
  "since_save_point": 3,
  "summary": { "added": 1, "deleted": 1, "changed": 3, "renamed_or_moved": 1, "functions_added": 3, "functions_deleted": 2 },
  "look_at_first": [ { "path": ".env", "level": "critical", "why": "passwords or keys file was changed" } ],
  "files": [
    { "path": "src/helpers.js", "what": "renamed", "from": "src/utils.js" },
    { "path": "docs/notes.md", "what": "moved", "from": "notes.md" },
    { "path": "src/cart.js", "what": "changed", "lines": "+5 -8",
      "functions": [ { "name": "removeItem", "what": "deleted", "line": 14 }, { "name": "clearCart", "what": "added", "line": 14 } ] }
  ]
}
```

So an agent can check its own work before it says "done": which files it renamed or moved, which functions it added, deleted or renamed, and whether it touched something risky.

### "Undo that"

When you ask an agent to undo its work, that request is a new task of its own, and nothing has changed in it yet. So `undo_changes` without a number (and `undone undo --task`) goes back to the start of the last task that **changed something**, not simply the last task. The answer names that task and says whether every file now matches the save point, so the agent has no reason to read the files again:

```json
{ "target": 2, "restored": 2, "deleted": 1, "undid_task": "Raise the Polish tax rate to 25% and add a notes file.",
  "files": [ { "path": "NOTES.md", "what": "removed" }, { "path": "api/server.py", "what": "brought back" }, { "path": "src/tax.js", "what": "put back" } ],
  "save_point": 5, "files_match_save_point": true }
```

If the last thing that changed the files was itself an undo, a second "undo that" is refused instead of bringing the work back, and the answer points to `redo_changes`.

**Will the agent really use it, and not repair the files by hand?** Nothing can force a model. Three things push it the right way:

1. The note at the start of the session says how to undo.
2. The moment you write "undo that" (or "revert", "cofnij to", "rückgängig", ...), the hook answers with one line for the agent: the tool to call, or the command to run. A long session forgets its first note; this arrives exactly when it is needed. A long prompt that only has the word in it ("add an undo button to the editor ...") gets no such line.
3. The tool's description says what "without a number" means, so one call is enough.

What was tried with real agents, and what was not:

| Agent | How it was tried | What it did on "undo that" |
|---|---|---|
| Claude Code (Sonnet and Haiku) | Hooks and tools, in every round of the benchmark in [bench/](../bench) | One call to `undo_changes`, every time; every file back exactly |
| Codex CLI (gpt-6-luna) | Only the rules in `AGENTS.md`; its hooks were not in play in that run | One command, `undone undo --task`; every file back exactly. Before that it ran `undone task` when it started and `undone diff --task` before it answered, as the rules say |
| Gemini CLI | Not tried with the real program yet. The hooks are built from its documentation and tested with the events it describes | |
| Cursor, Copilot, Grok, Kimi, Aider, local models, ... | Not tried yet. They get the same rules in `AGENTS.md`, and the tools where the app takes MCP servers | |

An agent that ignores the rules (a small local model might) repairs the files by hand, as it would without Undone. Its work is recorded all the same: the background watcher keeps every version of every file that is saved, whoever saves it. If a repair by hand leaves something different, the window shows it, and one click puts the files back exactly. So what depends on the model is only whether the undo takes it one step or twenty.

### "Did I do the right job?"

`check_my_work` lets the agent ask the [on-task check](on-task.md) about its own last task before it tells you it is done. The answer names the changes that were probably not part of what you asked for, how to put each back (`undo_changes` with the task's number and those paths), and the "good faith" line: whether the work looks like it cut corners or did much more than needed.

```json
{ "checked": true, "task": "Round the cart total to two decimals.", "model": "jev-1.13.0", "changes_checked": 5,
  "not_part_of_the_task": [ { "path": ".env", "what": "changed (+1 -1)", "chance_it_belongs": 0.03 } ],
  "what_to_do": "For each change listed: if the task really needed it, keep it and tell the user why in one sentence. If not, put it back exactly as it was: undo_changes with to=2 and paths=[those files]. Do not repair files by hand." }
```

It uses the model you set up (`undone ai setup jev`, or any chat model). With none set up it answers `"checked": false` and the agent goes on; it is told not to ask you for a key. Agents without the tools run `undone ontask` for the same answer as text. To have the check run by itself after every task, whether the agent asks or not: `undone ai guard warn` or `fix`.

## Agents without hooks

Any agent that can run commands can use Undone through the command line: Grok, Cursor, Aider, GitHub Copilot, Windsurf, OpenCode, and the rest.

```
undone connect --agent any        # rules for every other agent, in the project's AGENTS.md
undone instructions               # the same rules, and the MCP setting, to paste in by hand
```

`AGENTS.md` is the file most coding agents read by themselves. The rules sit between two marker lines at its end, so whatever else is in the file stays as it is, and `undone disconnect` takes out exactly those lines. They tell the agent to:

| When | Run |
|---|---|
| It starts on a new request | `undone task "<the request>" --agent <name>` |
| Before a large or risky change | `undone mark -m "<what>" --agent <name>` |
| Before it says it is done | `undone diff --task` (and `undone ontask`, if you set the on-task check up) |
| You ask it to undo its work | `undone undo --task`, once (`undone redo` takes it back) |

Agents with an app and settings of their own (a Grok bot, ChatGPT, Claude Desktop) get the rules pasted into their instructions. Apps that take MCP servers can use the six tools too: `undone instructions` prints the setting, with `undone mcp --dir <project>` so the tools know which project they work on. Most apps read it under `mcpServers`; VS Code calls that key `servers`.

Every file such an agent saves is recorded too: Undone watches in the background by itself (`undone watch status`). An agent that never says it is done is taken to be done when nothing was saved for 15 minutes; what changes after that is yours again.

Or wrap the agent:

```
undone run -- <command>
undone run --agent aider -- aider --message "fix the tests"
```

A save point, then the command, then a list of every file it changed and the one command that undoes all of it. The exit code is the command's own.

## Does it cost tokens?

Almost nothing. Undone is a normal program on your computer, not an AI.

- Recording is free. The hooks save your files locally and, after the note at the start of a session, print nothing the agent reads.
- Each agent session reads the short note and the list of six tools once: under 1,000 tokens.
- A hook call that is not about a protected folder takes about as long as starting the program: 0.06 s on the Windows PC this was measured on (0.05 s for the bare start).
- `list_changes` costs tokens only when the agent calls it, and the answer is kept short: about 350 tokens for a task that touched 8 files. At most 150 files are listed, and a huge change is summed up per folder (540 deleted files in 45 folders: about 1,000 tokens).
- An undo through the tools is cheaper than one by hand. Measured with Claude Code and Sonnet (a 4-file task, then "Undo all of that", five rounds each way, middle values): 2 tool calls, 277 written tokens, $0.014 and 4.6 seconds with Undone; 8 tool calls, 1,559 written tokens, $0.035 and 13.3 seconds without, and in two of the five rounds one file was still a blank line short. With Haiku: 245 against 1,889 tokens, 4.0 against 10.9 seconds, every file exact both ways. [bench/](../bench) has the method and every round. The reason holds in general: putting files back by hand means rewriting them, and the model pays for every line it writes.
- Explain and the on-task check are the only features that send anything to a model. With a local model (Ollama, LM Studio, ...) they are free, and nothing leaves your computer.
