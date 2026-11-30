//! The window: a calendar and the list of days on the left, the day's entry
//! on the right, all driven from the keyboard.

use crate::i18n::I18n;
use crate::journal::{self, Journal};
use crate::markdown::{self, BOLD, BOLD_ITALIC, ITALIC};
use crate::theme::{Colors, Theme};
use chrono::{Datelike, Duration as Days, Local, NaiveDate};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, FontData, FontDefinitions, FontFamily, FontId, Frame, Id, Key,
    Layout, Margin, Modifiers, RichText, Sense, Stroke, TextStyle, Vec2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SAVE_AFTER: Duration = Duration::from_millis(600);
const BODY: f32 = 16.0;

/// A deleted entry kept for a while so the toast can bring it back.
struct Deleted {
    date: NaiveDate,
    text: String,
    at: Instant,
}

pub struct JotApp {
    journal: Option<Journal>,
    dir: PathBuf,
    theme: Theme,
    i18n: I18n,
    today: NaiveDate,
    day: NaiveDate,
    buffer: String,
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
        let mut app = Self {
            buffer: journal.as_ref().map(|j| j.text(day).to_owned()).unwrap_or_default(),
            journal,
            dir,
            theme: Theme::new(theme_dir),
            i18n: I18n::new(None),
            today,
            day,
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
            remove: |path| trash::delete(path).map_err(std::io::Error::other),
        };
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
        let Some(journal) = self.journal.as_mut() else { return };
        match journal.save(self.day, &self.buffer) {
            Ok(()) => {
                self.dirty = false;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(
                    self.i18n.tr("Couldn't save %1: %2").replace("%1", &journal.path(self.day).display().to_string()).replace("%2", &e.to_string()),
                );
            }
        }
    }

    /// Shows another day, saving the current one first.
    fn go_to(&mut self, ctx: &egui::Context, date: NaiveDate) {
        if date == self.day {
            return;
        }
        self.save();
        self.day = date;
        self.buffer = self.journal.as_ref().map(|j| j.text(date).to_owned()).unwrap_or_default();
        self.dirty = false;
        self.month = first_of_month(date);
        self.reveal = true;
        self.place_cursor(ctx, usize::MAX);
    }

    /// Moves to the next day with an entry in the list's order: up is newer.
    fn step_entry(&mut self, ctx: &egui::Context, up: bool) {
        let list = self.visible_days();
        if list.is_empty() {
            return;
        }
        let index = list.iter().position(|d| *d == self.day);
        let next = match index {
            Some(i) if up => i.saturating_sub(1),
            Some(i) => (i + 1).min(list.len() - 1),
            // Not in the list: pick the nearest in the direction asked.
            None => list.iter().position(|d| if up { *d > self.day } else { *d < self.day }).map_or(0, |i| {
                if up { list.iter().rposition(|d| *d > self.day).unwrap_or(i) } else { i }
            }),
        };
        self.go_to(ctx, list[next]);
    }

    /// The days the list shows: search results, or every entry plus today.
    fn visible_days(&self) -> Vec<NaiveDate> {
        let Some(journal) = self.journal.as_ref() else { return vec![] };
        let mut days = journal.search(&self.search);
        if self.search.trim().is_empty() && !days.contains(&self.today) {
            let at = days.iter().position(|d| *d < self.today).unwrap_or(days.len());
            days.insert(at, self.today);
        }
        days
    }

    fn delete(&mut self, ctx: &egui::Context, date: NaiveDate) {
        if date == self.day {
            self.save();
        }
        let Some(journal) = self.journal.as_mut() else { return };
        let text = journal.text(date).to_owned();
        if text.is_empty() {
            return;
        }
        if let Err(e) = journal.remove_with(date, self.remove) {
            self.error = Some(
                self.i18n.tr("Couldn't move %1 to the trash: %2").replace("%1", &journal.path(date).display().to_string()).replace("%2", &e.to_string()),
            );
            return;
        }
        self.deleted = Some(Deleted { date, text, at: Instant::now() });
        if date == self.day {
            self.buffer.clear();
            self.dirty = false;
            self.place_cursor(ctx, 0);
        }
    }

    fn undo_delete(&mut self, ctx: &egui::Context) {
        let Some(deleted) = self.deleted.take() else { return };
        if let Some(journal) = self.journal.as_mut() {
            if let Err(e) = journal.save(deleted.date, &deleted.text) {
                self.error = Some(e.to_string());
                return;
            }
        }
        if deleted.date == self.day {
            self.day = deleted.date.pred_opt().unwrap_or(deleted.date);
        }
        self.go_to(ctx, deleted.date);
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
            if self.day == self.today && self.buffer.trim().is_empty() {
                self.day = today;
                self.month = first_of_month(today);
            }
            self.today = today;
        }

        if self.dirty && self.last_edit.elapsed() >= SAVE_AFTER {
            self.save();
        }
        if self.last_scan.elapsed() >= Duration::from_secs(1) {
            self.last_scan = Instant::now();
            if let Some(journal) = self.journal.as_mut() {
                // Unsaved typing wins over the disk; it is written at the next pause.
                let reload = journal.rescan().is_ok_and(|changed| changed.contains(&self.day)) && !self.dirty;
                if reload {
                    self.buffer = journal.text(self.day).to_owned();
                    let cursor = self.cursor(ctx);
                    self.place_cursor(ctx, cursor.unwrap_or(usize::MAX));
                }
            }
        }
        if self.deleted.as_ref().is_some_and(|d| d.at.elapsed() > Duration::from_secs(10)) {
            self.deleted = None;
        }

        let title = match journal::title(&self.buffer) {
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
        ctx.request_repaint_after(if self.dirty { Duration::from_millis(200) } else { Duration::from_secs(1) });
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
            self.delete(ctx, self.day);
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
            if let Some(first) = self.visible_days().first().copied() {
                self.go_to(ctx, first);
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
            self.delete(ctx, self.day);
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

        let search = egui::TextEdit::singleline(&mut self.search)
            .id(self.search_id)
            .hint_text(self.i18n.tr("Search"))
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 8));
        ui.add(search);
        ui.add_space(14.0);

        if self.search.trim().is_empty() {
            self.calendar(ui, &ctx);
            ui.add_space(14.0);
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, c.muted.gamma_multiply(0.6)));
            ui.add_space(10.0);
        }

        let days = self.visible_days();
        if days.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(self.i18n.tr("No matching entries")).color(c.dim)));
            return;
        }

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut month = None;
            for date in days {
                let first = first_of_month(date);
                if month != Some(first) {
                    month = Some(first);
                    ui.add_space(6.0);
                    ui.label(RichText::new(self.i18n.date(date, "%B %Y").to_uppercase()).size(11.0).color(c.dim));
                    ui.add_space(4.0);
                }
                self.day_row(ui, &ctx, date);
            }
        });
    }

    fn day_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, date: NaiveDate) {
        let c = self.theme.colors.clone();
        let selected = date == self.day;
        let text = if selected { self.buffer.clone() } else { self.journal.as_ref().map(|j| j.text(date).to_owned()).unwrap_or_default() };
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

        let label = if date == self.today {
            self.i18n.tr("Today")
        } else if Some(date) == self.today.pred_opt() {
            self.i18n.tr("Yesterday")
        } else {
            self.i18n.date(date, "%a %-d")
        };
        let bold = FontId::new(14.0, FontFamily::Name(BOLD.into()));
        painter.text(rect.min + Vec2::new(14.0, 9.0), Align2::LEFT_TOP, &label, bold, if date == self.today { c.accent } else { c.strong });
        let preview = if has_entry { title } else { self.i18n.tr("Nothing written yet") };
        let preview = elide(ui, &preview, FontId::proportional(13.0), width - 28.0);
        painter.text(rect.min + Vec2::new(14.0, 29.0), Align2::LEFT_TOP, preview, FontId::proportional(13.0), if has_entry { c.text } else { c.dim });

        if response.clicked() {
            self.go_to(ctx, date);
            ctx.memory_mut(|m| m.request_focus(self.editor_id));
        }
        response.context_menu(|ui| {
            ui.set_min_width(180.0);
            if ui.button(self.i18n.tr("Open")).clicked() {
                self.go_to(ctx, date);
                ctx.memory_mut(|m| m.request_focus(self.editor_id));
                ui.close();
            }
            let trash = ui.add_enabled(has_entry, egui::Button::new(RichText::new(self.i18n.tr("Move to trash")).color(c.red)));
            if trash.clicked() {
                self.delete(ctx, date);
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
                    let has = self.journal.as_ref().is_some_and(|j| j.has(date)) || (date == self.day && !self.buffer.trim().is_empty());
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
                                self.delete(ctx, date);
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
                ui.vertical(|ui| {
                    let heading = self.i18n.day_name(self.day, self.today);
                    ui.label(RichText::new(heading).size(26.0).family(FontFamily::Name(BOLD.into())).color(c.strong));
                    let year = if self.day.year() == self.today.year() { "%A, %B %-d" } else { "%A, %B %-d, %Y" };
                    let full = self.i18n.date(self.day, year);
                    if full != self.i18n.day_name(self.day, self.today) {
                        ui.label(RichText::new(full).size(13.0).color(c.dim));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
                        .hint_text(RichText::new(self.i18n.tr("What's on your mind today?")).size(BODY).color(c.dim))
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
                    ui.label(RichText::new(left).size(12.0).color(c.dim));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(self.i18n.tr("? for shortcuts")).size(12.0).color(c.dim));
                        ui.add_space(12.0);
                        let status = if self.dirty { self.i18n.tr("Saving…") } else { self.i18n.tr("Saved") };
                        ui.label(RichText::new(status).size(12.0).color(c.dim));
                    });
                });
            });
        });
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some(deleted) = &self.deleted else { return };
        let c = self.theme.colors.clone();
        let message = self.i18n.tr("Entry from %1 moved to the trash").replace("%1", &self.i18n.day_name(deleted.date, self.today));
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
    }

    fn on_exit(&mut self) {
        self.save();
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

    fn write(dir: &std::path::Path, date: NaiveDate, text: &str) {
        std::fs::write(dir.join(journal::file_name(date)), text).unwrap();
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
    }
}
