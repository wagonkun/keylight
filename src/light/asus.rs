//! LIGHT DRIVER: ASUS Vivobooks, and other ASUS laptops whose light works the same way.
//!
//! TRIED ON ONE ASUS LAPTOP SO FAR, with `cargo run --example check_light`: it could set
//! and read the light, and it noticed the laptop's own key. If you have an ASUS, please
//! run it too and tell us what happened.
//!
//! HOW IT WORKS. It is the same idea as in lenovo.rs, which explains the words. ASUS
//! laptops come with a device driver called "ASUS System Control Interface". Its
//! file-like name is `\\.\ATKACPI`. We send it four numbers and it answers with four, of
//! which only the first matters to us. It hands our question to the FIRMWARE, the
//! software inside the laptop itself.
//!
//! ASUS's driver is about the whole laptop: fans, battery, screen and so on. So every
//! message has to say which part it is about. Ours always say "the keyboard light".
//!
//! WHERE THE NUMBERS COME FROM. ASUS doesn't publish them. Three open-source projects
//! control the keyboard light this way, and we compared them: G-Helper (a Windows
//! program), Linux (drivers/platform/x86/asus-wmi.c) and FreeBSD. How to pack the numbers
//! in a message for `\\.\ATKACPI` comes from G-Helper, which needs no administrator
//! rights for it either.
//!
//! FOUR LEVELS. ASUS has off, low, medium and high, and KeyLight has off, dim and
//! bright. KeyLight only sets low (dim) and high (bright), so medium can only come from
//! you, with the laptop's own key. KeyLight has to notice that you did that, so medium
//! must never look like the level that KeyLight set itself. See `medium_after`.

use super::{means_no_such_light, AnyLight, Light};
use crate::logic::Level;
use std::cell::Cell;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::mem::{size_of, size_of_val};
use std::os::windows::io::AsRawHandle;
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HANDLE};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::IO::DeviceIoControl;

/// The driver's name.
const DRIVER: &str = r"\\.\ATKACPI";
/// The only kind of question we ask it: "pass this message on to the firmware".
const PASS_IT_ON: u32 = 0x0022_240C;

/// The two things a message can ask for. Read as text, from back to front, the bytes
/// say "DSTS" (device status) and "DEVS" (device set).
const WHAT_IS_SHOWING: u32 = 0x5354_5344;
const CHANGE: u32 = 0x5356_4544;

/// The part of the laptop we talk about. Never put another number here: the others are
/// for things like the fans and the battery.
const KEYBOARD_LIGHT: u32 = 0x0005_0021;

/// In an answer, this bit means "yes, this laptop has that part".
const IT_EXISTS: u32 = 0x0001_0000;
/// The firmware's answer to something it doesn't know.
const UNKNOWN_REQUEST: u32 = 0xFFFF_FFFE;

/// Our messages and the answers are four numbers of 4 bytes each.
type Message = [u32; 4];

/// An open connection to ASUS's driver.
struct Asus {
    driver: File,
    /// What we call the medium level at the moment: dim or bright. A `Cell` can be
    /// changed even where the rest is read-only, and `set` below only gets `&self`.
    medium: Cell<Level>,
}

/// Is this an ASUS laptop with the kind of light we know?
pub fn connect() -> Result<Option<AnyLight>> {
    let light = match OpenOptions::new().read(true).write(true).open(DRIVER) {
        Ok(driver) => Asus {
            driver,
            medium: Cell::new(Level::Bright),
        },
        // No such driver, so this isn't an ASUS (or its driver isn't installed).
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    // Windows writes these down in the registry each time the PC starts.
    let names = [w!("SystemFamily"), w!("SystemProductName")].map(name_of_this_pc);
    if names.iter().any(|name| works_another_way(name)) {
        return Ok(None);
    }
    // Some ASUS PCs have the driver but no keyboard light, such as desktops.
    match light.ask(WHAT_IS_SHOWING, 0) {
        // `map` leaves `None` as it is. The level itself doesn't matter here, only that
        // we understood the answer.
        Ok(answer) => {
            let level = level_from(answer, light.medium.get());
            Ok(level.map(|_| Box::new(light) as AnyLight))
        }
        Err(error) if means_no_such_light(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

impl Light for Asus {
    fn get(&self) -> Result<Level> {
        let answer = self.ask(WHAT_IS_SHOWING, 0)?;
        level_from(answer, self.medium.get()).ok_or_else(|| {
            let text = format!("the light reported an unknown level: {answer:#x}");
            Error::new(E_FAIL, text)
        })
    }

    fn set(&self, level: Level) -> Result<()> {
        if self.ask(CHANGE, command_for(level))? == UNKNOWN_REQUEST {
            return Err(Error::new(E_FAIL, "the laptop refused to change its light"));
        }
        self.medium.set(medium_after(level, self.medium.get()));
        Ok(())
    }
}

impl Asus {
    /// Sends one message about the keyboard light, and returns the first number of the
    /// answer.
    fn ask(&self, request: u32, value: u32) -> Result<u32> {
        let message = message(request, value);
        // If the driver fills in nothing, the zeros stay. `level_from` refuses a zero,
        // because the bit `IT_EXISTS` is missing.
        let mut answer: Message = [0; 4];
        let mut answer_size = 0u32; // Windows insists on telling us, but we don't use it
        const SIZE: u32 = size_of::<Message>() as u32; // 16 bytes
        unsafe {
            DeviceIoControl(
                HANDLE(self.driver.as_raw_handle()),
                PASS_IT_ON,
                Some(message.as_ptr() as *const c_void),
                SIZE,
                Some(answer.as_mut_ptr() as *mut c_void),
                SIZE,
                Some(&mut answer_size),
                None,
            )?;
        }
        Ok(answer[0])
    }
}

/// Packs a message the way ASUS's driver wants it.
fn message(request: u32, value: u32) -> Message {
    // The second number says how many bytes come after it: two numbers of 4 bytes.
    [request, 8, KEYBOARD_LIGHT, value]
}

/// What the answer to `WHAT_IS_SHOWING` means. `medium` is what to call that level.
fn level_from(answer: u32, medium: Level) -> Option<Level> {
    if answer & IT_EXISTS == 0 {
        return None;
    }
    // `&` keeps only the bits that are also in the second number. The lowest seven are
    // the level. The ones above it are about other things, such as how light the room is.
    match answer & 0x7F {
        0 => Some(Level::Off),
        1 => Some(Level::Dim),
        2 => Some(medium),
        3 => Some(Level::Bright),
        _ => None,
    }
}

/// What to call the medium level, now that KeyLight has set the light to `set`.
///
/// Imagine KeyLight set it to bright, and you turn it down one step, to medium. If we
/// called that bright too, KeyLight would think that nothing happened, and a moment
/// later it would undo what you did. So then medium counts as dim. If KeyLight set it to
/// dim and you turn it up one step, it is the other way around.
fn medium_after(set: Level, medium: Level) -> Level {
    match set {
        Level::Bright => Level::Dim,
        Level::Dim => Level::Bright,
        // Keep the name it had. The light may still show medium for a moment, and with
        // another name that would look like a change made by you.
        Level::Off => medium,
    }
}

/// The number that tells the firmware to change the light. The bit `0x80` has to be
/// there each time, also for off.
fn command_for(level: Level) -> u32 {
    match level {
        Level::Off => 0x80,
        Level::Dim => 0x81,
        Level::Bright => 0x83,
    }
}

/// ROG gaming laptops (Strix is one kind) and the ProArt P16 control their light in
/// another way, through the keyboard itself. But they may still answer our question, as
/// if this way works. Without this check KeyLight would say that all is well while the
/// light does nothing. The names come from a similar list in Linux, and from G-Helper.
fn works_another_way(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    // Compare whole words, because other words can contain the letters "rog" too.
    let is_rog = name
        .split_whitespace()
        .any(|word| word == "rog" || word == "strix");
    is_rog || name.contains("proart p16")
}

/// Looks up one of the names that the maker gave this PC. No name gives an empty text.
fn name_of_this_pc(which: PCWSTR) -> String {
    let mut text = [0u16; 128];
    let mut size = size_of_val(&text) as u32; // in bytes
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\BIOS"),
            which,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
    };
    if result.is_err() {
        return String::new();
    }
    // `size` now says how much was filled in, with the zero at the end included.
    let length = (size as usize / size_of::<u16>()).saturating_sub(1);
    String::from_utf16_lossy(&text[..length])
}

#[cfg(test)]
mod tests {
    use super::*;

    // These answers are NOT recorded on a real laptop. They follow what the three
    // projects at the top of this file say about them.

    const OFF: u32 = 0x1_0000;
    const LOW: u32 = 0x1_0001;
    const MEDIUM: u32 = 0x1_0002;
    const HIGH: u32 = 0x1_0003;

    #[test]
    fn answers_are_understood() {
        for medium in [Level::Dim, Level::Bright] {
            assert_eq!(level_from(OFF, medium), Some(Level::Off));
            assert_eq!(level_from(LOW, medium), Some(Level::Dim));
            assert_eq!(level_from(MEDIUM, medium), Some(medium));
            assert_eq!(level_from(HIGH, medium), Some(Level::Bright));
        }
    }

    #[test]
    fn the_other_bits_of_an_answer_are_ignored() {
        let level = |answer| level_from(answer, Level::Bright);
        assert_eq!(level(0x1_8000), Some(Level::Off)); // Linux: "considered as off"
        assert_eq!(level(0x1_0081), Some(Level::Dim));
        assert_eq!(level(0x5_0283), Some(Level::Bright));
    }

    /// Found in a review: from high to medium looked like nothing had happened.
    #[test]
    fn one_step_up_or_down_is_always_noticed() {
        for before in [Level::Dim, Level::Bright] {
            for set in [Level::Dim, Level::Bright] {
                let medium = medium_after(set, before);
                assert_ne!(level_from(MEDIUM, medium), Some(set));
            }
        }
    }

    #[test]
    fn turning_it_off_does_not_rename_medium() {
        for medium in [Level::Dim, Level::Bright] {
            assert_eq!(medium_after(Level::Off, medium), medium);
        }
    }

    #[test]
    fn unknown_answers_are_refused() {
        // Nothing filled in, no such part, a level we don't know, and two ways to say no.
        for answer in [0x0, 0x3, 0x1_0004, UNKNOWN_REQUEST, 0xFFFF_FFFF] {
            assert_eq!(level_from(answer, Level::Bright), None);
        }
    }

    /// A wrong number here would send something else to the hardware.
    #[test]
    fn only_the_known_messages_are_sent() {
        let change = |level| message(CHANGE, command_for(level));
        assert_eq!(change(Level::Off), [0x53564544, 8, 0x00050021, 0x80]);
        assert_eq!(change(Level::Dim), [0x53564544, 8, 0x00050021, 0x81]);
        assert_eq!(change(Level::Bright), [0x53564544, 8, 0x00050021, 0x83]);
        let look = message(WHAT_IS_SHOWING, 0);
        assert_eq!(look, [0x53545344, 8, 0x00050021, 0]);
    }

    #[test]
    fn laptops_that_work_another_way_are_left_alone() {
        for name in [
            "ROG Zephyrus G14",
            "ROG Flow",
            "Strix GL504GM",
            "ProArt P16",
        ] {
            assert!(works_another_way(name), "{name}");
        }
        for name in [
            "ASUS Vivobook 15",
            "VivoBook_ASUSLaptop X512DA_X512DA",
            "ProArt Studiobook",
            "Frogger 2000",
            "",
        ] {
            assert!(!works_another_way(name), "{name}");
        }
    }

    #[test]
    fn a_name_that_does_not_exist_is_empty() {
        assert_eq!(name_of_this_pc(w!("KeyLight has no such name")), "");
    }
}
