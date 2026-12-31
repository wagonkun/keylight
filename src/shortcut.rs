//! THE SHORTCUT: Ctrl+Alt+K pauses and resumes KeyLight, whatever program you are in.
//!
//! Windows calls this a HOTKEY. We tell Windows which keys we want, and from then on it
//! sends our hidden window a `WM_HOTKEY` message when you press them. We never see any
//! other key, so this is very different from a "keyboard hook", which sees them all.
//!
//! There is one catch: a hotkey belongs to a single program, and the others don't notice
//! those keys any more. That is why the shortcut is off until you switch it on.

use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Our number for the shortcut. A program can have several.
const ID: i32 = 1;
const KEY: VIRTUAL_KEY = VK_K;

/// Switches the shortcut on or off. `window` is the one that gets the messages.
///
/// Switching it on fails if another program already has these keys.
pub fn listen(window: HWND, on: bool) -> Result<()> {
    unsafe {
        if on {
            // NOREPEAT = holding the keys down counts only once.
            let keys = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            RegisterHotKey(Some(window), ID, keys, KEY.0.into())
        } else {
            // Taking away something that isn't there is an error we can ignore.
            let _ = UnregisterHotKey(Some(window), ID);
            Ok(())
        }
    }
}

/// Is there a letter that you could no longer type with this shortcut? Which one?
///
/// Windows treats the AltGr key as Ctrl and Alt together. So on a keyboard where AltGr+K
/// types a letter, such as "ł" on a Czech one, the shortcut would take that letter away.
/// We ask about every keyboard LAYOUT you have added to Windows, because you may switch
/// between them. A layout is the list that says which key types what.
pub fn letter_it_would_take() -> Option<char> {
    let layouts = unsafe {
        // Called without a list, this function only tells how long the list has to be.
        let count = GetKeyboardLayoutList(None).max(0) as usize;
        let mut layouts = vec![HKL::default(); count];
        let count = GetKeyboardLayoutList(Some(&mut layouts)).max(0) as usize;
        layouts.truncate(count);
        layouts
    };
    layouts
        .into_iter()
        .filter_map(|layout| typed_with_altgr(KEY, layout))
        // On some layouts, AltGr+K is just another way to type a K. No loss.
        .find(|letter| !letter.eq_ignore_ascii_case(&'k'))
}

/// What a key types together with AltGr, if anything.
fn typed_with_altgr(key: VIRTUAL_KEY, layout: HKL) -> Option<char> {
    // Pretend that these keys are down. One byte per key; the highest bit means "down".
    let mut keys = [0u8; 256];
    for held in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
        keys[usize::from(held.0)] = 0x80;
    }
    // Normally this function also remembers accents, for the next letter you type. This
    // tells it not to, because nobody is really typing here.
    const REMEMBER_NOTHING: u32 = 1 << 2;
    let mut text = [0u16; 8];
    unsafe {
        let key = u32::from(key.0);
        let scan_code = MapVirtualKeyExW(key, MAPVK_VK_TO_VSC, Some(layout));
        let layout = Some(layout);
        // 0 = types nothing. Negative = an accent that waits for the next letter.
        if ToUnicodeEx(key, scan_code, &keys, &mut text, REMEMBER_NOTHING, layout) == 0 {
            return None;
        }
    }
    let first = char::decode_utf16(text).next()?.ok()?;
    (!first.is_control()).then_some(first)
}
