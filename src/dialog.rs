//! QUESTIONS AND MESSAGES: the small window the installer uses, and every error.
//!
//! Windows has ready-made message boxes, but they look like Windows and not like
//! KeyLight. This one has our logo at the top, some text, sometimes a few
//! switches, and one or two buttons.
//!
//! It is MODAL: the function `ask` only returns once you have answered, like
//! Python's `input()`.

use crate::canvas::{colour_edge, key_counts, position, style_frame, to_dips, Canvas, Painted};
use crate::settings::Settings;
use crate::settings_window::{windows_uses_dark_mode, work_area};
use crate::view::{area, Fonts, Look, Pen};
use std::cell::RefCell;
use std::mem::size_of;
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WIDTH: f32 = 380.0;
const MARGIN: f32 = 28.0;
const INNER: f32 = WIDTH - 2.0 * MARGIN;
/// Where the text starts, below the logo key and the title.
const TEXT_TOP: f32 = 174.0;
const KEY_HEIGHT: f32 = 38.0;
const SWITCH_HEIGHT: f32 = 28.0;
const GAP: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    /// Shows our logo.
    Fine,
    /// Shows a dark key with an exclamation mark.
    Problem,
}

pub struct Question<'a> {
    pub mood: Mood,
    pub title: &'a str,
    pub text: &'a str,
    /// Up to two switches: their name, and whether they start switched on.
    pub switches: &'a [(&'a str, bool)],
    /// One or two buttons. The first is the main one, which Enter presses.
    pub buttons: &'a [&'a str],
}

pub struct Reply {
    /// Which button you pressed, or `None` if you closed the window.
    pub button: Option<usize>,
    /// How the switches were set at that moment.
    pub switches: Vec<bool>,
}

/// Something you can click.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Switch(usize),
    Button(usize),
    Close,
}

/// Where everything goes. The text decides how tall the window is.
struct Layout {
    text_height: f32,
    switches: usize,
    buttons: usize,
}

impl Layout {
    fn buttons_top(&self) -> f32 {
        let below_text = TEXT_TOP + self.text_height + 20.0;
        if self.switches > 0 {
            below_text + SWITCH_HEIGHT + 20.0
        } else {
            below_text
        }
    }

    fn height(&self) -> f32 {
        self.buttons_top() + (KEY_HEIGHT + GAP) * self.buttons as f32 + 14.0
    }

    fn place(&self, item: Item) -> D2D_RECT_F {
        match item {
            // Switches sit next to each other.
            Item::Switch(i) => {
                let width = INNER / self.switches as f32;
                let y = TEXT_TOP + self.text_height + 20.0;
                area(MARGIN + width * i as f32, y, width, SWITCH_HEIGHT)
            }
            // Buttons go below each other, with the main one on top.
            Item::Button(i) => {
                let y = self.buttons_top() + (KEY_HEIGHT + GAP) * i as f32;
                area(MARGIN, y, INNER, KEY_HEIGHT)
            }
            Item::Close => area(WIDTH - 42.0, 10.0, 32.0, 32.0),
        }
    }

    /// Everything you can reach with Tab, in order.
    fn items(&self) -> Vec<Item> {
        let switches = (0..self.switches).map(Item::Switch);
        switches
            .chain((0..self.buttons).map(Item::Button))
            .collect()
    }

    /// Where the up and down arrows go. The switches are one row, and every button is a
    /// row of its own.
    fn up_or_down(&self, from: Option<Item>, down: bool) -> Item {
        match (from, down) {
            // Start at the main button, which is also the one that Enter presses.
            (None, _) | (Some(Item::Switch(_)), true) => Item::Button(0),
            (Some(Item::Button(0)), false) if self.switches > 0 => Item::Switch(0),
            (Some(Item::Button(i)), false) if i > 0 => Item::Button(i - 1),
            (Some(Item::Button(i)), true) if i + 1 < self.buttons => Item::Button(i + 1),
            (Some(item), _) => item, // there is nothing further
        }
    }

    fn item_at(&self, x: f32, y: f32) -> Option<Item> {
        let mut all = self.items();
        all.push(Item::Close);
        all.into_iter().find(|&item| {
            let r = self.place(item);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }
}

struct Dialog {
    window: HWND,
    mood: Mood,
    title: String,
    text: String,
    switches: Vec<(String, bool)>,
    buttons: Vec<String>,
    layout: Layout,
    hover: Option<Item>,
    press: Option<Item>,
    focus: Option<Item>,
    /// `Some` once you have answered.
    answer: Option<Option<usize>>,
    look: Look,
    fonts: Fonts,
    canvas: Option<Canvas>,
}

// The same arrangement as in settings_window.rs.
thread_local! {
    static OPEN: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

fn with_open<R>(job: impl FnOnce(&mut Dialog) -> R) -> Option<R> {
    OPEN.with(|open| open.try_borrow_mut().ok()?.as_mut().map(job))
}

/// Shows a message with an OK button.
pub fn tell(owner: Option<HWND>, mood: Mood, title: &str, text: &str) {
    let question = Question {
        mood,
        title,
        text,
        switches: &[],
        buttons: &["OK"],
    };
    ask(owner, &question);
}

/// Shows the window and waits for your answer. `owner` is a window that can't be
/// used in the meantime.
pub fn ask(owner: Option<HWND>, question: &Question) -> Reply {
    let already_open = with_open(|_| ()).is_some();
    if already_open || open(owner, question).is_err() {
        // Something is wrong with our own window, so use a plain one from
        // Windows. A question then counts as "no".
        let text = HSTRING::from(format!("{}\n\n{}", question.title, question.text));
        unsafe { MessageBoxW(owner, &text, w!("KeyLight"), MB_OK) };
        return Reply {
            button: None,
            switches: Vec::new(),
        };
    }

    // Our own message loop, just until there is an answer. The rest of the app
    // keeps working, because its messages pass through here too.
    let mut message = MSG::default();
    while with_open(|open| open.answer.is_none()).unwrap_or(false) {
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            0 => {
                // The whole program is ending. Pass that on to the main loop.
                unsafe { PostQuitMessage(0) };
                break;
            }
            -1 => break,
            _ => unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }

    // Free the owner BEFORE closing, or Windows would bring some other program to
    // the front.
    if let Some(owner) = owner {
        let _ = unsafe { EnableWindow(owner, true) };
    }
    let dialog = OPEN.with(|open| open.borrow_mut().take());
    let Some(dialog) = dialog else {
        return Reply {
            button: None,
            switches: Vec::new(),
        };
    };
    let _ = unsafe { DestroyWindow(dialog.window) };
    Reply {
        button: dialog.answer.flatten(),
        switches: dialog.switches.iter().map(|(_, on)| *on).collect(),
    }
}

fn open(owner: Option<HWND>, question: &Question) -> Result<()> {
    let fonts = Fonts::load()?;
    let canvas = Canvas::new(WIDTH)?;
    let layout = Layout {
        text_height: fonts.height_of(question.text, INNER)?,
        switches: question.switches.len(),
        buttons: question.buttons.len(),
    };
    let night = Settings::load()
        .night
        .unwrap_or_else(windows_uses_dark_mode);
    unsafe {
        let program = GetModuleHandleW(None)?;
        let class_name = w!("KeyLightDialog");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: program.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(program.into()), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time
        let window = CreateWindowExW(
            WS_EX_APPWINDOW, // show it in the taskbar
            class_name,
            w!("KeyLight"),
            WS_POPUP | WS_SYSMENU,
            0,
            0,
            100,
            100,
            owner,
            None,
            Some(program.into()),
            None,
        )?;
        // Now we know the screen, so we can work out the size and the middle.
        let scale = GetDpiForWindow(window) as f32 / 96.0;
        let (width, height) = ((WIDTH * scale) as i32, (layout.height() * scale) as i32);
        let screen = work_area(window);
        let x = (screen.left + screen.right - width) / 2;
        let y = (screen.top + screen.bottom - height) / 2;
        let _ = SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER);
        style_frame(window);
        colour_edge(window, night);
        let dialog = Dialog {
            window,
            mood: question.mood,
            title: question.title.to_string(),
            text: question.text.to_string(),
            switches: question
                .switches
                .iter()
                .map(|(name, on)| (name.to_string(), *on))
                .collect(),
            buttons: question.buttons.iter().map(|b| b.to_string()).collect(),
            layout,
            hover: None,
            press: None,
            focus: None,
            answer: None,
            look: Look::still(night),
            fonts,
            canvas: Some(canvas),
        };
        OPEN.with(|open| *open.borrow_mut() = Some(dialog));
        if let Some(owner) = owner {
            let _ = EnableWindow(owner, false);
        }
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(window);
    }
    Ok(())
}

impl Dialog {
    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn paint(&mut self) {
        // Take the canvas out for a moment, so that `draw` can use the rest.
        let Some(mut canvas) = self.canvas.take() else {
            return;
        };
        let painted = canvas.paint(self.window, |target| {
            self.draw(&Pen::new(target, &self.fonts, &self.look)?)
        });
        self.canvas = Some(canvas);
        if painted == Painted::TryAgain {
            self.redraw();
        }
    }

    fn draw(&self, pen: &Pen) -> Result<()> {
        match self.mood {
            Mood::Fine => pen.logo(WIDTH / 2.0, 32.0)?,
            Mood::Problem => pen.problem_key(WIDTH / 2.0, 42.0),
        }
        pen.heading(&self.title, area(MARGIN, 136.0, INNER, 30.0));
        let text = area(MARGIN, TEXT_TOP, INNER, self.layout.text_height);
        pen.paragraph(&self.text, text);
        pen.close_button(
            self.layout.place(Item::Close),
            self.hover == Some(Item::Close),
        );
        for item in self.layout.items() {
            let rect = self.layout.place(item);
            let hover = self.hover == Some(item);
            // A key only goes down while the mouse is still on it.
            let down = hover && self.press == Some(item);
            match item {
                Item::Switch(i) => {
                    let (label, on) = &self.switches[i];
                    pen.tick_key(rect, label, *on, hover, down);
                }
                // The main button is lit.
                Item::Button(i) => pen.button_key(rect, &self.buttons[i], i == 0, hover, down),
                Item::Close => {}
            }
            if self.focus == Some(item) {
                pen.ring(rect);
            }
        }
        Ok(())
    }

    fn use_item(&mut self, item: Item) {
        match item {
            Item::Switch(i) => self.switches[i].1 = !self.switches[i].1,
            Item::Button(i) => self.answer = Some(Some(i)),
            Item::Close => self.answer = Some(None),
        }
        self.redraw();
    }

    fn point_at(&mut self, item: Option<Item>) {
        if self.hover != item {
            self.hover = item;
            self.redraw();
        }
    }

    fn mouse_moved(&mut self, x: f32, y: f32) {
        // Ask Windows to tell us when the mouse leaves the window.
        let mut request = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.window,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut request) };
        self.point_at(self.layout.item_at(x, y));
    }

    fn key_pressed(&mut self, key: VIRTUAL_KEY, shift: bool) {
        match key {
            VK_ESCAPE => self.answer = Some(None),
            VK_RETURN => self.use_item(self.focus.unwrap_or(Item::Button(0))),
            VK_SPACE => {
                if let Some(item) = self.focus {
                    self.use_item(item);
                }
            }
            VK_UP | VK_DOWN => {
                self.focus = Some(self.layout.up_or_down(self.focus, key == VK_DOWN));
                self.redraw();
            }
            VK_TAB | VK_LEFT | VK_RIGHT => {
                let items = self.layout.items();
                let back = key == VK_LEFT || (key == VK_TAB && shift);
                let now = items.iter().position(|&item| Some(item) == self.focus);
                let next = match (now, back) {
                    (None, false) => 0,
                    (None, true) => items.len() - 1,
                    (Some(i), false) => (i + 1) % items.len(),
                    (Some(i), true) => (i + items.len() - 1) % items.len(),
                };
                self.focus = Some(items[next]);
                self.redraw();
            }
            _ => {}
        }
    }
}

extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let dips = |spot: POINT| to_dips(window, WIDTH, spot);
    match message {
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(window), None) };
            with_open(Dialog::paint);
        }
        WM_MOUSEMOVE => {
            let (x, y) = dips(position(lparam));
            with_open(|open| open.mouse_moved(x, y));
        }
        WM_MOUSELEAVE => {
            with_open(|open| open.point_at(None));
        }
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(window) };
            let (x, y) = dips(position(lparam));
            with_open(|open| {
                open.focus = None;
                open.press = open.layout.item_at(x, y);
                open.redraw();
            });
        }
        WM_LBUTTONUP => {
            let (x, y) = dips(position(lparam));
            with_open(|open| {
                let pressed = open.press.take();
                // Only counts if you let go on the same key.
                if let Some(item) = pressed.filter(|_| open.layout.item_at(x, y) == pressed) {
                    open.use_item(item);
                }
                open.redraw();
            });
            let _ = unsafe { ReleaseCapture() };
        }
        // Something interrupted a click, for example Alt+Tab.
        WM_CAPTURECHANGED => {
            with_open(|open| {
                open.press = None;
                open.redraw();
            });
        }
        WM_KEYDOWN => {
            let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
            let key = VIRTUAL_KEY(wparam.0 as u16);
            if key_counts(key, lparam) {
                with_open(|open| open.key_pressed(key, shift));
            }
        }
        // Pressing Alt alone would open a menu we don't have, and the next Enter would
        // go to that menu instead of to us. The settings window does the same.
        WM_SYSCOMMAND if wparam.0 as u32 & 0xFFF0 == SC_KEYMENU && lparam.0 == 0 => {}
        // You can drag the window by its top, except by the close button.
        WM_NCHITTEST => {
            let mut spot = position(lparam);
            let _ = unsafe { ScreenToClient(window, &mut spot) };
            let (x, y) = dips(spot);
            let title = y < 42.0 && x < WIDTH - 42.0;
            return LRESULT(if title { HTCAPTION } else { HTCLIENT } as isize);
        }
        WM_NCLBUTTONDBLCLK => {}
        WM_ERASEBKGND => return LRESULT(1),
        WM_DPICHANGED => {
            // Moved to a screen with another scaling: take the size Windows suggests.
            let r = unsafe { *(lparam.0 as *const RECT) };
            let (width, height) = (r.right - r.left, r.bottom - r.top);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = unsafe { SetWindowPos(window, None, r.left, r.top, width, height, flags) };
        }
        WM_SIZE => {
            with_open(|open| open.redraw());
        }
        // Alt+F4 means "no answer". `ask` closes the window.
        WM_CLOSE => {
            with_open(|open| open.answer = Some(None));
        }
        // The window is gone, and it wasn't `ask` that closed it: that one first takes the
        // dialog out of `OPEN`. Windows does this if the owner disappears. Nobody can
        // answer any more, so stop waiting, or `ask` would never return.
        WM_DESTROY => {
            with_open(|open| open.answer = open.answer.or(Some(None)));
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_overlaps_and_everything_fits() {
        let layout = Layout {
            text_height: 48.0,
            switches: 2,
            buttons: 2,
        };
        let items = layout.items();
        for (i, &a) in items.iter().enumerate() {
            let r = layout.place(a);
            assert!(r.left >= MARGIN && r.right <= WIDTH - MARGIN + 0.01);
            assert!(r.bottom < layout.height());
            for &b in &items[i + 1..] {
                let s = layout.place(b);
                let apart = r.right <= s.left
                    || s.right <= r.left
                    || r.bottom <= s.top
                    || s.bottom <= r.top;
                assert!(apart, "{a:?} and {b:?} overlap");
            }
        }
        // The main button is above the other one.
        assert!(layout.place(Item::Button(0)).top < layout.place(Item::Button(1)).top);
        // Up and down follow what you see.
        let go = |from, down| layout.up_or_down(from, down);
        assert_eq!(go(None, true), Item::Button(0));
        assert_eq!(go(Some(Item::Switch(1)), true), Item::Button(0));
        assert_eq!(go(Some(Item::Button(0)), true), Item::Button(1));
        assert_eq!(go(Some(Item::Button(1)), true), Item::Button(1));
        assert_eq!(go(Some(Item::Button(0)), false), Item::Switch(0));
        // Every item can be clicked in its middle.
        for item in items {
            let r = layout.place(item);
            let middle = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            assert_eq!(layout.item_at(middle.0, middle.1), Some(item));
        }
    }
}
