//! THE TRAY ICON: the little key next to the clock. Its menu is in tray_menu.rs.

use crate::logic::{Contact, Level, Mode};
use crate::view::Model;
use std::cell::Cell;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NINF_KEY, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, DestroyIcon, FindWindowW, GetClassNameW, GetSystemMetrics, GetWindowRect,
    IsWindowVisible, HICON, SM_CXSMICON, WM_APP, WM_CONTEXTMENU,
};

/// The message Windows sends us when you use the icon. Numbers from WM_APP
/// upwards are free for programs to use for their own messages.
pub const WM_TRAY: u32 = WM_APP + 1;
/// Our number for the icon. A program can have several.
const ICON: u32 = 1;

pub struct Tray {
    window: HWND,
    icon: Cell<HICON>,
    /// Is our icon in the taskbar?
    added: Cell<bool>,
}

impl Tray {
    pub fn new(window: HWND) -> Tray {
        Tray {
            window,
            icon: Cell::new(HICON::default()),
            added: Cell::new(false),
        }
    }

    /// Adds the icon, or updates it. Returns false if the taskbar isn't ready yet.
    pub fn show(&self, model: &Model) -> bool {
        let (mode, light) = (model.mode, model.light);
        // `match` can look at two things at once.
        let tip = match (model.contact, mode) {
            (Contact::Lost, _) => "KeyLight: can't reach the light",
            (Contact::Unsupported, _) => "KeyLight: this light isn't supported yet",
            (Contact::Fine, Mode::Automatic) if model.nothing_wakes_it() => {
                "KeyLight: nothing wakes the light"
            }
            (Contact::Fine, Mode::Automatic) => "KeyLight: following your typing",
            (Contact::Fine, Mode::ManualOn) => "KeyLight: staying on",
            (Contact::Fine, Mode::ManualOff) => "KeyLight: staying off",
            (Contact::Fine, Mode::Paused) => "KeyLight: paused",
        };
        let new_icon = make_icon(light, mode == Mode::Paused).unwrap_or_default();
        let old_icon = self.icon.replace(new_icon);

        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = new_icon;
        // Copy the text into the fixed space for it. `zip` stops at the shorter
        // one; the rest is already zero, which marks the end of the text.
        for (to, from) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
            *to = from;
        }
        unsafe {
            let updated = self.added.get() && Shell_NotifyIconW(NIM_MODIFY, &data).as_bool();
            if !updated {
                // Windows refuses to add an icon that is still there, so remove any
                // old one first. If there is none, that simply does nothing.
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                let added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
                self.added.set(added);
                if added {
                    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                    let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
                }
            }
            if !old_icon.is_invalid() {
                let _ = DestroyIcon(old_icon);
            }
        }
        self.added.get()
    }

    /// The middle of the icon on the screen. `None` if Windows doesn't tell us.
    pub fn place(&self) -> Option<POINT> {
        let icon = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.window,
            uID: ICON,
            ..Default::default()
        };
        let r = unsafe { Shell_NotifyIconGetRect(&icon) }.ok()?;
        Some(POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        })
    }

    /// Takes the icon away. Without this, a dead icon would stay in the taskbar
    /// until you move the mouse over it.
    pub fn remove(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
        self.added.set(false);
    }

    /// The taskbar may have forgotten our icon, so the next `show` adds it again.
    pub fn forget(&self) {
        self.added.set(false);
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: ICON,
            ..Default::default()
        }
    }
}

/// What you did with the icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayEvent {
    Click,
    /// Show the menu at this spot (in real pixels).
    Menu {
        x: i32,
        y: i32,
    },
}

/// Where Windows' pop-up with hidden icons is, if it is open.
///
/// There is no official way to ask, so we look for the window by the name of its class:
/// first Windows 11's, then Windows 10's. If a later Windows uses another name, we just
/// don't find it.
pub fn popup() -> Option<RECT> {
    let names = [
        w!("TopLevelWindowForOverflowXamlIsland"),
        w!("NotifyIconOverflowWindow"),
    ];
    names.into_iter().find_map(|name| unsafe {
        let window = FindWindowW(name, None).ok()?;
        let mut place = RECT::default();
        // Windows doesn't destroy the pop-up when it closes, it only hides it.
        let open = IsWindowVisible(window).as_bool();
        (open && GetWindowRect(window, &mut place).is_ok()).then_some(place)
    })
}

/// Is this window the taskbar, on any screen, or is its pop-up with hidden icons open?
pub fn is_taskbar(window: HWND) -> bool {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) } as usize;
    let name = String::from_utf16_lossy(&name[..length]);
    popup().is_some() || name == "Shell_TrayWnd" || name == "Shell_SecondaryTrayWnd"
}

/// Works out what a WM_TRAY message means. `None` = nothing we care about.
pub fn decode(wparam: WPARAM, lparam: LPARAM) -> Option<TrayEvent> {
    // The lower 16 bits of `lparam` say what happened to the icon.
    let what = lparam.0 as u32 & 0xFFFF;
    if what == NIN_SELECT || what == NIN_SELECT | NINF_KEY {
        Some(TrayEvent::Click) // clicked, or chosen with the keyboard
    } else if what == WM_CONTEXTMENU {
        // `wparam` holds the position: x in the lower half, y in the upper. They
        // can be negative, on a second screen to the left of the main one.
        Some(TrayEvent::Menu {
            x: i32::from(wparam.0 as i16),
            y: i32::from((wparam.0 >> 16) as i16),
        })
    } else {
        None
    }
}

/// Is this click the second half of a double-click?
///
/// Windows reports a double-click on the icon as two clicks. The first would open the
/// window and the second would close it again, so the second one must not count.
pub fn is_double(last: Option<Instant>, now: Instant, limit: Duration) -> bool {
    last.is_some_and(|last| now.duration_since(last) < limit)
}

fn make_icon(light: Level, paused: bool) -> Result<HICON> {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let pixels = icon_pixels(size as usize, light, paused);
    // An old-style mask: one bit per pixel. Our pixels carry their own
    // transparency, so it stays empty. Rows are padded to whole 16-bit steps.
    let mask = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
    unsafe { CreateIcon(None, size, size, 1, 32, mask.as_ptr(), pixels.as_ptr()) }
}

/// Paints a keycap, pixel by pixel. Each pixel is 4 bytes: blue, green, red, alpha.
fn icon_pixels(size: usize, light: Level, paused: bool) -> Vec<u8> {
    let edge = [0xB4_u8, 0xBA, 0xC4];
    let face: [u8; 3] = match light {
        Level::Off => [0x3A, 0x3D, 0x43],
        Level::Dim => [0xA9, 0xB4, 0xC4],
        Level::Bright => [0xFF, 0xFF, 0xFF],
    };
    let mark: [u8; 3] = match light {
        Level::Off => [0xF2, 0xF4, 0xF7],
        _ => [0x23, 0x26, 0x2D],
    };
    // How much of a pixel lies inside a rounded square: 0.0 to 1.0. Values in
    // between give smooth edges. Positions go from -1 to 1 across the icon.
    let pixel = 2.0 / size as f32;
    let inside = |x: f32, y: f32, half_w: f32, half_h: f32, radius: f32| {
        let dx = (x.abs() - half_w + radius).max(0.0);
        let dy = (y.abs() - half_h + radius).max(0.0);
        let distance = dx.hypot(dy) - radius;
        (0.5 - distance / pixel).clamp(0.0, 1.0)
    };
    let mut pixels = Vec::with_capacity(size * size * 4);
    for row in 0..size {
        for column in 0..size {
            let x = (column as f32 + 0.5) * pixel - 1.0;
            let y = (row as f32 + 0.5) * pixel - 1.0;
            let outer = inside(x, y, 0.92, 0.92, 0.42);
            let inner = inside(x, y, 0.76, 0.76, 0.30);
            let sign = if paused {
                // Two bars: the usual sign for "paused".
                inside(x - 0.26, y, 0.13, 0.38, 0.05) + inside(x + 0.26, y, 0.13, 0.38, 0.05)
            } else {
                // A short line near the bottom, like the space bar.
                inside(x, y - 0.32, 0.42, 0.11, 0.05)
            };
            for i in [2, 1, 0] {
                let blend = |a: f32, b: f32, part: f32| a + (b - a) * part;
                let colour = blend(f32::from(edge[i]), f32::from(face[i]), inner);
                pixels.push(blend(colour, f32::from(mark[i]), sign.min(1.0)) as u8);
            }
            pixels.push((outer * 255.0) as u8);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_has_see_through_corners_and_a_solid_middle() {
        let size = 16;
        let pixels = icon_pixels(size, Level::Bright, false);
        assert_eq!(pixels.len(), size * size * 4);
        assert_eq!(pixels[3], 0); // alpha of the first pixel, in the corner
        let middle = (size / 2 * size + size / 2) * 4;
        assert_eq!(pixels[middle + 3], 255);
    }

    #[test]
    fn every_state_has_its_own_icon() {
        let off = icon_pixels(16, Level::Off, false);
        assert_ne!(off, icon_pixels(16, Level::Dim, false));
        assert_ne!(off, icon_pixels(16, Level::Bright, false));
        assert_ne!(off, icon_pixels(16, Level::Off, true));
    }

    #[test]
    fn tray_messages_are_understood() {
        // Pack two numbers into one, the way Windows does.
        let pack = |low: i16, high: i16| (low as u16 as usize) | (high as u16 as usize) << 16;
        let click = LPARAM(pack(NIN_SELECT as i16, 1) as isize);
        assert_eq!(decode(WPARAM(0), click), Some(TrayEvent::Click));
        let menu = LPARAM(pack(WM_CONTEXTMENU as i16, 1) as isize);
        let spot = WPARAM(pack(-300, 1040));
        let expected = TrayEvent::Menu { x: -300, y: 1040 };
        assert_eq!(decode(spot, menu), Some(expected));
        assert_eq!(decode(WPARAM(0), LPARAM(0x200)), None); // just a mouse move
    }

    #[test]
    fn the_taskbar_is_recognised() {
        // Every PC with a desktop has one. If there is none, there is nothing to check.
        if let Ok(taskbar) = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) } {
            assert!(is_taskbar(taskbar));
        }
        // Unless the pop-up happens to be open right now, no window means no taskbar.
        assert_eq!(is_taskbar(HWND::default()), popup().is_some());
    }

    #[test]
    fn a_double_click_counts_once() {
        let limit = Duration::from_millis(500);
        let first = Instant::now();
        assert!(!is_double(None, first, limit));
        assert!(is_double(Some(first), first + limit / 2, limit));
        assert!(!is_double(Some(first), first + limit, limit));
    }
}
