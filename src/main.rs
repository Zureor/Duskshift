#![windows_subsystem = "windows"]

mod menu;
mod panel;
mod power;
mod schedule;
mod settings;
mod switch;
mod tray;

fn main() {
    if std::env::args().any(|a| a == "--settings") {
        return panel::run();
    }
    tray::run();
}
