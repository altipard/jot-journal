//! The journal on disk: a folder per month, `YYYY-MM/`, holding one Markdown
//! file per day, `J_YYYY-MM-DD.md`, and any number of notes, named after the
//! minute they were started, `N_YYYY-MM-DD_HHMM.md`. Plain files keep the
//! journal readable and editable by any other tool, and backed up by whatever
//! already backs up the home folder.

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Notes are meant to be short; a huge file dropped into the folder is read
/// by its beginning rather than whole on every rescan.
const MAX_READ: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub date: NaiveDate,
    pub text: String,
    pub modified: SystemTime,
}

/// One file of the journal: a day's entry or a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Doc {
    Day(NaiveDate),
    Note(NaiveDateTime),
}

impl From<NaiveDate> for Doc {
    fn from(date: NaiveDate) -> Self {
        Doc::Day(date)
    }
}

impl Doc {
    pub fn date(self) -> NaiveDate {
        match self {
            Doc::Day(d) => d,
            Doc::Note(at) => at.date(),
        }
    }
}

pub struct Journal {
    dir: PathBuf,
    entries: BTreeMap<Doc, Entry>,
}

impl Journal {
    /// `$JOT_DIR`, or `~/Documents/Journal`.
    pub fn default_dir() -> PathBuf {
        match std::env::var_os("JOT_DIR") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => home().join("Documents/Journal"),
        }
    }

    /// Opens the folder, creating it if needed, and reads every entry.
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let dir = dir.canonicalize()?;
        migrate(&dir)?;
        let mut journal = Self { dir, entries: BTreeMap::new() };
        journal.rescan()?;
        Ok(journal)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, doc: impl Into<Doc>) -> PathBuf {
        let doc = doc.into();
        self.dir.join(doc.date().format("%Y-%m").to_string()).join(file_name(doc))
    }

    /// How many days have an entry.
    pub fn len(&self) -> usize {
        self.entries.keys().filter(|d| matches!(d, Doc::Day(_))).count()
    }

    pub fn get(&self, doc: impl Into<Doc>) -> Option<&Entry> {
        self.entries.get(&doc.into())
    }

    pub fn text(&self, doc: impl Into<Doc>) -> &str {
        self.get(doc).map_or("", |e| e.text.as_str())
    }

    /// The file's text as it is on disk now, which another program may have
    /// changed since the last rescan.
    pub fn on_disk(&self, doc: impl Into<Doc>) -> String {
        read(&self.path(doc)).unwrap_or_default()
    }

    pub fn has(&self, doc: impl Into<Doc>) -> bool {
        self.entries.contains_key(&doc.into())
    }

    /// Days and notes whose text contains every word of the query, in any
    /// case, newest first. An empty query matches everything.
    pub fn find(&self, query: &str) -> Vec<Doc> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut docs: Vec<Doc> = self
            .entries
            .iter()
            .filter(|(_, e)| {
                let text = e.text.to_lowercase();
                words.iter().all(|w| text.contains(w.as_str()))
            })
            .map(|(d, _)| *d)
            .collect();
        // Newest first by when they were written; a day counts as its end.
        docs.sort_by_key(|d| std::cmp::Reverse(sort_time(*d)));
        docs
    }

    /// Days whose entry contains every word of the query, newest first.
    pub fn search(&self, query: &str) -> Vec<NaiveDate> {
        self.find(query).into_iter().filter_map(|d| if let Doc::Day(d) = d { Some(d) } else { None }).collect()
    }

    /// Notes whose text contains every word of the query, newest first.
    pub fn notes(&self, query: &str) -> Vec<NaiveDateTime> {
        self.find(query).into_iter().filter_map(|d| if let Doc::Note(at) = d { Some(at) } else { None }).collect()
    }

    /// A name for a note started at `now`: that minute, or the next free one.
    pub fn new_note(&self, now: NaiveDateTime) -> NaiveDateTime {
        let mut at = now.with_second(0).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);
        while self.has(Doc::Note(at)) || self.path(Doc::Note(at)).exists() {
            at += chrono::Duration::minutes(1);
        }
        at
    }

    /// Re-reads the folder. Returns the days whose text changed, appeared, or
    /// disappeared, so the window can reload the day it shows.
    pub fn rescan(&mut self) -> io::Result<Vec<Doc>> {
        let mut found = BTreeMap::new();
        for month in fs::read_dir(&self.dir)? {
            let month = month?;
            let Some(name) = month.file_name().to_str().map(str::to_owned) else { continue };
            if !is_month(&name) || !month.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            for item in fs::read_dir(month.path())? {
                let item = item?;
                let Some(doc) = item.file_name().to_str().and_then(parse_file_name) else {
                    continue;
                };
                // A file in the wrong month would be saved twice: skip it.
                if doc.date().format("%Y-%m").to_string() != name {
                    continue;
                }
                let Ok(meta) = item.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                // Unchanged files keep their cached text, so a rescan only
                // reads what another tool actually touched.
                let entry = match self.entries.get(&doc) {
                    Some(old) if old.modified == modified => old.clone(),
                    _ => match read(&item.path()) {
                        Ok(text) => Entry { date: doc.date(), text, modified },
                        Err(_) => continue,
                    },
                };
                found.insert(doc, entry);
            }
        }

        let mut changed: Vec<Doc> = found
            .iter()
            .filter(|(d, e)| self.entries.get(d).map(|o| &o.text) != Some(&e.text))
            .map(|(d, _)| *d)
            .collect();
        changed.extend(self.entries.keys().filter(|d| !found.contains_key(d)));
        self.entries = found;
        Ok(changed)
    }

    /// Saves a day's text. Writes beside the target and renames over it, so a
    /// crash mid-save never leaves a half-written entry. A day left empty holds
    /// nothing worth keeping, so its file is removed instead.
    pub fn save(&mut self, doc: impl Into<Doc>, text: &str) -> io::Result<()> {
        let doc = doc.into();
        let path = self.path(doc);
        if text.trim().is_empty() {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            self.entries.remove(&doc);
            return Ok(());
        }
        if self.text(doc) == text && path.exists() {
            return Ok(());
        }

        let folder = path.parent().unwrap_or(&self.dir).to_owned();
        fs::create_dir_all(&folder)?;
        let temp = folder.join(format!(".{}.tmp", file_name(doc)));
        let result = (|| {
            let mut file = fs::File::create(&temp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            fs::rename(&temp, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;

        let modified = fs::metadata(&path)?.modified().unwrap_or_else(|_| SystemTime::now());
        self.entries.insert(doc, Entry { date: doc.date(), text: text.to_owned(), modified });
        Ok(())
    }

    /// Adds a paragraph to the end of a day's entry.
    pub fn append(&mut self, date: NaiveDate, paragraph: &str) -> io::Result<()> {
        let existing = self.text(date).trim_end().to_owned();
        let paragraph = paragraph.trim();
        let text = if existing.is_empty() {
            format!("{paragraph}\n")
        } else {
            format!("{existing}\n\n{paragraph}\n")
        };
        self.save(date, &text)
    }

    /// Removes a day's file with the given function: the window moves it to
    /// the trash, so a slip can be undone from the file manager too; tests
    /// pass a plain delete so they never fill the real trash.
    pub fn remove_with(
        &mut self,
        doc: impl Into<Doc>,
        remove: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let doc = doc.into();
        let path = self.path(doc);
        if path.exists() {
            remove(&path)?;
        }
        self.entries.remove(&doc);
        Ok(())
    }
}

/// When a file was written, for sorting days and notes together.
fn sort_time(doc: Doc) -> NaiveDateTime {
    match doc {
        Doc::Day(d) => d.and_hms_opt(23, 59, 59).unwrap_or_default(),
        Doc::Note(at) => at,
    }
}

pub fn file_name(doc: impl Into<Doc>) -> String {
    match doc.into() {
        Doc::Day(d) => format!("J_{}.md", d.format("%Y-%m-%d")),
        Doc::Note(at) => format!("N_{}.md", at.format("%Y-%m-%d_%H%M")),
    }
}

/// Only `J_YYYY-MM-DD.md` and `N_YYYY-MM-DD_HHMM.md` count, so nothing else
/// in the folder is touched and names can't reach outside it.
pub fn parse_file_name(name: &str) -> Option<Doc> {
    let stem = name.strip_suffix(".md")?;
    if let Some(day) = stem.strip_prefix("J_") {
        return (day.len() == 10).then(|| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()).flatten().map(Doc::Day);
    }
    let note = stem.strip_prefix("N_")?;
    (note.len() == 15).then(|| NaiveDateTime::parse_from_str(note, "%Y-%m-%d_%H%M").ok()).flatten().map(Doc::Note)
}

fn is_month(name: &str) -> bool {
    name.len() == 7 && NaiveDate::parse_from_str(&format!("{name}-01"), "%Y-%m-%d").is_ok()
}

/// Moves files from the old flat layout into month folders: days
/// (`YYYY-MM-DD.md`) and the first Jot's notes (`YYYY-MM-DD-HHMMSS.md`).
/// Two notes from one minute take the next free one; a day already in its
/// folder gets the old file's text added below its own.
fn migrate(dir: &Path) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let Some(name) = item.file_name().to_str().map(str::to_owned) else { continue };
        let Some(stem) = name.strip_suffix(".md") else { continue };
        let doc = match stem.len() {
            10 => NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok().map(Doc::Day),
            17 => NaiveDateTime::parse_from_str(stem, "%Y-%m-%d-%H%M%S").ok().map(|t| Doc::Note(t.with_second(0).unwrap_or(t))),
            _ => None,
        };
        let Some(mut doc) = doc else { continue };
        if !item.file_type()?.is_file() {
            continue;
        }
        let folder = dir.join(doc.date().format("%Y-%m").to_string());
        fs::create_dir_all(&folder)?;
        while let Doc::Note(at) = doc {
            if !folder.join(file_name(doc)).exists() || at.date() != (at + chrono::Duration::minutes(1)).date() {
                break;
            }
            doc = Doc::Note(at + chrono::Duration::minutes(1));
        }
        let target = folder.join(file_name(doc));
        if target.exists() {
            let (old, new) = (read(&item.path())?, read(&target)?);
            if old.trim() != new.trim() && !new.contains(old.trim()) {
                fs::write(&target, format!("{}\n\n{}", new.trim_end(), old))?;
            }
            fs::remove_file(item.path())?;
        } else {
            fs::rename(item.path(), target)?;
        }
    }
    Ok(())
}

/// Accepts `YYYY-MM-DD`, `YYYY-MM-DD.md`, `today`, and `yesterday`.
pub fn parse_day(input: &str, today: NaiveDate) -> Option<NaiveDate> {
    match input {
        "today" | "heute" => Some(today),
        "yesterday" | "gestern" => today.pred_opt(),
        _ => {
            let name = Path::new(input).file_name()?.to_str()?;
            let name = name.strip_suffix(".md").unwrap_or(name);
            NaiveDate::parse_from_str(name, "%Y-%m-%d").ok()
        }
    }
}

/// The first line with any text, without Markdown heading or list marks.
pub fn title(text: &str) -> String {
    for line in text.lines() {
        let line = line.trim().trim_start_matches('#').trim();
        let line = line
            .strip_prefix("- [ ] ")
            .or_else(|| line.strip_prefix("- [x] "))
            .or_else(|| line.strip_prefix("- "))
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line);
        if !line.is_empty() {
            return line.chars().take(120).collect();
        }
    }
    String::new()
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn read(path: &Path) -> io::Result<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_READ).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn moves_the_flat_layout_into_month_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("deep/journal");
        fs::create_dir_all(dir.join("2026-11")).unwrap();
        fs::write(dir.join("2026-11-30.md"), "Hello").unwrap();
        fs::write(dir.join("2026-11-29-210123.md"), "old note").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        // Already taken in the new layout: both texts are kept.
        fs::write(dir.join("2026-11-28.md"), "flat").unwrap();
        fs::write(dir.join("2026-11/J_2026-11-28.md"), "foldered").unwrap();
        // Two old notes from the same minute both survive.
        fs::write(dir.join("2026-11-29-210145.md"), "same minute").unwrap();
        // Wrong month folder or unknown names are not entries.
        fs::create_dir_all(dir.join("2026-12")).unwrap();
        fs::write(dir.join("2026-12/J_2026-11-01.md"), "misplaced").unwrap();
        fs::write(dir.join("2026-12/todo.md"), "x").unwrap();

        let journal = Journal::open(&dir).unwrap();
        assert_eq!(journal.len(), 2);
        assert_eq!(fs::read_to_string(dir.join("2026-11/J_2026-11-30.md")).unwrap(), "Hello");
        assert_eq!(journal.text(day("2026-11-28")), "foldered\n\nflat");
        assert!(!dir.join("2026-11-28.md").exists() && dir.join("notes.txt").exists());
        assert_eq!(journal.notes(""), vec![at("2026-11-29 21:02"), at("2026-11-29 21:01")]);
        let texts: Vec<&str> = journal.notes("").into_iter().map(|t| journal.text(Doc::Note(t))).collect();
        assert!(texts.contains(&"old note") && texts.contains(&"same minute"));
        assert!(!journal.has(day("2026-11-01")));
    }

    #[test]
    fn saves_atomically_and_drops_empty_days() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        let d = day("2026-11-30");
        journal.save(d, "# Monday\nwrote things").unwrap();
        let file = tmp.path().join("2026-11/J_2026-11-30.md");
        assert_eq!(fs::read_to_string(&file).unwrap(), "# Monday\nwrote things");
        assert!(fs::read_dir(tmp.path().join("2026-11")).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        journal.save(d, "  \n").unwrap();
        assert!(!file.exists());
        assert!(!journal.has(d));
    }

    #[test]
    fn notes_live_beside_days_and_never_share_a_name() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        let first = journal.new_note(at("2026-12-02 14:30") + chrono::Duration::seconds(42));
        assert_eq!(first, at("2026-12-02 14:30"));
        journal.save(Doc::Note(first), "# Groceries\nmilk").unwrap();
        assert!(tmp.path().join("2026-12/N_2026-12-02_1430.md").exists());
        let second = journal.new_note(at("2026-12-02 14:30"));
        assert_eq!(second, at("2026-12-02 14:31"));
        journal.save(Doc::Note(second), "Book ideas: milk carton poetry").unwrap();
        journal.save(day("2026-12-02"), "A day with milk").unwrap();
        journal.save(day("2026-12-01"), "Yesterday").unwrap();

        assert_eq!(journal.len(), 2);
        assert_eq!(journal.notes(""), vec![second, first]);
        assert_eq!(journal.search("milk"), vec![day("2026-12-02")]);
        // Together, newest first: a day counts as written by its end.
        assert_eq!(journal.find("milk"), vec![Doc::Day(day("2026-12-02")), Doc::Note(second), Doc::Note(first)]);
        assert_eq!(Journal::open(tmp.path()).unwrap().notes("groceries"), vec![first]);
    }

    #[test]
    fn appends_paragraphs() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        let d = day("2026-11-30");
        journal.append(d, "first").unwrap();
        journal.append(d, "second\n").unwrap();
        assert_eq!(journal.text(d), "first\n\nsecond\n");
    }

    #[test]
    fn search_matches_every_word_in_any_case() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        journal.save(day("2026-11-28"), "Groceries: Milk and eggs").unwrap();
        journal.save(day("2026-11-29"), "milkshake bar idea").unwrap();
        journal.save(day("2026-11-30"), "Meeting").unwrap();
        assert_eq!(journal.search("milk"), vec![day("2026-11-29"), day("2026-11-28")]);
        assert_eq!(journal.search("MILK eggs"), vec![day("2026-11-28")]);
        assert_eq!(journal.search("").len(), 3);
    }

    #[test]
    fn rescan_reports_outside_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        journal.save(day("2026-11-30"), "before").unwrap();
        assert!(journal.rescan().unwrap().is_empty());
        // Another tool rewrites the file (a later mtime than our save).
        std::thread::sleep(std::time::Duration::from_millis(20));
        let month = tmp.path().join("2026-11");
        fs::write(month.join("J_2026-11-30.md"), "after").unwrap();
        fs::write(month.join("J_2026-11-29.md"), "new").unwrap();
        let mut changed = journal.rescan().unwrap();
        changed.sort();
        assert_eq!(changed, vec![Doc::Day(day("2026-11-29")), Doc::Day(day("2026-11-30"))]);
        assert_eq!(journal.text(day("2026-11-30")), "after");
        fs::remove_file(month.join("J_2026-11-29.md")).unwrap();
        assert_eq!(journal.rescan().unwrap(), vec![Doc::Day(day("2026-11-29"))]);
    }

    #[test]
    fn removes_with_the_given_function() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        let d = day("2026-11-30");
        journal.save(d, "x").unwrap();
        journal.remove_with(d, |p| fs::remove_file(p)).unwrap();
        assert!(!journal.has(d));
        assert!(!tmp.path().join("2026-11/J_2026-11-30.md").exists());
    }

    #[test]
    fn parses_days_and_titles() {
        let today = day("2026-11-30");
        assert_eq!(parse_day("today", today), Some(today));
        assert_eq!(parse_day("yesterday", today), Some(day("2026-11-29")));
        assert_eq!(parse_day("2026-01-02.md", today), Some(day("2026-01-02")));
        assert_eq!(parse_day("../x", today), None);
        assert_eq!(parse_file_name("2026-11-29-210123.md"), None);
        assert_eq!(parse_file_name("2026-11-29.md"), None);
        assert_eq!(parse_file_name("J_2026-11-29.md"), Some(Doc::Day(day("2026-11-29"))));
        assert_eq!(parse_file_name("N_2026-11-29_0905.md"), Some(Doc::Note(at("2026-11-29 09:05"))));
        assert_eq!(parse_file_name("N_2026-11-29_2561.md"), None);
        assert_eq!(title("\n\n## Plans\nmore"), "Plans");
        assert_eq!(title("- [ ] call mum"), "call mum");
        assert_eq!(title("  \n"), "");
    }
}
