//! The window: a calendar and the list of days on the left, the day's entry
//! on the right, all driven from the keyboard.

use crate::i18n::I18n;
use crate::journal::{self, Doc, Journal};
use crate::markdown::{self, BOLD, BOLD_ITALIC, ITALIC};
use crate::sync::{self, Repo, Service};
use crate::theme::{Colors, Theme};
use chrono::{Datelike, Duration as Days, Local, NaiveDate, NaiveDateTime};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, FontData, FontDefinitions, FontFamily, FontId, Frame, Id, Key,
    Layout, Margin, Modifiers, RichText, Sense, Stroke, TextStyle, Vec2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const SAVE_AFTER: Duration = Duration::from_millis(600);
const BODY: f32 = 16.0;
/// Syncs once typing has rested this long, and at least this often.
const SYNC_IDLE: Duration = Duration::from_secs(10);
const SYNC_EVERY: Duration = Duration::from_secs(300);
const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("de", "Deutsch"), ("da", "Dansk")];

/// A deleted entry kept for a while so the toast can bring it back.
struct Deleted {
    doc: Doc,
    text: String,
    at: Instant,
}

/// What a background git run hands back.
enum Done {
    Synced,
    Connected(String),
    Disconnected,
    Repos(Service, Vec<Repo>),
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Service(Service),
    Url,
}

/// The settings dialog's own state, kept while it is closed.
struct Settings {
    open: bool,
    source: Source,
    filter: String,
    url: String,
    repos: Option<(Service, Vec<Repo>)>,
    public: Option<Repo>,
}

pub struct JotApp {
    journal: Option<Journal>,
    dir: PathBuf,
    theme: Theme,
    i18n: I18n,
    today: NaiveDate,
    day: NaiveDate,
    /// The note in the editor; None shows `day` from the journal.
    note: Option<NaiveDateTime>,
    buffer: String,
    /// The text the buffer started from, to tell edits made on disk since.
    base: String,
    dirty: bool,
    last_edit: Instant,
    error: Option<String>,
    search: String,
    month: NaiveDate,
    help: bool,
    deleted: Option<Deleted>,
    real_italics: bool,
    styled: Option<(Colors, f32)>,
    last_scan: Instant,
    reveal: bool,
    title: String,
    editor_id: Id,
    search_id: Id,
    settings: Settings,
    /// The repository the folder syncs with, if any.
    remote: Option<String>,
    /// One git run at a time, with what to show while it runs.
    job: Option<(&'static str, mpsc::Receiver<Result<Done, String>>)>,
    last_sync: Option<Instant>,
    synced_at: Option<chrono::DateTime<Local>>,
    unsynced: bool,
    sync_error: Option<String>,
    /// How deleted entries leave the folder: the trash, or a plain delete in
    /// tests so they never fill the real trash.
    remove: fn(&std::path::Path) -> std::io::Result<()>,
}

impl JotApp {
    pub fn new(cc: &eframe::CreationContext<'_>, dir: PathBuf, start: Option<&str>, theme_dir: Option<PathBuf>) -> Self {
        let real_italics = install_fonts(&cc.egui_ctx);
        let today = Local::now().date_naive();
        let (journal, error) = match Journal::open(&dir) {
            Ok(j) => (Some(j), None),
            Err(e) => (None, Some(format!("{}: {e}", dir.display()))),
        };
        let day = start.and_then(|s| journal::parse_day(s, today)).unwrap_or(today);
        let base = journal.as_ref().map(|j| j.text(day).to_owned()).unwrap_or_default();
        let mut app = Self {
            base,
            buffer: journal.as_ref().map(|j| j.text(day).to_owned()).unwrap_or_default(),
            journal,
            dir,
            theme: Theme::new(theme_dir),
            i18n: I18n::new(None),
            today,
            day,
            note: None,
            dirty: false,
            last_edit: Instant::now(),
            error,
            search: String::new(),
            month: first_of_month(day),
            help: false,
            deleted: None,
            real_italics,
            styled: None,
            last_scan: Instant::now(),
            reveal: true,
            title: String::new(),
            editor_id: Id::unique("jot-editor"),
            search_id: Id::unique("jot-search"),
            settings: Settings { open: false, source: Source::Service(Service::GitHub), filter: String::new(), url: String::new(), repos: None, public: None },
            remote: None,
            job: None,
            last_sync: None,
            synced_at: None,
            unsynced: false,
            sync_error: None,
            remove: |path| trash::delete(path).map_err(std::io::Error::other),
        };
        app.remote = sync::origin(&app.dir);
        if let Some(error) = app.error.take() {
            app.error = Some(app.i18n.tr("Can't open the journal folder %1").replace("%1", &error));
        }
        let editor = app.editor_id;
        cc.egui_ctx.memory_mut(|m| m.request_focus(editor));
        app.place_cursor(&cc.egui_ctx, usize::MAX);
        app
    }

    /// For the screenshot harness: a fixed language file.
    #[cfg(test)]
    pub fn with_language(mut self, file: PathBuf) -> Self {
        self.i18n = I18n::new(Some(file));
        self.remove = |path| std::fs::remove_file(path);
        self
    }

    // ---- State -----------------------------------------------------------

    fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let doc = self.doc();
        let Some(journal) = self.journal.as_mut() else { return };
        // Changed on disk since it was opened (another computer's sync, another
        // editor): keep both sides' lines rather than writing over theirs.
        let disk = journal.on_disk(doc);
        if disk != self.base
            && let Some(merged) = sync::merge_text(&self.buffer, &self.base, &disk)
        {
            self.buffer = merged;
        }
        match journal.save(doc, &self.buffer) {
            Ok(()) => {
                self.base = self.buffer.clone();
                self.dirty = false;
                self.unsynced = true;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(
                    self.i18n.tr("Couldn't save %1: %2").replace("%1", &journal.path(doc).display().to_string()).replace("%2", &e.to_string()),
                );
            }
        }
    }

    /// What the editor shows: the day, or the open note.
    fn doc(&self) -> Doc {
        self.note.map_or(Doc::Day(self.day), Doc::Note)
    }

    /// Shows a day or a note, saving what was open first.
    fn open(&mut self, ctx: &egui::Context, doc: Doc) {
        if doc != self.doc() {
            self.save();
            self.load(ctx, doc);
        }
    }

    fn load(&mut self, ctx: &egui::Context, doc: Doc) {
        match doc {
            Doc::Day(date) => {
                self.day = date;
                self.note = None;
                self.month = first_of_month(date);
            }
            Doc::Note(at) => self.note = Some(at),
        }
        self.buffer = self.journal.as_ref().map(|j| j.text(doc).to_owned()).unwrap_or_default();
        self.base = self.buffer.clone();
        self.dirty = false;
        self.reveal = true;
        self.place_cursor(ctx, usize::MAX);
    }

    /// Starts an empty note; like an empty day, it has no file until typed in.
    fn new_note(&mut self, ctx: &egui::Context) {
        let Some(at) = self.journal.as_ref().map(|j| j.new_note(Local::now().naive_local())) else { return };
        self.open(ctx, Doc::Note(at));
        self.search.clear();
        ctx.memory_mut(|m| m.request_focus(self.editor_id));
    }

    /// The notes tab: the newest note, or a new one when there is none.
    fn show_notes(&mut self, ctx: &egui::Context) {
        if self.note.is_some() {
            return;
        }
        match self.journal.as_ref().and_then(|j| j.notes("").first().copied()) {
            Some(at) => self.open(ctx, Doc::Note(at)),
            None => self.new_note(ctx),
        }
    }

    /// Shows another day, saving what was open first.
    fn go_to(&mut self, ctx: &egui::Context, date: NaiveDate) {
        self.open(ctx, Doc::Day(date));
    }

    /// Moves to the next row of the list: up is newer.
    fn step_entry(&mut self, ctx: &egui::Context, up: bool) {
        let list = self.visible_docs();
        if list.is_empty() {
            return;
        }
        let current = self.doc();
        let next = match list.iter().position(|d| *d == current) {
            Some(i) if up => i.saturating_sub(1),
            Some(i) => (i + 1).min(list.len() - 1),
            // Not in the list (a day without an entry): the nearest that way.
            None => {
                let older = list.iter().position(|d| d.date() < current.date()).unwrap_or(list.len());
                if up { older.saturating_sub(1) } else { older.min(list.len() - 1) }
            }
        };
        self.open(ctx, list[next]);
    }

    /// What the list shows: search results across days and notes, or else
    /// the days with today, or the notes with the one being written.
    fn visible_docs(&self) -> Vec<Doc> {
        let Some(journal) = self.journal.as_ref() else { return vec![] };
        if !self.search.trim().is_empty() {
            return journal.find(&self.search);
        }
        let (mut docs, extra): (Vec<Doc>, Doc) = match self.note {
            None => (journal.search("").into_iter().map(Doc::Day).collect(), Doc::Day(self.today)),
            Some(at) => (journal.notes("").into_iter().map(Doc::Note).collect(), Doc::Note(at)),
        };
        if !docs.contains(&extra) {
            let at = docs.iter().position(|d| *d < extra).unwrap_or(docs.len());
            docs.insert(at, extra);
        }
        docs
    }

    fn delete(&mut self, ctx: &egui::Context, doc: Doc) {
        if doc == self.doc() {
            self.save();
        }
        let Some(journal) = self.journal.as_mut() else { return };
        let text = journal.text(doc).to_owned();
        if text.is_empty() {
            return;
        }
        if let Err(e) = journal.remove_with(doc, self.remove) {
            self.error = Some(
                self.i18n.tr("Couldn't move %1 to the trash: %2").replace("%1", &journal.path(doc).display().to_string()).replace("%2", &e.to_string()),
            );
            return;
        }
        self.deleted = Some(Deleted { doc, text, at: Instant::now() });
        self.unsynced = true;
        if doc == self.doc() {
            self.buffer.clear();
            self.base.clear();
            self.dirty = false;
            self.place_cursor(ctx, 0);
        }
    }

    fn undo_delete(&mut self, ctx: &egui::Context) {
        let Some(deleted) = self.deleted.take() else { return };
        if let Some(journal) = self.journal.as_mut()
            && let Err(e) = journal.save(deleted.doc, &deleted.text)
        {
            self.error = Some(e.to_string());
            return;
        }
        self.unsynced = true;
        self.save();
        self.load(ctx, deleted.doc);
    }

    /// Puts the editor's cursor at a character index (clamped to the end).
    fn place_cursor(&self, ctx: &egui::Context, index: usize) {
        let index = index.min(self.buffer.chars().count());
        let mut state = TextEditState::load(ctx, self.editor_id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(index))));
        state.store(ctx, self.editor_id);
    }

    fn cursor(&self, ctx: &egui::Context) -> Option<usize> {
        TextEditState::load(ctx, self.editor_id)?.cursor.char_range().map(|r| r.primary.index.0)
    }

    // ---- Sync ------------------------------------------------------------

    /// Runs git work on a thread so the window never waits on the network.
    fn start(&mut self, label: &'static str, work: impl FnOnce(PathBuf) -> Result<Done, String> + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let dir = self.dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work(dir));
        });
        self.job = Some((label, rx));
    }

    fn sync_now(&mut self) {
        if self.remote.is_none() || self.job.is_some() {
            return;
        }
        self.save();
        self.unsynced = false;
        self.last_sync = Some(Instant::now());
        self.start("Syncing…", |dir| sync::sync(&dir).map(|()| Done::Synced));
    }

    fn connect(&mut self, url: String, helper: Option<String>) {
        self.save();
        self.settings.public = None;
        self.start("Connecting…", move |dir| sync::connect(&dir, &url, helper.as_deref()).map(|()| Done::Connected(url)));
    }

    fn finish_job(&mut self) {
        let Some((_, rx)) = &self.job else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("git stopped unexpectedly".into()),
        };
        self.job = None;
        match result {
            Ok(Done::Synced) => {
                self.sync_error = None;
                self.synced_at = Some(Local::now());
            }
            Ok(Done::Connected(url)) => {
                self.sync_error = None;
                self.remote = Some(url);
                self.unsynced = false;
                self.last_sync = Some(Instant::now());
                self.synced_at = Some(Local::now());
            }
            Ok(Done::Disconnected) => {
                self.sync_error = None;
                self.remote = None;
                self.synced_at = None;
            }
            Ok(Done::Repos(service, repos)) => {
                self.sync_error = None;
                self.settings.repos = Some((service, repos));
            }
            Err(e) => {
                self.sync_error = Some(e);
                // Changes stay pending, so a failed run is retried.
                if self.remote.is_some() {
                    self.unsynced = true;
                }
            }
        }
    }

    /// Syncs at start, after typing rests, and every few minutes.
    fn auto_sync(&mut self) {
        if self.remote.is_none() || self.job.is_some() || self.dirty {
            return;
        }
        let due = match self.last_sync {
            None => true,
            // After a failure, only the slow beat retries: no git storm.
            Some(at) => {
                (self.unsynced && self.sync_error.is_none() && at.elapsed() >= SYNC_IDLE && self.last_edit.elapsed() >= SYNC_IDLE)
                    || at.elapsed() >= SYNC_EVERY
            }
        };
        if due {
            self.sync_now();
        }
    }

    /// Background work each frame: follow the theme, language, date, and the
    /// folder, and save typing after a short pause.
    fn tick(&mut self, ctx: &egui::Context) {
        self.theme.refresh();
        self.i18n.refresh();
        let style = (self.theme.colors.clone(), self.theme.radius());
        if self.styled.as_ref() != Some(&style) {
            apply_style(ctx, &style.0, style.1);
            self.styled = Some(style);
        }

        let today = Local::now().date_naive();
        if today != self.today {
            // Past midnight: an empty "today" moves on to the new day.
            let empty = match self.note {
                None => self.buffer.trim().is_empty(),
                Some(_) => !self.journal.as_ref().is_some_and(|j| j.has(self.day)),
            };
            if self.day == self.today && empty {
                self.day = today;
                self.month = first_of_month(today);
            }
            self.today = today;
        }

        self.finish_job();
        // No writes while git merges the folder.
        if self.dirty && self.last_edit.elapsed() >= SAVE_AFTER && self.job.is_none() {
            self.save();
        }
        self.auto_sync();
        if self.last_scan.elapsed() >= Duration::from_secs(1) {
            self.last_scan = Instant::now();
            if let Some(journal) = self.journal.as_mut() {
                // Unsaved typing stays; save() merges it with the disk's text.
                let doc = self.note.map_or(Doc::Day(self.day), Doc::Note);
                let reload = journal.rescan().is_ok_and(|changed| changed.contains(&doc)) && !self.dirty;
                if reload {
                    self.buffer = journal.text(doc).to_owned();
                    self.base = self.buffer.clone();
                    let cursor = self.cursor(ctx);
                    self.place_cursor(ctx, cursor.unwrap_or(usize::MAX));
                }
            }
        }
        if self.deleted.as_ref().is_some_and(|d| d.at.elapsed() > Duration::from_secs(10)) {
            self.deleted = None;
        }

        let title = match journal::title(&self.buffer) {
            t if t.is_empty() && self.note.is_some() => format!("{} — Jot", self.i18n.tr("New note")),
            t if t.is_empty() => format!("{} — Jot", self.i18n.day_name(self.day, self.today)),
            t => format!("{t} — Jot"),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.save();
        }
        let busy = self.dirty || self.job.is_some();
        ctx.request_repaint_after(if busy { Duration::from_millis(200) } else { Duration::from_secs(1) });
    }

    // ---- Keyboard --------------------------------------------------------

    fn keys(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        let editing = focused == Some(self.editor_id);
        let searching = focused == Some(self.search_id);
        let browsing = focused.is_none() && !self.help;
        let cmd = Modifiers::COMMAND;

        let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));

        if pressed(cmd, Key::Q) {
            self.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if pressed(cmd, Key::Comma) {
            self.settings.open = !self.settings.open;
        }
        // The dialog has text fields of its own: no journal keys behind it.
        if self.settings.open {
            return;
        }
        if pressed(cmd, Key::N) {
            self.new_note(ctx);
        }
        if pressed(cmd, Key::F) {
            ctx.memory_mut(|m| m.request_focus(self.search_id));
        }
        if pressed(Modifiers::NONE, Key::F1) {
            self.help = !self.help;
        }
        if pressed(cmd, Key::T) {
            self.go_to(ctx, self.today);
        }
        if pressed(Modifiers::ALT, Key::ArrowLeft) {
            self.go_to(ctx, self.day - Days::days(1));
        }
        if pressed(Modifiers::ALT, Key::ArrowRight) {
            self.go_to(ctx, self.day + Days::days(1));
        }
        if pressed(Modifiers::ALT, Key::ArrowUp) {
            self.step_entry(ctx, true);
        }
        if pressed(Modifiers::ALT, Key::ArrowDown) {
            self.step_entry(ctx, false);
        }
        if pressed(cmd, Key::Delete) {
            self.delete(ctx, self.doc());
        }

        if editing && pressed(cmd, Key::Enter) {
            self.toggle_task(ctx);
        }
        if searching && pressed(Modifiers::NONE, Key::Escape) {
            if self.search.is_empty() {
                ctx.memory_mut(|m| m.surrender_focus(self.search_id));
            } else {
                self.search.clear();
            }
        }
        if searching && (pressed(Modifiers::NONE, Key::Enter) || pressed(Modifiers::NONE, Key::ArrowDown)) {
            if let Some(first) = self.visible_docs().first().copied() {
                self.open(ctx, first);
            }
            ctx.memory_mut(|m| m.request_focus(self.editor_id));
        }

        let typed: Vec<String> = ctx.input(|i| {
            i.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.clone()) } else { None }).collect()
        });
        if self.help && focused.is_none() && typed.iter().any(|t| t == "?") {
            self.help = false;
            return;
        }
        if !browsing {
            return;
        }
        // Single keys only while browsing, so they never steal typing.
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if pressed(Key::ArrowUp) || pressed(Key::K) {
            self.step_entry(ctx, true);
        }
        if pressed(Key::ArrowDown) || pressed(Key::J) {
            self.step_entry(ctx, false);
        }
        if pressed(Key::ArrowLeft) || pressed(Key::H) {
            self.go_to(ctx, self.day - Days::days(1));
        }
        if pressed(Key::ArrowRight) || pressed(Key::L) {
            self.go_to(ctx, self.day + Days::days(1));
        }
        if pressed(Key::T) {
            self.go_to(ctx, self.today);
        }
        if pressed(Key::Enter) || pressed(Key::Space) || pressed(Key::E) {
            ctx.memory_mut(|m| m.request_focus(self.editor_id));
        }
        if pressed(Key::Delete) {
            self.delete(ctx, self.doc());
        }
        if pressed(Key::U) || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z)) {
            self.undo_delete(ctx);
        }
        if pressed(Key::Q) {
            self.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if pressed(Key::Escape) {
            self.search.clear();
        }
        if typed.iter().any(|t| t == "/") {
            ctx.memory_mut(|m| m.request_focus(self.search_id));
        }
        if typed.iter().any(|t| t == "?") {
            self.help = true;
        }
    }

    fn toggle_task(&mut self, ctx: &egui::Context) {
        let cursor = self.cursor(ctx).unwrap_or(0);
        let byte = char_to_byte(&self.buffer, cursor);
        let start = self.buffer[..byte].rfind('\n').map_or(0, |i| i + 1);
        let end = self.buffer[byte..].find('\n').map_or(self.buffer.len(), |i| byte + i);
        let line = self.buffer[start..end].to_owned();
        let toggled = markdown::toggle_task(&line);
        let delta = toggled.chars().count() as isize - line.chars().count() as isize;
        self.buffer.replace_range(start..end, &toggled);
        self.mark_edited();
        self.place_cursor(ctx, (cursor as isize + delta).max(0) as usize);
    }

    /// Enter in a list carries the marker on; Enter on an empty item ends it.
    fn continue_list(&mut self, ctx: &egui::Context) {
        let Some(cursor) = self.cursor(ctx) else { return };
        let byte = char_to_byte(&self.buffer, cursor);
        if byte == 0 || self.buffer.as_bytes()[byte - 1] != b'\n' {
            return;
        }
        let start = self.buffer[..byte - 1].rfind('\n').map_or(0, |i| i + 1);
        let line = self.buffer[start..byte - 1].to_owned();
        match markdown::continue_list(&line) {
            Some(markdown::Continue::With(prefix)) => {
                self.buffer.insert_str(byte, &prefix);
                self.place_cursor(ctx, cursor + prefix.chars().count());
            }
            Some(markdown::Continue::EndList) => {
                self.buffer.replace_range(start..byte, "");
                self.place_cursor(ctx, self.buffer[..start].chars().count());
            }
            None => {}
        }
    }

    fn mark_edited(&mut self) {
        self.dirty = true;
        self.last_edit = Instant::now();
    }

    // ---- Drawing ---------------------------------------------------------

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let c = self.theme.colors.clone();
        let ctx = ui.ctx().clone();

        // Journal or notes: which one is open decides the tab.
        let notes = self.note.is_some();
        ui.horizontal(|ui| {
            if ui.selectable_label(!notes, self.i18n.tr("Journal")).clicked() && notes {
                self.go_to(&ctx, self.day);
            }
            if ui.selectable_label(notes, self.i18n.tr("Notes")).clicked() && !notes {
                self.show_notes(&ctx);
            }
        });
        ui.add_space(10.0);

        let search = egui::TextEdit::singleline(&mut self.search)
            .id(self.search_id)
            .hint_text(self.i18n.tr("Search"))
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 8));
        ui.add(search);
        if notes {
            ui.add_space(8.0);
            let button = egui::Button::new(format!("+  {}", self.i18n.tr("New note"))).min_size(Vec2::new(ui.available_width(), 32.0));
            if ui.add(button).on_hover_text("Ctrl+N").clicked() {
                self.new_note(&ctx);
            }
        }
        ui.add_space(14.0);

        if self.search.trim().is_empty() && self.note.is_none() {
            self.calendar(ui, &ctx);
            ui.add_space(14.0);
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, c.muted.gamma_multiply(0.6)));
            ui.add_space(10.0);
        }

        let docs = self.visible_docs();
        if docs.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(self.i18n.tr("No matching entries")).color(c.dim)));
            return;
        }

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut month = None;
            for doc in docs {
                let first = first_of_month(doc.date());
                if month != Some(first) {
                    month = Some(first);
                    ui.add_space(6.0);
                    ui.label(RichText::new(self.i18n.date(doc.date(), "%B %Y").to_uppercase()).size(11.0).color(c.dim));
                    ui.add_space(4.0);
                }
                self.row(ui, &ctx, doc);
            }
        });
    }

    fn row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, doc: Doc) {
        let c = self.theme.colors.clone();
        let selected = doc == self.doc();
        let date = doc.date();
        let text = if selected { self.buffer.clone() } else { self.journal.as_ref().map(|j| j.text(doc).to_owned()).unwrap_or_default() };
        let title = journal::title(&text);
        let has_entry = !text.trim().is_empty();

        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::click());
        if selected && self.reveal {
            response.scroll_to_me(Some(Align::Center));
            self.reveal = false;
        }
        let painter = ui.painter_at(rect);
        let radius = CornerRadius::same(self.theme.radius().min(6.0) as u8);
        if selected {
            painter.rect_filled(rect, radius, c.selection);
            painter.rect_filled(egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 10.0), Vec2::new(3.0, rect.height() - 20.0)), 0, c.accent);
        } else if response.hovered() {
            painter.rect_filled(rect, radius, c.raised);
        }

        let day = if date == self.today {
            self.i18n.tr("Today")
        } else if Some(date) == self.today.pred_opt() {
            self.i18n.tr("Yesterday")
        } else {
            self.i18n.date(date, "%a %-d")
        };
        // A day leads with its date, a note with its title.
        let (label, label_color, preview, preview_color) = match doc {
            Doc::Day(_) => {
                let color = if date == self.today { c.accent } else { c.strong };
                let (preview, dim) = if has_entry { (title, c.text) } else { (self.i18n.tr("Nothing written yet"), c.dim) };
                (day, color, preview, dim)
            }
            Doc::Note(at) => {
                let name = if title.is_empty() { self.i18n.tr("New note") } else { title };
                (name, c.strong, format!("{} · {day}, {}", self.i18n.tr("Note"), at.format("%H:%M")), c.dim)
            }
        };
        let bold = FontId::new(14.0, FontFamily::Name(BOLD.into()));
        let label = elide(ui, &label, bold.clone(), width - 28.0);
        painter.text(rect.min + Vec2::new(14.0, 9.0), Align2::LEFT_TOP, &label, bold, label_color);
        let preview = elide(ui, &preview, FontId::proportional(13.0), width - 28.0);
        painter.text(rect.min + Vec2::new(14.0, 29.0), Align2::LEFT_TOP, preview, FontId::proportional(13.0), preview_color);

        if response.clicked() {
            self.open(ctx, doc);
            ctx.memory_mut(|m| m.request_focus(self.editor_id));
        }
        response.context_menu(|ui| {
            ui.set_min_width(180.0);
            if ui.button(self.i18n.tr("Open")).clicked() {
                self.open(ctx, doc);
                ctx.memory_mut(|m| m.request_focus(self.editor_id));
                ui.close();
            }
            let trash = ui.add_enabled(has_entry, egui::Button::new(RichText::new(self.i18n.tr("Move to trash")).color(c.red)));
            if trash.clicked() {
                self.delete(ctx, doc);
                ui.close();
            }
        });
    }

    fn calendar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let c = self.theme.colors.clone();
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new("‹").frame(false)).on_hover_text(self.i18n.tr("Previous month")).clicked() {
                self.month = first_of_month(self.month - Days::days(1));
            }
            let name = self.i18n.date(self.month, "%B %Y");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new("›").frame(false)).on_hover_text(self.i18n.tr("Next month")).clicked() {
                    self.month = first_of_month(self.month + Days::days(32));
                }
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new(name).family(FontFamily::Name(BOLD.into())).color(c.strong));
                });
            });
        });
        ui.add_space(6.0);

        let cell = Vec2::new(ui.available_width() / 7.0, 30.0);
        // Weeks start on Monday; 2024-01-01 was one.
        let monday = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for d in 0..7 {
                let name: String = self.i18n.date(monday + Days::days(d), "%a").chars().take(2).collect();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(cell.x, 18.0), Sense::hover());
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, name, FontId::proportional(11.0), c.dim);
            }
        });

        let offset = self.month.weekday().num_days_from_monday() as i64;
        let start = self.month - Days::days(offset);
        let radius = CornerRadius::same(self.theme.radius().min(6.0) as u8);
        for week in 0..6 {
            let week_start = start + Days::days(week * 7);
            if week > 3 && week_start.month() != self.month.month() {
                break;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for d in 0..7 {
                    let date = week_start + Days::days(d);
                    let (rect, response) = ui.allocate_exact_size(cell, Sense::click());
                    if date.month() != self.month.month() {
                        continue;
                    }
                    let has = self.journal.as_ref().is_some_and(|j| j.has(date)) || (self.doc() == Doc::Day(date) && !self.buffer.trim().is_empty());
                    let selected = date == self.day;
                    let inner = rect.shrink2(Vec2::new(3.0, 2.0));
                    let painter = ui.painter();
                    if selected {
                        painter.rect_filled(inner, radius, c.accent);
                    } else if response.hovered() {
                        painter.rect_filled(inner, radius, c.raised);
                    }
                    if date == self.today && !selected {
                        painter.rect_stroke(inner, radius, Stroke::new(1.0, c.accent), egui::StrokeKind::Inside);
                    }
                    let color = if selected { c.on_accent() } else if has { c.strong } else { c.dim };
                    let font = if has { FontId::new(13.0, FontFamily::Name(BOLD.into())) } else { FontId::proportional(13.0) };
                    painter.text(inner.center() - Vec2::new(0.0, 2.0), Align2::CENTER_CENTER, date.day().to_string(), font, color);
                    if has {
                        let dot = if selected { c.on_accent() } else { c.accent };
                        painter.circle_filled(egui::pos2(inner.center().x, inner.bottom() - 4.0), 1.8, dot);
                    }
                    if response.clicked() {
                        self.go_to(ctx, date);
                        ctx.memory_mut(|m| m.request_focus(self.editor_id));
                    }
                    if has {
                        response.context_menu(|ui| {
                            if ui.button(RichText::new(self.i18n.tr("Move to trash")).color(c.red)).clicked() {
                                self.delete(ctx, Doc::Day(date));
                                ui.close();
                            }
                        });
                    }
                }
            });
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let c = self.theme.colors.clone();
        let ctx = ui.ctx().clone();

        if let Some(error) = &self.error {
            Frame::new().fill(c.red.gamma_multiply(0.18)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(error).color(c.red));
            });
        }

        // Header: the day, with day-by-day navigation.
        Frame::new().inner_margin(Margin { left: 36, right: 24, top: 24, bottom: 6 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                let date = self.doc().date();
                ui.vertical(|ui| {
                    let heading = match self.note {
                        Some(_) => self.i18n.tr("Note"),
                        None => self.i18n.day_name(date, self.today),
                    };
                    ui.label(RichText::new(&heading).size(26.0).family(FontFamily::Name(BOLD.into())).color(c.strong));
                    let year = if date.year() == self.today.year() { "%A, %B %-d" } else { "%A, %B %-d, %Y" };
                    let mut full = self.i18n.date(date, year);
                    if let Some(at) = self.note {
                        full = format!("{full}, {}", at.format("%H:%M"));
                    }
                    if full != heading {
                        ui.label(RichText::new(full).size(13.0).color(c.dim));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(self.i18n.tr("Settings")).on_hover_text("Ctrl+,").clicked() {
                        self.settings.open = true;
                    }
                    ui.add_space(12.0);
                    if self.note.is_some() {
                        return;
                    }
                    if ui.button("›").on_hover_text(format!("{}  (Alt+→)", self.i18n.tr("Next day"))).clicked() {
                        self.go_to(&ctx, self.day + Days::days(1));
                    }
                    let today = ui.add_enabled(self.day != self.today, egui::Button::new(self.i18n.tr("Today")));
                    if today.on_hover_text("Ctrl+T").clicked() {
                        self.go_to(&ctx, self.today);
                    }
                    if ui.button("‹").on_hover_text(format!("{}  (Alt+←)", self.i18n.tr("Previous day"))).clicked() {
                        self.go_to(&ctx, self.day - Days::days(1));
                    }
                });
            });
        });

        let palette = markdown::Palette {
            text: c.text,
            strong: c.strong,
            dim: c.dim,
            accent: c.accent,
            code: c.strong,
            code_bg: c.raised,
            quote: c.text.gamma_multiply(0.8),
            real_italics: self.real_italics,
        };
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
            let job = markdown::layout(text.as_str(), &palette, BODY, wrap);
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };

        let enter = ctx.input(|i| i.key_pressed(Key::Enter) && i.modifiers.is_none());
        let hint = self.i18n.tr(if self.note.is_some() { "A title on the first line, then anything." } else { "What's on your mind today?" });
        let available = ui.available_height();
        let mut changed = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(available - 34.0).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 36, right: 36, top: 10, bottom: 40 }).show(ui, |ui| {
                let response = ui.add(
                    egui::TextEdit::multiline(&mut self.buffer)
                        .id(self.editor_id)
                        .frame(Frame::NONE)
                        .desired_width(f32::INFINITY)
                        .desired_rows(24)
                        .lock_focus(true)
                        .hint_text(RichText::new(hint).size(BODY).color(c.dim))
                        .layouter(&mut layouter),
                );
                changed = response.changed();
                // Clicking the empty space below the text still starts typing.
                let below = ui.allocate_response(ui.available_size().max(Vec2::new(0.0, 200.0)), Sense::click());
                if below.clicked() {
                    response.request_focus();
                    self.place_cursor(&ctx, usize::MAX);
                }
            });
        });
        if changed {
            if enter {
                self.continue_list(&ctx);
            }
            self.mark_edited();
        }

        // Status line.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            Frame::new().inner_margin(Margin { left: 36, right: 20, top: 4, bottom: 10 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let count = self.journal.as_ref().map_or(0, Journal::len);
                    let left = format!("{}  ·  {}", self.i18n.tr_n("%n entries", count), self.dir.display());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(self.i18n.tr("? for shortcuts")).size(12.0).color(c.dim));
                        ui.add_space(12.0);
                        if self.remote.is_some() {
                            let (text, color) = match (&self.job, &self.sync_error) {
                                (Some(_), _) => (self.i18n.tr("Syncing…"), c.dim),
                                (None, Some(_)) => (self.i18n.tr("Sync failed"), c.red),
                                (None, None) => (self.i18n.tr("Synced"), c.dim),
                            };
                            let status = ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).sense(Sense::click()));
                            if status.clicked() {
                                self.settings.open = true;
                            }
                            ui.add_space(12.0);
                        }
                        let status = if self.dirty { self.i18n.tr("Saving…") } else { self.i18n.tr("Saved") };
                        ui.label(RichText::new(status).size(12.0).color(c.dim));
                        ui.add_space(12.0);
                        // The folder gets whatever room is left, cut short if need be.
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(left).size(12.0).color(c.dim)).truncate());
                        });
                    });
                });
            });
        });
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some(deleted) = &self.deleted else { return };
        let c = self.theme.colors.clone();
        let message = match deleted.doc {
            Doc::Day(date) => self.i18n.tr("Entry from %1 moved to the trash").replace("%1", &self.i18n.day_name(date, self.today)),
            Doc::Note(_) => self.i18n.tr("Note “%1” moved to the trash").replace("%1", &journal::title(&deleted.text)),
        };
        let mut undo = false;
        egui::Area::new(Id::unique("jot-toast")).anchor(Align2::CENTER_BOTTOM, Vec2::new(150.0, -48.0)).show(ctx, |ui| {
            Frame::new()
                .fill(c.raised)
                .stroke(Stroke::new(1.0, c.muted))
                .corner_radius(CornerRadius::same(self.theme.radius().min(8.0) as u8))
                .inner_margin(Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(message).color(c.strong));
                        ui.add_space(12.0);
                        let label = RichText::new(format!("{}  (U)", self.i18n.tr("Undo"))).color(c.accent).family(FontFamily::Name(BOLD.into()));
                        undo = ui.add(egui::Button::new(label).frame(false)).clicked();
                    });
                });
        });
        if undo {
            self.undo_delete(ctx);
        }
    }

    fn help(&mut self, ctx: &egui::Context) {
        if !self.help {
            return;
        }
        let c = self.theme.colors.clone();
        let rows: Vec<(&str, String)> = vec![
            ("Ctrl+T  T", self.i18n.tr("Go to today")),
            ("Alt+← →  H L", self.i18n.tr("Previous or next day")),
            ("Alt+↑ ↓  J K", self.i18n.tr("Previous or next entry")),
            ("Ctrl+F  /", self.i18n.tr("Search the journal")),
            ("Esc", self.i18n.tr("Leave the editor to browse")),
            ("Enter  Space", self.i18n.tr("Write in the selected day")),
            ("Ctrl+Enter", self.i18n.tr("Tick or untick a task")),
            ("Right click", self.i18n.tr("Day menu: open or delete")),
            ("Ctrl+Del  Del", self.i18n.tr("Move the entry to the trash")),
            ("U", self.i18n.tr("Bring back a deleted entry")),
            ("Ctrl+Z  Ctrl+Shift+Z", self.i18n.tr("Undo and redo typing")),
            ("?  F1", self.i18n.tr("Show or hide shortcuts")),
            ("Ctrl+N", self.i18n.tr("New note")),
            ("Ctrl+,", self.i18n.tr("Settings")),
            ("Ctrl+Q  Q", self.i18n.tr("Quit")),
        ];
        let modal = egui::Modal::new(Id::unique("jot-help"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(
                Frame::new()
                    .fill(c.raised)
                    .stroke(Stroke::new(1.0, c.muted))
                    .corner_radius(CornerRadius::same(self.theme.radius() as u8))
                    .inner_margin(Margin::same(28)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new(self.i18n.tr("Keyboard shortcuts")).size(19.0).family(FontFamily::Name(BOLD.into())).color(c.strong));
                ui.add_space(12.0);
                egui::Grid::new("jot-help-grid").num_columns(2).spacing([28.0, 9.0]).show(ui, |ui| {
                    for (keys, what) in rows {
                        let keys = if keys == "Right click" { self.i18n.tr("Right click") } else { keys.to_owned() };
                        ui.label(RichText::new(keys).monospace().color(c.accent));
                        ui.label(RichText::new(what).color(c.text));
                        ui.end_row();
                    }
                });
                ui.add_space(12.0);
                ui.label(RichText::new(self.i18n.tr("Markdown is formatted as you type. Entries save themselves.")).size(12.0).color(c.dim));
            });
        if modal.should_close() {
            self.help = false;
        }
    }
}

impl JotApp {
    fn settings_dialog(&mut self, ctx: &egui::Context) {
        if !self.settings.open {
            return;
        }
        let c = self.theme.colors.clone();
        let busy = self.job.as_ref().map(|(label, _)| self.i18n.tr(label));
        let heading = |text: String| RichText::new(text).family(FontFamily::Name(BOLD.into())).color(c.strong);
        let modal = egui::Modal::new(Id::unique("jot-settings"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(
                Frame::new()
                    .fill(c.raised)
                    .stroke(Stroke::new(1.0, c.muted))
                    .corner_radius(CornerRadius::same(self.theme.radius() as u8))
                    .inner_margin(Margin::same(28)),
            )
            .show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new(self.i18n.tr("Settings")).size(19.0).family(FontFamily::Name(BOLD.into())).color(c.strong));
                ui.add_space(16.0);

                ui.label(heading(self.i18n.tr("Language")));
                ui.add_space(4.0);
                let chosen = self.i18n.chosen();
                let automatic = self.i18n.tr("Automatic (system)");
                let name = |code: &Option<String>| match code {
                    Some(code) => LANGUAGES.iter().find(|(c, _)| c == code).map_or(code.clone(), |(_, n)| (*n).to_owned()),
                    None => automatic.clone(),
                };
                let mut pick = None;
                egui::ComboBox::from_id_salt("jot-language").width(240.0).selected_text(name(&chosen)).show_ui(ui, |ui| {
                    let options = std::iter::once(None).chain(LANGUAGES.iter().map(|(c, _)| Some((*c).to_owned())));
                    for code in options {
                        if ui.selectable_label(chosen == code, name(&code)).clicked() {
                            pick = Some(code);
                        }
                    }
                });
                if let Some(Err(e)) = pick.map(|code| self.i18n.choose(code.as_deref())) {
                    self.error = Some(e.to_string());
                }

                ui.add_space(20.0);
                ui.label(heading(self.i18n.tr("Sync")));
                ui.label(RichText::new(self.i18n.tr("Keep the journal in a Git repository to write on several computers.")).size(13.0).color(c.dim));
                ui.add_space(8.0);
                match self.remote.clone() {
                    Some(url) => self.sync_connected(ui, &c, &url, busy.is_some()),
                    None => self.sync_setup(ui, &c, busy.is_some()),
                }
                if let Some(label) = &busy {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(label).color(c.dim));
                    });
                }
                if let Some(error) = &self.sync_error {
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().id_salt("jot-sync-error").max_height(90.0).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(error).size(12.0).color(c.red)).selectable(true));
                    });
                }
            });
        if modal.should_close() {
            self.settings.open = false;
        }
    }

    fn sync_connected(&mut self, ui: &mut egui::Ui, c: &Colors, url: &str, busy: bool) {
        ui.label(RichText::new(self.i18n.tr("Connected to %1").replace("%1", url)).color(c.text));
        if let Some(at) = self.synced_at {
            ui.label(RichText::new(self.i18n.tr("Last synced at %1").replace("%1", &at.format("%H:%M").to_string())).size(12.0).color(c.dim));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(self.i18n.tr("Sync now"))).clicked() {
                self.sync_now();
            }
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(self.i18n.tr("Disconnect")).color(c.red))).clicked() {
                self.start("Syncing…", |dir| sync::disconnect(&dir).map(|()| Done::Disconnected));
            }
        });
    }

    fn sync_setup(&mut self, ui: &mut egui::Ui, c: &Colors, busy: bool) {
        let before = self.settings.source;
        ui.horizontal(|ui| {
            let s = &mut self.settings.source;
            ui.selectable_value(s, Source::Service(Service::GitHub), "GitHub");
            ui.selectable_value(s, Source::Service(Service::GitLab), "GitLab");
            ui.selectable_value(s, Source::Url, self.i18n.tr("Other Git server"));
        });
        if self.settings.source != before {
            self.settings.public = None;
            self.sync_error = None;
        }
        ui.add_space(8.0);
        match self.settings.source {
            Source::Url => {
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings.url)
                        .hint_text("git@git.example.com:me/journal.git")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8)),
                );
                ui.label(RichText::new(self.i18n.tr("Any Git server. Signs in with your SSH key or Git credentials.")).size(12.0).color(c.dim));
                ui.add_space(6.0);
                let ready = !busy && !self.settings.url.trim().is_empty();
                if ui.add_enabled(ready, egui::Button::new(self.i18n.tr("Connect"))).clicked() {
                    self.connect(self.settings.url.trim().to_owned(), None);
                }
            }
            Source::Service(service) => {
                let loaded = self.settings.repos.as_ref().filter(|(s, _)| *s == service).map(|(_, r)| r.clone());
                let Some(repos) = loaded else {
                    if !busy && self.sync_error.is_none() {
                        self.start("Loading repositories…", move |_| sync::repos(service).map(|r| Done::Repos(service, r)));
                    }
                    return;
                };
                if let Some(repo) = self.settings.public.clone() {
                    ui.label(RichText::new(self.i18n.tr("%1 is public: anyone could read your journal.").replace("%1", &repo.name)).color(c.red));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!busy, egui::Button::new(self.i18n.tr("Use anyway"))).clicked() {
                            self.connect(repo.url.clone(), repo.helper.clone());
                        }
                        if ui.button(self.i18n.tr("Cancel")).clicked() {
                            self.settings.public = None;
                        }
                    });
                    return;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings.filter)
                        .hint_text(self.i18n.tr("Filter repositories"))
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8)),
                );
                ui.add_space(4.0);
                let filter = self.settings.filter.to_lowercase();
                let shown: Vec<&Repo> = repos.iter().filter(|r| r.name.to_lowercase().contains(&filter)).collect();
                if shown.is_empty() {
                    ui.label(RichText::new(self.i18n.tr("No repositories")).color(c.dim));
                }
                let mut picked = None;
                egui::ScrollArea::vertical().id_salt("jot-repos").max_height(220.0).min_scrolled_height(220.0).show(ui, |ui| {
                    for repo in shown {
                        let (visibility, color) = if repo.private { (self.i18n.tr("private"), c.dim) } else { (self.i18n.tr("public"), c.red) };
                        let row = ui.add_enabled(
                            !busy,
                            egui::Button::new(RichText::new(&repo.name).color(c.text))
                                .right_text(RichText::new(visibility).size(12.0).color(color))
                                .frame(false)
                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                        );
                        if row.clicked() {
                            picked = Some(repo.clone());
                        }
                    }
                });
                match picked {
                    Some(repo) if repo.private => self.connect(repo.url, repo.helper),
                    Some(repo) => self.settings.public = Some(repo),
                    None => {}
                }
            }
        }
    }
}

impl eframe::App for JotApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.keys(&ctx);
        let c = self.theme.colors.clone();

        egui::Panel::left("jot-days")
            .exact_size(300.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(c.panel).inner_margin(Margin::same(14)))
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(Frame::new().fill(c.background)).show(ui, |ui| self.editor(ui));

        self.toast(&ctx);
        self.help(&ctx);
        self.settings_dialog(&ctx);
    }

    fn on_exit(&mut self) {
        self.save();
        // Hand the last words to the repository, waiting five seconds at most.
        let deadline = Instant::now() + Duration::from_secs(5);
        if let Some((_, rx)) = self.job.take() {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(Done::Disconnected)) => self.remote = None,
                Ok(_) => {}
                // Still running: never start a second git beside it.
                Err(_) => return,
            }
        }
        if self.remote.is_some() && self.unsynced {
            let (tx, rx) = mpsc::channel();
            let dir = self.dir.clone();
            std::thread::spawn(move || {
                let _ = tx.send(sync::sync(&dir));
            });
            let _ = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        }
    }
}

// ---- Helpers ---------------------------------------------------------------

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

fn char_to_byte(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(b, _)| b)
}

fn elide(ui: &egui::Ui, text: &str, font: FontId, width: f32) -> String {
    let fits = |s: &str| ui.ctx().fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x) <= width;
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if fits(&candidate) { lo = mid } else { hi = mid - 1 }
    }
    chars[..lo].iter().collect::<String>().trim_end().to_owned() + "…"
}

/// Loads the system's sans faces for bold and italic Markdown, and its
/// monospace face for code. egui's own font has no bold, so without these
/// bold text falls back to the regular face (still colored as strong).
fn install_fonts(ctx: &egui::Context) -> bool {
    let find = |pattern: &str| -> Option<Vec<u8>> {
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output().ok()?;
        let path = String::from_utf8(out.stdout).ok()?;
        std::fs::read(path.trim()).ok()
    };
    let mut fonts = FontDefinitions::default();
    let proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut add = |name: &str, pattern: &str| -> bool {
        match find(pattern) {
            Some(bytes) => {
                fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
                true
            }
            None => false,
        }
    };
    let regular = add("sys-regular", "sans-serif");
    let bold = add("sys-bold", "sans-serif:weight=bold");
    let italic = add("sys-italic", "sans-serif:slant=italic");
    let bold_italic = add("sys-bold-italic", "sans-serif:weight=bold:slant=italic");
    let mono = add("sys-mono", "monospace");

    let chain = |first: Option<&str>| -> Vec<String> {
        first.map(String::from).into_iter().chain(proportional.iter().cloned()).collect()
    };
    if regular {
        fonts.families.insert(FontFamily::Proportional, chain(Some("sys-regular")));
    }
    let regular_name = regular.then_some("sys-regular");
    fonts.families.insert(FontFamily::Name(BOLD.into()), chain(if bold { Some("sys-bold") } else { regular_name }));
    fonts.families.insert(FontFamily::Name(ITALIC.into()), chain(if italic { Some("sys-italic") } else { regular_name }));
    fonts.families.insert(
        FontFamily::Name(BOLD_ITALIC.into()),
        chain(if bold_italic { Some("sys-bold-italic") } else if bold { Some("sys-bold") } else { regular_name }),
    );
    if mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "sys-mono".into());
    }
    ctx.set_fonts(fonts);
    italic
}

fn apply_style(ctx: &egui::Context, c: &Colors, radius: f32) {
    let mut visuals = if c.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let small = CornerRadius::same(radius.min(6.0) as u8);
    visuals.panel_fill = c.panel;
    visuals.window_fill = c.raised;
    visuals.extreme_bg_color = c.background;
    visuals.faint_bg_color = c.raised;
    visuals.code_bg_color = c.raised;
    visuals.text_edit_bg_color = Some(c.background);
    visuals.hyperlink_color = c.accent;
    visuals.selection.bg_fill = c.accent.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, c.strong);
    visuals.text_cursor.stroke = Stroke::new(2.0, c.accent);
    visuals.window_corner_radius = CornerRadius::same(radius as u8);
    visuals.menu_corner_radius = small;
    visuals.window_stroke = Stroke::new(1.0, c.muted);
    visuals.popup_shadow = egui::Shadow::NONE;
    visuals.window_shadow = egui::Shadow::NONE;
    let w = &mut visuals.widgets;
    for (state, fill, fg) in [
        (&mut w.noninteractive, c.panel, c.text),
        (&mut w.inactive, c.raised, c.text),
        (&mut w.hovered, c.selection, c.strong),
        (&mut w.active, c.selection, c.strong),
        (&mut w.open, c.selection, c.strong),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.fg_stroke = Stroke::new(1.0, fg);
        state.corner_radius = small;
        state.expansion = 0.0;
    }
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.muted);
    w.inactive.bg_stroke = Stroke::new(1.0, c.muted.gamma_multiply(0.7));
    w.hovered.bg_stroke = Stroke::new(1.0, c.muted);
    w.active.bg_stroke = Stroke::new(1.0, c.accent);

    ctx.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.text_styles.insert(TextStyle::Body, FontId::proportional(15.0));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(14.0));
        style.spacing.button_padding = Vec2::new(10.0, 5.0);
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    });
}

#[cfg(test)]
mod screenshots {
    //! Renders the real window offscreen with made-up entries. Run with
    //! `JOT_SHOTS=dir cargo test screenshots -- --ignored`; `JOT_LANG` and
    //! `JOT_THEME` (a theme folder) pick the language and palette.

    use super::*;
    use egui_kittest::Harness;

    fn write(dir: &std::path::Path, doc: impl Into<Doc>, text: &str) {
        let doc = doc.into();
        let month = dir.join(doc.date().format("%Y-%m").to_string());
        std::fs::create_dir_all(&month).unwrap();
        std::fs::write(month.join(journal::file_name(doc)), text).unwrap();
    }

    #[test]
    #[ignore]
    fn screenshots() {
        let Ok(out) = std::env::var("JOT_SHOTS") else { return };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Journal");
        std::fs::create_dir_all(&dir).unwrap();
        let today = Local::now().date_naive();
        write(&dir, today, "# A slow Sunday\n\nCoffee on the balcony, then a long walk along the river. The leaves are **almost gone** now.\n\n## Today\n- [x] call the bike shop\n- [x] water the plants\n- [ ] finish chapter 3 of *The Overstory*\n- [ ] plan dinner for Friday\n\n> Write what you see, not what you think you should see.\n\nIdea for the garden: a small `herb box` by the kitchen window. Seeds from [the market](https://example.com).\n");
        write(&dir, today - Days::days(1), "Groceries and errands\n- oat milk, lemons, basil\n- pick up the parcel\n");
        write(&dir, today - Days::days(3), "## Book ideas\nA lighthouse keeper who collects lost letters.\n");
        write(&dir, today - Days::days(6), "Rainy. Fixed the squeaky rear brake.\n");
        write(&dir, today - Days::days(9), "# Weekend trip\nPack the tent and the small stove.\n");
        write(&dir, today - Days::days(34), "Podcast notes: interviews feel better at 30 minutes.\n");
        let noon = |d: NaiveDate, h, m| Doc::Note(d.and_hms_opt(h, m, 0).unwrap());
        write(&dir, noon(today, 9, 15), "# Groceries\n- oat milk\n- lemons\n- basil\n");
        write(&dir, noon(today - Days::days(2), 18, 40), "# Talk outline\n1. Why plain files\n2. Sync with git\n3. Questions\n");
        write(&dir, noon(today - Days::days(12), 7, 5), "# Gift ideas\n- a good pen\n- the lighthouse book\n");

        let language = tmp.path().join("language");
        std::fs::write(&language, std::env::var("JOT_LANG").unwrap_or_else(|_| "en".into())).unwrap();
        let theme_dir = std::env::var("JOT_THEME").map(PathBuf::from).unwrap_or_else(|_| tmp.path().join("no-theme"));

        let mut harness = Harness::builder().with_size(Vec2::new(1040.0, 720.0)).build_eframe(|cc| {
            JotApp::new(cc, dir.clone(), None, Some(theme_dir.clone())).with_language(language.clone())
        });
        let shot = |harness: &mut Harness<'_, JotApp>, name: &str| {
            harness.run_steps(4);
            harness.render().unwrap().save(out.join(format!("{name}.png"))).unwrap();
        };
        shot(&mut harness, "main");

        // Leave the editor, browse down two entries.
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        harness.key_press(Key::J);
        harness.run_steps(2);
        harness.key_press(Key::J);
        shot(&mut harness, "browse");
        assert_eq!(harness.state().day, today - Days::days(3));

        // Right click on "Yesterday" in the list opens its menu.
        let at = egui::pos2(150.0, 478.0);
        harness.event(Event::PointerMoved(at));
        harness.run_steps(1);
        for pressed in [true, false] {
            harness.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            harness.run_steps(1);
        }
        shot(&mut harness, "menu");
        harness.key_press(Key::Escape);
        harness.run_steps(2);

        harness.event(Event::Text("?".into()));
        shot(&mut harness, "help");
        harness.key_press(Key::Escape);
        harness.run_steps(2);

        // Delete the selected day from the keyboard; the toast offers undo.
        harness.key_press(Key::Delete);
        shot(&mut harness, "deleted");
        assert!(!harness.state().journal.as_ref().unwrap().has(today - Days::days(3)));
        harness.key_press(Key::U);
        harness.run_steps(3);
        assert!(harness.state().journal.as_ref().unwrap().has(today - Days::days(3)));

        // Notes: the tab opens the newest one; Ctrl+N starts another.
        let ctx = harness.ctx.clone();
        harness.state_mut().show_notes(&ctx);
        shot(&mut harness, "notes");
        assert_eq!(harness.state().note, Some(today.and_hms_opt(9, 15, 0).unwrap()));
        harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
        harness.event(Event::Text("Call the plumber".into()));
        harness.run_steps(2);
        harness.state_mut().save();
        shot(&mut harness, "note-new");
        assert_eq!(harness.state().journal.as_ref().unwrap().notes("plumber").len(), 1);
        harness.state_mut().go_to(&ctx, today);
        harness.run_steps(2);

        // Another computer's lines land on disk while typing: both stay.
        let file = harness.state().journal.as_ref().unwrap().path(today);
        let on_disk = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("{on_disk}From the laptop.\n")).unwrap();
        harness.state_mut().buffer.push_str("Typed here.\n");
        harness.state_mut().dirty = true;
        harness.state_mut().save();
        let merged = std::fs::read_to_string(&file).unwrap();
        assert!(merged.contains("From the laptop.") && merged.contains("Typed here.") && merged.contains("A slow Sunday"), "{merged}");

        // Settings: a made-up repository list (no gh or glab is run), the
        // public-repo warning, then a real connect to a local bare repository.
        let repo = |name: &str, private| Repo { name: name.into(), url: String::new(), private, helper: None };
        harness.state_mut().settings.repos =
            Some((Service::GitHub, vec![repo("me/journal", true), repo("me/notes", true), repo("me/dotfiles", false)]));
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
        shot(&mut harness, "settings");
        assert!(harness.state().settings.open);
        harness.state_mut().settings.public = Some(repo("me/dotfiles", false));
        shot(&mut harness, "settings-public");
        harness.state_mut().settings.public = None;

        let remote = tmp.path().join("remote.git");
        assert!(std::process::Command::new("git").args(["init", "--quiet", "--bare"]).arg(&remote).status().unwrap().success());
        harness.state_mut().settings.source = Source::Url;
        harness.state_mut().settings.url = remote.display().to_string();
        shot(&mut harness, "settings-url");
        let url = harness.state().settings.url.clone();
        harness.state_mut().connect(url, None);
        for _ in 0..200 {
            harness.run_steps(1);
            if harness.state().job.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(harness.state().sync_error, None);
        assert!(harness.state().remote.is_some());
        shot(&mut harness, "settings-synced");
    }
}
