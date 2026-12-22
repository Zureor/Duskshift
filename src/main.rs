#![windows_subsystem = "windows"]

mod menu;
mod panel;
mod power;
mod schedule;
mod settings;
mod switch;
mod tray;
mod update;

fn main() {
    if std::env::args().any(|a| a == "--settings") {
        return panel::run();
    }
    if std::env::args().any(|a| a == "--restore-on-the-go") {
        return restore_on_the_go(); // used by the uninstaller
    }
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == switch::FADE_ARG) {
        if let Some(path) = args.next() {
            switch::fade(path.as_ref()); // used by the tray, so a crash in there can't take it down
        }
        return;
    }
    tray::run();
}

/// Puts back what On the go changed, and turns it off. Does nothing if it saved nothing.
fn restore_on_the_go() {
    let path = settings::default_path();
    let (s, _) = settings::load(&path);
    if let Some(saved) = &s.on_the_go.saved {
        let done = power::restore(saved);
        let _ = settings::edit(&path, &s, |s| {
            s.on_the_go.active = false;
            if done {
                s.on_the_go.saved = None; // else a later DuskShift start finishes the job
            }
        });
    }
}
