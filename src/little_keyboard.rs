//! THE LITTLE KEYBOARD at the top of the settings window: which keys it has, and
//! which one belongs to a key you press.
//!
//! PRIVACY: the keys light up only while KeyLight's own window is in front. Windows
//! sends the messages we use (`WM_KEYDOWN`) to the window in front and to nobody
//! else, so we can't see what you type in other programs. A key is remembered only
//! while it is held down, and is never saved or sent anywhere.

/// One row of keys: how wide each key is, and what is printed on it.
/// `_` marks a key without a letter.
pub struct Row {
    pub widths: &'static [f32],
    pub letters: &'static str,
    /// The SCAN CODE of each key: the number the keyboard itself uses for that
    /// position. It is about WHERE the key is, not what is printed on it, so it is
    /// the same for every language.
    codes: &'static [u16],
}

/// Some keys exist twice, such as Ctrl. They share a scan code, and the one that was
/// added to keyboards later is called "extended". We mark those with this extra bit.
const EXTENDED: u16 = 0x100;

pub const ROWS: [Row; 5] = [
    Row {
        widths: &[
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0,
        ],
        letters: "_1234567890-_",
        codes: &[
            0x29, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0E,
        ],
    },
    Row {
        widths: &[
            1.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.5,
        ],
        letters: "_QWERTYUIOP[_",
        codes: &[
            0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x2B,
        ],
    },
    Row {
        widths: &[1.75, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.25],
        letters: "_ASDFGHJKL;_",
        codes: &[
            0x3A, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x1C,
        ],
    },
    Row {
        widths: &[2.25, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.75],
        letters: "_ZXCVBNM,._",
        codes: &[
            LEFT_SHIFT,
            0x2C,
            0x2D,
            0x2E,
            0x2F,
            0x30,
            0x31,
            0x32,
            0x33,
            0x34,
            RIGHT_SHIFT,
        ],
    },
    Row {
        widths: &[1.25, 1.25, 1.25, 6.5, 1.25, 1.25, 1.25],
        letters: "_______",
        // Ctrl, Windows, Alt, Space, Alt, menu, Ctrl
        codes: &[
            0x1D,
            EXTENDED | 0x5B,
            0x38,
            SPACE_BAR,
            EXTENDED | 0x38,
            EXTENDED | 0x5D,
            EXTENDED | 0x1D,
        ],
    },
];

const LEFT_SHIFT: u16 = 0x2A;
const RIGHT_SHIFT: u16 = 0x36;
const SPACE_BAR: u16 = 0x39;

/// How many keys there are in total.
pub const KEYS: usize = 56;

/// Which keys are held down at the moment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Held([bool; KEYS]);

impl Held {
    pub const NONE: Held = Held([false; KEYS]);

    /// A list with 1.0 for keys that are down and 0.0 for the others.
    pub fn as_numbers(&self) -> [f32; KEYS] {
        self.0.map(f32::from)
    }

    /// A key went down. Returns its place on the little keyboard, but only if it
    /// was up before: holding a key makes Windows repeat the message.
    pub fn press(&mut self, code: u16) -> Option<usize> {
        let place = place_of(code)?;
        // `replace` puts in a new value and hands us the old one.
        (!std::mem::replace(&mut self.0[place], true)).then_some(place)
    }

    /// A key came up. Returns whether anything changed.
    pub fn release(&mut self, code: u16) -> bool {
        let before = *self;
        // If you hold both Shift keys, Windows reports only one of them coming up.
        let both = [LEFT_SHIFT, RIGHT_SHIFT];
        let codes = if both.contains(&code) {
            both
        } else {
            [code, code]
        };
        for place in codes.into_iter().filter_map(place_of) {
            self.0[place] = false;
        }
        *self != before
    }
}

/// Finds the scan code in the `lparam` of a key message. It is packed together with
/// other facts about the key press, each in a few bits of the same number.
pub fn scan_code(lparam: isize) -> u16 {
    // `>> 16` moves the bits we want to the end; `& 0xFF` keeps only the last 8.
    let code = (lparam >> 16) as u16 & 0xFF;
    let extended = lparam >> 24 & 1 != 0;
    match code {
        // Some keyboards call the right Shift key "extended", though there is only one.
        RIGHT_SHIFT => RIGHT_SHIFT,
        _ if extended => code | EXTENDED,
        _ => code,
    }
}

/// Where is the key with this letter or number on it? A space means the space bar.
pub fn place_of_letter(letter: char) -> Option<usize> {
    if letter == ' ' {
        return place_of(SPACE_BAR);
    }
    // The letters of all the rows one after the other, as in `place_of`.
    ROWS.iter()
        .flat_map(|row| row.letters.chars())
        .position(|l| l == letter)
}

/// Where is this key on the little keyboard, counting from the top left?
fn place_of(code: u16) -> Option<usize> {
    // `flat_map` puts the codes of all the rows one after the other.
    ROWS.iter()
        .flat_map(|row| row.codes)
        .position(|&c| c == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_complete() {
        for row in &ROWS {
            assert_eq!(row.widths.len(), row.letters.chars().count());
            assert_eq!(row.widths.len(), row.codes.len());
            assert_eq!(row.widths.iter().sum::<f32>(), 14.0); // all rows equally wide
        }
        let codes: Vec<u16> = ROWS.iter().flat_map(|row| row.codes).copied().collect();
        assert_eq!(codes.len(), KEYS);
        for (place, &code) in codes.iter().enumerate() {
            assert_eq!(place_of(code), Some(place), "{code:#x} is used twice");
        }
    }

    #[test]
    fn a_key_lights_up_once_and_goes_out() {
        let mut held = Held::NONE;
        let q = 0x10;
        assert_eq!(held.press(q), Some(14)); // after 13 keys in the row above and Tab
        assert_eq!(held.press(q), None); // Windows repeats it while you hold it
        assert!(held.release(q));
        assert!(!held.release(q));
        assert_eq!(held, Held::NONE);
        assert_eq!(held.press(0x3B), None); // F1 isn't on the little keyboard
    }

    #[test]
    fn letters_and_scan_codes_agree() {
        for (letter, code) in [('Q', 0x10), ('P', 0x19), ('1', 0x02), (' ', 0x39)] {
            assert_eq!(place_of_letter(letter), place_of(code));
        }
        assert_eq!(place_of_letter('?'), None);
    }

    #[test]
    fn one_shift_coming_up_releases_both() {
        let mut held = Held::NONE;
        held.press(LEFT_SHIFT);
        held.press(RIGHT_SHIFT);
        held.release(LEFT_SHIFT);
        assert_eq!(held, Held::NONE);
    }

    #[test]
    fn scan_codes_are_unpacked() {
        assert_eq!(scan_code(0x0010_0001), 0x10); // Q
        assert_eq!(scan_code(0xC010_0001), 0x10); // Q coming up
        assert_eq!(scan_code(0x011D_0001), EXTENDED | 0x1D); // right Ctrl
        assert_eq!(scan_code(0x0136_0001), RIGHT_SHIFT);
        // Enter on the number pad is another key than the big one.
        assert_eq!(place_of(scan_code(0x011C_0001)), None);
    }
}
