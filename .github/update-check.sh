#!/usr/bin/env bash
# Checks that an installed Undone finds a newer version and updates itself
# from a folder that holds a release's files (see package.sh).
#
#   bash .github/update-check.sh <the installed program> <folder with the downloads>
set -euo pipefail

undone="$1"
dist="$2"
file="$undone"
if [ -f "$undone.exe" ]; then file="$undone.exe"; fi

home="$(mktemp -d)"
export UNDONE_HOME="$home/history" UNDONE_WATCH=off UNDONE_EVERYWHERE=off UNDONE_KEY_STORE=off
export UNDONE_FROM="$dist"
unset UNDONE_SANDBOX

fail() {
    echo "FAIL: $1"
    exit 1
}

echo "== a newer version is announced"
echo "99.0.0" > "$dist/VERSION.txt"
said="$("$undone" update --check)"
echo "$said" | grep -q "A newer version is out: 99.0.0" || fail "not announced: $said"

echo "== the same program is fetched, checked, unpacked, and left alone"
if said="$("$undone" update 2>&1)"; then fail "it replaced the same program: $said"; fi
echo "$said" | grep -q "installed already" || fail "$said"

echo "== a download that does not match its checksum is refused"
cp "$dist/SHA256SUMS.txt" "$home/sums"
sed 's/^[0-9a-f]\{8\}/00000000/' "$home/sums" > "$dist/SHA256SUMS.txt"
if said="$("$undone" update 2>&1)"; then fail "a bad download was installed: $said"; fi
cp "$home/sums" "$dist/SHA256SUMS.txt"
echo "$said" | grep -q "does not match its checksum" || fail "$said"

# Another build of the program stands in for the older version: a byte more
# at its end. (Not on a Mac, where a changed program no longer starts.)
if [ "$(uname -s)" != "Darwin" ]; then
    echo "== an older program replaces itself with the download"
    printf 'x' >> "$file"
    said="$("$undone" update 2>&1)" || fail "$said"
    echo "$said" | grep -q "Undone is updated" || fail "$said"
    "$undone" --version > /dev/null || fail "the new program does not start"
    if said="$("$undone" update 2>&1)"; then fail "the download is not what was installed: $said"; fi
    echo "$said" | grep -q "installed already" || fail "$said"
fi

echo "== the person can switch the daily look off"
"$undone" update off | grep -q "does not look" || fail "update off"
"$undone" status | grep -q "never looks for a newer one" || fail "status after update off"

rm -rf "$home"
echo "update: ALL OK"
