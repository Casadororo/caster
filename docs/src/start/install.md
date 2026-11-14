# Install

caster is three binaries installed once per machine: `caster`, `caster-guard` and `caster-cockpit`. Nothing executable goes into a project.

## Requirements

- **git**, and a POSIX `sh` for the generated git hooks (Git Bash on Windows).
- **Claude Code**, for the team itself. The project-side commands (`init`, `slice`, `brief`, `status` …) work without it.
- **The GitHub CLI (`gh`), authenticated.** The repository is private, so release downloads go through `gh`. `caster push` also uses it to check that the remote is private (`[git] require_private = "verify"`); doctor `GIT006` reports when it is missing.
- **Rust**, only to build from source. The minimum supported version is 1.95; the repository pins its exact toolchain in `rust-toolchain.toml`.

Windows 11, Linux and macOS are supported, on x86_64 and aarch64.

## From a release

The install scripts download a release with `gh`, verify it against the release's `sha256sums.txt`, and only then install the binaries. They check for an authenticated `gh` first.

```sh
gh auth login                                     # once
gh repo clone Casadororo/caster && cd caster
sh scripts/install.sh                             # Linux, macOS: into ~/.local/bin
sh scripts/install.sh --version v0.1.0 --dir ~/bin
```

On Windows, in PowerShell:

```powershell
gh auth login
gh repo clone Casadororo/caster; cd caster
./scripts/install.ps1                             # into %LOCALAPPDATA%\caster\bin
./scripts/install.ps1 -Version v0.1.0 -Dir C:\tools\caster
```

Put the target directory on `PATH`.

## From source

From a clone, one command installs all three binaries:

```sh
cargo run -p xtask --locked -- install            # --plan prints the cargo commands instead
```

Or with cargo directly. The guard must be installed in its own invocation, because cargo unifies features within one invocation and the guard needs the policy engine without its primary-side rules:

```sh
export CARGO_NET_GIT_FETCH_WITH_CLI=true          # the repository is private
cargo install --git https://github.com/Casadororo/caster --locked caster caster-cockpit
cargo install --git https://github.com/Casadororo/caster --locked caster-guard
```

## Set up the machine

```sh
caster version
caster setup --plan                               # shows what it will write
caster setup --yes                                # user config, ops dir, the Claude Code plugin
```

`setup` is a journaled transaction. With the default `--plugin local` it materialises the plugin embedded in the binary as a local marketplace and installs it, so the plugin version always matches the binary and no repository access is needed. `--plugin github` installs from the repository instead; `--plugin none` skips the plugin.

`setup` writes absolute paths to the `caster` binary into the plugin's hook and MCP entries, so they work even when Claude Code is started from a desktop shortcut with a different `PATH`. Doctor `BIN001` warns when another program called `caster` comes earlier on `PATH`.

## Upgrade

Install the new binaries, then run `caster setup --yes` again. It reinstalls the plugin when its content changed; doctor `PLG002` reports a plugin that does not match the binary. There is no separate update command.

## Uninstall

```sh
caster uninstall --scope project --plan           # what init added to this repository
caster uninstall --scope machine --plan           # what setup added to this machine
```

Run the same commands with `--yes` to apply them, then delete the binaries.
