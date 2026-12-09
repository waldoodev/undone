# How Undone works

Undone is one program with no service behind it. Every command opens the history, does its work and closes it again. This page describes what is on the disk, what a save point and an undo do, and where to find things in the code.

## Three rules

Everything in the engine follows these:

1. Nothing on disk is deleted or overwritten unless its current content is already saved.
2. History is only ever added to. An undo records the state before and after itself, so it can always be taken back.
3. With a sandbox folder set, nothing outside it is read or changed.

## The history folder

```
config.json            protected folders, limits, model settings (never an API key)
points/
  0000000001.json      one file per save point, never written a second time
  0000000002.json
state/
  <folder id>.json     what a protected folder looked like at the last save point
blobs/                 every version of every file, stored once, compressed
answers/               answers of the on-task check, so nothing is asked twice
lock                   held by the one process that is working on the history
hook-errors.log        what went wrong inside an agent hook, if anything
```

Where it is:

| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\Undone` |
| macOS | `~/Library/Application Support/Undone` |
| Linux | `$XDG_DATA_HOME/undone`, or `~/.local/share/undone` |
| with a sandbox | `<sandbox>/.undone-data` |

`--home <folder>` or the environment variable `UNDONE_HOME` puts it somewhere else.

**Save points** are small JSON files. Each one lists what changed since the one before: for every path, what was there before and what is there now (a file with its size, time and content hash, a folder, a link, or nothing). The first save point of a folder lists every file as new.

**The state file** is the sum of all save points of one folder: path to entry. It only exists so that the save points do not have to be replayed on every start. If a crash leaves it behind, the missing save points are replayed over it. The save points are the truth.

**The store** (`blobs/`) holds file contents under their BLAKE3 hash, compressed with LZ4. The same content is stored once, however many files or save points have it. A copy is written to a temporary file first and renamed into place, so a crash cannot leave half a copy under a valid name.

## What a save point does

1. Walk the protected folder. Names on the exclude list (`node_modules`, `.venv`, `__pycache__`, `target`, and what you added) are skipped.
2. Compare each file's size and modification time with the state file. A file that looks the same is not read.
3. Read the files that look different, a few at a time, hash them and put new content into the store.
4. Write the save point: the list of differences. If there are none, no save point is written.

A file that was written in the last three seconds before a scan is read again at the next scan even when it looks the same, because a second write in the same clock tick would not show in its timestamp.

Files over 256 MB, and files that cannot be read (locked, no permission), are tracked by name only. Undone never deletes or overwrites such a file, because it has no copy of it.

After an agent edits one file, only that file is looked at. That is why a save point after an edit takes a tenth of a second in a project of 50,000 files.

## What an undo does

1. Take a save point of the folder as it is now. Whatever was not saved yet is saved here, so the undo can be taken back.
2. Work out the difference between now and the save point to go back to.
3. Carry it out in a fixed order: remove files that should not be there, then folders (deepest first, and only when empty), create folders, write files, create links.
4. Take a save point of the result.

Before a file is removed or replaced, Undone checks that it still has the size and time the scan saw. If it does not, its content is saved first. A file is written through a temporary file next to it and checked against its hash before it takes the old file's place.

A redo is an undo back to the save point from step 1.

Anything that could not be put back is listed, left untouched, and the command exits with code 3.

## Folders that are refused

`undone protect` refuses a whole drive, the home folder and anything above it, and the folders of the system and of installed programs. Undone is for project folders, and a scan of a whole disk would be slow and mostly noise.

## Reading a change

Everything the window, `undone diff` and the agent tools show comes from one place, `analyze`:

- A deleted file and a new file with the same content are a rename, or a move if the folder changed.
- Text files are compared line by line. Files over 2 MB and binary files are only counted.
- Functions are found by reading the lines, not by parsing: good enough to say "`total()` changed" in about a dozen languages.
- Git's internal files are folded into one line per `.git` folder that says what git did.
- Each change gets a risk level with a reason, and the risky ones are sorted to the top.

## Where things are in the code

```
src/
  main.rs          starts cli
  lib.rs           the library: everything below except cli
  cli/             the command line: arguments, one function per command, printing
  engine/          save points, scanning, undo and redo, clean-up
  store.rs         the content store (blobs/)
  model.rs         what is written to disk: entries, save points, settings
  analyze/         turning raw differences into something readable; risk levels
  tui/             the window in the terminal
  web/             the same history as a local web page
  watch.rs         records every saved version while it runs
  startup.rs       starting the watcher at sign-in, when the person said yes
  agents/          hooks and settings files for Claude Code, Codex and Gemini CLI
  mcp.rs           the tool server agents talk to
  ai.rs            Explain: talking to chat models
  ontask/          the on-task check: Jev, chat models, kept answers, signs of cut corners
  update.rs        newer versions: the daily look, the download and its checksum, swapping the program
tests/             one file per area; every test works in its own temporary folder
bench/             "undo that", measured: the same agent and task with Undone and without
```

The window can be drawn without a terminal (`tui/snapshot.rs`). The tests use that to press keys and read what is on screen, and the screenshots in the README are made the same way.
