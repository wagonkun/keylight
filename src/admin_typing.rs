//! TYPING IN ADMIN WINDOWS: a second way to notice that you are typing.
//!
//! Some programs, such as Task Manager, run with administrator rights. While one
//! of their windows is in front, Windows hides your typing from normal programs
//! like KeyLight. That is a good rule: otherwise any program could spy on them.
//! But it also means that input.rs notices nothing there.
//!
//! What Windows does still tell everyone is WHEN the PC was last used. That is
//! what screen savers look at. It doesn't say how, so it could have been the mouse.
//! So we count it as typing only if the mouse pointer hasn't moved.
//!
//! That isn't perfect: a click or a scroll without moving counts as typing too,
//! and so does an external keyboard. We only use it when an admin window is in
//! front. Everywhere else input.rs knows exactly which device you used.

use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{CloseHandle, HANDLE, POINT};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
};

/// What we saw the last time we looked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Glimpse {
    /// When the PC was last used, in milliseconds since Windows started.
    used_at: u32,
    pointer: (i32, i32),
}

pub struct AdminTyping {
    last: Option<Glimpse>,
    /// If KeyLight itself runs as administrator, nothing is hidden from it.
    nothing_is_hidden: bool,
}

impl AdminTyping {
    pub fn new() -> Self {
        AdminTyping {
            last: None,
            nothing_is_hidden: we_are_admin(),
        }
    }

    /// Did you type in an admin window since the last time we looked?
    pub fn noticed(&mut self) -> bool {
        if self.nothing_is_hidden {
            return false;
        }
        let Some(now) = look() else {
            return false;
        };
        // `replace` puts in the new value and hands us the old one.
        let before = self.last.replace(now);
        // The order matters: only look at the window if there is a reason to.
        before.is_some_and(|before| looks_like_typing(before, now)) && admin_window_in_front()
    }
}

// Clippy, Rust's style checker, wants this for every `new` without arguments.
impl Default for AdminTyping {
    fn default() -> Self {
        Self::new()
    }
}

/// Does KeyLight itself have administrator rights? It doesn't need them, but you
/// may have started it with "Run as administrator".
pub fn we_are_admin() -> bool {
    // This "handle" means "the program that is asking", so us.
    is_elevated(unsafe { GetCurrentProcess() }) == Some(true)
}

fn looks_like_typing(before: Glimpse, now: Glimpse) -> bool {
    before.used_at != now.used_at && before.pointer == now.pointer
}

fn look() -> Option<Glimpse> {
    // Windows wants to know how big our struct is, as a check that both sides
    // agree on what it looks like.
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    let mut pointer = POINT::default();
    unsafe {
        // `as_bool` turns Windows' kind of true/false into Rust's.
        if !GetLastInputInfo(&mut info).as_bool() {
            return None;
        }
        GetCursorPos(&mut pointer).ok()?;
    }
    Some(Glimpse {
        used_at: info.dwTime,
        pointer: (pointer.x, pointer.y),
    })
}

/// Does the window you are using belong to a program with administrator rights?
fn admin_window_in_front() -> bool {
    unsafe {
        let mut id = 0;
        // There may be no window in front, for example on the lock screen.
        // Then `id` stays 0.
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut id));
        if id == 0 {
            return false;
        }
        let Ok(program) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else {
            // We may not even ask, so it certainly has more rights than we do.
            return true;
        };
        let elevated = is_elevated(program);
        let _ = CloseHandle(program);
        elevated.unwrap_or(true)
    }
}

/// Does this program have administrator rights? `None` = Windows won't tell us.
///
/// Every program carries a TOKEN, a kind of badge that says who it works for and
/// what it may do. ELEVATED means that it was given administrator rights.
fn is_elevated(program: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    let mut answer = TOKEN_ELEVATION::default();
    let mut size = 0;
    unsafe {
        OpenProcessToken(program, TOKEN_QUERY, &mut token).ok()?;
        let asked = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut answer as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        asked.ok()?;
    }
    Some(answer.TokenIsElevated != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Glimpse = Glimpse {
        used_at: 1000,
        pointer: (300, 200),
    };

    #[test]
    fn use_without_moving_the_mouse_looks_like_typing() {
        // `..START` fills in the other fields from START.
        let typed = Glimpse {
            used_at: 1200,
            ..START
        };
        assert!(looks_like_typing(START, typed));
        assert!(!looks_like_typing(START, START)); // nothing happened
    }

    #[test]
    fn moving_the_mouse_is_not_typing() {
        let moved = Glimpse {
            used_at: 1200,
            pointer: (301, 200),
        };
        assert!(!looks_like_typing(START, moved));
    }

    #[test]
    fn windows_answers_our_questions() {
        assert!(look().is_some());
        assert!(is_elevated(unsafe { GetCurrentProcess() }).is_some());
    }

    #[test]
    fn the_first_look_never_counts() {
        assert!(!AdminTyping::new().noticed());
    }
}
