//! Follows the Omarchy theme live: its palette from
//! `~/.local/state/omarchy/current/theme/colors.toml`, and Hyprland's window
//! rounding for corners. A theme switch replaces files and symlinks, so the
//! file is simply re-read once a second rather than watched.

use eframe::egui::Color32;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Colors {
    pub dark: bool,
    pub accent: Color32,
    pub background: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub selection: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub dim: Color32,
    pub muted: Color32,
    pub red: Color32,
}

impl Default for Colors {
    /// Without Omarchy: a plain dark look with Omarchy's default yellow.
    fn default() -> Self {
        Self {
            dark: true,
            accent: hex("#FFD60A").unwrap(),
            background: hex("#0e0e10").unwrap(),
            panel: hex("#131316").unwrap(),
            raised: hex("#1c1c22").unwrap(),
            selection: hex("#2a2a31").unwrap(),
            text: hex("#d6d6dc").unwrap(),
            strong: hex("#f2f2f5").unwrap(),
            dim: hex("#6e6e77").unwrap(),
            muted: hex("#3a3a42").unwrap(),
            red: hex("#ff6b6b").unwrap(),
        }
    }
}

impl Colors {
    /// Reads the keys Omarchy themes define; anything missing keeps the
    /// fallback, so a partial or odd theme still gives a usable window.
    pub fn parse(toml: &str) -> Self {
        let mut c = Self::default();
        let mut mode_light = false;
        for line in toml.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim();
            let value = value.trim().trim_matches(|ch| ch == '"' || ch == '\'');
            if key == "mode" {
                mode_light = value == "light";
                continue;
            }
            let Some(color) = hex(value) else { continue };
            match key {
                "accent" => c.accent = color,
                "darker_background" => c.background = color,
                "background" => c.panel = color,
                "lighter_background" => c.raised = color,
                "selection" => c.selection = color,
                "foreground" => c.text = color,
                "bright_foreground" => c.strong = color,
                "dark_foreground" => c.dim = color,
                "muted" => c.muted = color,
                "red" => c.red = color,
                _ => {}
            }
        }
        c.dark = !mode_light;
        c
    }

    /// Black or white, whichever reads on the accent (WCAG relative luminance).
    pub fn on_accent(&self) -> Color32 {
        let linear = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let a = self.accent;
        let l = 0.2126 * linear(a.r()) + 0.7152 * linear(a.g()) + 0.0722 * linear(a.b());
        if l > 0.179 { Color32::BLACK } else { Color32::WHITE }
    }
}

pub fn hex(value: &str) -> Option<Color32> {
    let v = value.strip_prefix('#')?;
    if v.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(v, 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

pub struct Theme {
    path: PathBuf,
    raw: Option<String>,
    pub colors: Colors,
    radius: Arc<AtomicI32>,
    checked: Instant,
}

impl Theme {
    pub fn new(theme_dir: Option<PathBuf>) -> Self {
        let follow_hyprland = theme_dir.is_none();
        let dir = theme_dir.unwrap_or_else(|| crate::journal::home().join(".local/state/omarchy/current/theme"));
        let radius = Arc::new(AtomicI32::new(0));
        // Corners follow Hyprland's effective rounding, which themes and
        // personal overrides can both set, so ask hyprctl rather than reading
        // its config. Without Hyprland the corners stay sharp, like Omarchy's
        // default.
        if follow_hyprland && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            let radius = radius.clone();
            std::thread::spawn(move || loop {
                if let Some(value) = hyprland_rounding() {
                    radius.store(value, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_secs(2));
            });
        }
        let mut theme = Self {
            path: dir.join("colors.toml"),
            raw: None,
            colors: Colors::default(),
            radius,
            checked: Instant::now() - Duration::from_secs(10),
        };
        theme.refresh();
        theme
    }

    pub fn radius(&self) -> f32 {
        self.radius.load(Ordering::Relaxed).clamp(0, 24) as f32
    }

    /// Re-reads the palette at most once a second; true when it changed.
    pub fn refresh(&mut self) -> bool {
        if self.checked.elapsed() < Duration::from_secs(1) {
            return false;
        }
        self.checked = Instant::now();
        let raw = std::fs::read_to_string(&self.path).ok();
        if raw == self.raw {
            return false;
        }
        self.colors = raw.as_deref().map(Colors::parse).unwrap_or_default();
        self.raw = raw;
        true
    }
}

fn hyprland_rounding() -> Option<i32> {
    let out = Command::new("hyprctl").args(["-j", "getoption", "decoration:rounding"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    json.get("int")?.as_i64().map(|v| v as i32).filter(|v| *v >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_without_omarchy() {
        let tmp = tempfile::tempdir().unwrap();
        let theme = Theme::new(Some(tmp.path().to_path_buf()));
        assert_eq!(theme.colors, Colors::default());
        assert_eq!(theme.colors.on_accent(), Color32::BLACK);
        assert_eq!(theme.radius(), 0.0);
    }

    #[test]
    fn reads_the_palette() {
        let c = Colors::parse("mode = \"light\"\naccent = \"#112233\"\nforeground = '#445566'\nbogus = \"#zzzzzz\"\n");
        assert!(!c.dark);
        assert_eq!(c.accent, Color32::from_rgb(0x11, 0x22, 0x33));
        assert_eq!(c.text, Color32::from_rgb(0x44, 0x55, 0x66));
        assert_eq!(c.panel, Colors::default().panel);
        assert_eq!(c.on_accent(), Color32::WHITE);
    }

    #[test]
    fn notices_a_theme_switch() {
        let tmp = tempfile::tempdir().unwrap();
        let mut theme = Theme::new(Some(tmp.path().to_path_buf()));
        std::fs::write(tmp.path().join("colors.toml"), "accent = \"#7aa2f7\"\n").unwrap();
        theme.checked = Instant::now() - Duration::from_secs(5);
        assert!(theme.refresh());
        assert_eq!(theme.colors.accent, Color32::from_rgb(0x7a, 0xa2, 0xf7));
    }
}
