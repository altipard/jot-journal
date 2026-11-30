//! Live Markdown formatting for the editor. The text stays exactly as typed:
//! headings grow, emphasis turns bold or italic, tasks, quotes, code, and
//! links take their colors, and the marks themselves stay visible but dim,
//! so the cursor never jumps over hidden characters.

use eframe::egui::{
    Color32, FontFamily, FontId, Stroke,
    text::{LayoutJob, TextFormat},
};

pub const BOLD: &str = "jot-bold";
pub const ITALIC: &str = "jot-italic";
pub const BOLD_ITALIC: &str = "jot-bold-italic";

#[derive(Clone, Debug)]
pub struct Palette {
    pub text: Color32,
    pub strong: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub code: Color32,
    pub code_bg: Color32,
    pub quote: Color32,
    /// Whether real italic faces were loaded; without them egui slants the
    /// regular face instead.
    pub real_italics: bool,
}

#[derive(Clone, Copy)]
struct Look {
    size: f32,
    bold: bool,
    italic: bool,
    mono: bool,
    strike: bool,
    underline: bool,
    color: Color32,
    background: Color32,
}

impl Look {
    fn dim(self, p: &Palette) -> Self {
        Self { color: p.dim, underline: false, strike: false, ..self }
    }
}

/// Lays out the whole text with Markdown styling. `size` is the body size.
pub fn layout(text: &str, palette: &Palette, size: f32, wrap_width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    let p = palette;
    let base = Look {
        size,
        bold: false,
        italic: false,
        mono: false,
        strike: false,
        underline: false,
        color: p.text,
        background: Color32::TRANSPARENT,
    };

    let mut in_code = false;
    for raw in text.split_inclusive('\n') {
        let (line, newline) = match raw.strip_suffix('\n') {
            Some(line) => (line, "\n"),
            None => (raw, ""),
        };
        let trimmed = line.trim_start();

        if in_code || trimmed.starts_with("```") {
            if trimmed.starts_with("```") {
                in_code = !in_code;
            }
            let code = Look { mono: true, color: p.code, background: p.code_bg, size: size * 0.9, ..base };
            push(&mut job, p, line, code);
            push(&mut job, p, newline, code);
            continue;
        }

        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let scale = [1.75, 1.45, 1.25, 1.1, 1.0, 1.0][hashes - 1];
            let heading = Look { size: size * scale, bold: true, color: p.strong, ..base };
            let marker_end = line.len() - trimmed.len() + hashes + 1;
            push(&mut job, p, &line[..marker_end], heading.dim(p));
            inline(&mut job, p, &line[marker_end..], heading);
            push(&mut job, p, newline, heading);
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("> ").or_else(|| (trimmed == ">").then_some("")) {
            let quote = Look { italic: true, color: p.quote, ..base };
            push(&mut job, p, &line[..line.len() - rest.len()], quote.dim(p));
            inline(&mut job, p, rest, quote);
            push(&mut job, p, newline, base);
            continue;
        }

        if is_rule(trimmed) {
            push(&mut job, p, line, base.dim(p));
            push(&mut job, p, newline, base);
            continue;
        }

        if let Some(marker) = list_marker(line) {
            let task_done = marker.ends_with("[x] ") || marker.ends_with("[X] ");
            push(&mut job, p, marker, Look { color: p.accent, bold: true, ..base });
            let rest = &line[marker.len()..];
            if task_done {
                inline(&mut job, p, rest, Look { strike: true, color: p.dim, ..base });
            } else {
                inline(&mut job, p, rest, base);
            }
            push(&mut job, p, newline, base);
            continue;
        }

        inline(&mut job, p, line, base);
        push(&mut job, p, newline, base);
    }
    job
}

/// Emphasis, code, strikethrough, and links within one line.
fn inline(job: &mut LayoutJob, p: &Palette, s: &str, look: Look) {
    let b = s.as_bytes();
    let mut plain = 0;
    let mut i = 0;
    // Every marker is ASCII, so slicing at these byte positions always lands
    // on character boundaries.
    while i < b.len() {
        let rest = &s[i..];
        let span: Option<(usize, usize, usize, Look)> = if b[i] == b'`' {
            // (marker length, content end, closing marker length, look)
            s[i + 1..].find('`').filter(|n| *n > 0).map(|n| {
                (1, i + 1 + n, 1, Look { mono: true, color: p.code, background: p.code_bg, ..look })
            })
        } else if rest.starts_with("**") || rest.starts_with("__") {
            let marker = &rest[..2];
            s[i + 2..].find(marker).filter(|n| *n > 0).map(|n| (2, i + 2 + n, 2, Look { bold: true, color: p.strong, ..look }))
        } else if rest.starts_with("~~") {
            s[i + 2..].find("~~").filter(|n| *n > 0).map(|n| (2, i + 2 + n, 2, Look { strike: true, ..look }))
        } else if (b[i] == b'*' || b[i] == b'_')
            && b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace())
            && (b[i] == b'*' || i == 0 || !b[i - 1].is_ascii_alphanumeric())
        {
            let marker = b[i] as char;
            s[i + 1..]
                .find(marker)
                .filter(|n| *n > 0 && !b[i + *n].is_ascii_whitespace())
                .map(|n| (1, i + 1 + n, 1, Look { italic: true, ..look }))
        } else if b[i] == b'[' {
            link(s, i).map(|(text_end, close)| (1, text_end, close - text_end, Look { color: p.accent, ..look }))
        } else {
            None
        };

        let Some((open, end, close, inner)) = span else {
            // Step a whole character, so `i` always sits on a boundary.
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        push(job, p, &s[plain..i], look);
        push(job, p, &s[i..i + open], look.dim(p));
        if inner.mono {
            push(job, p, &s[i + open..end], inner);
        } else {
            inline(job, p, &s[i + open..end], inner);
        }
        push(job, p, &s[end..end + close], look.dim(p));
        i = end + close;
        plain = i;
    }
    push(job, p, &s[plain..], look);
}

/// For `[text](url)` starting at `start`, the end of the text and the end of
/// the whole link.
fn link(s: &str, start: usize) -> Option<(usize, usize)> {
    let text_end = start + 1 + s[start + 1..].find("](")?;
    if text_end == start + 1 {
        return None;
    }
    let close = text_end + 2 + s[text_end + 2..].find(')')?;
    Some((text_end, close + 1))
}

fn push(job: &mut LayoutJob, p: &Palette, text: &str, look: Look) {
    if text.is_empty() {
        return;
    }
    let family = match (look.mono, look.bold, look.italic && p.real_italics) {
        (true, _, _) => FontFamily::Monospace,
        (false, true, true) => FontFamily::Name(BOLD_ITALIC.into()),
        (false, true, false) => FontFamily::Name(BOLD.into()),
        (false, false, true) => FontFamily::Name(ITALIC.into()),
        (false, false, false) => FontFamily::Proportional,
    };
    let format = TextFormat {
        font_id: FontId::new(look.size, family),
        color: look.color,
        background: look.background,
        italics: look.italic && !p.real_italics && !look.mono,
        underline: if look.underline { Stroke::new(1.0, look.color) } else { Stroke::NONE },
        strikethrough: if look.strike { Stroke::new(1.0, look.color) } else { Stroke::NONE },
        line_height: Some((look.size * 1.5).round()),
        ..Default::default()
    };
    job.append(text, 0.0, format);
}

fn is_rule(line: &str) -> bool {
    let line = line.trim_end();
    line.len() >= 3
        && ["-", "*", "_"].iter().any(|c| line.chars().all(|x| x.to_string() == *c))
}

/// The list or task marker at the start of a line, with its indentation:
/// `"  - "`, `"- [ ] "`, `"3. "`.
pub fn list_marker(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent..];
    let bullet = if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
        2
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && digits < 10 && rest[digits..].starts_with(". ") {
            digits + 2
        } else {
            return None;
        }
    };
    let after = &rest[bullet..];
    let task = ["[ ] ", "[x] ", "[X] "].iter().any(|t| after.starts_with(t));
    Some(&line[..indent + bullet + if task { 4 } else { 0 }])
}

/// What Enter at the end of `line` should do in a list: carry the marker on
/// to the new line (numbered items count up, tasks start unchecked), or end
/// the list when the item was left empty.
#[derive(Debug, PartialEq)]
pub enum Continue {
    With(String),
    EndList,
}

pub fn continue_list(line: &str) -> Option<Continue> {
    let marker = list_marker(line)?;
    if line[marker.len()..].trim().is_empty() {
        return Some(Continue::EndList);
    }
    let indent = &marker[..marker.len() - marker.trim_start().len()];
    let core = marker.trim_start();
    let next = if let Some(n) = core.split(". ").next().and_then(|n| n.parse::<u64>().ok()).filter(|_| core.as_bytes()[0].is_ascii_digit()) {
        let task = if core.contains("] ") { "[ ] " } else { "" };
        format!("{indent}{}. {task}", n + 1)
    } else if core.len() > 2 {
        format!("{indent}{}[ ] ", &core[..2])
    } else {
        marker.to_owned()
    };
    Some(Continue::With(next))
}

/// Ctrl+Enter on a line: ticks or unticks a task, and turns any other line
/// into an open task.
pub fn toggle_task(line: &str) -> String {
    if let Some(marker) = list_marker(line) {
        let rest = &line[marker.len()..];
        if let Some(open) = marker.strip_suffix("[ ] ") {
            return format!("{open}[x] {rest}");
        }
        if let Some(done) = marker.strip_suffix("[x] ").or_else(|| marker.strip_suffix("[X] ")) {
            return format!("{done}[ ] {rest}");
        }
        return format!("{marker}[ ] {rest}");
    }
    let indent = line.len() - line.trim_start().len();
    format!("{}- [ ] {}", &line[..indent], &line[indent..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        Palette {
            text: Color32::from_gray(200),
            strong: Color32::WHITE,
            dim: Color32::from_gray(90),
            accent: Color32::from_rgb(255, 214, 10),
            code: Color32::from_gray(220),
            code_bg: Color32::from_gray(30),
            quote: Color32::from_gray(160),
            real_italics: true,
        }
    }

    fn sections(text: &str) -> Vec<(String, TextFormat)> {
        let job = layout(text, &palette(), 16.0, 500.0);
        assert_eq!(job.text, text, "layout must keep the text exactly");
        let mut covered = 0;
        job.sections
            .iter()
            .map(|s| {
                assert_eq!(s.byte_range.start.0, covered, "sections must cover every byte in order");
                covered = s.byte_range.end.0;
                (job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned(), s.format.clone())
            })
            .collect()
    }

    fn find<'a>(sections: &'a [(String, TextFormat)], text: &str) -> &'a TextFormat {
        &sections.iter().find(|(t, _)| t.trim_end_matches('\n') == text).unwrap_or_else(|| panic!("no section {text:?}: {:?}", sections.iter().map(|s| &s.0).collect::<Vec<_>>())).1
    }

    #[test]
    fn keeps_every_character() {
        for text in ["", "plain", "# H\n**b** *i* `c` ~~s~~ [l](u)\n- [x] done\n> q\n```\ncode\n```\n", "ünïcødé **fétt** ✓", "a*b*c_d_e", "**unclosed", "[x](", "1. one\n10. ten"] {
            sections(text);
        }
    }

    #[test]
    fn styles_headings_and_emphasis() {
        let s = sections("## Plans\nsome **bold** and *soft* and `code`");
        let heading = find(&s, "Plans");
        assert_eq!(heading.font_id.size, 16.0 * 1.45);
        assert_eq!(find(&s, "## ").color, palette().dim);
        assert_eq!(find(&s, "bold").font_id.family, FontFamily::Name(BOLD.into()));
        assert_eq!(find(&s, "soft").font_id.family, FontFamily::Name(ITALIC.into()));
        assert_eq!(find(&s, "code").font_id.family, FontFamily::Monospace);
        assert_eq!(find(&s, "**").color, palette().dim);
    }

    #[test]
    fn styles_tasks_quotes_and_links() {
        let s = sections("- [x] done\n- [ ] open\n> said\n[site](https://x.y)");
        assert_eq!(find(&s, "- [x] ").color, palette().accent);
        assert_ne!(find(&s, "done").strikethrough, Stroke::NONE);
        assert_eq!(find(&s, "open").strikethrough, Stroke::NONE);
        assert_eq!(find(&s, "said").color, palette().quote);
        assert_eq!(find(&s, "site").color, palette().accent);
        assert_eq!(find(&s, "](https://x.y)").color, palette().dim);
    }

    #[test]
    fn snake_case_is_not_italic() {
        let s = sections("my_var_name");
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn continues_lists() {
        assert_eq!(continue_list("- milk"), Some(Continue::With("- ".into())));
        assert_eq!(continue_list("  * milk"), Some(Continue::With("  * ".into())));
        assert_eq!(continue_list("- [x] milk"), Some(Continue::With("- [ ] ".into())));
        assert_eq!(continue_list("9. nine"), Some(Continue::With("10. ".into())));
        assert_eq!(continue_list("- "), Some(Continue::EndList));
        assert_eq!(continue_list("- [ ] "), Some(Continue::EndList));
        assert_eq!(continue_list("plain"), None);
    }

    #[test]
    fn toggles_tasks() {
        assert_eq!(toggle_task("- [ ] call"), "- [x] call");
        assert_eq!(toggle_task("- [x] call"), "- [ ] call");
        assert_eq!(toggle_task("- call"), "- [ ] call");
        assert_eq!(toggle_task("  call"), "  - [ ] call");
    }
}
