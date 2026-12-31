//! Shows the settings window with a pretend keyboard light, to try the design.
//! It never touches the real light, and forgets your changes when you close it.
//!
//! Run it with:  cargo run --example preview
//! Add words to change how it starts: night, day, bright, off, paused, staying-on,
//! staying-off, trouble, unsupported. With "tray" it goes away when you click elsewhere.
//! The word "menu" shows the tray menu instead, and "install", "remove" and
//! "problem" show those windows. Their buttons do nothing here.
//! For example:  cargo run --example preview night bright

use keylight::dialog::{self, Mood};
use keylight::install::{self, Answer};
use keylight::logic::{Contact, Level, Mode};
use keylight::settings::Settings;
use keylight::settings_window::{self, Action};
use keylight::tray_menu;
use keylight::view::Model;
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, IsWindow, TranslateMessage, MSG,
};

fn main() -> windows::core::Result<()> {
    // `any` checks whether at least one of the words matches.
    let asked_for = |wanted: &str| std::env::args().any(|word| word == wanted);
    let mut settings = Settings::default();
    if asked_for("bright") {
        settings.brightness = Level::Bright;
    }
    if asked_for("night") || asked_for("day") {
        settings.night = Some(asked_for("night"));
    }
    let light = if asked_for("off") {
        Level::Off
    } else {
        settings.brightness
    };
    let start_mode = if asked_for("paused") {
        Mode::Paused
    } else if asked_for("staying-on") {
        Mode::ManualOn
    } else if asked_for("staying-off") {
        Mode::ManualOff
    } else {
        Mode::Automatic
    };
    let contact = if asked_for("trouble") {
        Contact::Lost
    } else if asked_for("unsupported") {
        Contact::Unsupported
    } else {
        Contact::Fine
    };

    // Plays the part of the rest of the app: the pretend light follows your choice.
    let mode = Cell::new(start_mode);
    let brightness = Cell::new(light);
    let on_action = move |action| {
        match action {
            Action::Pause => mode.set(Mode::Paused),
            Action::Resume => mode.set(Mode::Automatic),
            Action::Change { settings, .. } => brightness.set(settings.brightness),
        }
        settings_window::show_state(mode.get(), brightness.get(), contact);
    };

    unsafe {
        // Without this, Windows would stretch our window and make it blurry.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        if asked_for("install") {
            match install::ask() {
                Answer::Install(choices) => println!("install: {choices:?}"),
                Answer::JustRun => println!("just run it"),
                Answer::Cancel => println!("cancel"),
            }
            return Ok(());
        }
        if asked_for("remove") {
            println!("remove: {}", install::ask_to_remove());
            return Ok(());
        }
        if asked_for("problem") {
            dialog::tell(None, Mood::Problem, "That didn't work", "Access is denied.");
            return Ok(());
        }
        let model = Model {
            settings,
            mode: start_mode,
            light,
            contact,
            night: settings
                .night
                .unwrap_or_else(settings_window::windows_uses_dark_mode),
            focus: None,
            shortcuts: false,
        };
        let window = if asked_for("menu") {
            tray_menu::open(700, 700, model, Rc::new(|_| {}))?
        } else {
            settings_window::open(model, None, !asked_for("tray"), Rc::new(on_action))?
        };
        let mut message = MSG::default();
        while IsWindow(Some(window)).as_bool() && GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
