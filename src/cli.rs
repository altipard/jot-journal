//! Commands that need no display, so scripts and agents can read and add to
//! the journal: plain text by default, `--json` for machines, exit 0 or 1 with
//! errors on stderr.

use crate::journal::{self, Journal};
use chrono::{Local, NaiveDate};
use serde_json::json;
use std::io::{IsTerminal, Read};
use std::path::PathBuf;

const USAGE: &str = "Usage: jot [command] [--dir PATH] [--json]

  jot                     open the window at today
  jot open [DAY]          open the window at a day
  jot today               print today's entry
  jot add [TEXT...]       add a paragraph to today (TEXT, or stdin)
  jot show DAY            print a day's entry
  jot list                list days with entries, newest first
  jot search WORDS...     list days whose entry contains every word
  jot path                print the journal folder
  jot skill install       install the agent skill for Claude Code
  jot help                show this help

A DAY is YYYY-MM-DD, today, or yesterday. Entries are Markdown files in a
folder per month, YYYY-MM/J_YYYY-MM-DD.md, beside notes named
YYYY-MM/N_YYYY-MM-DD_HHMM.md, in ~/Documents/Journal (or $JOT_DIR, or --dir).
";

const SKILL: &str = "---
name: jot
description: Read, search, and add to the user's daily journal kept by the Jot app. Use when the user mentions their journal, diary, daily notes, jotting something down, or asks what they wrote on a day or about a topic.
---

# Jot journal

Jot keeps one Markdown file per day, `YYYY-MM/J_YYYY-MM-DD.md`, and loose
notes, `YYYY-MM/N_YYYY-MM-DD_HHMM.md` (named after the minute they were
started, title on the first line), in one folder (`jot path` prints it). The
commands below work on days; read notes as files. Every command takes
`--json`, exits 0 on success and 1 on failure with the error on stderr.

- `jot today --json` — today's entry.
- `jot add \"TEXT\"` — add a paragraph to the end of today's entry (or pipe stdin).
- `jot show DAY --json` — one day (YYYY-MM-DD, today, yesterday).
- `jot list --json` — every day with an entry, newest first.
- `jot search WORDS... --json` — days whose entry contains every word.

Entries are Markdown: `- [ ]` open tasks, `- [x]` done. To change an existing
entry, write its file atomically (a temp file beside it, then rename); the
open Jot window picks the change up. Never delete entries unless the user
asks.
";

/// The parsed command line: the words, `--dir`, and `--json`.
pub struct Args {
    pub words: Vec<String>,
    pub dir: Option<PathBuf>,
    pub json: bool,
}

impl Args {
    pub fn parse(raw: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut args = Args { words: vec![], dir: None, json: false };
        let mut raw = raw.into_iter();
        while let Some(arg) = raw.next() {
            if arg == "--json" {
                args.json = true;
            } else if arg == "--dir" {
                args.dir = Some(raw.next().ok_or("--dir needs a path")?.into());
            } else if let Some(dir) = arg.strip_prefix("--dir=") {
                args.dir = Some(dir.into());
            } else {
                args.words.push(arg);
            }
        }
        Ok(args)
    }

    /// Everything but `jot` and `jot open` runs here, without a window.
    pub fn is_command(&self) -> bool {
        self.words.first().is_some_and(|w| w != "open")
    }
}

pub fn run(args: Args) -> i32 {
    match execute(args) {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("jot: {message}");
            1
        }
    }
}

fn execute(args: Args) -> Result<(), String> {
    let command = args.words[0].as_str();
    let rest = &args.words[1..];
    let today = Local::now().date_naive();

    match command {
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            return Ok(());
        }
        "skill" => {
            if rest.first().map(String::as_str) != Some("install") {
                return Err("usage: jot skill install".into());
            }
            let dir = journal::home().join(".claude/skills/jot");
            let path = dir.join("SKILL.md");
            std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(dir.join(".SKILL.md.tmp"), SKILL))
                .and_then(|_| std::fs::rename(dir.join(".SKILL.md.tmp"), &path))
                .map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
            if args.json {
                println!("{}", json!({ "installed": path }));
            } else {
                println!("Installed {}", path.display());
            }
            return Ok(());
        }
        _ => {}
    }

    let dir = args.dir.clone().unwrap_or_else(Journal::default_dir);
    let mut journal = Journal::open(&dir).map_err(|e| format!("can't open {}: {e}", dir.display()))?;

    let day = |input: Option<&String>| -> Result<NaiveDate, String> {
        let input = input.ok_or("this command needs a DAY")?;
        journal::parse_day(input, today).ok_or_else(|| format!("not a day: {input} (use YYYY-MM-DD, today, or yesterday)"))
    };

    match command {
        "path" => {
            if args.json {
                println!("{}", json!({ "path": journal.dir() }));
            } else {
                println!("{}", journal.dir().display());
            }
        }
        "today" | "show" => {
            let date = if command == "today" { today } else { day(rest.first())? };
            let entry = journal.get(date);
            if command == "show" && entry.is_none() {
                return Err(format!("nothing written on {date}"));
            }
            let text = entry.map_or("", |e| e.text.as_str());
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "date": date.to_string(),
                        "title": journal::title(text),
                        "path": journal.path(date),
                        "text": text,
                    }))
                    .unwrap()
                );
            } else if !text.is_empty() {
                print!("{text}{}", if text.ends_with('\n') { "" } else { "\n" });
            }
        }
        "add" => {
            let mut text = rest.join(" ");
            if rest.is_empty() {
                if std::io::stdin().is_terminal() {
                    return Err("usage: jot add TEXT (or pipe text on stdin)".into());
                }
                std::io::stdin().read_to_string(&mut text).map_err(|e| format!("couldn't read stdin: {e}"))?;
            }
            if text.trim().is_empty() {
                return Err("nothing to add".into());
            }
            journal.append(today, &text).map_err(|e| format!("couldn't save {}: {e}", journal.path(today).display()))?;
            if args.json {
                println!("{}", json!({ "date": today.to_string(), "path": journal.path(today) }));
            } else {
                println!("{today}");
            }
        }
        "list" | "search" => {
            if command == "search" && rest.is_empty() {
                return Err("usage: jot search WORDS...".into());
            }
            let dates = journal.search(&rest.join(" "));
            if args.json {
                let list: Vec<_> = dates
                    .iter()
                    .map(|d| {
                        json!({
                            "date": d.to_string(),
                            "title": journal::title(journal.text(*d)),
                            "path": journal.path(*d),
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&list).unwrap());
            } else {
                for d in dates {
                    let title = journal::title(journal.text(d));
                    println!("{d}  {}", if title.is_empty() { "(empty)" } else { &title });
                }
            }
        }
        other => return Err(format!("unknown command {other}\n\n{USAGE}")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Args {
        Args::parse(list.iter().map(|s| s.to_string())).unwrap()
    }

    #[test]
    fn parses_options_anywhere() {
        let a = args(&["show", "--json", "today", "--dir", "/x"]);
        assert_eq!(a.words, vec!["show", "today"]);
        assert!(a.json);
        assert_eq!(a.dir, Some(PathBuf::from("/x")));
        assert!(Args::parse(["--dir".to_string()]).is_err());
    }

    #[test]
    fn open_and_nothing_mean_the_window() {
        assert!(!args(&[]).is_command());
        assert!(!args(&["open", "2026-11-30"]).is_command());
        assert!(!args(&["--dir", "/x"]).is_command());
        assert!(args(&["list"]).is_command());
    }

    #[test]
    fn adds_and_lists() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_str().unwrap();
        assert_eq!(run(args(&["add", "first", "thought", "--dir", dir])), 0);
        assert_eq!(run(args(&["add", "second", "--dir", dir])), 0);
        let journal = Journal::open(tmp.path()).unwrap();
        assert_eq!(journal.text(Local::now().date_naive()), "first thought\n\nsecond\n");
        assert_eq!(run(args(&["show", "1999-01-01", "--dir", dir])), 1);
        assert_eq!(run(args(&["show", "nonsense", "--dir", dir])), 1);
        assert_eq!(run(args(&["bogus", "--dir", dir])), 1);
    }
}
