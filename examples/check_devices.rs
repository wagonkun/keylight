//! Listens for 40 seconds and shows which devices KeyLight recognises, using the
//! same code as the real app. It also checks that "the screen is on" messages arrive.
//! It never looks at which key was pressed.
//!
//! Run it with:  cargo run --example check_devices

use keylight::input::{self, Source, Sources};
use keylight::ui::{screen_is_on, watch_the_screen};
use std::cell::Cell;
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

// One counter per source, plus one for the screen message.
thread_local! {
    static COUNTS: [Cell<u32>; 5] = const { [const { Cell::new(0) }; 5] };
}

fn count(place: usize) {
    COUNTS.with(|counts| counts[place].set(counts[place].get() + 1));
}

extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_INPUT => match input::source_of(l) {
            Some(Source::BuiltInKeyboard) => count(0),
            Some(Source::ExternalKeyboard) => count(1),
            Some(Source::Touchpad) => count(2),
            Some(Source::Mouse) => count(3),
            None => {}
        },
        WM_POWERBROADCAST if screen_is_on(w, l) == Some(true) => count(4),
        WM_TIMER => unsafe { PostQuitMessage(0) },
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn main() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: w!("KeyLightCheck"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            None,
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )?;
        let everything = Sources {
            built_in_keyboard: true,
            external_keyboards: true,
            touchpad: true,
            mouse: true,
        };
        input::listen(window, everything)?;
        watch_the_screen(window)?;
        SetTimer(Some(window), 1, 40_000, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
    let names = [
        "Laptop keyboard",
        "External keyboard",
        "Touchpad",
        "Mouse",
        "Screen is on",
    ];
    COUNTS.with(|counts| {
        for (name, number) in names.iter().zip(counts) {
            println!("{name:<18} {} messages", number.get());
        }
    });
    Ok(())
}
