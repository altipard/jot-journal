<p align="center">
  <img src="pkgbuild/jot.svg" alt="Jot logo: a dark page on a yellow tile" width="96">
</p>

<h1 align="center">Jot</h1>

<p align="center">
  <b>A daily Markdown journal and notes, in plain files.</b><br>
  Opens on today. No save button, no account, no lock-in.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/rust-2024-dea584?logo=rust&logoColor=white" alt="Rust 2024">
  <img src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20macOS-lightgrey" alt="Linux and macOS">
</p>

![Jot showing today's entry](docs/screenshot.png)

- **One file per day**, plus as many notes as you like, as Markdown in month
  folders: `2026-12/J_2026-12-02.md`, `2026-12/N_2026-12-02_1430.md`. Any
  editor, grep, or backup tool can read them.
- **Saves itself** a moment after you stop typing. Markdown is formatted as
  you type.
- **Syncs through Git** with GitHub, GitLab, or any Git server, so every
  computer shows the latest entries.
- **Keyboard first.** Calendar, search, tasks, and trash with undo.
- **English, Deutsch, Dansk.** Follows the [Omarchy](https://omarchy.org)
  theme and language when present.

## Install

You need [Rust](https://rustup.rs).

```sh
cargo install --git https://github.com/altipard/jot-journal
```

This puts the `jot` command into `~/.cargo/bin`. For a launcher entry, run
the script for your system from a clone instead:

- **macOS:** `bin/install-macos` adds `Jot.app` to `~/Applications`, for
  Spotlight, Launchpad, and the Dock. Needs ImageMagick for the icon.
- **Arch:** `bin/install` builds and installs a pacman package.

> [!NOTE]
> macOS ships an unrelated `/usr/bin/jot`. If `which jot` prints
> `/usr/bin/jot`, add `export PATH="$HOME/.cargo/bin:$PATH"` at the end of
> `~/.zshrc`.

## Sync

Open **Settings** (top right, or `Ctrl+,`) > **Sync**:

- **GitHub** or **GitLab**: pick a repository from your list. Needs a
  signed-in [`gh`](https://cli.github.com) or [`glab`](https://gitlab.com/gitlab-org/cli)
  (`gh auth login`).
- **Other Git server**: paste any clone URL. Sign-in uses your SSH key or Git
  credentials.

Jot syncs on start, a few seconds after you stop typing, every five minutes,
and on quit. A day written on two computers is merged line by line, so
neither side is lost. Use a private repository: it is your journal.

## Command line

```sh
jot                       # open the window at today
jot open [DAY]            # open at a day: YYYY-MM-DD, today, yesterday
jot today [--json]        # print today's entry
jot add "TEXT"            # add a paragraph to today (or pipe stdin)
jot show DAY [--json]     # print a day
jot list [--json]         # days with entries, newest first
jot search WORDS [--json] # days whose entry contains every word
jot path                  # print the journal folder
jot skill install         # teach Claude Code to read and add to the journal
```

The journal lives in `~/Documents/Journal`; set `JOT_DIR` or pass
`--dir PATH` to use another folder.

## Shortcuts

| Key | Action |
| --- | --- |
| `Ctrl+T` | Today |
| `Alt+←` `Alt+→` | Previous or next day |
| `Alt+↑` `Alt+↓` | Previous or next entry |
| `Ctrl+F` | Search days and notes |
| `Ctrl+N` | New note |
| `Ctrl+Enter` | Tick a task |
| `Ctrl+Del` | Move to trash (`U` brings it back) |
| `Ctrl+,` | Settings |
| `?` | All shortcuts |

## Development

With [just](https://github.com/casey/just) (`just` lists every task):

```sh
just run         # open the window
just check       # clippy and tests
just shots de    # render the window offscreen into docs/shots
just install     # Jot.app on macOS, a pacman package on Arch
```

The same tasks work without just through the scripts in `bin/`.

Built with [egui](https://github.com/emilk/egui). MIT licensed.
