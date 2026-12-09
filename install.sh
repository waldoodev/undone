#!/bin/sh
# Installs Undone on macOS and Linux: takes the program for this computer
# from the project's releases, checks it against the published checksum and
# puts it into ~/.local/bin. Run it again later and it puts the newest
# version over the old one, also while Undone is in use.
#
#   curl -fsSL https://raw.githubusercontent.com/waldoodev/undone/main/install.sh | sh
#
# What can be set (all optional):
#   UNDONE_VERSION   the version to install, like v0.1.0 (default: the latest)
#   UNDONE_BIN       the folder for the program (default: ~/.local/bin)
#   UNDONE_TARGET    the download to take, when the guess for this computer
#                    is wrong, like x86_64-unknown-linux-musl
#   UNDONE_FROM      a folder or a web address that already holds the
#                    download and SHA256SUMS.txt (a copy you made, a mirror)
#   UNDONE_REPO      another copy of the project on GitHub, as owner/name
set -eu

REPO="${UNDONE_REPO:-waldoodev/undone}"
BIN="${UNDONE_BIN:-$HOME/.local/bin}"

say() { printf '%s\n' "$*"; }
fail() {
    printf 'undone install: %s\n' "$*" >&2
    exit 1
}

fetch() {
    if command -v curl > /dev/null 2>&1; then
        curl -fsSL "$1" -o "$2" || fail "cannot download $1"
    elif command -v wget > /dev/null 2>&1; then
        wget -qO "$2" "$1" || fail "cannot download $1"
    else
        fail "curl or wget is needed for the download"
    fi
}

# Which download fits this computer.
target="${UNDONE_TARGET:-}"
if [ -z "$target" ]; then
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os $arch" in
        "Darwin arm64") target=aarch64-apple-darwin ;;
        "Darwin x86_64") target=x86_64-apple-darwin ;;
        "Linux x86_64" | "Linux amd64") target=x86_64-unknown-linux-musl ;;
        MINGW* | MSYS* | CYGWIN*)
            fail "this is Windows. In PowerShell run:  irm https://raw.githubusercontent.com/$REPO/main/install.ps1 | iex"
            ;;
        *)
            fail "there is no download for $os $arch yet. With Rust installed you can build it: cargo install --git https://github.com/$REPO"
            ;;
    esac
fi
name="undone-$target"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

from="${UNDONE_FROM:-}"
case "$from" in
    http://* | https://* | "")
        if [ -z "$from" ]; then
            # No question to GitHub's API (it turns shared addresses away
            # after a few dozen an hour): the newest release has an address
            # of its own.
            if [ -n "${UNDONE_VERSION:-}" ]; then
                from="https://github.com/$REPO/releases/download/$UNDONE_VERSION"
            else
                from="https://github.com/$REPO/releases/latest/download"
            fi
        fi
        from="${from%/}"
        say "Downloading Undone ($target)..."
        fetch "$from/$name.tar.gz" "$tmp/$name.tar.gz"
        fetch "$from/SHA256SUMS.txt" "$tmp/SHA256SUMS.txt"
        ;;
    *)
        for file in "$name.tar.gz" SHA256SUMS.txt; do
            [ -f "$from/$file" ] || fail "there is no $file in $from"
            cp "$from/$file" "$tmp/"
        done
        ;;
esac

# The download must be the very file the project published.
want="$(awk -v file="$name.tar.gz" '{ f = $2; sub(/^\*/, "", f); if (f == file) print $1 }' "$tmp/SHA256SUMS.txt")"
[ -n "$want" ] || fail "SHA256SUMS.txt does not list $name.tar.gz"
if command -v sha256sum > /dev/null 2>&1; then
    have="$(sha256sum "$tmp/$name.tar.gz" | cut -d ' ' -f 1)"
elif command -v shasum > /dev/null 2>&1; then
    have="$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d ' ' -f 1)"
else
    fail "sha256sum or shasum is needed to check the download"
fi
[ "$want" = "$have" ] || fail "the download does not match its checksum. Nothing was installed"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/undone" ] || fail "the download has no program in it"

# Next to where it goes (the temporary folder may not allow programs to run).
mkdir -p "$BIN"
cp "$tmp/$name/undone" "$BIN/.undone.new"
chmod +x "$BIN/.undone.new"
# macOS refuses to open what a browser downloaded until it is cleared.
if [ "$(uname -s)" = Darwin ]; then
    xattr -d com.apple.quarantine "$BIN/.undone.new" 2> /dev/null || true
fi
# It must start on this computer before it replaces anything.
version="$("$BIN/.undone.new" --version 2> /dev/null)" || version=""
if [ -z "$version" ]; then
    rm -f "$BIN/.undone.new"
    fail "the downloaded program does not start on this computer. Nothing was installed"
fi
# Into place in one step, so a copy that is running is never half replaced.
# Its watcher sees the new program and hands over to it within seconds.
mv -f "$BIN/.undone.new" "$BIN/undone"

say "Undone is installed ($version): $BIN/undone"
case ":$PATH:" in
    *":$BIN:"*) ;;
    *)
        say ""
        say "One more step: $BIN is not on your PATH yet. Add this line to ~/.zshrc"
        say "(macOS) or ~/.bashrc (Linux), then open a new terminal:"
        say ""
        say "  export PATH=\"$BIN:\$PATH\""
        ;;
esac
say ""
say "Now go to your project folder and type:  undone"
