//! START WITH WINDOWS.
//!
//! Windows keeps a list of programs to start when you log in. It is in the
//! REGISTRY, Windows' own database of settings, where every entry has a KEY (like a
//! folder) and VALUES (like files with a name and contents). Our value is called
//! "KeyLight" and contains the command to run.
//!
//! The list belongs to your own account, so changing it needs no administrator
//! rights. You can also see it in Settings > Apps > Startup. If you switch
//! KeyLight off there, Windows remembers that separately, and that choice wins.

use std::ffi::c_void;
use std::path::Path;
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
};

/// Added to the command: start quietly, with only the tray icon.
pub const BACKGROUND: &str = "--background";

const STARTUP_LIST: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const OUR_NAME: PCWSTR = w!("KeyLight");

/// Switches starting with Windows on or off.
pub fn set(program: &Path, on: bool) -> Result<()> {
    if on {
        add(STARTUP_LIST, program)
    } else {
        remove()
    }
}

/// Takes KeyLight off the list. It is fine if it wasn't on it.
pub fn remove() -> Result<()> {
    remove_from(STARTUP_LIST)
}

// The list is passed in, so that the test below can use a list of its own.
fn add(list: PCWSTR, program: &Path) -> Result<()> {
    let command = HSTRING::from(command_for(program));
    // Windows wants the size in bytes, including the zero that ends the text.
    // `HSTRING` always keeps such a zero after its text.
    let size = (command.len() + 1) * size_of::<u16>();
    let text = command.as_ptr() as *const c_void;
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            list,
            OUR_NAME,
            REG_SZ.0,
            Some(text),
            size as u32,
        )
        .ok()
    }
}

fn remove_from(list: PCWSTR) -> Result<()> {
    let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, list, OUR_NAME) };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    result.ok()
}

/// The quotes matter: without them, Windows would stop reading at a space in the
/// path, and your user name may well have one.
fn command_for(program: &Path) -> String {
    format!("\"{}\" {BACKGROUND}", program.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, RRF_RT_REG_SZ};

    /// Uses a registry key of its own, not the real startup list.
    #[test]
    fn keylight_can_be_added_and_removed() {
        let list = HSTRING::from(format!(r"Software\KeyLight-test-{}", std::process::id()));
        let list = PCWSTR(list.as_ptr());
        let program = Path::new(r"C:\Users\A Name\KeyLight\keylight.exe");
        add(list, program).unwrap();

        let mut text = [0u16; 200];
        let mut size = size_of_val(&text) as u32;
        let target = text.as_mut_ptr() as *mut c_void;
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                list,
                OUR_NAME,
                RRF_RT_REG_SZ,
                None,
                Some(target),
                Some(&mut size),
            )
            .ok()
            .unwrap();
        }
        // `size` counts bytes and includes the zero at the end.
        let found = String::from_utf16_lossy(&text[..size as usize / 2 - 1]);
        assert_eq!(
            found,
            r#""C:\Users\A Name\KeyLight\keylight.exe" --background"#
        );

        remove_from(list).unwrap();
        remove_from(list).unwrap(); // a second time is fine too
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, list).ok().unwrap() };
    }
}
