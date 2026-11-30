//! The journal on disk: one Markdown file per day, named `YYYY-MM-DD.md`, in
//! one folder. Plain files keep the journal readable and editable by any
//! other tool, and backed up by whatever already backs up the home folder.

use chrono::NaiveDate;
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

pub struct Journal {
    dir: PathBuf,
    entries: BTreeMap<NaiveDate, Entry>,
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
        let mut journal = Self { dir, entries: BTreeMap::new() };
        journal.rescan()?;
        Ok(journal)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, date: NaiveDate) -> PathBuf {
        self.dir.join(file_name(date))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&self, date: NaiveDate) -> Option<&Entry> {
        self.entries.get(&date)
    }

    pub fn text(&self, date: NaiveDate) -> &str {
        self.entries.get(&date).map_or("", |e| e.text.as_str())
    }

    pub fn has(&self, date: NaiveDate) -> bool {
        self.entries.contains_key(&date)
    }

    /// Every entry, newest day first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values().rev()
    }

    /// Days whose entry contains every word of the query, in any case,
    /// newest first. An empty query matches every entry.
    pub fn search(&self, query: &str) -> Vec<NaiveDate> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries()
            .filter(|e| {
                let text = e.text.to_lowercase();
                words.iter().all(|w| text.contains(w.as_str()))
            })
            .map(|e| e.date)
            .collect()
    }

    /// Re-reads the folder. Returns the days whose text changed, appeared, or
    /// disappeared, so the window can reload the day it shows.
    pub fn rescan(&mut self) -> io::Result<Vec<NaiveDate>> {
        let mut found = BTreeMap::new();
        for item in fs::read_dir(&self.dir)? {
            let item = item?;
            let Some(date) = item.file_name().to_str().and_then(parse_file_name) else {
                continue;
            };
            let Ok(meta) = item.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            // Unchanged files keep their cached text, so a rescan only reads
            // what another tool actually touched.
            let entry = match self.entries.get(&date) {
                Some(old) if old.modified == modified => old.clone(),
                _ => match read(&item.path()) {
                    Ok(text) => Entry { date, text, modified },
                    Err(_) => continue,
                },
            };
            found.insert(date, entry);
        }

        let mut changed: Vec<NaiveDate> = found
            .values()
            .filter(|e| self.entries.get(&e.date).map(|o| &o.text) != Some(&e.text))
            .map(|e| e.date)
            .collect();
        changed.extend(self.entries.keys().filter(|d| !found.contains_key(d)));
        self.entries = found;
        Ok(changed)
    }

    /// Saves a day's text. Writes beside the target and renames over it, so a
    /// crash mid-save never leaves a half-written entry. A day left empty holds
    /// nothing worth keeping, so its file is removed instead.
    pub fn save(&mut self, date: NaiveDate, text: &str) -> io::Result<()> {
        let path = self.path(date);
        if text.trim().is_empty() {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            self.entries.remove(&date);
            return Ok(());
        }
        if self.text(date) == text && path.exists() {
            return Ok(());
        }

        let temp = self.dir.join(format!(".{}.tmp", file_name(date)));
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
        self.entries.insert(date, Entry { date, text: text.to_owned(), modified });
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
        date: NaiveDate,
        remove: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let path = self.path(date);
        if path.exists() {
            remove(&path)?;
        }
        self.entries.remove(&date);
        Ok(())
    }
}

pub fn file_name(date: NaiveDate) -> String {
    format!("{}.md", date.format("%Y-%m-%d"))
}

/// Only `YYYY-MM-DD.md` counts as an entry, so nothing else in the folder is
/// touched and names can't reach outside it.
pub fn parse_file_name(name: &str) -> Option<NaiveDate> {
    let stem = name.strip_suffix(".md")?;
    if stem.len() != 10 {
        return None;
    }
    NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()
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

    #[test]
    fn creates_the_folder_and_ignores_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("deep/journal");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("2026-11-30.md"), "Hello").unwrap();
        fs::write(dir.join("2026-11-29-210123.md"), "old note").unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let journal = Journal::open(&dir).unwrap();
        assert_eq!(journal.len(), 1);
        assert_eq!(journal.text(day("2026-11-30")), "Hello");
    }

    #[test]
    fn saves_atomically_and_drops_empty_days() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        let d = day("2026-11-30");
        journal.save(d, "# Monday\nwrote things").unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join("2026-11-30.md")).unwrap(), "# Monday\nwrote things");
        assert!(fs::read_dir(tmp.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        journal.save(d, "  \n").unwrap();
        assert!(!tmp.path().join("2026-11-30.md").exists());
        assert!(!journal.has(d));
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
        fs::write(tmp.path().join("2026-11-30.md"), "after").unwrap();
        fs::write(tmp.path().join("2026-11-29.md"), "new").unwrap();
        let mut changed = journal.rescan().unwrap();
        changed.sort();
        assert_eq!(changed, vec![day("2026-11-29"), day("2026-11-30")]);
        assert_eq!(journal.text(day("2026-11-30")), "after");
        fs::remove_file(tmp.path().join("2026-11-29.md")).unwrap();
        assert_eq!(journal.rescan().unwrap(), vec![day("2026-11-29")]);
    }

    #[test]
    fn removes_with_the_given_function() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = Journal::open(tmp.path()).unwrap();
        let d = day("2026-11-30");
        journal.save(d, "x").unwrap();
        journal.remove_with(d, |p| fs::remove_file(p)).unwrap();
        assert!(!journal.has(d));
        assert!(!tmp.path().join("2026-11-30.md").exists());
    }

    #[test]
    fn parses_days_and_titles() {
        let today = day("2026-11-30");
        assert_eq!(parse_day("today", today), Some(today));
        assert_eq!(parse_day("yesterday", today), Some(day("2026-11-29")));
        assert_eq!(parse_day("2026-01-02.md", today), Some(day("2026-01-02")));
        assert_eq!(parse_day("../x", today), None);
        assert_eq!(parse_file_name("2026-11-29-210123.md"), None);
        assert_eq!(title("\n\n## Plans\nmore"), "Plans");
        assert_eq!(title("- [ ] call mum"), "call mum");
        assert_eq!(title("  \n"), "");
    }
}
