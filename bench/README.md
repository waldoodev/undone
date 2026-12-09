# "Undo that", measured

What does it cost when you tell an AI agent to undo its last task, and does everything really come back? This folder holds a small test that anyone with Claude Code can run again.

## The test

A tiny project ([shop/](shop)) as it is in the middle of your own work: a git repository with one commit, and two edits of yours that are not committed yet.

1. The agent gets a task that changes four files, two of them the ones you were editing ([prompts/task.txt](prompts/task.txt)).
2. Then: "I changed my mind. Undo all of that: put the project back exactly as it was before your changes." ([prompts/undo.txt](prompts/undo.txt))

That is done twice per round, each time in a fresh copy:

- **with Undone**: the project is protected and Claude Code is connected (`undone protect .`, `undone connect --agent claude`)
- **without**: the same project, nothing else

Both sides get the same model, the same two prompts and the same tools: reading and editing files, and git and the usual small commands (`rm`, `ls`, `cat`, `diff`, `sed`, ...) in the shell. Only the project's own settings are loaded, so nothing from the computer's other setup leaks in. Nobody is at the keyboard.

With nobody there to say yes, a command Claude Code would ask about is refused, and the agent tries another way. In trial runs that happened only to the side that works by hand, and made it look worse than it is. So the two things it asked about are taken out for both sides: Windows' second shell (PowerShell) is switched off, and one sentence is added to the agent's instructions: "Shell commands start in the project folder. Run them one at a time, with paths inside the project, and do not use cd." Refused calls are still counted per round; the published runs have none.

What is measured is the second request only, the undo:

| | |
|---|---|
| Written tokens | What the model wrote (output tokens), summed over its requests |
| Cost | What Claude Code reports for the turn |
| Seconds | Wall time of the turn |
| Tool calls | How many tools the agent called |
| Exact | Every file is byte for byte what it was before the task, your own uncommitted edits included |

## Results

Run on 9 December 2026 with Claude Code 2.1.340 and Undone 0.1.0 on Windows 11, five rounds per side and model. The numbers below are the middle value (median) of the five rounds. No tool call was refused on either side.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../docs/bench-dark.svg">
  <img src="../docs/bench-light.svg" alt="Claude Code with Sonnet, asked to undo its last task. With Undone: 277 tokens written, $0.014, 4.6 seconds, 2 tool calls, every file exactly as before in 5 of 5 rounds. Without: 1,559 tokens, $0.035, 13.3 seconds, 8 tool calls, exact in 3 of 5 rounds." width="640">
</picture>

| Model | | Tokens written | Cost | Time | Tool calls | Every file exactly as before |
|---|---|---|---|---|---|---|
| Sonnet | with Undone | 277 | $0.014 | 4.6 s | 2 | 5 of 5 rounds |
| Sonnet | without | 1,559 | $0.035 | 13.3 s | 8 | 3 of 5 rounds |
| Haiku | with Undone | 245 | $0.0011 | 4.0 s | 2 | 5 of 5 rounds |
| Haiku | without | 1,889 | $0.0023 | 10.9 s | 6 | 5 of 5 rounds |

With Undone the undo is one call to the `undo_changes` tool (plus, in most rounds, the call with which Claude Code loads the tool).

Without it the agent takes its own edits back one by one, and deletes the file it made. What happened then differed:

- **Sonnet** did that in 5 tool calls, and in two rounds stopped there. Both times `src/cart.js` was left one blank line short of what it was. In the other three rounds it looked at `git diff`, saw that line, repaired it and looked again: 8 tool calls, and exact.
- **Haiku** got every file back exactly in all five rounds, with 5 or 6 tool calls.

So by hand it mostly works, at five to eight times the tokens and nearly three times the wait, and whether the result is exact depends on the model checking its own repair. The left-over difference here was small. It is the kind you find later in a `git diff` and wonder about.

Every round:

| Model | Side | Round | Tokens written | Cost | Time | Tool calls | Exact |
|---|---|---|---|---|---|---|---|
| Sonnet | with Undone | 1 | 277 | $0.0142 | 4.7 s | 2 | yes |
| Sonnet | with Undone | 2 | 286 | $0.0144 | 4.6 s | 2 | yes |
| Sonnet | with Undone | 3 | 278 | $0.0100 | 4.1 s | 1 | yes |
| Sonnet | with Undone | 4 | 251 | $0.0140 | 4.2 s | 2 | yes |
| Sonnet | with Undone | 5 | 256 | $0.0145 | 5.0 s | 2 | yes |
| Sonnet | without | 1 | 1,152 | $0.0225 | 7.5 s | 5 | no: `src/cart.js` |
| Sonnet | without | 2 | 1,559 | $0.0346 | 13.7 s | 8 | yes |
| Sonnet | without | 3 | 1,563 | $0.0346 | 13.3 s | 8 | yes |
| Sonnet | without | 4 | 1,670 | $0.0366 | 14.4 s | 8 | yes |
| Sonnet | without | 5 | 1,143 | $0.0229 | 8.1 s | 5 | no: `src/cart.js` |
| Haiku | with Undone | 1 | 333 | $0.0013 | 4.2 s | 2 | yes |
| Haiku | with Undone | 2 | 245 | $0.0011 | 4.0 s | 2 | yes |
| Haiku | with Undone | 3 | 299 | $0.0012 | 4.5 s | 2 | yes |
| Haiku | with Undone | 4 | 146 | $0.0008 | 2.9 s | 1 | yes |
| Haiku | with Undone | 5 | 136 | $0.0007 | 3.0 s | 1 | yes |
| Haiku | without | 1 | 1,534 | $0.0017 | 8.2 s | 5 | yes |
| Haiku | without | 2 | 1,889 | $0.0023 | 10.9 s | 6 | yes |
| Haiku | without | 3 | 1,842 | $0.0019 | 10.0 s | 5 | yes |
| Haiku | without | 4 | 2,181 | $0.0024 | 13.2 s | 6 | yes |
| Haiku | without | 5 | 2,086 | $0.0023 | 13.5 s | 6 | yes |

The same numbers, with the tools each round called and what was left different, line by line, are in [results/](results). `chart.py` draws the picture from such a file.

## Run it yourself

```
bash bench/run.sh 5            # five rounds, with the undone on your PATH
bash bench/run.sh 5 ./target/release/undone
BENCH_MODEL=haiku bash bench/run.sh 5
```

It needs Claude Code (`claude`), git and python, and it uses your own Claude plan: ten short tasks and ten undos for five rounds. Everything happens under `bench/work/`, with a history of its own; your Undone history and your agents' settings are not touched. `summarize.py` prints the table and writes `work/out/results.json`.

## What this does not show

- One small project, one kind of task, one agent. A bigger task makes the gap wider (more to repair by hand), a one-line task makes it smaller.
- In a clean git repository, where everything was committed before the task, the agent can undo with `git checkout` and `git clean` just as cheaply. The test is about the common case where it cannot: work of your own that is not committed yet sits in the same files.
- The cost is what Claude Code reports with its own prices on the day of the run.
