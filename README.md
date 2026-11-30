# Jot

![Jot showing today's entry](docs/screenshot.png)

A daily Markdown journal for Omarchy. Jot opens on today; write, close it,
and come back tomorrow. Each day is one plain `YYYY-MM-DD.md` file in
`~/Documents/Journal`, saved atomically a moment after you stop typing, so
there is no save button and nothing to lose. Edits made by other tools show
up in the window right away.

- **Calendar and list.** A month calendar marks the days you wrote on; the
  list below shows every entry, newest first, grouped by month.
- **Live Markdown.** Headings grow, `**bold**`, `*italic*`, `` `code` ``,
  `~~strike~~`, quotes, links, and `- [ ]` tasks are formatted as you type.
  The marks stay visible but dim, so the cursor never jumps.
  Lists continue on Enter, and Ctrl+Enter ticks a task.
- **Easy deleting.** Right click a day (in the list or the calendar) and
  pick *Move to trash*, or press Del. The entry goes to the trash, and a toast
  offers to bring it back.
- **Follows Omarchy.** The whole palette of the current theme, Hyprland's
  window rounding, and the language from Setup > Language, all live.

## Shortcuts

| Key | Action |
| --- | --- |
| `Ctrl+T`, `T` | Go to today |
| `Alt+←` / `Alt+→`, `H` `L` | Previous or next day |
| `Alt+↑` / `Alt+↓`, `J` `K` | Previous or next entry |
| `Ctrl+F`, `/` | Search the journal (every word must match) |
| `Esc` | Leave the editor to browse |
| `Enter`, `Space` | Write in the selected day |
| `Ctrl+Enter` | Tick or untick a task |
| Right click | Day menu: open or delete |
| `Ctrl+Del`, `Del` | Move the entry to the trash |
| `U` | Bring back a deleted entry |
| `Ctrl+Z`, `Ctrl+Shift+Z` | Undo and redo typing |
| `?`, `F1` | Show or hide shortcuts |
| `Ctrl+Q`, `Q` | Quit |

Single-letter keys only work while browsing, not while typing. A day left
empty has no file.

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
jot skill install         # install an agent skill for Claude Code
```

Commands need no display, exit 0 or 1, and print errors on stderr. Use
`--dir PATH` or `$JOT_DIR` to keep the journal somewhere else.

## Build

Rust and [egui](https://github.com/emilk/egui) (eframe, wgpu).

```sh
bin/build        # target/release/jot
bin/test         # unit tests
bin/screenshots  # renders the window offscreen into docs/shots
bin/install      # builds the Arch package and installs it into the launcher
```
