//! Jot — a daily Markdown journal and notes in plain files.

mod app;
mod cli;
mod i18n;
mod journal;
mod markdown;
mod sync;
mod theme;

use eframe::egui;

fn main() {
    let args = match cli::Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("jot: {message}");
            std::process::exit(1);
        }
    };
    if args.is_command() {
        std::process::exit(cli::run(args));
    }

    let start_day = args.words.get(1).cloned();
    let dir = args.dir.unwrap_or_else(journal::Journal::default_dir);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Jot")
            // Matches the window to jot.desktop, so the compositor (Wayland
            // app_id) and the launcher pick up the installed icon.
            .with_app_id("jot")
            .with_inner_size([1040.0, 720.0])
            .with_min_inner_size([680.0, 440.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "jot",
        options,
        Box::new(move |cc| Ok(Box::new(app::JotApp::new(cc, dir, start_day.as_deref(), None)))),
    );
    if let Err(error) = result {
        eprintln!("jot: {error}");
        std::process::exit(1);
    }
}
