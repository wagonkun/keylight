//! THE TRAY MENU: opens when you right-click the key next to the clock.
//!
//! Windows has ready-made menus, but they would look out of place next to our
//! settings window. So this is a small window of our own that closes itself as
//! soon as you click somewhere else. What it looks like is decided in view.rs.

use crate::canvas::{colour_edge, position, style_frame, tidy_memory, to_dips, Canvas, Painted};
use crate::view::{self, Choice, Fonts, Model, CHOICES};
use std::cell::RefCell;
use std::mem::size_of;
use std::rc::Rc;
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Menu {
    window: HWND,
    model: Model,
    pointed_at: Option<Choice>,
    on_choice: Rc<dyn Fn(Choice)>,
    fonts: Fonts,
    canvas: Canvas,
}

// The same arrangement as in settings_window.rs: at most one menu, kept here.
thread_local! {
    static OPEN: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn with_open<R>(job: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    OPEN.with(|open| open.try_borrow_mut().ok()?.as_mut().map(job))
}

/// Opens the menu with its lower left corner at this spot (in real pixels).
pub fn open(x: i32, y: i32, model: Model, on_choice: Rc<dyn Fn(Choice)>) -> Result<HWND> {
    close(); // in case one is still open
    let fonts = Fonts::load()?;
    let canvas = Canvas::new(view::MENU_WIDTH)?;
    unsafe {
        let program = GetModuleHandleW(None)?;
        let class_name = w!("KeyLightMenu");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: program.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time

        let (left, top, width, height) = fit_on_screen(x, y);
        let window = CreateWindowExW(
            // Always on top, and without a button of its own in the taskbar.
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("KeyLight menu"),
            WS_POPUP,
            left,
            top,
            width,
            height,
            None,
            None,
            Some(program.into()),
            None,
        )?;
        style_frame(window);
        colour_edge(window, model.night);
        let menu = Menu {
            window,
            model,
            pointed_at: None,
            on_choice,
            fonts,
            canvas,
        };
        OPEN.with(|open| *open.borrow_mut() = Some(menu));
        let _ = ShowWindow(window, SW_SHOW);
        // Being in front matters: losing that place is our sign to close.
        let _ = SetForegroundWindow(window);
        Ok(window)
    }
}

fn close() {
    if let Some(window) = with_open(|menu| menu.window) {
        let _ = unsafe { DestroyWindow(window) };
    }
}

/// Position and size in real pixels, so that the whole menu is visible.
fn fit_on_screen(x: i32, y: i32) -> (i32, i32, i32, i32) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut dpi_y) = (96, 96);
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    let pixels = |dips: f32| (dips * dpi as f32 / 96.0).round() as i32;
    let (width, height) = (pixels(view::MENU_WIDTH), pixels(view::MENU_HEIGHT));
    // The "work area" is the screen without the taskbar. Stay a bit away from it.
    let (area, gap) = (info.rcWork, pixels(8.0));
    // `min` and then `max`: if it doesn't fit, the top left corner wins.
    let left = x.min(area.right - width - gap).max(area.left + gap);
    let top = (y - height)
        .min(area.bottom - height - gap)
        .max(area.top + gap);
    (left, top, width, height)
}

impl Menu {
    fn point_at(&mut self, choice: Option<Choice>) {
        let choice = choice.filter(|&c| view::can_choose(c, self.model.mode));
        if self.pointed_at != choice {
            self.pointed_at = choice;
            self.redraw();
        }
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn paint(&mut self) {
        let (fonts, model, pointed_at) = (&self.fonts, &self.model, self.pointed_at);
        let painted = self.canvas.paint(self.window, |target| {
            view::draw_menu(target, fonts, model, pointed_at)
        });
        if painted == Painted::TryAgain {
            self.redraw();
        }
    }

    fn mouse_moved(&mut self, x: f32, y: f32) {
        // Ask Windows to tell us when the mouse leaves the menu.
        let mut request = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.window,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut request) };
        self.point_at(view::choice_at(x, y));
    }

    /// Moves to the next choice that can be used: 1 = down, -1 = up.
    fn move_by(&mut self, direction: isize) {
        let count = CHOICES.len() as isize;
        // Start just outside the list, so the first step lands on its first item.
        let start = if direction > 0 { -1 } else { count };
        let mut i = self.pointed_at.map_or(start, |choice| choice as isize);
        for _ in 0..count {
            // `rem_euclid` is a remainder that is never negative, like Python's `%`.
            i = (i + direction).rem_euclid(count);
            let choice = CHOICES[i as usize];
            if view::can_choose(choice, self.model.mode) {
                self.point_at(Some(choice));
                return;
            }
        }
    }
}

/// Closes the menu and then reports the choice. In this order, because the
/// choice may open another window or end the whole program.
fn choose(choice: Option<Choice>) {
    let on_choice = with_open(|menu| {
        choice
            .filter(|&c| view::can_choose(c, menu.model.mode))
            .map(|c| (c, menu.on_choice.clone()))
    });
    if let Some((choice, on_choice)) = on_choice.flatten() {
        close();
        on_choice(choice);
    }
}

extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(window), None) };
            with_open(Menu::paint);
        }
        WM_MOUSEMOVE => {
            let (x, y) = to_dips(window, view::MENU_WIDTH, position(lparam));
            with_open(|menu| menu.mouse_moved(x, y));
        }
        WM_MOUSELEAVE => {
            with_open(|menu| menu.point_at(None));
        }
        // Menus react to both mouse buttons.
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = to_dips(window, view::MENU_WIDTH, position(lparam));
            choose(view::choice_at(x, y));
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wparam.0 as u16) {
            VK_DOWN => {
                with_open(|menu| menu.move_by(1));
            }
            VK_UP => {
                with_open(|menu| menu.move_by(-1));
            }
            VK_RETURN | VK_SPACE => choose(with_open(|menu| menu.pointed_at).flatten()),
            VK_ESCAPE => close(),
            _ => {}
        },
        // Another window came to the front: you clicked somewhere else. Posting
        // the message lets Windows finish switching before we close.
        WM_ACTIVATE if wparam.0 as u32 & 0xFFFF == WA_INACTIVE => {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        WM_ERASEBKGND => return LRESULT(1), // we draw every pixel ourselves
        WM_DESTROY => {
            // Take the menu out first and drop it when nothing is borrowed any more.
            let menu = OPEN.with(|open| open.try_borrow_mut().ok().and_then(|mut m| m.take()));
            drop(menu);
            tidy_memory();
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
