# sanitty

A little sanity for your tty.

sanitty is a non-modal IDE written in Rust that runs entirely in the terminal. Just type to edit. It uses the `karet` crates and `ratatui` and is designed to run over SSH and in terminals built into other apps. Most shortcuts use Alt because host apps can intercept Ctrl combinations.

## Features

- Search Everywhere finds files, actions, workspace symbols and text. Jump directly to a file, symbol or line, reopen recent files, or browse the project tree.
- Find and replace in the current file, or search across the project with Find in Files.
- Language servers provide definition and implementation jumps, usages, rename, problems, quick documentation, formatting and completion. Completion applies auto-imports when the server supplies them.
- Tree-sitter syntax highlighting for about 35 languages (edits reparse only what changed, except in TypeScript, C++, Kotlin, CMake, Svelte, Astro and Mojo, which get fuller colours than karet gives them; Mojo is coloured as Python plus its own keywords), rainbow columns for CSV and TSV, and colour swatches next to colour values in style files.
- A Review view (`Alt+9`) for your uncommitted changes, this branch against main, one or more commits, or an open GitHub pull request (through `gh`): a side-by-side or inline diff in syntax colours, comments on lines and ranges, viewed marks, and the whole review copied to the clipboard as Markdown. Comments are kept between runs, outside the project.
- A Database view (`Alt+8`) for PostgreSQL, MySQL/MariaDB and SQLite: connections found in `docker compose` (or set in `.sanitty/db.toml`), a schema tree, a query editor with completion (`Alt+J`) and documentation (`Alt+H`) from the schema, a result grid, and cell edits in any result that includes the table's primary key. Every statement that changes the database is shown and confirmed before it runs. `Alt+Enter` also runs the statement under the caret in any file, with the result in a popup.
- A Terminal view (`Alt+T`): your shell running inside sanitty, in the project root. It keeps running while you are back in the code, so `Alt+T` returns to the same session.
- Multi-caret editing: add carets above and below, at the next or every occurrence of a word, or at the ends of selected lines, then type, delete, paste or comment at all of them as one undo step.
- Check Keys records which shortcuts reach sanitty.

## Status

The first release is v0.1.0. See [CHANGELOG.md](CHANGELOG.md) for the changes in each release, [Known limits](#known-limits) below, and [DESIGN.md](DESIGN.md) for the reasoning behind it.

## Install

sanitty runs on Linux (amd64 and arm64). The release binaries are static, so they work on any distribution.

**apt** (Debian and Ubuntu). The packages live in the Tileception apt repository:

```sh
sudo install -d -m 755 /etc/apt/keyrings
curl -fsSL https://apt.tileception.space/tileception.gpg | sudo tee /etc/apt/keyrings/tileception.gpg >/dev/null
sudo tee /etc/apt/sources.list.d/tileception.sources <<SRC
Types: deb
URIs: https://apt.tileception.space
Suites: $(. /etc/os-release; echo "${UBUNTU_CODENAME:-$VERSION_CODENAME}")
Components: main
Signed-By: /etc/apt/keyrings/tileception.gpg
SRC
sudo apt update && sudo apt install sanitty
```

`sudo apt upgrade` then brings new versions.

**cargo-binstall** downloads the release binary; run it again to upgrade:

```sh
cargo binstall sanitty
```

**From source**, with Rust 1.100 or newer and a C compiler for the Tree-sitter parsers:

```sh
cargo install sanitty
```

## Run

```sh
sanitty /path/to/project
sanitty z project        # the directory zoxide knows as "project", like `z project`
```

Pass a directory (`.` included) to open exactly that directory as the workspace, or a file to open that file. With no path, or with a file, the workspace is the Git repository around it, else the current directory. The Review view always covers the whole repository. Press `F1` to see every action and its key.

Language servers are optional and installed separately on the machine running sanitty. A server starts when you open the first file of its language; if it is missing, sanitty works without it for the rest of the session, so restart sanitty after installing one.

| Language | Server |
| --- | --- |
| Python | `ty`, plus `ruff` for lint warnings and formatting: installed in the project (`uv add --dev ty ruff`) or for your user (`uv tool install ty`). sanitty looks in the project's venv first (`VIRTUAL_ENV`, else `UV_PROJECT_ENVIRONMENT`, else the venv in the project root whatever its name, preferring `.venv` and `venv`), then on `PATH`, and runs the server in that venv either way, so it sees the project's dependencies. When `ty` is not installed, sanitty uses the first of `basedpyright-langserver`, `pyright-langserver` and `pylsp` it finds. `settings.toml` can prefer another server or turn ruff off. |
| Rust | `rust-analyzer` (`rustup component add rust-analyzer`). |
| Mojo | `mojo-lsp-server`, which comes with Mojo (`uv tool install mojo`): the project's `.pixi/envs/default/bin` or `.venv/bin` first, else `PATH`. |
| TypeScript and JavaScript | TypeScript 7 or newer: `node_modules/.bin/tsc` in the workspace (`npm install -D typescript@7`), else `tsc` on `PATH`. Older TypeScript works through `typescript-language-server` on `PATH`. |

Other languages need one section in `settings.toml` per server:

```toml
[lsp.go]
command = "gopls"         # a program on PATH, or a path
extensions = ["go"]       # the files it serves
install = "`go install golang.org/x/tools/gopls@latest`"   # shown when it is missing
# args = []               # its arguments
# label = "Go"            # its name in messages (default: the section name)
# language_id = "go"      # the language id the server is sent (default: the section name)
# linter = true           # problems only, alongside the language's main server
# [lsp.go.init_options]   # the server's initializationOptions
```

A section named `python`, `ruff`, `rust` or `ts` changes that built-in server: `enabled = false` turns it off, and `command` replaces how sanitty finds it (for Python, that also skips the venv lookup). The top bar shows when a language's server is missing or failed, rather than "no problems".

## Default keys

With the mouse, drag over text in the editor to select and copy it (without line numbers), and use the wheel to scroll; hold `Shift` for your terminal's own selection. In Recent Files, `Enter` opens the preselected previous file. Copy Line and Check Keys are available in Search Everywhere.

| Group | Action | Key |
| --- | --- | --- |
| Navigate | Search Everywhere | `Alt+K` |
| | Go to File | `Alt+N` |
| | Go to Symbol | `Alt+S` |
| | Go to Line | `Alt+G` |
| | Recent Files | `Alt+E` |
| | Review Changes | `Alt+9` |
| | Database | `Alt+8` |
| | Project Tree | `Alt+1` |
| | Navigate Back | `Alt+,` |
| | Navigate Forward | `Alt+.` |
| Search | Find in File | `Ctrl+F` |
| | Replace in File | `Alt+R` |
| | Find Next | `F3` |
| | Find Previous | `Shift+F3` |
| | Find in Files | `Alt+F` |
| Code | Go to Definition | `Alt+B` |
| | Go to Implementation | `Alt+I` |
| | Find Usages | `Alt+F7` |
| | Quick Documentation | `Alt+H` |
| | Rename Symbol | `F2` |
| | Problems | `Alt+6` |
| | Next Problem | `F8` |
| | Previous Problem | `Shift+F8` |
| | Toggle Line Comment | `Alt+/` |
| | Reformat File | `Alt+L` |
| | Code Completion | `Alt+J` |
| | Run SQL | `Alt+Enter` |
| Edit | Duplicate Line | `Alt+D` |
| | Delete Line | `Alt+Y` |
| | Add Caret Above / Below | `Alt+Up` / `Alt+Down` |
| | Add Next Occurrence | `Alt+A` |
| | Remove Last Added Caret | `Alt+U` |
| | Select All Occurrences | `Ctrl+Alt+J` |
| | Carets at Ends of Selected Lines | `Ctrl+Alt+G` |
| | Undo | `Ctrl+Z` |
| | Redo | `Ctrl+Shift+Z` |
| | Copy | `Ctrl+C` |
| | Cut | `Ctrl+X` |
| | Paste (from sanitty's clipboard) | `Ctrl+V` |
| | Select All | `Ctrl+A` |
| File | Save | `Ctrl+S` |
| | Close File | `Alt+W` |
| App | All Keys | `F1` |
| | Terminal | `Alt+T` |
| | Quit | `Alt+Q` |

With no selection, `Ctrl+C` returns from a file to the project tree. From the home screen it quits, asking first when files have unsaved changes. To paste text from outside sanitty, use your terminal's own paste shortcut.

## Terminal notes

The default keys were tested in Ghostty and T3 Code's terminal. Launch sanitty with `--check-keys` or choose Check Keys in Search Everywhere to see which keys arrive as expected, arrive as a different key, or get intercepted. The check writes `keycheck-<terminal>.md` in the config directory.

## Configuration

On Linux, sanitty uses `$XDG_CONFIG_HOME/sanitty`, with `~/.config/sanitty` as the default. Override shortcuts in `keymap.toml`. For example, to move Go to Definition from `Alt+B` to `F12`:

```toml
[bindings]
"f12" = "goto-definition"
"alt+b" = "none"
```

Other settings go in `settings.toml`. Every key is optional; a mistake is shown in the status line and the default is used. Changes apply when sanitty starts.

```toml
[editor]
tab_size = 4          # spaces Tab inserts
theme = "dark"        # dark, light, or a VS Code theme (see below)

[python]
server = "ty"         # ty, basedpyright, pyright or pylsp; if it is missing, the next one installed
ruff = true           # ruff alongside, for lint warnings and formatting

[database]
table_rows = 500      # rows when opening a table from the tree
max_rows = 10000      # rows a result keeps
```

For another theme, put a VS Code colour theme in `themes/` in the config directory and set `theme` to its name (`theme = "nord"` reads `themes/nord.json`), or set a path to one.

The Database view finds PostgreSQL and MySQL/MariaDB services in `docker compose config` by their image or their `POSTGRES_*`, `MYSQL_*` and `MARIADB_*` variables. Override a service or add connections in `.sanitty/db.toml` in the project:

```toml
[connections.db]          # a compose service of that name: change its port
port = 5433

[connections.reports]
url = "postgres://reader@reports.internal/reports"
password_env = "REPORTS_PASSWORD"

[connections.local]
path = "db.sqlite3"       # SQLite, relative to the project
```

Queries are kept per connection in sanitty's state directory (`~/.local/state/sanitty/`), not in the project.

Set `SANITTY_LOG` to a file path to record debug output, including language-server messages.

## Known limits

- In terminals without the kitty keyboard protocol (tmux, older terminals), Ctrl+Shift+Z arrives as Ctrl+Z (undo instead of redo) and Ctrl+Alt+J as Alt+Enter (Run SQL instead of Select All Occurrences). T3 and Ghostty send both correctly.
- A CSV file lists at most 1,000 rows that do not fit its header as problems; the top bar counts them all.

## Releasing

Releases are made with [vommit](https://github.com/educationwarehouse/vommit) (run `vommit authenticate` once for crates.io): `vommit release` bumps the version in `Cargo.toml` from the conventional commits since the last tag, writes the `CHANGELOG.md` entry, commits and tags `vX.Y.Z`, pushes, and publishes the crates to crates.io (`scripts/publish.sh`: `sanitty-karet-lsp` only when its version is new, then `sanitty`).

The tag starts the `Release` workflow. It builds static binaries for amd64 and arm64, attaches them (as archives and `.deb` packages) to a GitHub release with the changelog entry as notes, and adds the `.deb` packages to the apt repository in every suite it serves. Running the workflow by hand only builds, to check the binaries without releasing. The apt step needs the `apt` environment on GitHub (`APT_SSH_HOST`, `APT_SSH_KEY`, `APT_SSH_KNOWN_HOSTS`); see the `tileception-apt` repository.

## License

sanitty is released under the MIT license. See [LICENSE](LICENSE).

sanitty uses `karet-lsp` 0.8.0 with two fixes, for hover Markdown and diagnostic requests, published as the crate `sanitty-karet-lsp` under MIT. See [SANITTY-PATCH.md](crates/sanitty-karet-lsp/SANITTY-PATCH.md).
