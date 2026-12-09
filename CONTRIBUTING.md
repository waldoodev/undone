# Contributing

Bug reports, ideas and pull requests are welcome. For anything bigger than a small fix, open an issue first so we can agree on the direction before you spend time on it.

## Getting started

```
git clone <this repository>
cd undone
cargo test
```

You need a recent stable Rust and a C compiler.

While you work on the engine, build with the safety lock: `--features sandbox-only`. That build refuses to start without a sandbox folder and never reads or changes anything outside it, so a bug in an undo costs you a test folder, not your home folder.

```
mkdir sandbox
export UNDONE_SANDBOX=$PWD/sandbox
mkdir sandbox/project && cd sandbox/project
cargo run --features sandbox-only -- protect .
```

The `sandbox` folder is in `.gitignore`.

## Before you open a pull request

```
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo check --features sandbox-only
```

CI runs the same checks, with the tests on Windows, macOS and Linux.

## What a change should look like

- A change in behaviour comes with a test. The tests in `tests/` drive the library, each in its own temporary folder, and `tests/cli.rs` starts the real program. For the window, `tui::snapshot_text` presses keys and gives back what is on screen.
- The engine has three rules, at the top of `src/engine/mod.rs`. A change that weakens one of them will not be merged, however convenient it is.
- Messages are for people who are not programmers. Say what happened and what to do next, in plain words: "No save points yet. Start with: undone protect <folder>".
- Comments say why, not what. If a number was measured, say so next to it.
- No new dependency without a good reason. The program should stay one small file that starts in a few milliseconds.

[docs/how-it-works.md](docs/how-it-works.md) has a map of the code.

## Reporting a bug

Please include your system, the output of `undone status`, and the command that went wrong with what it printed. If something was slow, run it again with `UNDONE_TIMING=1` and include those lines too.

If you think you found a way to make Undone lose a file, that is the most important kind of bug there is. Say so in the title.
