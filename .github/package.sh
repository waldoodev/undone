#!/usr/bin/env bash
# Makes the download for one system the way a release holds it, and the way
# install.sh and install.ps1 expect it: undone-<target>.zip (Windows) or
# undone-<target>.tar.gz, with the program, the README and the license in a
# folder of the same name. Run from the top of the repository.
#
#   .github/package.sh <target> <program file> <folder for the download>
set -eu
target="$1"
program="$2"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
name="undone-$target"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/$name"
cp README.md LICENSE "$program" "$work/$name/"
case "$program" in
    *.exe) (cd "$work" && 7z a "$out/$name.zip" "$name" > /dev/null) ;;
    *) tar -czf "$out/$name.tar.gz" -C "$work" "$name" ;;
esac
ls -l "$out"
