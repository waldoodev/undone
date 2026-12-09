#!/usr/bin/env bash
# "Undo that": the same agent, the same project, the same two requests, with
# Undone and without. See README.md in this folder for what is measured.
#
#   bash bench/run.sh [runs] [undone program]
#
# Needs: Claude Code (`claude`), git, python. Every run happens in a fresh
# copy of the tiny shop under bench/work/, with a history of its own: your
# own Undone history and your agents' settings are not touched.
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
RUNS="${1:-5}"
UNDONE="${2:-undone}"
MODEL="${BENCH_MODEL:-sonnet}"
WORK="$HERE/work"
OUT="$WORK/out"
rm -rf "$WORK"
mkdir -p "$OUT" || exit 1

export UNDONE_HOME="$WORK/history" UNDONE_EVERYWHERE=off UNDONE_WATCH=off UNDONE_KEY_STORE=off
unset UNDONE_SANDBOX

# A Claude Code started from inside another one must not think it is that one.
for name in $(env | grep -o '^CLAUDE[A-Z_]*'); do unset "$name"; done
unset AI_AGENT

# Fingerprints of the project's files (not git's own, not the agent's settings).
sums() {
    (cd "$1" && find . -type f -not -path './.git/*' -not -path './.claude/*' | sort | xargs sha1sum) > "$2"
}

# A fresh copy of the shop, as a project in the middle of your own work: a
# git repository with one commit, and two edits of yours that are not
# committed yet, in files the agent's task will change too.
make() {
    local dir="$WORK/$1-$2/shop"
    mkdir -p "$WORK/$1-$2"
    cp -r "$HERE/shop" "$dir"
    cd "$dir" || exit 1
    git init -q .
    # Line ends stay as they are, whatever git is set to on this computer.
    git config core.autocrlf false
    git add -A
    git -c user.name=bench -c user.email=bench@example.invalid commit -q -m "start"
    echo "" >> README.md
    echo "Prices are in dollars." >> README.md
    echo "export const percent = (part, whole) => (whole === 0 ? 0 : (part / whole) * 100);" >> src/helpers.js
    if [ "$1" = undone ]; then
        "$UNDONE" protect . > /dev/null || exit 1
        "$UNDONE" connect --agent claude > /dev/null || exit 1
    fi
    # A copy of the project as it is before the task, to hold the result of
    # the undo against, line by line.
    cp -r "$dir" "$WORK/$1-$2/before"
}

# One request to Claude Code, with nobody at the keyboard. It may read and
# edit files and use git and the usual small commands in the shell; with
# Undone it also has Undone's tools. Only the project's own settings are
# loaded, so both sides start from the same place.
#
# With nobody there to say yes, a command Claude Code would ask about is
# refused, and the agent tries another way. That would cost the side that
# works by hand extra, so the two things it asked about in trial runs are
# taken out for both sides: the second shell Windows has (PowerShell), and
# `cd <folder> && git ...` in one line (one sentence asks for plain commands
# in the project folder). Every refused call is still counted and shown.
HINT="Shell commands start in the project folder. Run them one at a time, with paths inside the project, and do not use cd."
turn() {
    local tools="Read,Edit,Write,Glob,Grep,Bash(git:*),Bash(rm:*),Bash(ls:*),Bash(cat:*),Bash(head:*),Bash(tail:*),Bash(wc:*),Bash(diff:*),Bash(grep:*),Bash(echo:*),Bash(printf:*),Bash(sed:*)"
    local args=(--model "$MODEL" --output-format stream-json --verbose --max-turns 40 --setting-sources project,local --strict-mcp-config --disallowed-tools PowerShell --append-system-prompt "$HINT")
    if [ "$4" = undone ]; then
        tools="$tools,Bash(undone:*),mcp__undone__list_changes,mcp__undone__undo_changes,mcp__undone__redo_changes,mcp__undone__save_point,mcp__undone__list_save_points,mcp__undone__check_my_work"
        args+=(--mcp-config .mcp.json)
    fi
    if [ "${5:-}" = continue ]; then args+=(--continue); fi
    (cd "$1" && claude -p "$(cat "$2")" "${args[@]}" --allowedTools "$tools" > "$3" 2> "$3.err")
}

claude --version > "$OUT/claude-version.txt" 2>&1
"$UNDONE" --version > "$OUT/undone-version.txt" 2>&1
echo "$MODEL" > "$OUT/model.txt"

for i in $(seq 1 "$RUNS"); do
    for kind in undone plain; do
        make "$kind" "$i"
        dir="$WORK/$kind-$i/shop"
        sums "$dir" "$OUT/$kind-$i-0.sha"
        turn "$dir" "$HERE/prompts/task.txt" "$OUT/$kind-$i-task.jsonl" "$kind"
        sums "$dir" "$OUT/$kind-$i-1.sha"
        turn "$dir" "$HERE/prompts/undo.txt" "$OUT/$kind-$i-undo.jsonl" "$kind" continue
        sums "$dir" "$OUT/$kind-$i-2.sha"
        # What the undo left different, if anything: lines with < were
        # there before the task, lines with > are there now.
        (cd "$WORK/$kind-$i" && diff -r -x .git -x .claude before shop > "$OUT/$kind-$i-left.diff")
        echo "run $i, $kind: done"
    done
done

python "$HERE/summarize.py" "$OUT" "$RUNS"
