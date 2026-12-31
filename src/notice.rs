//! NOTICES: a small message that appears on the screen and goes away by itself, like the
//! one Windows shows when you change the volume.
//!
//! Pausing doesn't change the light. So if you use the shortcut while the settings window
//! is closed, this message is the only way to see that it worked.
//!
//! It never comes "to the front" in the way other windows do. The program you are using
//! stays active, so you can simply go on typing. What it looks like is in view.rs.

use crate::canvas::{colour_edge, style_frame, tidy_memory, Canvas, Painted};
use crate::settings_window::{animations_are_off, place_for, set_alpha, work_area};
use crate::tray;
use crate::view::{self, Fonts, Model, Notice};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

/// How long appearing and disappearing take.
const FADE_IN: Duration = Duration::from_millis(120);
const FADE_OUT: Duration = Duration::from_millis(250);
/// How far the message stays from the bottom of the screen, in DIPs. Windows shows the
/// volume there too, and this is just above it.
const ABOVE_THE_VOLUME: f32 = 84.0;
/// How far it stays from the taskbar if it is about our icon.
const GAP: f32 = 12.0;
/// Our name for the timer.
const NEXT: usize = 1;

struct Open {
    window: HWND,
    notice: Notice,
    model: Model,
    /// When it appeared.
    since: Instant,
    fonts: Fonts,
    canvas: Canvas,
}

// The same arrangement as in settings_window.rs: at most one, and it lives here.
thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

fn with_open<R>(job: impl FnOnce(&mut Open) -> R) -> Option<R> {
    OPEN.with(|open| open.try_borrow_mut().ok()?.as_mut().map(job))
}

/// How long a message stays before it fades away. Longer texts need more time.
fn reading_time(notice: Notice) -> Duration {
    Duration::from_millis(match notice {
        Notice::Paused | Notice::Automatic => 1200,
        Notice::ShortcutTaken | Notice::StillRunning => 7000,
    })
}

/// Shows a message. `icon` is where our tray icon is, for the message about that.
///
/// Returns its window. If this fails, you just don't see the message, and that is no
/// reason to bother you with an error. So then it only says `None`.
pub fn show(notice: Notice, model: Model, icon: Option<POINT>) -> Option<HWND> {
    let already_open = with_open(|open| {
        // Already in sight? Then it doesn't have to appear again, only to change.
        open.since = Instant::now().checked_sub(FADE_IN).unwrap_or(open.since);
        open.notice = notice;
        open.model = model;
        open.window
    });
    let window = match already_open {
        Some(window) => window,
        None => create(notice, model, icon).ok()?,
    };
    arrange(window, notice, icon);
    colour_edge(window, model.night);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
        // The usual SW_SHOW would also make it the active window.
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    next_step(window);
    Some(window)
}

/// Closes the message at once, for when KeyLight itself is ending.
///
/// Windows would also remove the window, but only when most of our program has already
/// been taken down. Our window procedure would then look for data that no longer exists,
/// and that counts as a crash.
pub fn close() {
    if let Some(window) = with_open(|open| open.window) {
        let _ = unsafe { DestroyWindow(window) };
    }
}

fn create(notice: Notice, model: Model, icon: Option<POINT>) -> Result<HWND> {
    let fonts = Fonts::load()?;
    let canvas = Canvas::new(view::NOTICE_WIDTH)?;
    let window = unsafe {
        let program = GetModuleHandleW(None)?;
        let class_name = w!("KeyLightNotice");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: program.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time

        // Start on the right screen, so that Windows gives us the scaling of that one.
        let spot = icon.unwrap_or_else(where_you_are);
        CreateWindowExW(
            // On top of everything, without a button in the taskbar, never active, and
            // able to become see-through.
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name,
            w!("KeyLight message"),
            WS_POPUP,
            spot.x - 50,
            spot.y - 50,
            100,
            100,
            None,
            None,
            Some(program.into()),
            None,
        )?
    };
    style_frame(window);
    set_alpha(window, 0);
    let open = Open {
        window,
        notice,
        model,
        since: Instant::now(),
        fonts,
        canvas,
    };
    OPEN.with(|place| *place.borrow_mut() = Some(open));
    Ok(window)
}

/// The middle of the window you are using, so that the message appears on that screen.
fn where_you_are() -> POINT {
    let mut place = RECT::default();
    unsafe {
        if GetWindowRect(GetForegroundWindow(), &mut place).is_err() {
            // Nothing is in front. Use the main screen.
            place.right = GetSystemMetrics(SM_CXSCREEN);
            place.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
    }
    POINT {
        x: (place.left + place.right) / 2,
        y: (place.top + place.bottom) / 2,
    }
}

/// Gives the message its size and its place: near our icon if it is about that, and
/// otherwise at the bottom of the screen, in the middle.
fn arrange(window: HWND, notice: Notice, icon: Option<POINT>) {
    let screen = work_area(window);
    let scale = unsafe { GetDpiForWindow(window) } as f32 / 96.0;
    let pixels = |dips: f32| (dips * scale).round() as i32;
    let width = pixels(view::NOTICE_WIDTH);
    let height = pixels(view::notice_height(notice));
    let (x, y) = match icon {
        Some(icon) => {
            let size = (width, height);
            place_for(size, icon, tray::popup(), screen, pixels(GAP))
        }
        None => (
            (screen.left + screen.right - width) / 2,
            screen.bottom - height - pixels(ABOVE_THE_VOLUME),
        ),
    };
    let flags = SWP_NOACTIVATE;
    let _ = unsafe { SetWindowPos(window, Some(HWND_TOPMOST), x, y, width, height, flags) };
}

/// How solid the message is at a certain age: 0 = invisible, 255 = solid.
/// `None` = its time is over.
fn solidity(age: Duration, reading: Duration, animate: bool) -> Option<u8> {
    let (fade_in, fade_out) = if animate {
        (FADE_IN, FADE_OUT)
    } else {
        (Duration::ZERO, Duration::ZERO)
    };
    let leaving_at = fade_in + reading;
    // How far one length of time is within another, from 0.0 to 1.0.
    let part = |a: Duration, b: Duration| a.as_secs_f32() / b.as_secs_f32();
    let amount = if age < fade_in {
        part(age, fade_in)
    } else if age < leaving_at {
        1.0
    } else if age < leaving_at + fade_out {
        1.0 - part(age - leaving_at, fade_out)
    } else {
        return None;
    };
    Some((amount * 255.0) as u8)
}

/// Makes the message as solid as it should be now, and plans when to look again.
fn next_step(window: HWND) {
    let Some((age, reading)) = with_open(|open| (open.since.elapsed(), reading_time(open.notice)))
    else {
        return;
    };
    let Some(alpha) = solidity(age, reading, !animations_are_off()) else {
        let _ = unsafe { DestroyWindow(window) };
        return;
    };
    set_alpha(window, alpha);
    // While it is fading we look often. While you are reading there is nothing to do, so
    // sleep until that is over. (Without animations, `FADE_IN` is just a tiny bit extra.)
    let wait = if alpha == 255 {
        (FADE_IN + reading).saturating_sub(age).as_millis() as u32
    } else {
        0
    };
    unsafe { SetTimer(Some(window), NEXT, wait.max(15), None) };
}

fn paint(open: &mut Open) {
    let (fonts, model, notice) = (&open.fonts, &open.model, open.notice);
    let painted = open.canvas.paint(open.window, |target| {
        view::draw_notice(target, fonts, model, notice)
    });
    if painted == Painted::TryAgain {
        let _ = unsafe { InvalidateRect(Some(open.window), None, false) };
    }
}

extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(window), None) };
            with_open(paint);
        }
        WM_TIMER => next_step(window),
        // In the way? Click it and it is gone.
        WM_LBUTTONUP => {
            let _ = unsafe { DestroyWindow(window) };
        }
        WM_ERASEBKGND => return LRESULT(1), // we draw every pixel ourselves
        WM_DESTROY => {
            // Take it out first and drop it when nothing is borrowed any more.
            let open = OPEN.with(|open| open.try_borrow_mut().ok().and_then(|mut o| o.take()));
            drop(open);
            tidy_memory();
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_appears_stays_and_goes_away() {
        let reading = Duration::from_secs(1);
        let at = |ms: u64| solidity(Duration::from_millis(ms), reading, true);
        assert_eq!(at(0), Some(0));
        assert!(at(60) > at(30));
        assert_eq!(at(120), Some(255));
        assert_eq!(at(1119), Some(255));
        assert!(at(1300) < at(1200));
        assert_eq!(at(1370), None);
    }

    #[test]
    fn without_animations_it_is_there_at_once_and_gone_at_once() {
        let reading = Duration::from_secs(1);
        let at = |ms: u64| solidity(Duration::from_millis(ms), reading, false);
        assert_eq!(at(0), Some(255));
        assert_eq!(at(999), Some(255));
        assert_eq!(at(1000), None);
    }
}
