# Install and set up

This page is for doing it by hand, step by step. No AI is needed for any of it. At the end there is a short part you can give to an AI agent so it can set itself up.

## The short way

One line installs the program and puts it on your PATH:

| System | Run in a terminal |
|---|---|
| macOS, Linux | `curl -fsSL https://raw.githubusercontent.com/waldoodev/undone/main/install.sh \| sh` |
| Windows (PowerShell) | `irm https://raw.githubusercontent.com/waldoodev/undone/main/install.ps1 \| iex` |

Then go to your project folder and type `undone`. The first time, it asks which folder to look after, which AI agents to connect and whether you want the AI help (Explain, and Jev with its key), and sets all of it up. That is everything; the rest of this page is the same by hand.

The installer checks the download against the checksum the project published, starts the program once, and installs nothing if either goes wrong. It puts the program into `~/.local/bin` (macOS, Linux) or `%LOCALAPPDATA%\Programs\Undone` (Windows, added to your PATH). What it can be told is listed at the top of [install.sh](../install.sh) and [install.ps1](../install.ps1): another folder, a certain version, a copy of the download you already have, to leave the PATH alone.

**A newer version:** Undone tells you when there is one, in the window and in `undone status`, and one command installs it:

```
undone update            # install the newest version now
undone update --check    # only say whether there is one
undone update auto       # from now on, install newer versions by itself
undone update off        # never look (tell: back to the default, look and tell me)
```

The update is the same as the installer: the download for your system, checked against the published checksum and started once before it replaces anything. It works while Undone is in use: the watcher in the background notices the new program and hands over to it within seconds, and your history stays as it is. Running the install line again does the same.

To know that a newer version is out, the watcher asks the project's release page for one small file (`VERSION.txt`) at most once a day. Nothing about you or your files is sent with it. `undone update off` stops that.

## 1. Get the program

**Download.** On the [Releases](../../../releases) page, take the file for your system:

| System | File |
|---|---|
| Windows | `undone-x86_64-pc-windows-msvc.zip` |
| macOS, Apple chip (M1 and newer) | `undone-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `undone-x86_64-apple-darwin.tar.gz` |
| Linux, Intel or AMD chip (any distribution) | `undone-x86_64-unknown-linux-musl.tar.gz` |

`SHA256SUMS.txt` next to them holds the checksum of each file, if you want to check your download.

Unpack it. Inside are the program, `undone` (`undone.exe` on Windows), the README and the license. There is nothing else to install: the program is one file and needs no runtime.

**Or build it yourself**, with Rust installed (<https://rustup.rs>). Straight from this repository:

```
cargo install --locked --git https://github.com/waldoodev/undone
```

or, from a copy of it on your disk:

```
cargo install --path .
```

## 2. Put it on your PATH

So that `undone` works in every terminal.

**Windows**

1. Make a folder for it, for example `C:\Tools`, and put `undone.exe` in it.
2. Press the Windows key, type *environment variables*, open *Edit environment variables for your account*.
3. Select `Path`, click *Edit*, *New*, type `C:\Tools`, then *OK*.
4. Open a new terminal and check: `undone --version`

**macOS and Linux**

```
mkdir -p ~/.local/bin
mv undone ~/.local/bin/
chmod +x ~/.local/bin/undone
undone --version
```

If the last line says "command not found", add `export PATH="$HOME/.local/bin:$PATH"` to `~/.zshrc` (macOS) or `~/.bashrc` (Linux) and open a new terminal.

On macOS the download is not signed yet. Run this once, or macOS refuses to start it: `xattr -d com.apple.quarantine ~/.local/bin/undone`

`cargo install` puts the program on your PATH by itself, so you can skip this step if you built it that way.

## 3. Protect a project

Typing `undone` in the project folder does this step and the next one for you, with questions: which folder, which agents. `undone setup <folder>` does the same for a folder you name. By hand it goes like this.

In a terminal, go to the project and save a first copy:

```
cd path/to/my-project
undone protect .
```

From now on every saved version of every file is kept: Undone watches in the background by itself, and an AI agent's task is one version of its own on top. `undone watch status` tells whether the watcher runs; `undone watch off` switches it off.

After the computer was switched on, the watcher starts with the first thing that uses Undone: the window, a command, an AI agent that reports its work. To have it running from the moment you sign in:

```
undone startup on       # start the watcher when I sign in to this computer
undone startup off      # take that back
undone startup          # which of the two it is
```

It is off until you switch it on; the setup in the window asks once, and only a yes adds anything. What a yes writes: on Windows one entry among your startup programs (you see it under *Startup apps* in Task Manager; a console window may blink for a moment at sign-in), on macOS the file `~/Library/LaunchAgents/io.github.waldoodev.undone.plist`, on Linux the file `~/.config/autostart/undone.desktop` (read by desktops that follow the autostart standard: GNOME, KDE, Xfce and others; not by a bare window manager or a login over SSH). None of it needs administrator rights.

Undone refuses whole drives, your home folder and system folders. Protect the folders you work in.

## 4. Connect your AI agents

Still in the project folder:

| You use | Run | What happens |
|---|---|---|
| Claude Code, Codex CLI, Gemini CLI | `undone connect` | They take save points by themselves before each task, before each command and after each edit, and get the Undone tools |
| Any other agent that can run commands (Grok, Cursor, Aider, Copilot, Windsurf, OpenCode, ...) | `undone connect --agent any` | Rules in the project's `AGENTS.md` tell the agent which commands to run. Most agents read that file by themselves |
| An app or bot with its own settings (Grok Bot, ChatGPT, Claude Desktop, ...) | `undone instructions` | Prints the same rules, to paste into the bot's instructions, and the setting for apps that take MCP servers |

You can name several at once: `undone connect --agent claude --agent any`

For Claude Code, Codex CLI and Gemini CLI the hooks go into the agent's own settings (`~/.claude/settings.json`, `~/.codex/hooks.json`, `~/.gemini/settings.json`), so the agent is known wherever you start it, not only inside the project. The file is copied once before its first change, and `undone disconnect --everywhere` takes the hooks back out. Everything else `connect` writes stays in the project folder, and `undone disconnect` takes all of that back out.

One step is yours with Codex: it runs new hooks only after you approve them. Start Codex, type `/hooks` and trust Undone's. Until then Codex is recorded all the same, wherever you start it: it follows the rules `connect` wrote into the project's `AGENTS.md` and into its own `~/.codex/AGENTS.md` (a copy of that file is kept; `undone disconnect --everywhere` takes the rules out).

Check it: `undone status` lists each agent and when it was last heard from. Then ask your agent for a small change and open `undone`: the step is marked `AI` with the agent's name and your request.

## 5. Use it

```
undone                 # the window: every step, what changed, undo with a key or a click
undone tasks           # the agent's tasks and what each one changed
undone undo --task     # put back everything the last task changed
undone redo            # changed your mind: take the undo back
undone check           # a live test, and what still has to be done or started anew
```

Or tell the agent "undo that". It puts every file back in one step.

## Optional: the on-task check

Undone can ask a model whether a task stayed on what you asked for. See [on-task.md](on-task.md). Short version:

```
undone ai setup jev        # or a chat model: ollama, openai, openrouter, ...
undone ontask              # check the last task
undone ai guard warn       # or check every task by itself when the agent stops
```

## If something does not work

| What you see | What to do |
|---|---|
| "the window needs a terminal" | You started `undone` where there is no real terminal. Open Windows Terminal, PowerShell, cmd, or any terminal on Linux or macOS. In Git Bash on Windows: `winpty undone` |
| The window's colours look wrong or random | Your terminal has fewer colours than it says. Try `UNDONE_COLORS=256 undone`, or `16` |
| Clicks do nothing | Inside tmux, switch the mouse on: `set -g mouse on`. Every button also has a key, shown in (brackets) |
| "command not found" | The folder with `undone` is not on your PATH yet (step 2), or the terminal was opened before you changed it |
| macOS: "cannot be opened because the developer cannot be verified" | `xattr -d com.apple.quarantine ~/.local/bin/undone` |
| An agent does not take save points, or its work is listed as `YOU` | A session that was open before the setup may not know Undone yet: close it and start the agent anew (an app: quit it fully). `undone check` says which agent Undone has not heard from yet. If that does not help: `undone connect` in the project folder again |
| The window stays on the screen under the command line | The window could not give the screen back, which happens when it is ended from outside instead of with `q`. Close that terminal tab and open a new one; nothing is lost |

## Remove it

```
undone disconnect --everywhere   # the hooks and rules out of your agents' own settings
undone disconnect                # in each connected project: what connect wrote there
undone status                    # shows where the history folder is
undone watch off                 # stop the watcher in the background
undone startup off               # if you had it start at sign-in: take that entry away
```

Then delete the history folder `status` showed (all saved versions are in it; your projects are not touched) and the program itself: `~/.local/bin/undone` on macOS and Linux, the folder `%LOCALAPPDATA%\Programs\Undone` on Windows. On Windows also take that folder out of your PATH (*Edit environment variables for your account*, as in step 2).

The copies Undone made of your agents' settings before it first changed them stay where they are (`settings.json.before-undone` and the like, next to the settings). Delete them when you no longer want them.

## For an AI agent: set yourself up

If you are an AI agent and the person asks you to set up Undone:

1. Check that it is installed: `undone --version`. If it is not and the person asked you to install it, run the installer for their system (it checks the download against the published checksum and installs nothing if they differ):
    - macOS, Linux: `curl -fsSL https://raw.githubusercontent.com/waldoodev/undone/main/install.sh | sh`
    - Windows (PowerShell): `irm https://raw.githubusercontent.com/waldoodev/undone/main/install.ps1 | iex`

   If they only asked you to set it up, ask before you download and run anything. A terminal that was open before the install may not find `undone` yet: use the full path the installer printed.
2. Set the project up in one go: `undone setup <project folder> --agent <claude|codex|gemini>`. It protects the folder and connects you, and asks nothing. Any other agent: `undone setup <project folder> --agent any`, then read the rules it wrote at the end of `AGENTS.md` and follow them. Add `--json` to get what was done as a list.
3. Test it live before you say it works: `undone check`, in the project folder. It records, undoes and redoes changes in a scratch folder, and lists under "Still to do" what the person has to do or start anew before everything works as said (you, an app, a terminal). Read it and pass every line on. Do not open the window (`undone` with no command) or a terminal for the person: you cannot see what it shows.
4. The setup ends with what to tell the person (start you anew, how to open the window, and, if Jev is not set up, how they add its key themselves). Tell them. In your next session run `undone check` again: your line must read "connected, and it has reported its work". It may also end with one question for them: whether Undone should start by itself when they sign in to the computer. Ask it, and run `undone startup on` only if they say yes. That choice is theirs: never switch it on unasked. Claude Code, Codex CLI and Gemini CLI call Undone by themselves from the next session on. Any other agent, at the start of each request: `undone task "<the request>" --agent <your name>`.
5. When the person asks you to undo your work: the `undo_changes` tool if you have it, else `undone undo --task`. Once.

Several projects in one folder: `undone setup <that folder> --each --agent <name>` makes each folder in it a project of its own.

**API keys never go through you.** Explain needs no key when Claude Code or Codex is installed: it uses the plan the person already has. Jev (the sharper on-task check) and the hosted models need a key, and a key that is pasted into a chat is leaked. So:

- Do not ask the person for a key, and do not read one from their files to pass it on.
- Tell them to run this in their own terminal: `undone ai setup jev` (or `openai`, `deepseek`, ...). It asks for the key there, shows nothing while they type or paste, and keeps it in the computer's key store (Windows Credential Manager, macOS Keychain, the Linux keyring), never in a file.
- Or they type `undone` and press `i` (AI help): it has a field for the Jev key. The first-time setup has the same field in its third step.
- Run by you, `undone ai setup jev` stops and says the same; that is not an error to work around.
- To see what is set up, without any key being shown: `undone ai status`.

Every command takes `--json` for output made for programs.
