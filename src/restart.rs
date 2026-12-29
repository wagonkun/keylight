//! STARTING AGAIN AFTER A CRASH.
//!
//! Windows doesn't restart a program that crashed. So KeyLight does it itself: in
//! its last moment it starts a fresh copy.

use crate::startup::BACKGROUND;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

/// Tells the fresh copy that the old one may need a moment to disappear.
pub const AFTER_CRASH: &str = "--after-crash";

/// When we started, and how long we must have been running to deserve a restart.
/// `OnceLock` is a `OnceCell` that all threads can use.
static STARTED: OnceLock<(Instant, Duration)> = OnceLock::new();
/// Two threads could crash at the same time; only the first may do this.
/// An "atomic" value can safely be changed by several threads.
static BUSY: AtomicBool = AtomicBool::new(false);

/// Call this once, at the start. A program that crashes sooner than `minimum`
/// would probably crash again at once, so it isn't restarted.
pub fn after_a_crash(minimum: Duration) {
    let _ = STARTED.set((Instant::now(), minimum));
    // There are two kinds of crash. A PANIC is Rust noticing a mistake in our own
    // code. On the main thread that ends the program. On another thread, such as
    // our worker, it ends only that thread. KeyLight would then carry on, but the
    // light would no longer react. So for us every panic means: start again.
    std::panic::set_hook(Box::new(|_| start_again()));
    // The other kind happens in Windows' code or an `unsafe` block, for example
    // using memory that isn't ours. Windows then calls this function.
    unsafe { SetUnhandledExceptionFilter(Some(on_crash)) };
}

unsafe extern "system" fn on_crash(_details: *const EXCEPTION_POINTERS) -> i32 {
    start_again();
    1 // "handled": end the program without showing an error
}

/// A program that crashes right after starting would only do it again.
fn deserves_restart(running: Duration, minimum: Duration) -> bool {
    running >= minimum
}

fn start_again() {
    // `swap` puts in a new value and returns the old one, in a single step.
    if BUSY.swap(true, Ordering::SeqCst) {
        // Another thread is already starting the fresh copy. Returning now could
        // end the program before it is done, so wait for it to end us.
        thread::sleep(Duration::from_secs(5));
        return;
    }
    let (running, minimum) = STARTED
        .get()
        .map_or((Duration::ZERO, Duration::MAX), |(start, minimum)| {
            (start.elapsed(), *minimum)
        });
    if deserves_restart(running, minimum) {
        if let Ok(program) = std::env::current_exe() {
            let _ = Command::new(program)
                .args([BACKGROUND, AFTER_CRASH])
                .spawn();
        }
    }
    // End at once. After a crash we can't trust our own memory any more.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 1) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_that_ran_for_a_while_is_restarted() {
        let minute = Duration::from_secs(60);
        assert!(!deserves_restart(Duration::from_secs(3), minute));
        assert!(deserves_restart(Duration::from_secs(61), minute));
    }
}
