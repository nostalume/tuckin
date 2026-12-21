# tuckin

This tutorial describes Tuckin 0.3.0.

[简体中文](README.zh-CN.md)

Keep one dotfiles repository for all your machines. Tuckin can deploy a file you own, change a few lines in a file an application maintains, and keep secrets encrypted in the repository.

For an installed release, use its tagged README.

[Install](#install) · [Your first file](#first) · [Paths](#repository) · [Tags](#templates) · [Patches](#patch) · [Secrets](#seals) · [Scripts](#scripts) · [Workflows](docs/operations.md)

<a id="install"></a>

## Install

Release archives cover Windows x64, Linux x64, and Apple Silicon macOS. [Download v0.3.0](https://github.com/nostalume/tuckin/releases/tag/v0.3.0) · [Build from source](#build)

**Scoop on Windows**

With Git installed, add the Tuckin repository as a Scoop bucket and install from it.

```powershell
scoop bucket add tuckin https://github.com/nostalume/tuckin
scoop install tuckin/tuckin
tuckin --version
```

To upgrade, run `scoop update` and then `scoop update tuckin`. The Release workflow updates the [Scoop manifest](tuckin.json) after publishing a new version.

**Nix on Linux or macOS**

The default Nix package installs a checksum-pinned GitHub release binary. After publication, the Release workflow updates its [version and checksums](.github/release.json) from the same release as the Scoop manifest.

```sh
nix --extra-experimental-features 'nix-command flakes' profile add github:nostalume/tuckin
tuckin --version
```

Use `#source` to build the selected source revision.

```sh
nix --extra-experimental-features 'nix-command flakes' profile add 'github:nostalume/tuckin#source'
```

**Install script**

Run the command for your platform from the directory containing the script. Each script verifies the release archive and installs into `~/.local/bin` by default. [Released PowerShell script](https://github.com/nostalume/tuckin/releases/download/v0.3.0/install.ps1) · [Released shell script](https://github.com/nostalume/tuckin/releases/download/v0.3.0/install.sh)

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.3.0
```

The PowerShell script adds the default directory to your user PATH. Reopen your terminal and run `tuckin --version`. To check the installed executable directly, run `& "$HOME\.local\bin\tuckin.exe" --version`.

```sh
sh install.sh v0.3.0
export PATH="$HOME/.local/bin:$PATH"
tuckin --version
```

If the shell needs that `export` on each start, put it in the startup file it already uses, such as `~/.bashrc` for interactive non-login Bash or `~/.zshrc` for interactive Zsh. The shell script in this checkout prints the exact command for the chosen directory. It never edits startup files.

Set `TUCKIN_INSTALL_DIR` to choose another location, for example a directory already on PATH. The Windows installer leaves PATH to you when you choose a custom directory.

<a id="first"></a>

## Deploy your first file

Start in a new empty directory you can use as a demo repository. Pick an unused target name in your home directory for the exercise. Run `tuckin init`, then create `home/.tuckin-demo` in the repository with two lines.

```ini
theme=light
zoom=125
```

Run these from the repository.

```text
tuckin diff --patch home/.tuckin-demo
tuckin apply --no-scripts home/.tuckin-demo
tuckin diff
```

The first preview says `create` and exits with 1 to signal pending work. Open `~/.tuckin-demo` and you'll find the two lines you wrote. The final preview is empty with exit status 0. Tuckin leaves other files in your home directory alone.

For an existing repository, enter its directory and start with `tuckin diff`. Plain `tuckin init` creates a skeleton in an empty directory without Git. To clone a trusted repository, make Git available and run `tuckin init --from <repository>` in an empty directory. If you only have a repository archive, unpack it and run `tuckin status` there.

<a id="repository"></a>

## Give one file the right path on each machine

Suppose you keep Zed's settings at `home/@config/zed/settings.json`. Add these rows to `tuckin.toml` to map the same source to Zed's platform directory.

```toml
[map.home]
win = "dirs:home"
posix = "dirs:home"

[map."home/@config/zed"]
win = "dirs:config/Zed"
linux = "dirs:config/zed"
posix = ".config/zed"
```

On Windows, `dirs:config/Zed` starts at the OS configuration directory. On another POSIX system that uses the fallback, `.config/zed` starts at the parent mapping, here your home directory. Keep using the source path in commands, even when the destination differs on each machine.

<a id="templates"></a>

## Give two machines different roles

Say you want to keep the same repo on a workstation and a Linux server. On the server, put `headless` on a line by itself in `tuckin.tags`, alongside `tuckin.toml`. Add `/tuckin.tags` to Git's ignore file so each machine can choose its own roles. With the mapping above, add this rule to `tuckin.toml`.

```toml
[[ignore]]
platform = "linux"
tags = ["headless"]
paths = ["home/@config/zed/**"]
```

Run `tuckin status` on the server. Zed drops out of its plan. A Linux workstation without that tag still sees Zed in its plan. The same tag can choose a template value. For example, put `editor={{editor}}` in a managed file and add `editor = "vi"` under `[data]` and `editor = "nano"` under `[data."@headless"]`.

<a id="patch"></a>

## Manage one line in a changing file

Imagine an app owns the zoom value from the first exercise and you only want to control the theme. Replace the repository copy of `home/.tuckin-demo` with this single line. Keep the existing target from the exercise.

```handlebars
{{#patch prefix="theme="}}dark{{/patch}}
```

Run `tuckin diff --patch home/.tuckin-demo`. Switching from whole-file ownership to a patch introduces a new managed range. Confirm this first update with `tuckin apply --no-scripts --overwrite home/.tuckin-demo`. You'll see `theme=dark` in the target beside the original `zoom=125`. The app can update zoom after that, and a future apply still owns only the theme's value. If a target already has a stable `zoom=` line but might lack a theme line, add `insert_before="zoom="` to the header. For a group of lines, use a [range patch between two markers](docs/spec.md#patch).

## Save the whole file while managing a few settings

If the application changes other settings, you may still want a complete copy for a new machine. Keep the patch above, then run:

```text
tuckin absorb --whole home/.tuckin-demo
```

Tuckin saves the target around your declarations inside `{{#record}}…{{/record}}`. Existing targets still receive only the theme patch. A missing target is restored from the complete copy. Later `tuckin absorb home/.tuckin-demo` refreshes both the saved context and declared values. Apply leaves the saved copy alone.

If the file contains another program's `{{ home }}` expression, leave it as written between declarations in a complete document. Inside a patch value or a regular template, use `\{{ home }}` to keep it literal.

Use a located `record` instead of `patch` for a value you want to collect without imposing it on the running application. Both can use shared references or local seals. Fill every sensitive slot before complete capture; undeclared text is stored as ordinary text. See [complete recording](docs/operations.md#complete) for the workflow.

<a id="seals"></a>

## Store and share secrets

Create another test file at `~/.tuckin-demo-token`, with a fake token such as `demo-value`. Run these commands from the demo repository.

```text
tuckin init --key
tuckin add --encrypt home/.tuckin-demo-token
tuckin diff --patch home/.tuckin-demo-token
tuckin apply --no-scripts home/.tuckin-demo-token
```

The repository now has a `seal` block in place of the token. Add records the file; apply also protects its deployed copy. Tuckin creates or reuses a local private identity and, on first setup, puts its public recipient in `tuckin.toml`. Keep the private identity and its backup outside the repository. No external encryption program is needed. You can set top-level `identity_file = "~/.config/age/keys.txt"` to make the location explicit. Recipients are public; they can stay in Git.

For example, set `$env:EDITOR = 'code --wait'` in PowerShell or `export EDITOR='zed --wait'` in a POSIX shell. Quote executable paths containing spaces before adding options.

To edit this whole-file secret, set `EDITOR` to a trusted editor that waits for the file to close and run `tuckin edit home/.tuckin-demo-token`. Tuckin uses a private temporary directory; on Windows it must be on local NTFS. For one-line input without an editor, use `tuckin edit home/.tuckin-demo-token --seal`.

### One password, two consumers

Keep a shared password in one definition. Add `sync_password` to the demo repository's existing `[data]` table, or create the table as shown.

```toml
[data]
sync_password = { seal = "" }
```

Create a test target at `~/.tuckin-demo-client.toml` containing `theme = "light"`. In the repository, create `home/.tuckin-demo-client.toml` with this patch. It inserts the password above the theme if it is missing, and updates it on later runs.

```handlebars
{{#patch name="password" prefix="password =" insert_before="theme ="}} {{quote sync_password}}{{/patch}}
```

Create another source, `home/.tuckin-demo-password`, containing just this reference:

```handlebars
{{sync_password}}
```

Now fill the password once. Type a fake value such as `demo-value` at the hidden prompt.

```text
tuckin edit home/.tuckin-demo-client.toml --seal=password
tuckin diff
tuckin apply --no-scripts home/.tuckin-demo-client.toml home/.tuckin-demo-password
```

The edit receipt names `tuckin.toml` and `data.sync_password`: `password` selects the patch, whose reference leads to that definition. The TOML target gets `password = "demo-value"`; its theme stays. The second target gets the raw value. `quote` supplies the quotes and escapes needed for a JSON or TOML string. Source newlines remain literal, so a final newline in the second source also appears in its target. Both targets are private and their previews hide the contents.

Use the same pattern for a shared username, either as a public string or as another sealed definition. Give a backup repository's independent encryption password a different data key. Sharing follows explicit references, never matching password text. See the [combined workflow](docs/operations.md#composed) for independent connections, scoped repeated fields, and complete application records. Global definitions identify the connection and purpose; file-local names can stay `username` and `password`.

### Collect a local change

In the test client's target, change the line to `password = "new-demo-value"`, then run:

```text
tuckin absorb home/.tuckin-demo-client.toml
tuckin diff
tuckin apply --no-scripts home/.tuckin-demo-password
```

Absorb updates the encrypted definition and preserves the patch reference. The other target remains unchanged until apply reaches it. Repeating absorb does not collect that old copy back over the new value. If two consumers were independently changed to different passwords, absorb stops before writing sources. Choose the trusted one explicitly with `tuckin absorb home/.tuckin-demo-client.toml --seal=password`, then apply to the other consumer. With no deployment record, use the same explicit selection or edit the definition directly:

```text
tuckin edit tuckin.toml --seal=sync_password
```

### Change a key or recover a value

`tuckin edit --rekey` preserves plaintext and re-encrypts every native seal in the working tree, including ignored sources and inactive data layers. A normal rotation keeps the old identity, first encrypts to old and new recipients, then switches to the new identity and encrypts to new recipients only. Follow the [two-stage rotation procedure](docs/spec.md#rotation) before retiring a key.

If the old identity is lost but a trusted deployed copy remains, configure the replacement recipients and use `tuckin absorb home/.tuckin-demo-client.toml --seal=password --rekey`. This takes the current target as the new value without opening the old ciphertext. `absorb --rekey` can recover multiple selected targets when their shared values agree; it cannot recover secrets that have no readable copy. The [specification](docs/spec.md#seals) defines selection, empty values, and failure effects.

<a id="scripts"></a>

## Run setup after deployment

For a trusted repository, place a setup script such as `scripts/gate-10-setup.ps1` in `scripts/`. That example uses PowerShell 7. `tuckin apply` writes files first and then runs setup. A successful `gate-` script can be reused on a later apply. Use `tuckin apply --no-scripts` whenever you only want file changes.

Install the script's runtime before applying: `.ps1` needs `pwsh` (PowerShell 7), `.sh` needs `sh`, `.py` needs Python 3, and `.lua` needs Lua. A missing required runtime stops the operation before file writes. See [interpreter dispatch](docs/spec.md#scripts) for the complete selection rules.

<a id="cli"></a>
<a id="deployment"></a>

## Commands and reference

When `apply` stops for an existing change, inspect it with `tuckin diff --patch home/.gitconfig`. To keep the local edits, run `tuckin absorb home/.gitconfig` if the source can represent them. To choose the repository copy, run `tuckin apply --overwrite home/.gitconfig`. A normal `apply` lists a few completed changes. Add `--list` to capture every changed path or `--patch home/.gitconfig` to show the actual change for that one file.

Use `tuckin --help` to find commands and `tuckin apply --help` for an individual command. `status` lists planned actions, `diff` shows what needs to change, and `apply` deploys it. Use `add` to adopt an existing file, `edit` to open a source with the program and arguments in `EDITOR`, and `absorb` to collect supported target changes back into a source.

[Working with existing files](docs/operations.md): choose what to keep, collect local changes, insert settings, share private values, and recover files or keys.

[Behavior specification](docs/spec.md) · [Architecture](docs/architecture.md)

<a id="build"></a>

## Build from source

Run `cargo build --release --locked` with Rust 1.88 or newer. Find the executable at `target/release/tuckin` or `target/release/tuckin.exe` on Windows.
