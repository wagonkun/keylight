//! Shows the settings window with a pretend keyboard light, to try the design.
//! It never touches the real light, and forgets your changes when you close it.
//!
//! Run it with:  cargo run --example preview
//! Add words to change how it starts: night, day, bright, off, paused, staying-on,
//! staying-off, trouble, unsupported, nothing. With "tray" it goes away when you click
//! elsewhere. The word "menu" shows the tray menu instead, and "install", "remove" and
//! "problem" show those windows. Their buttons do nothing here. The words "say-paused",
//! "say-automatic", "say-taken" and "say-running" show a message on the screen.
//! For example:  cargo run --example preview night bright

use keylight::dialog::{self, Mood};
use keylight::input::Sources;
use keylight::install::{self, Answer};
use keylight::logic::{Contact, Level, Mode};
use keylight::notice;
use keylight::settings::Settings;
use keylight::settings_window::{self, Action};
use keylight::tray_menu;
use keylight::view::{Model, Notice};
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, POINT};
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
    if asked_for("nothing") {
        settings.sources = Sources::NONE;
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
            Action::PauseShortcut(on) => settings_window::show_shortcut(on),
            Action::Closed => {}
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
            shortcut_works: false,
            shortcuts: false,
        };
        let messages = [
            ("say-paused", Notice::Paused),
            ("say-automatic", Notice::Automatic),
            ("say-taken", Notice::ShortcutTaken),
            ("say-running", Notice::StillRunning),
        ];
        if let Some((_, message)) = messages.into_iter().find(|(word, _)| asked_for(word)) {
            // The first two appear in the middle, and the others near the tray icon.
            let about_icon = matches!(message, Notice::ShortcutTaken | Notice::StillRunning);
            let corner = POINT { x: 9999, y: 9999 };
            let window = notice::show(message, model, about_icon.then_some(corner));
            return handle_messages(window);
        }
        let window = if asked_for("menu") {
            tray_menu::open(700, 700, model, Rc::new(|_| {}))?
        } else {
            settings_window::open(model, None, !asked_for("tray"), Rc::new(on_action))?
        };
        handle_messages(Some(window))
    }
}

/// Handles messages until this window is gone.
fn handle_messages(window: Option<HWND>) -> windows::core::Result<()> {
    let mut message = MSG::default();
    unsafe {
        while IsWindow(window).as_bool() && GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
