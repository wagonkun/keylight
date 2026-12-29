//! Where the program starts.

// Without this line, Windows would open a black console window next to our app.
#![windows_subsystem = "windows"]

use keylight::dialog::{self, Mood};
use keylight::install::{self, Answer, INSTALL, UNINSTALL};
use keylight::startup::BACKGROUND;
use keylight::{restart, ui};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, Error, Result};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, E_FAIL, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW,
};

fn main() {
    if let Err(error) = start() {
        // There is no console to print to, so show the problem in a window.
        dialog::tell(
            None,
            Mood::Problem,
            "KeyLight had to stop",
            &error.message(),
        );
    }
}

fn start() -> Result<()> {
    install::leave_the_folder();
    // Words after the program's name, as in `keylight.exe --background`.
    let asked_for = |wanted: &str| std::env::args().any(|word| word == wanted);
    if asked_for(UNINSTALL) {
        install::uninstall();
        return Ok(());
    }
    // "Background" means: start quietly, with only the tray icon.
    let background = asked_for(BACKGROUND);
    let loose_copy = !install::is_installed();
    if asked_for(INSTALL) || (loose_copy && !background) {
        let answer = if asked_for(INSTALL) {
            Answer::Install(install::usual_choices())
        } else {
            install::ask()
        };
        match answer {
            Answer::Install(choices) => {
                install::install(choices);
                return Ok(());
            }
            Answer::JustRun => {}
            Answer::Cancel => return Ok(()),
        }
    }

    // After a crash, the old copy may need a moment to disappear.
    let patience = if asked_for(restart::AFTER_CRASH) {
        5
    } else {
        0
    };
    if !become_the_only_one(Duration::from_secs(patience))? {
        if background {
            return Ok(());
        }
        if loose_copy {
            let text = "So this copy can't start. Choose Exit in the tray menu of the other one \
                        first. Its settings will open now.";
            dialog::tell(None, Mood::Problem, "KeyLight is already running", text);
        }
        return wake_the_other_one();
    }
    restart::after_a_crash(Duration::from_secs(60));
    ui::run(!background)
}

/// Two copies of KeyLight would fight over the light. Returns whether we are the
/// only one.
///
/// A MUTEX is a flag that Windows keeps for us, and creating it tells us if
/// someone else has it. We never give ours back: Windows does that when our
/// program ends, even after a crash.
fn become_the_only_one(patience: Duration) -> Result<bool> {
    let give_up = Instant::now() + patience;
    loop {
        match unsafe { CreateMutexW(None, false, w!("Local\\KeyLight.Running")) } {
            Ok(flag) => {
                if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
                    return Ok(true);
                }
                let _ = unsafe { CloseHandle(flag) };
            }
            // The other one was started "as administrator", so we may not even
            // touch its flag. But that does mean that there is another one.
            Err(error) if error.code() == ERROR_ACCESS_DENIED.to_hresult() => {}
            Err(error) => return Err(error),
        }
        if Instant::now() >= give_up {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// KeyLight is already running: ask that one to show its settings.
fn wake_the_other_one() -> Result<()> {
    unsafe {
        let window = FindWindowW(ui::CLASS_NAME, None)?;
        // Windows only lets the program you just used put a window in front.
        // That is us, so pass the permission on to the other one.
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
        let asked = PostMessageW(Some(window), ui::WM_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
        asked.map_err(|_| {
            let text = "KeyLight is already running. You can open it from its tray icon.";
            Error::new(E_FAIL, text)
        })
    }
}
