#![windows_subsystem = "windows"]

mod menu;
mod schedule;
mod settings;
mod switch;
mod tray;

fn main() {
    if std::env::args().any(|a| a == "--settings") {
        return; // settings panel: added in the panel task
    }
    tray::run();
}
