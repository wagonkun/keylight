//! THE SETTINGS WINDOW: turns clicks and key presses into changes, and runs the
//! animations. What it all looks like is decided in view.rs.
//!
//! This file doesn't know about the keyboard light. When you change something it
//! calls a function it was given (`on_action`), and ui.rs does the rest.

use crate::canvas::{
    colour_edge, is_repeat, key_counts, let_windows_animate, position, style_frame, tidy_memory,
    to_dips, Canvas, Painted,
};
use crate::flight::{towards_taskbar, Flight, Moment, Stage};
use crate::little_keyboard::{scan_code, Held};
use crate::logic::{Contact, Level, Mode};
use crate::screen_clock::ScreenClock;
use crate::settings::{Settings, OVERRIDE_LIMITS, TYPING_LIMITS, WINDOW_LIMITS};
use crate::tray;
use crate::view::{self, is_slider, Control, Direction, Fonts, Look, Model, CONTROLS};
use std::cell::RefCell;
use std::mem::size_of;
use std::rc::Rc;
use std::time::Instant;
use windows::core::{w, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient, UpdateWindow, ValidateRect,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const STYLE: WINDOW_STYLE = WINDOW_STYLE(
    WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_THICKFRAME.0,
);
/// How close to the edge (in DIPs) you can grab the window to resize it, and how
/// far from a corner that still counts as the corner.
const EDGE: f32 = 6.0;
const CORNER: f32 = 16.0;
/// How far the window stays from the taskbar and the edge of the screen, in DIPs.
const GAP: f32 = 12.0;
/// Our name for the timer that drives the animations in the window.
const ANIMATION: usize = 1;
/// The window itself moves each time the screen shows a new picture. This is the message
/// that says so. See screen_clock.rs.
const NEXT_PICTURE: u32 = WM_APP + 5;
/// While the screen is off there may be no new pictures, and then the window would never
/// arrive or close. So this slow timer moves it too, every so many milliseconds.
const FLIGHT: usize = 2;
const FLIGHT_BACKUP: u32 = 100;
/// Two more: save a slider you moved, and see whether you went to another program.
const SAVE: usize = 3;
const LOOK_AWAY: usize = 4;
/// Save this long after the last step, in milliseconds. Holding an arrow key makes about
/// 30 steps per second, and writing the file each time would be a waste.
const SAVE_AFTER: u32 = 400;
/// How long another window must be in front before ours goes away, in milliseconds.
/// Windows sometimes puts something else in front for just a moment.
const LOOK_AWAY_FOR: u32 = 100;
/// How often we look after that, if we can't tell yet whether you are gone.
const LOOK_AGAIN: u32 = 250;

/// What you did in the window.
#[derive(Clone, Copy)]
pub enum Action {
    Change {
        settings: Settings,
        /// False while you are still dragging a slider.
        finished: bool,
        /// You chose Dim or Bright, so let the real light show what that looks like.
        show_light: bool,
    },
    Pause,
    Resume,
    /// Switch Ctrl+Alt+K on or off. Not a `Change`, because it may fail. The app says what
    /// came of it with `show_shortcut`.
    PauseShortcut(bool),
    /// The window has gone. (Not when KeyLight itself ends.)
    Closed,
}

struct SettingsWindow {
    window: HWND,
    model: Model,
    /// What is on screen now. It moves step by step towards what `model` asks for.
    look: Look,
    hover: Option<Control>,
    press: Option<Control>,
    /// What you used last, with the mouse or the keyboard. Tab and the arrow keys go on
    /// from there.
    last_used: Option<Control>,
    /// Has a slider moved without being saved yet?
    unsaved: bool,
    /// How far the mouse wheel has turned towards its next step.
    wheel: i32,
    /// Does the window stay open when you click somewhere else? See `open`.
    stays: bool,
    /// The keys you are holding down, to light them up on the little keyboard.
    held: Held,
    /// When the last animation step was drawn. `None` = nothing is moving.
    last_step: Option<Instant>,
    /// Is an edge being dragged?
    resizing: bool,
    /// The way from or to the taskbar. `None` = at home.
    journey: Option<Journey>,
    /// Which way the taskbar is. See `towards_taskbar`.
    way: (f32, f32),
    /// `Rc` lets several places share one value, by counting who still uses it.
    /// (Python does this for every value; in C++ it is `shared_ptr`.)
    on_action: Rc<dyn Fn(Action)>,
    fonts: Fonts,
    canvas: Canvas,
}

/// The window is on its way.
struct Journey {
    flight: Flight,
    /// When we last moved. `None` = we haven't yet.
    last: Option<Instant>,
    /// Says when to move. It stops when the journey is thrown away. The `_` tells Rust that
    /// we never use it ourselves.
    _clock: ScreenClock,
}

// Only one settings window can be open, and it lives here while it is.
// `RefCell` checks the borrowing rules while the program runs instead of while
// it compiles: only one place at a time may change what is inside.
thread_local! {
    static OPEN: RefCell<Option<SettingsWindow>> = const { RefCell::new(None) };
}

/// Runs `job` on the open window. Returns `None` if there is no window, or if we
/// are already busy with it: Windows sometimes sends a message while we are
/// still handling another one, and then it's best to leave things alone.
fn with_open<R>(job: impl FnOnce(&mut SettingsWindow) -> R) -> Option<R> {
    OPEN.with(|open| open.try_borrow_mut().ok()?.as_mut().map(job))
}

/// Opens the window, or brings it to the front if it is open already.
///
/// `icon` is the middle of the tray icon, and the window opens near it. `None` = we don't
/// know where it is.
///
/// `stays` is about what happens when you click in another program. True = the window
/// stays, like a normal one. False = it goes away by itself, like Windows' own pop-ups by
/// the clock. That is for a window you open from the tray: to click the icon again, you
/// often have to open the pop-up with hidden icons first, because it closes as soon as
/// you use our window. If you drag or minimise the window, it stays after all.
pub fn open(
    model: Model,
    icon: Option<POINT>,
    stays: bool,
    on_action: Rc<dyn Fn(Action)>,
) -> Result<HWND> {
    let already_open = with_open(|open| {
        // If it is just flying away, call it back.
        if let Some(journey) = &mut open.journey {
            journey.flight.turn(false);
        }
        open.stays |= stays; // `|=` is "or": once it stays, it keeps doing so
        open.window
    });
    if let Some(window) = already_open {
        unsafe {
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = SetForegroundWindow(window);
        }
        return Ok(window);
    }

    unsafe {
        let program = GetModuleHandleW(None)?;
        let class_name = w!("KeyLightSettings");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: program.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // The logo, for the taskbar and Alt+Tab. build.rs stores it as number 1.
            // (The preview has no logo; `unwrap_or_default` then means "none".)
            hIcon: LoadIconW(Some(program.into()), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time

        // Prepare everything that can fail before the window exists.
        let fonts = Fonts::load()?;
        let canvas = Canvas::new(view::WIDTH)?;

        let percent = model.settings.window_percent;
        let (width, height) = window_size(GetDpiForSystem(), percent);
        // The clock and the icons are usually in the bottom right corner.
        let icon = icon.unwrap_or(POINT {
            x: GetSystemMetrics(SM_CXSCREEN),
            y: GetSystemMetrics(SM_CYSCREEN),
        });
        let window = CreateWindowExW(
            // LAYERED means that Windows can make the whole window see-through.
            WS_EX_LAYERED,
            class_name,
            w!("KeyLight"),
            STYLE,
            // Around the icon for now, so that it is on the same screen.
            icon.x - width / 2,
            icon.y - height / 2,
            width,
            height,
            None,
            None,
            Some(program.into()),
            None,
        )?;
        // Only now do we know which screen the window is on, so correct the size
        // for its scaling, and put the window right above the tray icon.
        let (width, _) = window_size(GetDpiForWindow(window), percent);
        let screen = work_area(window);
        let width = width.min(widest(screen));
        let height = height_for(width);
        let gap = (GAP * GetDpiForWindow(window) as f32 / 96.0) as i32;
        let (x, y) = place_for((width, height), icon, tray::popup(), screen, gap);
        let _ = SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER);
        let place = RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        };
        style_frame(window);
        let state = SettingsWindow {
            window,
            model,
            look: Look::goal(&model, None, None, &Held::NONE),
            hover: None,
            press: None,
            last_used: None,
            unsaved: false,
            wheel: 0,
            stays,
            held: Held::NONE,
            last_step: None,
            resizing: false,
            journey: None,
            way: towards_taskbar(place, icon),
            on_action,
            fonts,
            canvas,
        };
        colour_edge(window, model.night);
        OPEN.with(|open| *open.borrow_mut() = Some(state));
        // A layered window stays invisible until we say how solid it is.
        if with_open(|open| open.take_off(false)) != Some(true) {
            set_alpha(window, 255);
        }
        let _ = ShowWindow(window, SW_SHOW);
        // Draw it now instead of "soon". The first time takes longest, and it would hold up
        // the first steps of the flight.
        let _ = UpdateWindow(window);
        let _ = SetForegroundWindow(window);
        Ok(window)
    }
}

/// The open window, if there is one.
pub fn window() -> Option<HWND> {
    with_open(|open| open.window)
}

/// Can you see the window? Not if it is closed, minimised or behind another window.
///
/// Asking "is it in front?" doesn't work for a click on the tray icon, because that
/// click has just put the taskbar in front. So look at the screen instead: which window
/// is at the spot where the middle of ours should be?
pub fn is_in_sight() -> bool {
    let staying = with_open(|open| {
        let journey = open.journey.as_ref();
        let leaving = journey.is_some_and(|journey| journey.flight.is_leaving());
        (!leaving).then_some(open.window)
    });
    let Some(window) = staying.flatten() else {
        return false;
    };
    let mut place = RECT::default();
    unsafe {
        if IsIconic(window).as_bool() || GetWindowRect(window, &mut place).is_err() {
            return false; // "iconic" is Windows' old word for minimised
        }
        let middle = POINT {
            x: (place.left + place.right) / 2,
            y: (place.top + place.bottom) / 2,
        };
        WindowFromPoint(middle) == window
    }
}

/// Have you gone to another program, and not to KeyLight or a part of Windows itself?
///
/// The taskbar doesn't count because our tray icon is there. You may be about to click
/// it again, or Windows' pop-up with hidden icons may still be open from the last click.
///
/// The Alt+Tab list, the Start menu and the lock screen don't count either: you only pass
/// through those, and may come straight back. What they have in common is that they lie
/// on top of all other windows, even when you use another one ("topmost").
fn you_went_elsewhere() -> bool {
    let mut process = 0;
    unsafe {
        let front = GetForegroundWindow();
        GetWindowThreadProcessId(front, Some(&mut process));
        // Sometimes nothing is in front, for example while the screen is locked.
        let nothing = front.is_invalid();
        // Our own windows are the tray menu and error messages.
        let ours = process == GetCurrentProcessId();
        let passing_through = GetWindowLongPtrW(front, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        !(nothing || ours || passing_through || tray::is_taskbar(front))
    }
}

/// Sends the window back to the taskbar, if it is open. It closes when it gets there.
pub fn close() {
    // While one of our messages waits for an answer, the window behind it is disabled.
    // Windows would take the message away together with this window, so answer it first.
    if window().is_some_and(|window| !unsafe { IsWindowEnabled(window) }.as_bool()) {
        return;
    }
    if with_open(|open| open.take_off(true)) == Some(false) {
        close_and_tell();
    }
}

/// Closes the window, and tells the app that you did.
fn close_and_tell() {
    // Closing throws the window's data away, so get the function out first.
    let on_action = with_open(|open| open.on_action.clone());
    close_now();
    if let Some(on_action) = on_action {
        on_action(Action::Closed);
    }
}

/// Closes the window at once, for when KeyLight itself is ending.
pub fn close_now() {
    if let Some(window) = window() {
        let _ = unsafe { DestroyWindow(window) };
    }
}

/// Shows other settings, for when a change turned out to be impossible.
pub fn show_settings(settings: Settings) {
    with_open(|open| {
        open.model.settings = settings;
        open.refresh();
    });
}

/// Tells the window what KeyLight and the light are doing now.
pub fn show_state(mode: Mode, light: Level, contact: Contact) {
    with_open(|open| {
        open.model.mode = mode;
        open.model.light = light;
        open.model.contact = contact;
        open.refresh();
    });
}

/// Tells the window whether Ctrl+Alt+K works now.
pub fn show_shortcut(works: bool) {
    with_open(|open| {
        open.model.shortcut_works = works;
        open.refresh();
    });
}

/// Does Windows itself use dark mode for apps?
pub fn windows_uses_dark_mode() -> bool {
    // The REGISTRY is Windows' own database of settings.
    let mut light: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut _ as *mut _),
            Some(&mut size),
        )
    };
    result.is_ok() && light == 0
}

/// What to remember after a click on the day/night switch. `None` = follow Windows.
///
/// Did you pick the same as Windows? Then there is nothing special to remember, and we
/// follow Windows again. That way there is a way back without an extra button. If you pick
/// the other one, it stays that way, also when Windows changes later.
fn own_choice(night: bool, windows_is_dark: bool) -> Option<bool> {
    (night != windows_is_dark).then_some(night)
}

/// Makes the whole window see-through: 0 = invisible, 255 = solid.
pub fn set_alpha(window: HWND, alpha: u8) {
    let _ = unsafe { SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA) };
}

/// Has animation been switched off in Windows' accessibility settings?
pub fn animations_are_off() -> bool {
    let mut on = BOOL::from(true);
    let pointer = &mut on as *mut _ as *mut _;
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(pointer),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && !on.as_bool()
}

/// The window's size in real pixels.
fn window_size(dpi: u32, percent: u32) -> (i32, i32) {
    // DPI = dots per inch. 96 means 100 %, 144 means 150 %.
    let scale = dpi as f32 / 96.0 * percent as f32 / 100.0;
    let width = (view::WIDTH * scale).round() as i32;
    (width, height_for(width))
}

/// The window always keeps its shape, so the width decides the height.
fn height_for(width: i32) -> i32 {
    (width as f32 * view::HEIGHT / view::WIDTH).round() as i32
}

/// The part of the screen that isn't covered by the taskbar.
pub fn work_area(window: HWND) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            // Windows doesn't say. Use the whole main screen instead.
            info.rcWork.right = GetSystemMetrics(SM_CXSCREEN);
            info.rcWork.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
    }
    info.rcWork
}

/// Where the window should open: its top left corner.
///
/// It goes right above the tray icon, with the middle of the window above the middle of
/// the icon. But Windows keeps icons it hides in a little pop-up, which opens above the
/// taskbar. If our icon is in there, the window goes above the middle of the whole
/// pop-up, so that the two line up.
pub fn place_for(
    (width, height): (i32, i32),
    icon: POINT,
    popup: Option<RECT>,
    screen: RECT,
    gap: i32,
) -> (i32, i32) {
    let mut middle = icon.x;
    let (mut top, mut bottom) = (screen.top, screen.bottom);
    if let Some(popup) = popup {
        let across = popup.left..popup.right;
        let down = popup.top..popup.bottom;
        if across.contains(&icon.x) && down.contains(&icon.y) {
            middle = (popup.left + popup.right) / 2;
        }
        // Stay clear of the pop-up. Its rectangle has an invisible edge about as wide as
        // our gap, so we don't need another gap there.
        if popup.top > (screen.top + screen.bottom) / 2 {
            bottom = bottom.min(popup.top + gap);
        } else {
            top = top.max(popup.bottom - gap);
        }
    }
    (
        near(middle, width, screen.left, screen.right, gap),
        near(icon.y, height, top, bottom, gap),
    )
}

/// Where something of this size starts if its middle should be as close to `middle` as
/// possible, without leaving the space between `start` and `end`. This works for one
/// direction, so we use it twice: once from left to right and once from top to bottom.
///
/// The taskbar isn't part of that space. So with the usual taskbar, the window ends up
/// right above it. With a taskbar on the left, it ends up to the right of it.
fn near(middle: i32, size: i32, start: i32, end: i32, gap: i32) -> i32 {
    // A window that nearly fills the space leaves less room for the gaps.
    let gap = gap.min((end - start - size) / 2).max(0);
    // Around the middle would be ideal. `min` and `max` push it back into the space.
    (middle - size / 2).min(end - size - gap).max(start + gap)
}

/// The widest the window can be and still fit in this part of the screen.
fn widest(screen: RECT) -> i32 {
    let height = screen.bottom - screen.top;
    let for_height = (height as f32 * view::WIDTH / view::HEIGHT) as i32;
    for_height.min(screen.right - screen.left)
}

/// Which edge or corner is at this spot (in DIPs)? The answer is one of Windows'
/// hit-test codes, or `None` if you aren't near the edge.
fn edge_at(x: f32, y: f32, height: f32) -> Option<u32> {
    let near = |distance: f32| distance < EDGE;
    let (right, bottom) = (view::WIDTH - x, height - y);
    if !(near(x) || near(y) || near(right) || near(bottom)) {
        return None;
    }
    // Corners reach a bit further along the edges, so they are easy to grab.
    let (l, t) = (x < CORNER, y < CORNER);
    let (r, b) = (right < CORNER, bottom < CORNER);
    Some(match (l, t, r, b) {
        (true, true, ..) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, _, true, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTTOP,
        (_, _, true, _) => HTRIGHT,
        _ => HTBOTTOM,
    })
}

/// Corrects the size while you drag an edge, so that the window keeps its shape
/// and stays between `min` and `max` wide. The opposite side stays where it is.
fn keep_shape(rect: RECT, edge: u32, min: i32, max: i32) -> RECT {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    // Dragging the top or bottom edge means you are choosing the height.
    let wanted = if edge == WMSZ_TOP || edge == WMSZ_BOTTOM {
        (height as f32 * view::WIDTH / view::HEIGHT).round() as i32
    } else {
        width
    };
    let width = wanted.min(max).max(min);
    let height = height_for(width);
    let mut new = rect;
    if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
        new.left = rect.right - width;
    } else {
        new.right = rect.left + width;
    }
    if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
        new.top = rect.bottom - height;
    } else {
        new.bottom = rect.top + height;
    }
    new
}

impl SettingsWindow {
    // --- Drawing and animation ---

    /// Something changed: start moving towards the new look.
    fn refresh(&mut self) {
        if animations_are_off() {
            self.look = self.goal();
        } else if self.last_step.is_none() {
            self.last_step = Some(Instant::now());
            // Ask for a WM_TIMER message about 60 times a second. The timer only
            // runs while something moves, so an idle window costs nothing.
            unsafe { SetTimer(Some(self.window), ANIMATION, 15, None) };
        }
        self.redraw();
    }

    fn goal(&self) -> Look {
        Look::goal(&self.model, self.hover, self.press, &self.held)
    }

    fn animate(&mut self) {
        let now = Instant::now();
        let before = self.last_step.replace(now).unwrap_or(now);
        let goal = self.goal();
        let moving = self.look.step(&goal, (now - before).as_secs_f32());
        if !moving {
            self.last_step = None;
            let _ = unsafe { KillTimer(Some(self.window), ANIMATION) };
        }
        self.redraw();
    }

    /// Starts the flight from the taskbar, or back to it. Returns false if there is
    /// nothing to see, because you don't want animations or the window is minimised.
    fn take_off(&mut self, leaving: bool) -> bool {
        if let Some(journey) = &mut self.journey {
            journey.flight.turn(leaving);
            return true;
        }
        let mut place = RECT::default();
        unsafe {
            if animations_are_off()
                || IsIconic(self.window).as_bool()
                || GetWindowRect(self.window, &mut place).is_err()
            {
                return false;
            }
            // `let ... else` is for when we can't go on without the value.
            let Some(clock) = ScreenClock::start(self.window, NEXT_PICTURE) else {
                return false;
            };
            let home = POINT {
                x: place.left,
                y: place.top,
            };
            let scale = GetDpiForWindow(self.window) as f32 / 96.0;
            let flight = Flight::new(home, self.way, scale, leaving);
            self.journey = Some(Journey {
                flight,
                last: None,
                _clock: clock,
            });
            let_windows_animate(self.window, false);
            self.follow(flight.moment());
            SetTimer(Some(self.window), FLIGHT, FLIGHT_BACKUP, None);
        }
        true
    }

    /// The next step of the flight. Returns true if the window has to close now.
    fn fly(&mut self) -> bool {
        let Some(journey) = &mut self.journey else {
            return false; // a message that was still on its way
        };
        let now = Instant::now();
        // The first message only starts the clock. By then the window has been drawn.
        let last = journey.last.replace(now).unwrap_or(now);
        let stage = journey.flight.step((now - last).as_secs_f32());
        let moment = journey.flight.moment();
        self.follow(moment);
        if stage == Stage::Arrived {
            self.land();
        }
        stage == Stage::Gone
    }

    /// Puts the window where the flight says it should be.
    fn follow(&self, moment: Moment) {
        let (x, y) = (moment.place.x, moment.place.y);
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(self.window, None, x, y, 0, 0, flags) };
        set_alpha(self.window, moment.alpha);
    }

    /// Ends the flight. The window stays where it is.
    fn land(&mut self) {
        if self.journey.take().is_some() {
            let _ = unsafe { KillTimer(Some(self.window), FLIGHT) };
            set_alpha(self.window, 255);
            let_windows_animate(self.window, true);
        }
    }

    /// Asks Windows to send us WM_PAINT soon.
    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn paint(&mut self) {
        let (fonts, model, look) = (&self.fonts, &self.model, &self.look);
        let painted = self
            .canvas
            .paint(self.window, |target| view::draw(target, fonts, model, look));
        if painted == Painted::TryAgain {
            self.redraw();
        }
    }

    /// You let go of the window. If you were resizing it, remember the new size.
    fn let_go(&mut self) -> Option<Action> {
        // Windows also calls this after a move. The window may be smaller than
        // you chose, to fit on this screen, and that isn't worth remembering.
        if !std::mem::take(&mut self.resizing) {
            return None;
        }
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.window, &mut rect).ok()? };
        let (normal, _) = window_size(unsafe { GetDpiForWindow(self.window) }, 100);
        let percent = (rect.right as f32 / normal as f32 * 100.0).round() as u32;
        let percent = percent.clamp(WINDOW_LIMITS.0, WINDOW_LIMITS.1);
        if percent == self.model.settings.window_percent {
            return None; // the same size as before
        }
        self.model.settings.window_percent = percent;
        Some(self.changed(true))
    }

    // --- Mouse ---

    fn mouse_moved(&mut self, x: f32, y: f32) -> Option<Action> {
        // Ask Windows to tell us when the mouse leaves the window.
        let mut request = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.window,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut request) };

        self.point_at(self.control_at(x, y));
        // While a slider is held down, moving the mouse drags it.
        match self.press {
            Some(slider @ (Control::TypingTime | Control::OverrideTime)) => self.drag(slider, x),
            _ => None,
        }
    }

    /// Which control is here? One that can't be used now doesn't count.
    fn control_at(&self, x: f32, y: f32) -> Option<Control> {
        view::control_at(x, y).filter(|&control| self.model.can_use(control))
    }

    fn point_at(&mut self, control: Option<Control>) {
        if self.hover != control {
            self.hover = control;
            self.refresh();
        }
    }

    fn mouse_pressed(&mut self, x: f32, y: f32) -> Option<Action> {
        self.model.focus = None; // hide the focus ring when you use the mouse
        self.press = self.control_at(x, y);
        self.last_used = self.press.or(self.last_used);
        self.refresh();
        match self.press {
            Some(slider @ (Control::TypingTime | Control::OverrideTime)) => self.drag(slider, x),
            _ => None,
        }
    }

    fn mouse_released(&mut self, x: f32, y: f32) -> Option<Action> {
        // `take` gets the value out and leaves `None` behind.
        let pressed = self.press.take()?;
        self.refresh();
        match pressed {
            Control::TypingTime | Control::OverrideTime => Some(self.changed(true)),
            // Only counts if you let go on the same control. Moving away first is
            // the usual way to change your mind.
            _ if self.control_at(x, y) == Some(pressed) => self.activate(pressed),
            _ => None,
        }
    }

    /// Sets a slider to where the mouse is.
    fn drag(&mut self, slider: Control, x: f32) -> Option<Action> {
        let part = view::slider_fraction(x);
        let ((min, max), step, _) = slider_range(slider);
        let steps = (part * (max - min) as f32 / step as f32).round() as u32;
        self.set_slider(slider, min + steps * step)
    }

    /// The mouse wheel turned above this spot. Up means more.
    fn wheel_turned(&mut self, x: f32, y: f32, amount: i32) -> Option<Action> {
        let slider = self.control_at(x, y).filter(|&c| is_slider(c));
        let Some(slider) = slider else {
            self.wheel = 0;
            return None;
        };
        // One click of a wheel counts as 120. A touchpad sends many smaller amounts, so
        // add them up until they are worth a step.
        self.wheel += amount;
        let steps = self.wheel / WHEEL_DELTA as i32;
        self.wheel %= WHEEL_DELTA as i32;
        self.move_slider(slider, steps)
    }

    // --- Keyboard ---

    /// Lights up a key on the little keyboard for as long as you hold it.
    fn key_went_down(&mut self, code: u16) {
        if let Some(place) = self.held.press(code) {
            self.look.light_key(place);
            self.refresh();
        }
    }

    fn key_came_up(&mut self, code: u16) {
        if self.held.release(code) {
            self.refresh();
        }
    }

    /// From now on we won't hear about keys coming up, so don't leave them lit.
    fn forget_keys(&mut self) {
        self.held = Held::NONE;
        self.model.shortcuts = false;
        self.refresh();
    }

    /// Shows the shortcuts for as long as you hold Ctrl.
    ///
    /// We ask Windows which keys are down, at every key press. Keeping track ourselves
    /// would go wrong if we ever missed that Ctrl came up: the next letter you typed
    /// would then change a setting.
    fn watch_ctrl(&mut self) {
        // The AltGr key on many keyboards tells Windows that it is Ctrl and Alt together.
        // You use it to type letters, so it isn't a shortcut.
        let show = is_down(VK_CONTROL) && !is_down(VK_MENU); // "menu" is an old name for Alt
        if self.model.shortcuts != show {
            self.model.shortcuts = show;
            self.refresh();
        }
    }

    fn key_pressed(&mut self, key: VIRTUAL_KEY, shift: bool, repeated: bool) -> Option<Action> {
        if self.model.shortcuts {
            // For letters, numbers and the space bar, Windows' number for a key is the
            // same as the number of the character: 65 is both the A key and "A".
            let letter = char::from(key.0 as u8);
            if let Some(control) = view::control_for(letter) {
                // Holding Ctrl+P mustn't pause and resume thirty times a second.
                return if repeated {
                    None
                } else {
                    self.use_shortcut(control)
                };
            }
        }
        // Where are you? If there is no ring yet, at whatever you used last.
        let here = self.model.focus.or(self.last_used);
        let slider = here.filter(|&c| is_slider(c));
        match (key, slider) {
            (VK_TAB, _) => self.next_control(here, shift),
            (VK_SPACE | VK_RETURN, _) => {
                // This one does need the ring: a space may also be part of a sentence
                // you are typing to see the little keyboard light up.
                let control = self.model.focus.filter(|&c| !is_slider(c))?;
                self.look.tap(control);
                self.refresh();
                return self.activate(control);
            }
            (VK_LEFT, Some(slider)) => return self.nudge(slider, -1),
            (VK_RIGHT, Some(slider)) => return self.nudge(slider, 1),
            // Windows calls Page Up "prior" and Page Down "next".
            (VK_PRIOR, Some(slider)) => return self.nudge(slider, slider_range(slider).2),
            (VK_NEXT, Some(slider)) => return self.nudge(slider, -slider_range(slider).2),
            // A thousand steps is more than any slider has, so this goes to the end.
            (VK_HOME, Some(slider)) => return self.nudge(slider, -1000),
            (VK_END, Some(slider)) => return self.nudge(slider, 1000),
            (VK_LEFT, None) => self.go(here, Direction::Left),
            (VK_RIGHT, None) => self.go(here, Direction::Right),
            (VK_UP, _) => self.go(here, Direction::Up),
            (VK_DOWN, _) => self.go(here, Direction::Down),
            (VK_ESCAPE, _) => return self.activate(Control::Close),
            _ => {}
        }
        None
    }

    /// Ctrl and a letter: the same as clicking that control.
    fn use_shortcut(&mut self, control: Control) -> Option<Action> {
        // Ctrl+P pauses, and Ctrl+P again resumes.
        let control = match control {
            Control::Paused if self.model.mode == Mode::Paused => Control::Automatic,
            other => other,
        };
        if is_slider(control) {
            self.focus_on(control); // now the arrow keys move it
            return None;
        }
        self.look.tap(control);
        self.refresh();
        self.activate(control)
    }

    /// Puts the ring around a control.
    fn focus_on(&mut self, control: Control) {
        self.model.focus = Some(control);
        self.last_used = Some(control);
        self.redraw();
    }

    /// The Tab key: to the next control, or to the one before with Shift.
    fn next_control(&mut self, here: Option<Control>, back: bool) {
        // Going back is the same as going forward through the list in reverse.
        let mut list: Vec<Control> = CONTROLS.into();
        if back {
            list.reverse();
        }
        let place = here.and_then(|here| list.iter().position(|&c| c == here));
        // `cycle` makes the list go round: after the last comes the first.
        let start = place.map_or(0, |i| i + 1);
        let mut following = list.iter().copied().cycle().skip(start).take(list.len());
        if let Some(next) = following.find(|&c| self.model.can_use(c)) {
            self.focus_on(next);
        }
    }

    /// An arrow key: to the control that lies in that direction.
    fn go(&mut self, here: Option<Control>, towards: Direction) {
        let Some(here) = here else {
            return self.next_control(None, false); // the first one
        };
        let mut next = view::neighbour(here, towards);
        while let Some(control) = next.filter(|&c| !self.model.can_use(c)) {
            next = view::neighbour(control, towards); // skip it
        }
        // Nothing there? Then at least show where you are.
        self.focus_on(next.unwrap_or(here));
    }

    /// Moves a slider with the keyboard.
    fn nudge(&mut self, slider: Control, steps: i32) -> Option<Action> {
        self.focus_on(slider);
        self.move_slider(slider, steps)
    }

    /// Moves a slider by some steps, and makes sure that it will be saved.
    fn move_slider(&mut self, slider: Control, steps: i32) -> Option<Action> {
        let (_, step, _) = slider_range(slider);
        let now = match slider {
            Control::TypingTime => self.model.settings.typing_seconds,
            _ => self.model.settings.override_seconds,
        };
        // "saturating" = stop at zero instead of going below it.
        let action = self.set_slider(slider, now.saturating_add_signed(steps * step as i32))?;
        self.unsaved = true;
        // Setting a timer that is already running starts it again. So this one only
        // goes off once you have stopped.
        unsafe { SetTimer(Some(self.window), SAVE, SAVE_AFTER, None) };
        Some(action)
    }

    /// Saves a slider that was moved by `move_slider`.
    fn save(&mut self) -> Option<Action> {
        let _ = unsafe { KillTimer(Some(self.window), SAVE) };
        // `take` hands us the old value and leaves `false` behind.
        std::mem::take(&mut self.unsaved).then(|| self.changed(true))
    }

    // --- Changes ---

    /// Moves a slider. It isn't saved yet, because you may not have finished.
    fn set_slider(&mut self, slider: Control, value: u32) -> Option<Action> {
        let ((min, max), _, _) = slider_range(slider);
        let value = value.clamp(min, max);
        let settings = &mut self.model.settings;
        let place = match slider {
            Control::TypingTime => &mut settings.typing_seconds,
            _ => &mut settings.override_seconds,
        };
        if *place == value {
            return None;
        }
        *place = value;
        self.redraw();
        Some(self.changed(false))
    }

    fn changed(&self, finished: bool) -> Action {
        Action::Change {
            settings: self.model.settings,
            finished,
            show_light: false,
        }
    }

    /// A control was clicked, or chosen with the keyboard.
    fn activate(&mut self, control: Control) -> Option<Action> {
        if !self.model.can_use(control) {
            return None;
        }
        // `PostMessageW` puts a message in our own queue, for after this one.
        // Closing right here would remove the window while we're still using it.
        let post = |message: u32, value: u32| {
            let value = WPARAM(value as usize);
            let _ = unsafe { PostMessageW(Some(self.window), message, value, LPARAM(0)) };
        };
        let settings = &mut self.model.settings;
        let sources = &mut settings.sources;
        match control {
            // Already so? Then there is nothing to do.
            Control::Automatic if self.model.mode == Mode::Automatic => return None,
            Control::Automatic => return Some(Action::Resume),
            Control::Paused if self.model.mode == Mode::Paused => return None,
            Control::Paused => return Some(Action::Pause),
            Control::Minimise => {
                post(WM_SYSCOMMAND, SC_MINIMIZE);
                return None;
            }
            Control::Close => {
                post(WM_CLOSE, 0);
                return None;
            }
            Control::TypingTime | Control::OverrideTime => return None,
            Control::Dim => settings.brightness = Level::Dim,
            Control::Bright => settings.brightness = Level::Bright,
            // `x = !x` flips true and false.
            Control::ThisLaptop => sources.built_in_keyboard = !sources.built_in_keyboard,
            Control::OtherKeys => sources.external_keyboards = !sources.external_keyboards,
            Control::Touchpad => sources.touchpad = !sources.touchpad,
            Control::Mouse => sources.mouse = !sources.mouse,
            Control::StartWithWindows => settings.start_with_windows = !settings.start_with_windows,
            Control::PauseShortcut => {
                return Some(Action::PauseShortcut(!self.model.shortcut_works));
            }
            Control::DayNight => {
                self.model.night = !self.model.night;
                settings.night = own_choice(self.model.night, windows_uses_dark_mode());
                colour_edge(self.window, self.model.night);
            }
        }
        self.refresh();
        Some(Action::Change {
            settings: self.model.settings,
            finished: true,
            // Also if it was that already: maybe you just want to see it.
            show_light: matches!(control, Control::Dim | Control::Bright),
        })
    }

    /// Windows' own light/dark setting may have changed. Follow it, unless you
    /// have made your own choice.
    fn follow_windows_theme(&mut self) {
        if self.model.settings.night.is_none() {
            self.model.night = windows_uses_dark_mode();
            colour_edge(self.window, self.model.night);
            self.refresh();
        }
    }
}

/// A slider's limits, how many seconds one step is, and how many steps Page Up takes.
fn slider_range(slider: Control) -> ((u32, u32), u32, i32) {
    match slider {
        Control::TypingTime => (TYPING_LIMITS, 1, 5),
        _ => (OVERRIDE_LIMITS, 10, 6), // 6 x 10 seconds is a minute
    }
}

extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let done = LRESULT(0);
    match message {
        WM_PAINT => {
            // Tell Windows we are dealing with it. This comes first, so that a
            // redraw requested while painting isn't cancelled by it.
            let _ = unsafe { ValidateRect(Some(window), None) };
            with_open(|open| open.paint());
            done
        }
        WM_TIMER if wparam.0 == ANIMATION => {
            with_open(|open| open.animate());
            done
        }
        // `|` is "or", and the `if` belongs to both.
        NEXT_PICTURE | WM_TIMER if message == NEXT_PICTURE || wparam.0 == FLIGHT => {
            // First finish with the window's data, and only then destroy the window.
            if with_open(|open| open.fly()) == Some(true) {
                close_and_tell();
            }
            done
        }
        WM_TIMER if wparam.0 == SAVE => {
            tell_app(with_open(|open| open.save()));
            done
        }
        WM_TIMER if wparam.0 == LOOK_AWAY => {
            let may_go = with_open(|open| !open.stays) == Some(true);
            if !may_go || you_went_elsewhere() {
                let _ = unsafe { KillTimer(Some(window), LOOK_AWAY) };
                if may_go {
                    close();
                }
            } else {
                unsafe { SetTimer(Some(window), LOOK_AWAY, LOOK_AGAIN, None) };
            }
            done
        }
        // Our window came to the front, or another one did. The lower half of `wparam`
        // says which.
        WM_ACTIVATE => {
            let left = wparam.0 as u32 & 0xFFFF == WA_INACTIVE;
            unsafe {
                if left {
                    SetTimer(Some(window), LOOK_AWAY, LOOK_AWAY_FOR, None);
                } else {
                    let _ = KillTimer(Some(window), LOOK_AWAY);
                }
                DefWindowProcW(window, message, wparam, lparam)
            }
        }
        // You are dragging the window to a place of your own, so it's here to stay.
        WM_MOVING => {
            with_open(|open| open.stays = true);
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        // The close button, Esc, Alt+F4 or "Close window" in the taskbar. Without this,
        // Windows would destroy the window at once.
        WM_CLOSE => {
            close();
            done
        }
        // You grabbed or minimised the window while it was still arriving. Then it is
        // yours, so stop moving it.
        WM_ENTERSIZEMOVE => {
            with_open(|open| open.land());
            done
        }
        WM_MOUSEMOVE => {
            let (x, y) = dips(window, position(lparam));
            tell_app(with_open(|open| open.mouse_moved(x, y)));
            done
        }
        WM_MOUSEWHEEL => {
            // Unlike the other mouse messages, this one gives a place on the screen.
            let mut spot = position(lparam);
            let _ = unsafe { ScreenToClient(window, &mut spot) };
            let (x, y) = dips(window, spot);
            // How far it turned is in the upper half of `wparam`, and can be negative.
            let amount = i32::from((wparam.0 >> 16) as i16);
            tell_app(with_open(|open| open.wheel_turned(x, y, amount)));
            done
        }
        WM_MOUSELEAVE => {
            with_open(|open| open.point_at(None));
            done
        }
        WM_LBUTTONDOWN => {
            // Keep getting mouse messages, even if you drag out of the window.
            unsafe { SetCapture(window) };
            let (x, y) = dips(window, position(lparam));
            tell_app(with_open(|open| open.mouse_pressed(x, y)));
            done
        }
        WM_LBUTTONUP => {
            let (x, y) = dips(window, position(lparam));
            tell_app(with_open(|open| open.mouse_released(x, y)));
            let _ = unsafe { ReleaseCapture() };
            done
        }
        // Something interrupted a click, for example Alt+Tab.
        WM_CAPTURECHANGED => {
            tell_app(with_open(|open| {
                let pressed = open.press.take()?;
                open.refresh();
                // A half-finished drag still counts, so save where it ended.
                matches!(pressed, Control::TypingTime | Control::OverrideTime)
                    .then(|| open.changed(true))
            }));
            done
        }
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(wparam.0 as u16);
            tell_app(with_open(|open| {
                open.key_went_down(scan_code(lparam.0));
                open.watch_ctrl();
                // `then` runs the closure only if the condition is true. It gives an
                // Option of an Option here, and `flatten` makes that a single one.
                key_counts(key, lparam)
                    .then(|| open.key_pressed(key, is_down(VK_SHIFT), is_repeat(lparam)))
                    .flatten()
            }));
            done
        }
        WM_KEYUP => {
            with_open(|open| {
                open.key_came_up(scan_code(lparam.0));
                open.watch_ctrl();
            });
            done
        }
        // Keys pressed together with Alt, and Alt itself. Windows also needs these,
        // for example for Alt+F4.
        WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let code = scan_code(lparam.0);
            with_open(|open| {
                match message {
                    WM_SYSKEYDOWN => open.key_went_down(code),
                    _ => open.key_came_up(code),
                }
                open.watch_ctrl();
            });
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        // Pressing Alt alone would open a menu, and we don't have one. Windows would
        // wait for you to choose from it, and the next key would be lost.
        WM_SYSCOMMAND if wparam.0 as u32 & 0xFFF0 == SC_KEYMENU && lparam.0 == 0 => done,
        // We won't hear about keys coming up while another window is in front, and
        // neither while Windows shows the window menu (Alt+Space).
        WM_KILLFOCUS | WM_ENTERMENULOOP | WM_EXITMENULOOP => {
            with_open(|open| open.forget_keys());
            done
        }
        // "How much room do the title bar and borders need?" None: we draw our own.
        WM_NCCALCSIZE => done,
        // -1 stops Windows from drawing its own title bar when we lose focus.
        WM_NCACTIVATE => unsafe { DefWindowProcW(window, message, wparam, LPARAM(-1)) },
        // "What is at this spot?" Calling the top strip a title bar makes Windows
        // let you drag the window by it.
        WM_NCHITTEST => {
            let mut spot = position(lparam);
            let _ = unsafe { ScreenToClient(window, &mut spot) };
            let (x, y) = dips(window, spot);
            let mut rect = RECT::default();
            let _ = unsafe { GetClientRect(window, &mut rect) };
            let corner = POINT {
                x: rect.right,
                y: rect.bottom,
            };
            if let Some(edge) = edge_at(x, y, dips(window, corner).1) {
                return LRESULT(edge as isize);
            }
            let on_title_bar = y < view::TITLE_BAR && x < view::TITLE_BUTTONS;
            LRESULT(if on_title_bar { HTCAPTION } else { HTCLIENT } as isize)
        }
        WM_ERASEBKGND => LRESULT(1), // we draw every pixel ourselves
        // The window moved to a screen with a different scaling.
        WM_DPICHANGED => {
            // `lparam` is the address of the position Windows suggests.
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            let (x, y) = (suggested.left, suggested.top);
            let width = (suggested.right - suggested.left).min(widest(work_area(window)));
            let height = height_for(width);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = unsafe { SetWindowPos(window, None, x, y, width, height, flags) };
            done
        }
        // You are dragging an edge. `lparam` is the address of the size Windows is
        // about to use, and we may change it. TRUE (1) says that we did.
        WM_SIZING => {
            let rect = unsafe { &mut *(lparam.0 as *mut RECT) };
            let dpi = unsafe { GetDpiForWindow(window) };
            let (min, _) = window_size(dpi, WINDOW_LIMITS.0);
            let (max, _) = window_size(dpi, WINDOW_LIMITS.1);
            with_open(|open| open.resizing = true);
            *rect = keep_shape(
                *rect,
                wparam.0 as u32,
                min,
                max.min(widest(work_area(window))),
            );
            LRESULT(1)
        }
        // Double-clicking an edge would make Windows stretch the window from the top
        // to the bottom of the screen, and ours has to keep its shape.
        WM_NCLBUTTONDBLCLK => done,
        WM_SIZE => {
            with_open(|open| {
                if wparam.0 as u32 == SIZE_MINIMIZED {
                    open.land();
                    open.stays = true; // you want to find it in the taskbar later
                }
                open.redraw();
            });
            done
        }
        WM_EXITSIZEMOVE => {
            tell_app(with_open(|open| open.let_go()));
            done
        }
        WM_SETTINGCHANGE => {
            with_open(|open| open.follow_windows_theme());
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_DESTROY => {
            // Take the state out first and drop it afterwards, when nothing is
            // borrowed any more.
            let state = OPEN.with(|open| open.try_borrow_mut().ok().and_then(|mut o| o.take()));
            // Did you close the window right after moving a slider? Then save it now.
            if let Some(open) = state.as_ref().filter(|open| open.unsaved) {
                (open.on_action)(open.changed(true));
            }
            drop(state);
            tidy_memory();
            done
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Are you holding this key down?
fn is_down(key: VIRTUAL_KEY) -> bool {
    // Windows sets the highest bit if so, which makes the number negative.
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// Turns real pixels into the DIPs that view.rs works with.
fn dips(window: HWND, spot: POINT) -> (f32, f32) {
    to_dips(window, view::WIDTH, spot)
}

/// Passes what you did on to the rest of the app.
///
/// By now `with_open` has finished, so the app is free to call `show_state`.
/// Calling it from inside would mean borrowing the window twice.
fn tell_app(action: Option<Option<Action>>) {
    // `flatten` turns "maybe a maybe" into a plain "maybe".
    if let Some(action) = action.flatten() {
        if let Some(on_action) = with_open(|open| open.on_action.clone()) {
            on_action(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_the_same_as_windows_follows_windows_again() {
        for windows_is_dark in [true, false] {
            let other = !windows_is_dark;
            assert_eq!(own_choice(other, windows_is_dark), Some(other));
            assert_eq!(own_choice(windows_is_dark, windows_is_dark), None);
        }
    }

    #[test]
    fn resizing_keeps_the_shape_and_the_opposite_side() {
        let start = RECT {
            left: 100,
            top: 100,
            right: 700, // dragged to 600 wide
            bottom: 200,
        };
        let new = keep_shape(start, WMSZ_RIGHT, 300, 900);
        assert_eq!((new.left, new.top, new.right), (100, 100, 700));
        assert_eq!(new.bottom - new.top, height_for(600));
        // From the top left corner, the lower right corner must not move.
        let new = keep_shape(start, WMSZ_TOPLEFT, 300, 500);
        assert_eq!((new.right, new.bottom), (700, 200));
        assert_eq!(new.right - new.left, 500); // no wider than allowed
    }

    /// A rectangle in one line, to keep the tests short.
    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Numbers measured on a real laptop: 1920 x 1080, with a taskbar of 60.
    const SCREEN: (i32, i32, i32, i32) = (0, 0, 1920, 1020);
    const POPUP: (i32, i32, i32, i32) = (1439, 927, 1732, 1020);

    #[test]
    fn the_window_lines_up_with_the_hidden_icons() {
        let (l, t, r, b) = SCREEN;
        let screen = rect(l, t, r, b);
        let (l, t, r, b) = POPUP;
        let popup = rect(l, t, r, b);
        let arrow = POINT { x: 1585, y: 1050 };
        // Every size you can choose that has room to spare on the right.
        for width in 200..=640 {
            let size = (width, 600);
            // Wherever our icon is in the pop-up, as much of the window sticks out on
            // the left as on the right (or one pixel more, for an odd width).
            for x in [1440, 1485, 1585, 1731] {
                let icon = POINT { x, y: 973 };
                let (left, top) = place_for(size, icon, Some(popup), screen, 15);
                let sticks_out = (popup.left - left, left + width - popup.right);
                assert!((sticks_out.0 - sticks_out.1).abs() <= 1, "{sticks_out:?}");
                assert_eq!(top + 600, popup.top);
            }
            // With the pop-up closed, Windows says our icon is at the arrow that opens
            // it. The window then has to be in the same place from left to right.
            let (left, top) = place_for(size, arrow, None, screen, 15);
            assert_eq!(left, 1585 - width / 2);
            assert_eq!(top + 600, 1020 - 15);
        }
    }

    #[test]
    fn the_window_stays_on_the_screen() {
        let screen = rect(0, 0, 1920, 1020);
        let place = |size, x, y| place_for(size, POINT { x, y }, None, screen, 15);
        // An icon on the taskbar itself: right above it, or as close as it gets.
        assert_eq!(place((466, 673), 1500, 1050), (1500 - 233, 1020 - 673 - 15));
        assert_eq!(place((466, 673), 1900, 1050).0, 1920 - 466 - 15);
        // A window as tall as the screen still fits exactly.
        assert_eq!(place((706, 1020), 1585, 1050), (1920 - 706 - 15, 0));
        // It doesn't fit above the pop-up: then at least its top stays on the screen.
        let popup = Some(rect(1439, 927, 1732, 1020));
        let icon = POINT { x: 1485, y: 973 };
        assert_eq!(place_for((706, 1020), icon, popup, screen, 15).1, 0);

        // A taskbar at the top, with its pop-up below it.
        let screen = rect(0, 60, 1920, 1080);
        let popup = Some(rect(1439, 60, 1732, 153));
        let icon = POINT { x: 1485, y: 107 };
        let place = place_for((466, 673), icon, popup, screen, 15);
        assert_eq!(place, (1585 - 233, 153));
        // A taskbar on the left, and a second screen to the left of the main one.
        assert_eq!(near(30, 500, 60, 1920, 12), 60 + 12);
        assert_eq!(near(-100, 500, -1920, 0, 12), -500 - 12);
    }

    #[test]
    fn every_edge_keeps_the_shape() {
        let start = RECT {
            left: 0,
            top: 0,
            right: 460,
            bottom: 1077, // 1.5 times the normal height
        };
        // Up and down, the height decides, and the opposite side stays put.
        let new = keep_shape(start, WMSZ_BOTTOM, 300, 900);
        assert_eq!((new.top, new.right, new.bottom), (0, 690, 1077));
        let new = keep_shape(start, WMSZ_TOP, 300, 900);
        assert_eq!((new.top, new.right, new.bottom), (0, 690, 1077));
        let new = keep_shape(start, WMSZ_LEFT, 500, 900);
        assert_eq!((new.left, new.right), (-40, 460)); // no narrower than allowed
    }

    #[test]
    fn the_window_fits_on_low_and_on_narrow_screens() {
        let screen = |right, bottom| RECT {
            left: 0,
            top: 0,
            right,
            bottom,
        };
        assert!(height_for(widest(screen(1536, 816))) <= 816);
        assert_eq!(widest(screen(400, 2000)), 400);
    }

    #[test]
    fn no_control_lies_under_an_edge() {
        for control in view::CONTROLS {
            let place = view::place(control);
            for (x, y) in [(place.left, place.top), (place.right, place.bottom)] {
                assert_eq!(edge_at(x, y, view::HEIGHT), None, "{control:?}");
            }
        }
    }

    #[test]
    fn only_the_edges_resize() {
        let (w, h) = (view::WIDTH, view::HEIGHT);
        assert_eq!(edge_at(w / 2.0, h / 2.0, h), None);
        assert_eq!(edge_at(2.0, h / 2.0, h), Some(HTLEFT));
        assert_eq!(edge_at(w - 2.0, h - 10.0, h), Some(HTBOTTOMRIGHT));
        assert_eq!(edge_at(w / 2.0, h - 1.0, h), Some(HTBOTTOM));
    }
}
