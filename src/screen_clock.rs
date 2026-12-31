//! THE SCREEN CLOCK: tells a window each time the screen shows a new picture.
//!
//! A screen shows a new picture 60 times a second, and many laptops do it 120 or 144
//! times. Something that moves looks smooth if it takes exactly one step per picture.
//! An ordinary Windows timer can't do that. It comes about 64 times a second at most and
//! knows nothing about the screen, so some pictures get no step and others get a big one.
//!
//! The part of Windows that puts all windows together into one picture is called DWM
//! (Desktop Window Manager). `DwmFlush` waits until it has finished the next one. Waiting
//! would freeze our windows, so a small helper thread does it and sends us a message.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Runs until you throw it away.
pub struct ScreenClock {
    /// `Arc` is like `Rc`, a value with several owners, but safe to share between
    /// threads. `AtomicBool` is a bool that two threads may use at the same time.
    running: Arc<AtomicBool>,
}

impl ScreenClock {
    /// Starts sending `message` to `window`. Returns `None` if Windows can't make another
    /// thread right now.
    pub fn start(window: HWND, message: u32) -> Option<ScreenClock> {
        let running = Arc::new(AtomicBool::new(true));
        let clock = ScreenClock {
            running: running.clone(),
        };
        // Rust doesn't let a window's handle go to another thread, because most things you
        // can do with it aren't safe there. Sending a message is, so pass it as a number.
        let number = window.0 as isize;
        let tick = move || {
            let window = HWND(number as *mut _);
            loop {
                wait_for_the_screen();
                let stopped = !running.load(Ordering::Relaxed);
                // Posting fails when the window is gone. Then nobody is listening any more.
                if stopped
                    || unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) }.is_err()
                {
                    break;
                }
            }
        };
        // `thread::spawn` would crash KeyLight if this went wrong. A `Builder` doesn't.
        thread::Builder::new().spawn(tick).ok()?;
        Some(clock)
    }
}

/// Rust calls `drop` when a value is thrown away, like a destructor in C++. One message may
/// still arrive after that, so whoever listens has to be able to ignore it.
impl Drop for ScreenClock {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

fn wait_for_the_screen() {
    let start = Instant::now();
    if unsafe { DwmFlush() }.is_err() {
        thread::sleep(Duration::from_millis(15)); // about as often as a normal screen
    } else if start.elapsed() < Duration::from_millis(1) {
        // Usually the next picture was just about to come. But if `DwmFlush` ever stops
        // waiting, this keeps us from sending messages as fast as the processor can.
        thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Counts the messages that arrive in this time.
    fn count(window: HWND, time: Duration) -> usize {
        thread::sleep(time);
        let mut message = MSG::default();
        let next = || unsafe {
            PeekMessageW(&mut message, Some(window), WM_APP, WM_APP, PM_REMOVE).as_bool()
        };
        std::iter::repeat_with(next)
            .take_while(|&found| found)
            .count()
    }

    #[test]
    fn it_ticks_until_you_throw_it_away() {
        // A window that only receives messages. "STATIC" is a type that always exists.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .unwrap();
        let clock = ScreenClock::start(window, WM_APP).unwrap();
        let ticks = count(window, Duration::from_millis(300));
        assert!((3..=300).contains(&ticks), "{ticks} ticks");
        drop(clock);
        count(window, Duration::from_millis(100)); // the last one may still be on its way
        assert_eq!(count(window, Duration::from_millis(100)), 0);
        let _ = unsafe { DestroyWindow(window) };
    }
}
