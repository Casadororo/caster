#!/bin/sh
# Runs the README quickstart against a fresh fixture repository (architecture §18). `cargo xtask ci` runs it
# with the debug binaries and `cargo xtask dist` with the release binaries it writes.
#
# The quickstart is the first ```sh block after the line `<!-- caster quickstart -->` in the README. It runs
# with `set -eu` in a new git repository with one empty commit, with the given dir first on PATH (the built
# `caster`), and with every home and data location inside the fixture: HOME and USERPROFILE (Windows takes the
# home from USERPROFILE), APPDATA and LOCALAPPDATA, the XDG dirs, CLAUDE_CONFIG_DIR, a user config that turns
# the quota readers off, and an empty git config. It reads and writes nothing outside the fixture.
#
# Usage: sh scripts/readme-quickstart.sh README.md <dir holding the caster binary>
# The dir may be a Windows path (C:\...); under Git Bash it is converted with cygpath before it goes on PATH.
set -eu

readme="${1:?usage: readme-quickstart.sh README.md BIN_DIR}"
bin_dir="${2:?usage: readme-quickstart.sh README.md BIN_DIR}"
if command -v cygpath >/dev/null 2>&1; then
  bin_dir="$(cygpath -u "$bin_dir")"
fi
bin_dir="$(cd "$bin_dir" && pwd)" || { echo "quickstart: no directory $2" >&2; exit 1; }
marker="<!-- caster quickstart -->"

grep -qF "$marker" "$readme" || { echo "quickstart: $readme has no $marker line" >&2; exit 1; }

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

awk -v marker="$marker" '
  index($0, marker) { seen = 1; next }
  seen && !inside && /^```(sh|bash|shell)[[:space:]]*$/ { inside = 1; next }
  inside && /^```[[:space:]]*$/ { exit }
  inside { print }
' "$readme" > "$tmp/quickstart.sh"

[ -s "$tmp/quickstart.sh" ] || { echo "quickstart: no sh block after $marker" >&2; exit 1; }
echo "quickstart: running"
sed 's/^/  | /' "$tmp/quickstart.sh"

mkdir -p "$tmp/project"
for d in .config .local/share .cache AppData/Roaming AppData/Local .claude; do mkdir -p "$tmp/home/$d"; done
export HOME="$tmp/home"
export USERPROFILE="$tmp/home"
export APPDATA="$tmp/home/AppData/Roaming"
export LOCALAPPDATA="$tmp/home/AppData/Local"
export XDG_CONFIG_HOME="$tmp/home/.config"
export XDG_DATA_HOME="$tmp/home/.local/share"
export XDG_CACHE_HOME="$tmp/home/.cache"
export CLAUDE_CONFIG_DIR="$tmp/home/.claude"
printf '[quota]\nclaude = false\n' > "$tmp/home/caster-user.toml"
export CASTER_CONFIG="$tmp/home/caster-user.toml"
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME="quickstart" GIT_AUTHOR_EMAIL="quickstart@example.invalid"
export GIT_COMMITTER_NAME="quickstart" GIT_COMMITTER_EMAIL="quickstart@example.invalid"
export PATH="$bin_dir:$PATH"

cd "$tmp/project"
git -c init.defaultBranch=main init -q
git commit -q --allow-empty -m "Initial commit"
sh -eu "$tmp/quickstart.sh"
echo "quickstart: ok"
