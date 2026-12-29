//! LIGHT DRIVER: Lenovo laptops with a white keyboard light (off, dim, bright).
//!
//! Tested on a Lenovo LOQ 15APH8 only. It should fit other Lenovo laptops with the
//! same kind of light, because it asks the laptop first whether it has one.
//!
//! HOW IT WORKS. Lenovo laptops come with a DEVICE DRIVER, a piece of software
//! that runs inside Windows itself and is allowed to talk to the hardware. Lenovo's is
//! called "Virtual Power Controller". Programs reach it through a name that looks
//! like a file: `\\.\EnergyDrv`. We open it and send it numbers, and it answers
//! with numbers. Windows' name for such a question is an IOCTL (say "eye-octal"),
//! short for "input/output control".
//!
//! Everyone may open this one, so KeyLight needs no administrator rights.
//! Lenovo's other way in, through WMI, does need them.
//!
//! WHERE THE NUMBERS COME FROM. Lenovo doesn't publish them. They were worked out by
//! the makers of the open-source program Lenovo Legion Toolkit, and we checked
//! them on the real laptop. `cargo run --example check_light` repeats that check.
//!
//! ABOUT `unsafe`: Rust normally guarantees there are no memory mistakes, such
//! as using something after it was deleted. It can't check Windows' own code,
//! which is written in C and C++. `unsafe { ... }` means "Rust can't verify this
//! part, so the programmer has to be careful". Only files that talk to Windows
//! need it. The brain, for example, stays fully checked.

use super::{AnyLight, Light};
use crate::logic::Level;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::mem::size_of;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use windows::core::{Error, Result};
use windows::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, E_FAIL, HANDLE,
};
use windows::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_WRITE_DATA};
use windows::Win32::System::IO::DeviceIoControl;

/// The driver's name. `r"..."` is a raw string: backslashes are just backslashes.
const DRIVER: &str = r"\\.\EnergyDrv";
/// Which part of the driver we want: the keyboard light.
/// `0x` starts a hexadecimal number, as in Python and C++.
const KEYBOARD_LIGHT: u32 = 0x8310_2144;

/// The two questions we ask it.
const WHICH_KIND: u32 = 0x1;
const WHAT_IS_SHOWING: u32 = 0x22;

/// An open connection to Lenovo's driver.
struct Lenovo {
    // The driver looks like a file, so Rust's own `File` can hold it. It closes
    // itself when it is no longer used.
    driver: File,
}

/// Is this a Lenovo laptop with the kind of light we know?
pub fn connect() -> Result<Option<AnyLight>> {
    let driver = OpenOptions::new()
        .access_mode((FILE_READ_DATA | FILE_WRITE_DATA).0)
        .open(DRIVER);
    let light = match driver {
        Ok(driver) => Lenovo { driver },
        // No such driver, so this isn't a Lenovo (or its driver isn't installed).
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    match light.ask(WHICH_KIND) {
        // `then(...)` gives `Some(...)` if it's true, and `None` if not.
        Ok(answer) => Ok(has_three_levels(answer).then(|| Box::new(light) as AnyLight)),
        Err(error) if means_no_such_light(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

impl Light for Lenovo {
    fn get(&self) -> Result<Level> {
        let answer = self.ask(WHAT_IS_SHOWING)?;
        // `ok_or_else` turns `None` into an error, using the closure after `||`.
        // (`|| ...` is Rust's version of Python's `lambda: ...`.)
        level_from(answer).ok_or_else(|| {
            let text = format!("the light reported an unknown level: {answer:#x}");
            Error::new(E_FAIL, text)
        })
    }

    fn set(&self, level: Level) -> Result<()> {
        // `?` means: if this failed, stop and return the error to our caller.
        self.ask(command_for(level))?;
        Ok(())
    }
}

impl Lenovo {
    /// Sends the driver one number and returns the number it answers with.
    fn ask(&self, question: u32) -> Result<u32> {
        let mut answer = 0u32;
        let mut answer_size = 0u32;
        const SIZE: u32 = size_of::<u32>() as u32; // 4 bytes
        unsafe {
            // We pass the ADDRESS of our two numbers. The driver reads the first
            // and fills in the second, like passing pointers in C++.
            DeviceIoControl(
                HANDLE(self.driver.as_raw_handle()),
                KEYBOARD_LIGHT,
                Some(&question as *const u32 as *const c_void),
                SIZE,
                Some(&mut answer as *mut u32 as *mut c_void),
                SIZE,
                Some(&mut answer_size),
                None,
            )?;
        }
        if answer_size != SIZE {
            return Err(Error::new(E_FAIL, "the light gave no answer"));
        }
        Ok(answer)
    }
}

/// Lenovo has several kinds of keyboard light. Kind 2 has off, dim and bright.
fn has_three_levels(answer: u32) -> bool {
    // `>> 1` drops the lowest bit, which is about something else.
    answer >> 1 == 2
}

/// Did the driver say "I don't know that question"?
fn means_no_such_light(error: &Error) -> bool {
    [
        ERROR_INVALID_FUNCTION,
        ERROR_INVALID_PARAMETER,
        ERROR_NOT_SUPPORTED,
    ]
    .iter()
    .any(|code| error.code() == code.to_hresult())
}

/// What the driver's answer to `WHAT_IS_SHOWING` means.
fn level_from(answer: u32) -> Option<Level> {
    match answer {
        0x1 => Some(Level::Off),
        0x3 => Some(Level::Dim),
        0x5 => Some(Level::Bright),
        _ => None, // `_` means "anything else", like `case _` in Python
    }
}

/// The number that tells the driver to change the light.
fn command_for(level: Level) -> u32 {
    match level {
        Level::Off => 0x0_0023,
        Level::Dim => 0x1_0023,
        Level::Bright => 0x2_0023,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_understood() {
        // These were recorded on the real laptop.
        assert!(has_three_levels(0x5));
        assert_eq!(level_from(0x1), Some(Level::Off));
        assert_eq!(level_from(0x3), Some(Level::Dim));
        assert_eq!(level_from(0x5), Some(Level::Bright));
    }

    #[test]
    fn unknown_answers_are_refused() {
        for kind in [0x0, 0x1, 0x3, 0x7, 0xFFFF_FFFF] {
            assert!(!has_three_levels(kind));
        }
        for level in [0x0, 0x2, 0x7, 0xFFFF_FFFF] {
            assert_eq!(level_from(level), None);
        }
    }

    /// A wrong number here would send something else to the hardware.
    #[test]
    fn only_the_three_known_commands_are_sent() {
        assert_eq!(command_for(Level::Off), 0x00023);
        assert_eq!(command_for(Level::Dim), 0x10023);
        assert_eq!(command_for(Level::Bright), 0x20023);
    }
}
