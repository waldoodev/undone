#!/usr/bin/env bash
# Tries an installed copy of the program on a small project of its own: a
# save point, an undo and a redo, an AI agent's hook, and the watcher in the
# background. The history is a throw-away one; nothing of the computer's own
# is read or changed.
#
#   bash .github/smoke.sh <the installed program>
set -eu
undone="$1"
work="$(mktemp -d)"
export UNDONE_HOME="$work/history" UNDONE_KEY_STORE=off UNDONE_EVERYWHERE=off UNDONE_WATCH=off
unset UNDONE_SANDBOX
done_with_it() {
    "$undone" watch off > /dev/null 2>&1 || true
    sleep 2
    rm -rf "$work" || true
}
trap done_with_it EXIT
fail() {
    echo "FAIL: $*" >&2
    exit 1
}
mkdir "$work/project"
cd "$work/project"
# The folder as the system itself writes it (C:/... on Windows).
here="$(pwd -W 2> /dev/null || pwd)"

"$undone" --version

echo "== a save point, an undo, a redo"
echo one > a.txt
"$undone" protect . > /dev/null
echo two > a.txt
"$undone" mark -m "the second version" > /dev/null
"$undone" undo 1 > /dev/null
[ "$(cat a.txt)" = one ] || fail "undo did not bring the first version back"
"$undone" redo > /dev/null
[ "$(cat a.txt)" = two ] || fail "redo did not bring the second version back"

echo "== an AI agent's task, through its hook"
hook() {
    printf '{"session_id":"smoke","hook_event_name":"%s","cwd":"%s"%s}' "$1" "$here" "$2" | "$undone" hook claude-code
}
hook UserPromptSubmit ',"prompt":"Make it three"'
echo three > a.txt
hook Stop ''
"$undone" tasks | grep -q "Make it three" || fail "the agent's task was not recorded"
"$undone" undo --task > /dev/null
[ "$(cat a.txt)" = two ] || fail "undo --task did not put the file back"

echo "== the watcher in the background"
"$undone" watch on > /dev/null
# It has to be watching before the file is written.
sleep 3
echo four > b.txt
saved=no
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    if "$undone" log | grep -q "changed: b.txt"; then
        saved=yes
        break
    fi
    sleep 1
done
[ "$saved" = yes ] || fail "the watcher did not save a new file within 20 seconds"
"$undone" watch off > /dev/null

echo "== starting at sign-in: off until asked for, and taken back again"
# A place of the test's own, never the system's: a registry key on Windows,
# a folder elsewhere.
case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) export UNDONE_STARTUP_AT="Software\\Undone-smoke-$$" ;;
    *) export UNDONE_STARTUP_AT="$work/at-sign-in" ;;
esac
"$undone" startup | grep -q "does not start by itself" || fail "it starts at sign-in without being asked"
"$undone" startup on | grep -q "now starts by itself" || fail "startup on did not say so"
"$undone" status | grep -q "the watcher starts by itself" || fail "the status does not say that it starts at sign-in"
"$undone" startup --now || fail "what the system runs at sign-in failed"
"$undone" startup off | grep -q "no longer starts" || fail "startup off did not take it back"
"$undone" startup | grep -q "does not start by itself" || fail "it still starts at sign-in"
case "$UNDONE_STARTUP_AT" in
    Software*) reg delete "HKCU\\$UNDONE_STARTUP_AT" //f > /dev/null 2>&1 || true ;;
esac

echo "ALL OK"
