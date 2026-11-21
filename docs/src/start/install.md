# Install

caster is three CLI binaries installed once per machine: `caster`, `caster-engine` and `caster-guard`. The desktop app is installed separately. Nothing executable goes into a project.

## Requirements

- **git**, and a POSIX `sh` for the generated git hooks (Git Bash on Windows).
- **Access to the private repository**, with the git credentials you already use (a credential helper, the GitHub CLI or an SSH key). caster is distributed from source only: there are no release downloads, no crates.io packages and no public site.
- **Rust**, to build. The minimum supported version is 1.95; the repository pins its exact toolchain in `rust-toolchain.toml`.
- **Claude Code**, for the team itself. The project-side commands (`init`, `slice`, `brief`, `status` …) work without it.
- **The GitHub CLI (`gh`), authenticated**, for `caster push`, which uses it to check that the remote is private (`[git] require_private = "verify"`); doctor `GIT006` reports when it is missing.

The code targets Windows 11, Linux and macOS, on x86_64 and aarch64. There is no hosted CI, so an OS is tested only where someone runs `cargo xtask ci` on it; the repository's own runs are on Windows.

## From a clone

```sh
git clone https://github.com/Casadororo/caster.git && cd caster
sh scripts/install.sh                             # cargo install --path for each package, into ~/.cargo/bin
sh scripts/install.sh --root ~/tools              # into ~/tools/bin instead
sh scripts/install.sh --plan                      # print the cargo commands, run nothing
```

On Windows, in PowerShell:

```powershell
git clone https://github.com/Casadororo/caster.git; cd caster
./scripts/install.ps1                             # into %USERPROFILE%\.cargo\bin
./scripts/install.ps1 -Root C:\tools\caster       # into C:\tools\caster\bin instead
```

`cargo run -p xtask --locked -- install` does the same from a clone (`--plan` prints the commands). Every route installs the guard in its own cargo invocation, because cargo unifies features within one invocation and the guard needs the policy engine without its primary-side rules, and builds it with the home, cargo home and source paths remapped, as `cargo xtask guard-scan` does.

## From prebuilt binaries

`cargo run -p xtask --locked -- dist` builds the three CLI binaries in release, scans the guard and `caster` as `xtask guard-scan` does, and writes them with a `sha256sums.txt` to `build/dist/` (gitignored). It uploads nothing. The install scripts check the sums and copy the binaries, on this machine or on another one of the same OS and architecture that received a copy of `build/dist/`:

```sh
sh scripts/install.sh --dist build/dist           # into ~/.local/bin
```

```powershell
./scripts/install.ps1 -Dist build\dist           # into %LOCALAPPDATA%\caster\bin
```

## From the private remote

Without a clone, cargo can build from the repository itself. The scripts set `CARGO_NET_GIT_FETCH_WITH_CLI=true`, so git fetches with your own credentials:

```sh
sh scripts/install.sh --git https://github.com/Casadororo/caster.git              # the default branch
sh scripts/install.sh --git git@github.com:Casadororo/caster.git --tag v0.1.0     # a tag, over SSH
```

By hand, the guard again in its own invocation (without the scripts' path remapping, so its panic strings keep this machine's paths):

```sh
export CARGO_NET_GIT_FETCH_WITH_CLI=true
cargo install --git https://github.com/Casadororo/caster.git --locked caster caster-engine
cargo install --git https://github.com/Casadororo/caster.git --locked caster-guard
```

Put the target directory on `PATH`.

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
