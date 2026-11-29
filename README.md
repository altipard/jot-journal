# Jot

![Jot with a handful of notes](docs/screenshot.png)

Quick Markdown notes for Omarchy. Open it, type, close it. Every note is a
plain `.md` file in `~/Documents/Notes`, saved atomically a moment after you
stop typing, so there is no save button and nothing to lose. Edits made by
other tools show up in the window right away.

Jot follows the Omarchy theme accent, window rounding, and language live.

## Shortcuts

| Key | Action |
| --- | --- |
| `Ctrl+N` | New note |
| `Ctrl+F`, `/` | Search notes (every word must match) |
| `Alt+↑` / `Alt+↓` | Previous or next note |
| `Esc` | Leave the editor to browse (clears the search when browsing) |
| `↑` `↓`, `J` `K` | Previous or next note, while browsing |
| `Space`, `Enter` | Edit the selected note |
| `N` | New note, while browsing |
| `Ctrl+Del`, `Del` | Move the note to the trash |
| `Ctrl+Z`, `Ctrl+Shift+Z` | Undo and redo |
| `?`, `F1` | Show or hide shortcuts |
| `Ctrl+Q`, `Q` | Quit |

Single-letter keys only work while browsing, not while typing. A note left
empty is dropped when you move on; deleted notes go to the trash.

## Command line

```sh
jot                       # open the window
jot open [ID]             # open the window at a note
jot list [--json]         # notes, newest first
jot search WORDS [--json] # notes containing every word
jot show ID [--json]      # print a note
jot new "TEXT"            # new note (or pipe text on stdin)
jot path                  # print the notes folder
jot skill install         # install an agent skill for Claude Code
```

Commands need no display, exit 0 or 1, and print errors on stderr. Use
`--dir PATH` or `$JOT_DIR` to keep notes somewhere else.

## Build

```sh
bin/build     # build/jot
bin/test      # Qt Test suite, offscreen
bin/install   # makepkg -fsi: installs jot into the app launcher
```

Needs `qmake6`, `make`, and Qt 6 (base, declarative, wayland), all part of
Omarchy.
