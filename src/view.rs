//! THE LOOK: where everything in the settings window sits and how it is drawn.
//!
//! One idea runs through the design: EVERYTHING IS A KEY. A switch is a keycap
//! that lights up when it is on, a slider is a strip of small lights, and the
//! keyboard at the top glows along with the real one.
//!
//! Windows' ready-made buttons can't look like that, so we draw everything
//! ourselves with Direct2D, the graphics system built into Windows.
//!
//! All sizes are in DIPs (device-independent pixels). On a screen set to 150 %,
//! Direct2D turns one DIP into 1.5 real pixels, so everything stays sharp.

use crate::input::Sources;
use crate::little_keyboard::{place_of_letter, Held, KEYS, ROWS};
use crate::logic::{Contact, Level, Mode};
use crate::settings::{Settings, OVERRIDE_LIMITS, TYPING_LIMITS};
use crate::theme::{fade, hex, mix, Colour, Theme};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
};
use windows_numerics::Vector2;

/// The size of the window.
pub const WIDTH: f32 = 460.0;
pub const HEIGHT: f32 = 718.0;
/// The strip at the top that you can drag the window by.
pub const TITLE_BAR: f32 = 48.0;

/// From here to the right, that strip holds buttons instead.
pub const TITLE_BUTTONS: f32 = RIGHT - 132.0;

const LEFT: f32 = 28.0;
const RIGHT: f32 = WIDTH - 28.0;
const FULL: f32 = RIGHT - LEFT;
/// How far a key sticks up above its base.
const KEY_DEPTH: f32 = 4.0;
/// How far settings fade while they have no effect. More would look clearer, but then
/// the text would be hard to read.
const ASLEEP: f32 = 0.35;
/// What the bottom line says on the right, so that you can tell which KeyLight you have.
/// `env!` looks up the number in Cargo.toml while the program is being built, and `concat!`
/// glues the two texts together. So there is only one place where the number is written.
const VERSION: &str = concat!("Version ", env!("CARGO_PKG_VERSION"));
/// How many lights a slider has.
const LAMPS: usize = 40;

/// Everything in the window that you can click or reach with the Tab key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Automatic,
    Paused,
    Dim,
    Bright,
    TypingTime,
    OverrideTime,
    ThisLaptop,
    OtherKeys,
    Touchpad,
    Mouse,
    StartWithWindows,
    /// Ctrl+Alt+K in every program. See shortcut.rs.
    PauseShortcut,
    DayNight,
    Minimise,
    Close,
}

/// All controls, in the order the Tab key visits them.
pub const CONTROLS: [Control; 15] = [
    Control::Automatic,
    Control::Paused,
    Control::Dim,
    Control::Bright,
    Control::TypingTime,
    Control::OverrideTime,
    Control::ThisLaptop,
    Control::OtherKeys,
    Control::Touchpad,
    Control::Mouse,
    Control::StartWithWindows,
    Control::PauseShortcut,
    Control::DayNight,
    Control::Minimise,
    Control::Close,
];

/// The same controls the way you see them, row by row, for the arrow keys.
const GRID: [&[Control]; 7] = [
    &[Control::DayNight, Control::Minimise, Control::Close],
    &[Control::Automatic, Control::Paused],
    &[Control::Dim, Control::Bright],
    &[Control::TypingTime],
    &[Control::OverrideTime],
    &[
        Control::ThisLaptop,
        Control::OtherKeys,
        Control::Touchpad,
        Control::Mouse,
    ],
    &[Control::StartWithWindows, Control::PauseShortcut],
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Which control is next to this one? `None` = nothing further in that direction.
pub fn neighbour(from: Control, towards: Direction) -> Option<Control> {
    // Find the row, and the place in that row.
    let (row, column) = GRID.iter().enumerate().find_map(|(row, controls)| {
        let column = controls.iter().position(|&c| c == from)?;
        Some((row, column))
    })?;
    // `checked_sub` gives `None` instead of going below zero.
    let row = match towards {
        Direction::Left => return GRID[row].get(column.checked_sub(1)?).copied(),
        Direction::Right => return GRID[row].get(column + 1).copied(),
        Direction::Up => row.checked_sub(1)?,
        Direction::Down => row + 1,
    };
    // Up or down: take the one whose left side is closest to ours.
    let distance = |c: &Control| (place(*c).left - place(from).left).abs();
    GRID.get(row)?
        .iter()
        .copied()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

/// The key that works a control while you hold Ctrl. (A space is the space bar.)
///
/// Why not without Ctrl? Because people type in this window just to see the little
/// keyboard light up, and that mustn't change their settings.
pub fn shortcut(control: Control) -> char {
    match control {
        Control::Automatic => 'A',
        Control::Paused => 'P',
        Control::Dim => 'D',
        Control::Bright => 'B',
        Control::TypingTime => 'L',   // Lights out after
        Control::OverrideTime => 'F', // stay on For
        Control::ThisLaptop => '1',
        Control::OtherKeys => '2',
        Control::Touchpad => '3',
        Control::Mouse => '4',
        Control::StartWithWindows => ' ',
        Control::PauseShortcut => 'K', // the same letter as in Ctrl+Alt+K
        Control::DayNight => 'N',
        Control::Minimise => 'M',
        Control::Close => 'W', // as in most programs
    }
}

/// Which control does this key work, together with Ctrl?
pub fn control_for(letter: char) -> Option<Control> {
    CONTROLS.into_iter().find(|&c| shortcut(c) == letter)
}

pub fn is_slider(control: Control) -> bool {
    matches!(control, Control::TypingTime | Control::OverrideTime)
}

/// Where a control is. Drawing and clicking both use this, so they always agree.
pub fn place(control: Control) -> D2D_RECT_F {
    let source_width = (FULL - 3.0 * 12.0) / 4.0;
    let source = |i: f32| area(LEFT + (source_width + 12.0) * i, 552.0, source_width, 70.0);
    let half = (FULL - 12.0) / 2.0;
    match control {
        Control::DayNight => area(RIGHT - 128.0, 14.0, 56.0, 26.0),
        Control::Minimise => area(RIGHT - 54.0, 13.0, 28.0, 28.0),
        Control::Close => area(RIGHT - 20.0, 13.0, 28.0, 28.0),
        Control::Automatic => area(RIGHT - 180.0, 292.0, 84.0, 38.0),
        Control::Paused => area(RIGHT - 84.0, 292.0, 84.0, 38.0),
        Control::Dim => area(RIGHT - 180.0, 346.0, 84.0, 38.0),
        Control::Bright => area(RIGHT - 84.0, 346.0, 84.0, 38.0),
        Control::TypingTime => area(LEFT, 426.0, FULL, 24.0),
        Control::OverrideTime => area(LEFT, 486.0, FULL, 24.0),
        Control::ThisLaptop => source(0.0),
        Control::OtherKeys => source(1.0),
        Control::Touchpad => source(2.0),
        Control::Mouse => source(3.0),
        Control::StartWithWindows => area(LEFT, 642.0, half, 38.0),
        Control::PauseShortcut => area(RIGHT - half, 642.0, half, 38.0),
    }
}

/// Which control is at this spot, if any?
pub fn control_at(x: f32, y: f32) -> Option<Control> {
    CONTROLS.into_iter().find(|&control| {
        let r = place(control);
        x >= r.left && x < r.right && y >= r.top && y < r.bottom + KEY_DEPTH
    })
}

/// How far along a slider this spot is, from 0.0 (left) to 1.0 (right).
pub fn slider_fraction(x: f32) -> f32 {
    let lamp = FULL / LAMPS as f32;
    ((x - LEFT - lamp / 2.0) / (FULL - lamp)).clamp(0.0, 1.0)
}

/// WHAT the window shows.
#[derive(Clone, Copy)]
pub struct Model {
    pub settings: Settings,
    pub mode: Mode,
    /// What the real keyboard light is showing.
    pub light: Level,
    /// Can KeyLight control the light at the moment?
    pub contact: Contact,
    /// Night colours? (Already decided, whether by you or by Windows.)
    pub night: bool,
    /// The control the Tab key is on, once you have used the keyboard.
    pub focus: Option<Control>,
    /// Does Ctrl+Alt+K work now? Not if another program has those keys, for example.
    pub shortcut_works: bool,
    /// Are you holding Ctrl? Then the window shows which key does what.
    pub shortcuts: bool,
}

impl Model {
    /// Pausing makes no sense if KeyLight can't control the light in the first place.
    pub fn can_use(&self, control: Control) -> bool {
        let pauses = matches!(
            control,
            Control::Automatic | Control::Paused | Control::PauseShortcut
        );
        !(pauses && self.contact == Contact::Unsupported)
    }

    /// Are all four "Wakes up for" keys off? Then automatic mode never does anything.
    pub fn nothing_wakes_it(&self) -> bool {
        self.settings.sources == Sources::NONE
    }

    /// Do the settings for the light have no effect at the moment?
    fn is_asleep(&self) -> bool {
        self.mode == Mode::Paused || self.contact == Contact::Unsupported
    }

    /// Is this control switched on, and should it be lit?
    fn is_on(&self, control: Control) -> bool {
        let settings = &self.settings;
        match control {
            // After Fn+Space neither is lit: then you are in charge for a while.
            Control::Automatic => self.mode == Mode::Automatic && self.can_use(control),
            Control::Paused => self.mode == Mode::Paused && self.can_use(control),
            Control::Dim => settings.brightness == Level::Dim,
            Control::Bright => settings.brightness == Level::Bright,
            Control::ThisLaptop => settings.sources.built_in_keyboard,
            Control::OtherKeys => settings.sources.external_keyboards,
            Control::Touchpad => settings.sources.touchpad,
            Control::Mouse => settings.sources.mouse,
            Control::StartWithWindows => settings.start_with_windows,
            Control::PauseShortcut => self.shortcut_works,
            _ => false,
        }
    }
}

/// HOW it looks at this very moment, including half-finished animations.
/// Every number goes from 0.0 (not at all) to 1.0 (completely).
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    night: f32,
    glow: f32,
    /// How far the settings that have no effect now have faded.
    asleep: f32,
    /// How visible the shortcuts are.
    shortcuts: f32,
    // One number per control, in the order of the `Control` enum.
    on: [f32; CONTROLS.len()],
    hover: [f32; CONTROLS.len()],
    press: [f32; CONTROLS.len()],
    // One number per key of the little keyboard.
    typed: [f32; KEYS],
}

impl Look {
    /// How things should look once every animation has finished.
    pub fn goal(
        model: &Model,
        hover: Option<Control>,
        press: Option<Control>,
        held: &Held,
    ) -> Look {
        // `CONTROLS.map(f)` makes a new list by calling `f` on each item.
        // `f32::from` turns false into 0.0 and true into 1.0.
        Look {
            night: f32::from(model.night),
            glow: match model.light {
                Level::Off => 0.0,
                Level::Dim => 0.5,
                Level::Bright => 1.0,
            },
            asleep: f32::from(model.is_asleep()),
            shortcuts: f32::from(model.shortcuts),
            on: CONTROLS.map(|c| f32::from(model.is_on(c))),
            hover: CONTROLS.map(|c| f32::from(hover == Some(c))),
            press: CONTROLS.map(|c| f32::from(press == Some(c))),
            typed: held.as_numbers(),
        }
    }

    /// A look without animations, for the small windows in dialog.rs.
    pub fn still(night: bool) -> Look {
        Look {
            night: f32::from(night),
            glow: 1.0,
            asleep: 0.0,
            shortcuts: 0.0,
            on: [0.0; CONTROLS.len()],
            hover: [0.0; CONTROLS.len()],
            press: [0.0; CONTROLS.len()],
            typed: [0.0; KEYS],
        }
    }

    /// Moves a bit closer to the goal. Fast at first and slower near the end,
    /// which looks natural. Returns true while there is still some way to go.
    pub fn step(&mut self, goal: &Look, seconds: f32) -> bool {
        let part = |speed: f32| 1.0 - (-seconds * speed).exp();
        let approach = |value: &mut f32, goal: f32, part: f32| {
            *value += (goal - *value) * part;
            if (goal - *value).abs() < 0.004 {
                *value = goal; // close enough: finish
            }
        };
        approach(&mut self.night, goal.night, part(9.0));
        approach(&mut self.glow, goal.glow, part(12.0));
        approach(&mut self.asleep, goal.asleep, part(12.0));
        approach(&mut self.shortcuts, goal.shortcuts, part(24.0));
        for i in 0..CONTROLS.len() {
            approach(&mut self.on[i], goal.on[i], part(18.0));
            approach(&mut self.hover[i], goal.hover[i], part(20.0));
            approach(&mut self.press[i], goal.press[i], part(28.0));
        }
        for (typed, goal) in self.typed.iter_mut().zip(goal.typed) {
            approach(typed, goal, part(9.0)); // slowly, for a soft afterglow
        }
        self != goal
    }

    /// Pushes a key all the way down at once; it then comes up by itself.
    /// Used when you press a control with the keyboard.
    pub fn tap(&mut self, control: Control) {
        self.press[control as usize] = 1.0;
    }

    /// The same for a key on the little keyboard: it lights up at once, so that even
    /// a very quick key press can be seen.
    pub fn light_key(&mut self, place: usize) {
        self.typed[place] = 1.0;
    }
}

/// The logo is designed on a grid of 256 by 256. This is how large we draw it: 1 on the
/// grid becomes 0.4 DIP.
const LOGO_SCALE: f32 = 0.4;

/// Fonts are slow to look up, so we do that once and keep them.
pub struct Fonts {
    name: IDWriteTextFormat,
    status: IDWriteTextFormat,
    label: IDWriteTextFormat,
    small: IDWriteTextFormat,
    value: IDWriteTextFormat,
    key: IDWriteTextFormat,
    small_key: IDWriteTextFormat,
    version: IDWriteTextFormat,
    tiny_key: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    small_icon: IDWriteTextFormat,
    menu_icon: IDWriteTextFormat,
    badge: IDWriteTextFormat,
    title: IDWriteTextFormat,
    paragraph: IDWriteTextFormat,
    logo: IDWriteTextFormat,
    logo_problem: IDWriteTextFormat,
}

impl Fonts {
    pub fn load() -> Result<Fonts> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let make = |family: PCWSTR,
                    size: f32,
                    weight: DWRITE_FONT_WEIGHT,
                    align: DWRITE_TEXT_ALIGNMENT| unsafe {
            let format = factory.CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            format.SetTextAlignment(align)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            Ok::<_, windows::core::Error>(format)
        };
        // Bahnschrift comes with Windows. Its shapes are based on the lettering
        // of German road signs, which is close to what is printed on keycaps.
        let text = w!("Bahnschrift");
        // In this font every "letter" is a little picture.
        let icons = w!("Segoe Fluent Icons");
        let (normal, bold) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD);
        let left = DWRITE_TEXT_ALIGNMENT_LEADING;
        let centre = DWRITE_TEXT_ALIGNMENT_CENTER;
        Ok(Fonts {
            name: make(text, 18.0, bold, left)?,
            status: make(text, 22.0, bold, left)?,
            label: make(text, 15.0, normal, left)?,
            small: make(text, 13.0, normal, left)?,
            value: make(text, 15.0, bold, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            key: make(text, 14.0, bold, centre)?,
            small_key: make(text, 12.5, normal, centre)?,
            version: make(text, 13.0, normal, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            tiny_key: make(text, 9.5, bold, centre)?,
            icon: make(icons, 20.0, normal, centre)?,
            small_icon: make(icons, 11.0, normal, centre)?,
            menu_icon: make(icons, 12.0, normal, centre)?,
            badge: make(text, 11.0, bold, centre)?,
            title: make(text, 20.0, bold, centre)?,
            paragraph: make(text, 13.5, normal, centre)?,
            logo: make(text, 112.0 * LOGO_SCALE, bold, centre)?,
            logo_problem: make(text, 36.0, bold, centre)?,
        })
    }

    /// How tall a paragraph becomes when it has to fit in this width.
    pub fn height_of(&self, text: &str, width: f32) -> Result<f32> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = DWRITE_TEXT_METRICS::default();
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let layout = factory.CreateTextLayout(&text, &self.paragraph, width, 1000.0)?;
            layout.GetMetrics(&mut size)?;
        }
        Ok(size.height.ceil())
    }
}

/// A rectangle from its corner and size. (Direct2D wants all four edges.)
pub fn area(x: f32, y: f32, width: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

/// The same rectangle, `by` larger on every side (or smaller, if negative).
fn grow(r: D2D_RECT_F, by: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left - by,
        top: r.top - by,
        right: r.right + by,
        bottom: r.bottom + by,
    }
}

/// Draws the whole window. Call between BeginDraw and EndDraw.
pub fn draw(target: &ID2D1RenderTarget, fonts: &Fonts, model: &Model, look: &Look) -> Result<()> {
    let pen = Pen::new(target, fonts, look)?;
    let settings = &model.settings;

    pen.title_bar();
    pen.little_keyboard(LEFT, 60.0);

    // --- What KeyLight is doing ---
    let (headline, detail) = headline(model);
    let text = pen.theme.text;
    let quiet = pen.theme.quiet_text;
    pen.text(headline, &fonts.status, area(LEFT, 232.0, FULL, 28.0), text);
    pen.text(&detail, &fonts.small, area(LEFT, 260.0, FULL, 20.0), quiet);
    // Two keys, of which the lit one says what KeyLight is doing NOW. (This used to be
    // one button that said what you COULD do, which is easy to read the wrong way.)
    pen.text("Mode", &fonts.label, area(LEFT, 294.0, 150.0, 38.0), text);
    pen.key_with_text(Control::Automatic, "Automatic");
    pen.key_with_text(Control::Paused, "Paused");

    // --- Brightness ---
    pen.text(
        "Brightness",
        &fonts.label,
        area(LEFT, 348.0, 150.0, 38.0),
        text,
    );
    pen.key_with_text(Control::Dim, "Dim");
    pen.key_with_text(Control::Bright, "Bright");

    // --- Countdowns ---
    pen.light_strip(
        Control::TypingTime,
        "Lights out after",
        settings.typing_seconds,
        TYPING_LIMITS,
    );
    pen.light_strip(
        Control::OverrideTime,
        "If you turn it on yourself, stay on for",
        settings.override_seconds,
        OVERRIDE_LIMITS,
    );

    // --- Wake sources ---
    pen.text(
        "Wakes up for",
        &fonts.label,
        area(LEFT, 524.0, 200.0, 20.0),
        text,
    );
    pen.key_with_icon(Control::ThisLaptop, "\u{E7F8}", "This laptop");
    pen.key_with_icon(Control::OtherKeys, "\u{E765}", "External");
    pen.key_with_icon(Control::Touchpad, "\u{EFA5}", "Touchpad");
    pen.key_with_icon(Control::Mouse, "\u{E962}", "Mouse");

    // Everything up to here fades if it has no effect now. You can still change it.
    let first = if model.contact == Contact::Unsupported {
        Control::Automatic // then the mode doesn't matter either
    } else {
        Control::Dim
    };
    let (from, to) = (place(first).top - 6.0, place(Control::Mouse).bottom + 12.0);
    pen.fade_out(area(0.0, from, WIDTH, to - from));

    // --- The bottom row: about KeyLight itself, not about the light ---
    pen.key_with_lamp(Control::StartWithWindows, "Start with Windows");
    pen.key_with_lamp(Control::PauseShortcut, "Pause with Ctrl+Alt+K");
    if !model.can_use(Control::PauseShortcut) {
        pen.fade_out(grow(place(Control::PauseShortcut), 5.0));
    }
    let line = area(LEFT, 691.0, FULL, 18.0);
    pen.text("Hold Ctrl for shortcuts", &fonts.small, line, quiet);
    pen.text(VERSION, &fonts.version, line, quiet);

    if let Some(control) = model.focus {
        pen.focus_ring(control);
    }
    if look.shortcuts > 0.0 {
        for control in CONTROLS.into_iter().filter(|&c| model.can_use(c)) {
            pen.shortcut_badge(control);
        }
    }
    Ok(())
}

// --- The messages on the screen ---

/// The messages that notice.rs can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    /// You used the shortcut, and this is the result.
    Paused,
    Automatic,
    /// The shortcut is switched on, but another program was first.
    ShortcutTaken,
    /// You closed the window. That doesn't end KeyLight.
    StillRunning,
}

pub const NOTICE_WIDTH: f32 = 300.0;

pub fn notice_height(notice: Notice) -> f32 {
    match notice {
        Notice::StillRunning => 82.0, // this text needs two lines
        _ => 64.0,
    }
}

/// The two lines of a message.
fn notice_text(model: &Model, notice: Notice) -> (&'static str, &'static str) {
    let lost = model.contact == Contact::Lost;
    match notice {
        Notice::Paused if lost => ("Paused", "Can't reach the light right now"),
        Notice::Paused => ("Paused", "The light stays as it is"),
        Notice::Automatic if lost => ("Automatic", "Can't reach the light right now"),
        Notice::Automatic if model.nothing_wakes_it() => ("Automatic", "Nothing wakes the light"),
        Notice::Automatic => ("Automatic", "The light follows your typing"),
        Notice::ShortcutTaken => ("Ctrl+Alt+K is taken", "Another program already uses it"),
        Notice::StillRunning => (
            "KeyLight is still running",
            "Its icon is next to the clock, maybe under the ^ arrow.",
        ),
    }
}

/// Draws a message: a key on the left and the text next to it.
pub fn draw_notice(
    target: &ID2D1RenderTarget,
    fonts: &Fonts,
    model: &Model,
    notice: Notice,
) -> Result<()> {
    let look = Look::goal(model, None, None, &Held::NONE);
    let pen = Pen::new(target, fonts, &look)?;
    let height = notice_height(notice);
    let cap = area(16.0, (height - 38.0) / 2.0, 40.0, 34.0);

    // The key for our icon looks like the icon itself, so that you know what to look for:
    // lit if the light is, with a short line like a space bar.
    let about_the_icon = notice == Notice::StillRunning;
    let lit = !about_the_icon || model.light != Level::Off;
    let (top, ink) = pen.keycap(cap, f32::from(lit), 0.0, 0.0);
    match notice {
        Notice::Paused => pen.text("\u{E769}", &fonts.menu_icon, top, ink),
        Notice::Automatic => pen.text("\u{E768}", &fonts.menu_icon, top, ink),
        Notice::ShortcutTaken => pen.text("!", &fonts.key, top, ink),
        Notice::StillRunning => {
            let line = area(top.left + 11.0, top.bottom - 13.0, 18.0, 4.0);
            pen.fill(line, 2.0, ink);
        }
    }

    let (title, detail) = notice_text(model, notice);
    let (left, width) = (72.0, NOTICE_WIDTH - 72.0 - 14.0);
    let line = area(left, 10.0, width, 24.0);
    pen.text(title, &fonts.name, line, pen.theme.text);
    let rest = area(left, 34.0, width, height - 34.0 - 10.0);
    pen.text(detail, &fonts.small, rest, pen.theme.quiet_text);
    Ok(())
}

// --- The tray menu ---

/// What you can choose from the tray menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Pause,
    Resume,
    Settings,
    Exit,
}

/// The choices that make sense at the moment, from top to bottom. The menu opens
/// upwards, so "Settings" and "Exit" are always in the same place.
///
/// `&'static` means that the list is part of the program itself, so it always exists.
pub fn choices(model: &Model) -> &'static [Choice] {
    match (model.contact, model.mode) {
        (Contact::Unsupported, _) => &[Choice::Settings, Choice::Exit],
        (_, Mode::Automatic) => &[Choice::Pause, Choice::Settings, Choice::Exit],
        (_, Mode::Paused) => &[Choice::Resume, Choice::Settings, Choice::Exit],
        // After Fn+Space you can go either way.
        (_, Mode::ManualOn | Mode::ManualOff) => &[
            Choice::Resume,
            Choice::Pause,
            Choice::Settings,
            Choice::Exit,
        ],
    }
}

pub const MENU_WIDTH: f32 = 176.0;

pub fn menu_height(model: &Model) -> f32 {
    34.0 + 29.0 * choices(model).len() as f32
}

fn place_choice(row: usize) -> D2D_RECT_F {
    area(6.0, 30.0 + 29.0 * row as f32, MENU_WIDTH - 12.0, 26.0)
}

pub fn choice_at(model: &Model, x: f32, y: f32) -> Option<Choice> {
    let row = (0..choices(model).len()).find(|&row| {
        let r = place_choice(row);
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    })?;
    Some(choices(model)[row])
}

/// Draws the tray menu. The choice you point at becomes a lit key.
pub fn draw_menu(
    target: &ID2D1RenderTarget,
    fonts: &Fonts,
    model: &Model,
    pointed_at: Option<Choice>,
) -> Result<()> {
    let look = Look::goal(model, None, None, &Held::NONE);
    let pen = Pen::new(target, fonts, &look)?;
    let t = &pen.theme;

    // The top line says what KeyLight is doing, with the same lamp as the window.
    pen.lamp(17.0, 17.0);
    let (headline, _) = headline(model);
    let line = area(32.0, 7.0, MENU_WIDTH - 36.0, 20.0);
    pen.text(headline, &fonts.small, line, t.quiet_text);

    for (row, &choice) in choices(model).iter().enumerate() {
        let (icon, label) = match choice {
            Choice::Pause => ("\u{E769}", "Pause"),
            Choice::Resume if model.mode == Mode::Paused => ("\u{E768}", "Resume"),
            Choice::Resume => ("\u{E768}", "Back to automatic"),
            Choice::Settings => ("\u{E713}", "Settings"),
            Choice::Exit => ("\u{E7E8}", "Exit"),
        };
        let rect = place_choice(row);
        let ink = if pointed_at == Some(choice) {
            let side = D2D_RECT_F {
                bottom: rect.bottom + 2.0,
                ..rect
            };
            pen.fill(side, 6.0, t.lit_side);
            pen.fill(rect, 6.0, t.lit_face);
            t.lit_text
        } else {
            t.text
        };
        let icon_area = area(rect.left + 2.0, rect.top, 18.0, 26.0);
        pen.text(icon, &fonts.menu_icon, icon_area, ink);
        let label_area = area(rect.left + 26.0, rect.top, 134.0, 26.0);
        pen.text(label, &fonts.small, label_area, ink);
    }
    Ok(())
}

/// Says in words what KeyLight is doing: a short line and some detail.
fn headline(model: &Model) -> (&'static str, String) {
    // `into` turns fixed text into a `String`, which is text we can also build.
    match model.contact {
        Contact::Fine => {} // then the mode is what matters; see below
        Contact::Lost => {
            return (
                "Can't reach the light",
                "Trying again every 2 seconds".into(),
            )
        }
        Contact::Unsupported => {
            let detail = "KeyLight can't control this laptop's light";
            return ("Not supported yet", detail.into());
        }
    }
    let typing = spoken_time(model.settings.typing_seconds);
    let longer = spoken_time(model.settings.override_seconds);
    match model.mode {
        Mode::Automatic if model.nothing_wakes_it() => (
            "Nothing wakes the light",
            "Switch on at least one key under \"Wakes up for\"".into(),
        ),
        Mode::Automatic => (
            "Following your typing",
            format!("The light goes off {typing} after you stop"),
        ),
        // Not "as you asked": the light may also have been on when KeyLight started.
        Mode::ManualOn => (
            "Staying on",
            format!("Automatic again after {longer} without typing"),
        ),
        Mode::ManualOff => (
            "Staying off",
            "Until you turn it on or choose Automatic".into(),
        ),
        Mode::Paused => (
            "Paused",
            "KeyLight leaves the light alone. You can still change it.".into(),
        ),
    }
}

/// Writes a number of seconds the way you would say it.
fn spoken_time(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// How far along a slider is, from 0.0 (left) to 1.0 (right).
fn fraction(value: u32, min: u32, max: u32) -> f32 {
    (value.clamp(min, max) - min) as f32 / (max - min) as f32
}

/// The drawing tools, bundled so we don't pass four things to every function.
///
/// `'a` is a LIFETIME. A `Pen` only borrows the target and fonts, and this
/// promises the compiler that the pen won't outlive them. In C++ you'd have to
/// make sure of that yourself.
pub struct Pen<'a> {
    target: &'a ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    fonts: &'a Fonts,
    theme: Theme,
    look: &'a Look,
}

impl<'a> Pen<'a> {
    /// Gets the tools ready and paints the background.
    pub fn new(target: &'a ID2D1RenderTarget, fonts: &'a Fonts, look: &'a Look) -> Result<Pen<'a>> {
        let theme = Theme::at(look.night);
        let brush = unsafe {
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.Clear(Some(&theme.background));
            target.CreateSolidColorBrush(&theme.text, None)?
        };
        Ok(Pen {
            target,
            brush,
            fonts,
            theme,
            look,
        })
    }

    // --- Basic shapes ---

    fn fill(&self, rect: D2D_RECT_F, radius: f32, colour: Colour) {
        let shape = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.brush.SetColor(&colour);
            self.target.FillRoundedRectangle(&shape, &self.brush);
        }
    }

    /// The same shape, with a colour that slowly changes from top to bottom.
    fn fill_gradient(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        top: Colour,
        bottom: Colour,
    ) -> Result<()> {
        let shape = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        // A STOP is a colour at a certain place: 0.0 is the start and 1.0 is the end.
        let stops = [(0.0, top), (1.0, bottom)]
            .map(|(position, color)| D2D1_GRADIENT_STOP { position, color });
        let from_top_to_bottom = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                x: 0.0,
                y: rect.top,
            },
            endPoint: Vector2 {
                x: 0.0,
                y: rect.bottom,
            },
        };
        unsafe {
            let stops = self.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = self
                .target
                .CreateLinearGradientBrush(&from_top_to_bottom, None, &stops)?;
            self.target.FillRoundedRectangle(&shape, &brush);
        }
        Ok(())
    }

    fn circle(&self, x: f32, y: f32, radius: f32, colour: Colour) {
        let circle = D2D1_ELLIPSE {
            point: Vector2 { x, y },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.brush.SetColor(&colour);
            self.target.FillEllipse(&circle, &self.brush);
        }
    }

    fn text(&self, text: &str, font: &IDWriteTextFormat, rect: D2D_RECT_F, colour: Colour) {
        unsafe {
            self.brush.SetColor(&colour);
            self.target.DrawText(
                &HSTRING::from(text), // Windows-style (UTF-16) text
                font,
                &rect,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Light spilling out from under a shape: many faint layers, each a bit larger.
    fn halo(&self, rect: D2D_RECT_F, radius: f32, reach: u32, strength: f32) {
        let layer = fade(self.theme.glow, strength / reach as f32);
        for by in 1..=reach {
            let by = by as f32;
            self.fill(grow(rect, by), radius + by, layer);
        }
    }

    // --- Keys ---

    /// Draws a keycap. Returns where its top is (it moves when pressed) and the
    /// colour to use for whatever is on it.
    fn key(&self, control: Control) -> (D2D_RECT_F, Colour) {
        let i = control as usize;
        let (on, hover, press) = (self.look.on[i], self.look.hover[i], self.look.press[i]);
        self.keycap(place(control), on, hover, press)
    }

    /// The same for any place. The last three go from 0.0 (no) to 1.0 (yes).
    fn keycap(&self, rect: D2D_RECT_F, on: f32, hover: f32, press: f32) -> (D2D_RECT_F, Colour) {
        let t = &self.theme;
        let base = D2D_RECT_F {
            bottom: rect.bottom + KEY_DEPTH,
            ..rect
        };
        let ink = mix(t.text, t.lit_text, on);
        // Pointing at a key tints it slightly.
        let face = mix(mix(t.key_face, t.lit_face, on), ink, 0.07 * hover);
        let down = (KEY_DEPTH - 1.0) * press;
        let top = D2D_RECT_F {
            top: rect.top + down,
            bottom: rect.bottom + down,
            ..rect
        };
        if on > 0.0 {
            self.halo(base, 9.0, 6, 0.30 * on);
        }
        self.fill(
            D2D_RECT_F {
                top: top.top,
                ..base
            },
            9.0,
            mix(t.key_side, t.lit_side, on),
        );
        self.fill(top, 9.0, face);
        // The top of a keycap is slightly hollow; a lighter middle suggests that.
        self.fill(grow(top, -4.0), 6.0, fade(hex(0xFFFFFF), 0.05 + 0.05 * on));
        (top, ink)
    }

    fn key_with_text(&self, control: Control, label: &str) -> (D2D_RECT_F, Colour) {
        let (top, ink) = self.key(control);
        self.text(label, &self.fonts.key, top, ink);
        (top, ink)
    }

    /// A wide key with a lamp.
    fn key_with_lamp(&self, control: Control, label: &str) {
        let (top, _) = self.key_with_text(control, label);
        self.indicator(top, control);
    }

    fn key_with_icon(&self, control: Control, icon: &str, label: &str) {
        let (top, ink) = self.key(control);
        let width = top.right - top.left;
        self.indicator(top, control);
        let line = |y: f32, height: f32| area(top.left, top.top + y, width, height);
        self.text(icon, &self.fonts.icon, line(7.0, 32.0), ink);
        self.text(label, &self.fonts.small_key, line(39.0, 22.0), ink);
    }

    /// The small lamp on a key, like the one on Caps Lock. It means you can tell
    /// on from off without relying on colour alone.
    ///
    /// It sits in the top right corner of every key that has one. Next to the text it would
    /// fill the space on one side, and then centred text looks as if it isn't.
    fn indicator(&self, top: D2D_RECT_F, control: Control) {
        let t = &self.theme;
        let (x, y) = (top.right - 12.0, top.top + 11.0);
        let on = self.look.on[control as usize];
        self.circle(x, y, 5.5, fade(t.lit_text, 0.18 * on));
        self.circle(x, y, 3.0, mix(fade(t.quiet_text, 0.45), t.lit_text, on));
    }

    /// Shows where the keyboard focus is.
    fn focus_ring(&self, control: Control) {
        let mut rect = place(control);
        if is_slider(control) {
            // Sliders have text right above them, so their ring only gets wider.
            rect.left -= 7.0;
            rect.right += 7.0;
        } else {
            rect.bottom += KEY_DEPTH;
            rect = grow(rect, 4.0);
        }
        self.outline(rect);
    }

    /// Lets a part of the window fade into the background, by laying a see-through
    /// sheet in the background colour over it.
    fn fade_out(&self, rect: D2D_RECT_F) {
        let sheet = fade(self.theme.background, ASLEEP * self.look.asleep);
        self.fill(rect, 0.0, sheet);
    }

    /// A tiny key at the corner of a control. It shows the shortcut for it.
    fn shortcut_badge(&self, control: Control) {
        let t = &self.theme;
        let visible = self.look.shortcuts;
        let r = place(control);
        let (label, width) = match shortcut(control) {
            ' ' => ("Space".to_string(), 38.0),
            letter => (letter.to_string(), 17.0),
        };
        let cap = if is_slider(control) {
            // There is text above a slider, so go next to it.
            area(r.left - 23.0, r.top + 3.0, width, 16.0)
        } else {
            area(r.left - 6.0, r.top - 7.0, width, 16.0)
        };
        let base = D2D_RECT_F {
            bottom: cap.bottom + 2.0,
            ..cap
        };
        // A rim in the background colour, so that it stands out on a lit key too.
        self.fill(grow(base, 2.0), 6.0, fade(t.background, visible));
        self.fill(base, 4.5, fade(t.lit_side, visible));
        self.fill(cap, 4.5, fade(t.lit_face, visible));
        self.text(&label, &self.fonts.badge, cap, fade(t.lit_text, visible));
    }

    fn outline(&self, rect: D2D_RECT_F) {
        let shape = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 12.0,
            radiusY: 12.0,
        };
        unsafe {
            self.brush.SetColor(&self.theme.text);
            self.target
                .DrawRoundedRectangle(&shape, &self.brush, 2.0, None);
        }
    }

    // --- For dialog.rs ---

    /// A button that isn't one of the settings window's controls.
    pub fn button_key(&self, rect: D2D_RECT_F, label: &str, lit: bool, hover: bool, down: bool) {
        let (top, ink) = self.keycap(rect, f32::from(lit), f32::from(hover), f32::from(down));
        self.text(label, &self.fonts.key, top, ink);
    }

    /// A small key with a tick on it, and its name next to it.
    pub fn tick_key(&self, rect: D2D_RECT_F, label: &str, on: bool, hover: bool, down: bool) {
        let cap = area(rect.left + 2.0, rect.top + 2.0, 24.0, 21.0);
        let (top, ink) = self.keycap(cap, f32::from(on), f32::from(hover), f32::from(down));
        if on {
            self.text("\u{E73E}", &self.fonts.small_icon, top, ink);
        }
        let mut name = rect;
        name.left += 36.0;
        self.text(label, &self.fonts.small, name, self.theme.text);
    }

    /// Shows that one of those has the keyboard focus.
    pub fn ring(&self, mut rect: D2D_RECT_F) {
        rect.bottom += KEY_DEPTH;
        self.outline(grow(rect, 4.0));
    }

    pub fn heading(&self, text: &str, rect: D2D_RECT_F) {
        self.text(text, &self.fonts.title, rect, self.theme.text);
    }

    pub fn paragraph(&self, text: &str, rect: D2D_RECT_F) {
        self.text(text, &self.fonts.paragraph, rect, self.theme.quiet_text);
    }

    pub fn close_button(&self, rect: D2D_RECT_F, hover: bool) {
        let t = &self.theme;
        if hover {
            self.fill(rect, 8.0, fade(t.text, 0.10));
        }
        self.text("\u{E8BB}", &self.fonts.small_icon, rect, t.quiet_text);
    }

    /// Our logo, the same picture as the program's icon: a lit key with a K, in a light
    /// blue base. It is 96 DIPs wide and high.
    ///
    /// The sizes and colours are those of the large picture in tools/make_icon.ps1. If
    /// you change one, change the other as well.
    pub fn logo(&self, middle: f32, top: f32) -> Result<()> {
        // From a place on the logo's own grid to a place in the window. The base starts
        // at 8 on that grid, not at 0.
        let on_grid = |x: f32, y: f32, width: f32, height: f32| {
            area(
                middle + (x - 128.0) * LOGO_SCALE,
                top + (y - 8.0) * LOGO_SCALE,
                width * LOGO_SCALE,
                height * LOGO_SCALE,
            )
        };
        let base = on_grid(8.0, 8.0, 240.0, 240.0);
        self.fill_gradient(base, 56.0 * LOGO_SCALE, hex(0xB4C2D6), hex(0x93A4BC))?;

        // The light from under the key fades out smoothly: the larger a layer, the
        // fainter it is. It ends just before the edge of the base.
        let front = on_grid(46.0, 58.0, 164.0, 156.0);
        let corner = 38.0 * LOGO_SCALE;
        for by in (1..=13).rev() {
            let layer = fade(hex(0xD3E6FF), 0.018 * (14 - by) as f32);
            self.fill(grow(front, by as f32), corner + by as f32, layer);
        }
        self.fill(front, corner, hex(0x7F8CA0));
        let key = on_grid(46.0, 42.0, 164.0, 148.0);
        self.fill_gradient(key, corner, hex(0xFFFFFF), hex(0xD3E2F8))?;

        // DirectWrite puts the letter in the middle of this area, or in fact slightly
        // below it. 114 was measured: it puts the K where it is in the icon.
        let letter = on_grid(46.0, 42.0, 164.0, 114.0);
        self.text("K", &self.fonts.logo, letter, hex(0x23262D));
        let line = on_grid(94.0, 158.0, 68.0, 11.0);
        self.fill(line, 5.5 * LOGO_SCALE, hex(0x8FB2E6));
        Ok(())
    }

    /// Instead of the logo when there is a problem: a key without light.
    pub fn problem_key(&self, middle: f32, top: f32) {
        let t = &self.theme;
        let rect = area(middle - 38.0, top, 76.0, 68.0);
        let base = D2D_RECT_F {
            bottom: rect.bottom + 7.0,
            ..rect
        };
        self.fill(base, 16.0, t.key_side);
        self.fill(rect, 16.0, t.key_face);
        self.text("!", &self.fonts.logo_problem, rect, t.text);
    }

    /// A slider made of small lights. As many are lit as the value is high.
    fn light_strip(&self, control: Control, label: &str, seconds: u32, limits: (u32, u32)) {
        let t = &self.theme;
        let strip = place(control);
        let line = area(LEFT, strip.top - 22.0, FULL, 20.0);
        self.text(label, &self.fonts.label, line, t.text);
        self.text(&spoken_time(seconds), &self.fonts.value, line, t.text);

        let step = FULL / LAMPS as f32;
        let position = fraction(seconds, limits.0, limits.1) * (LAMPS - 1) as f32;
        let last = position.round() as usize;
        for i in 0..LAMPS {
            let x = LEFT + step * i as f32 + 1.5;
            let lamp = area(x, strip.top + 6.0, step - 3.0, 12.0);
            if i != last {
                self.fill(lamp, 2.5, if i < last { t.strip } else { t.unlit });
            }
        }
        // The last lit lamp is larger: this is the handle you drag. It is drawn
        // after the others so that it sits on top of them.
        let x = LEFT + step * last as f32 + 1.5;
        let i = control as usize;
        let size = 3.0 + self.look.hover[i].max(self.look.press[i]);
        let handle = grow(area(x, strip.top + 6.0, step - 3.0, 12.0), size);
        self.halo(handle, 4.0, 4, 0.35);
        self.fill(handle, 4.0, t.handle);
    }

    // --- The top of the window ---

    /// The dot that is lit whenever the keyboard is.
    fn lamp(&self, x: f32, y: f32) {
        let t = &self.theme;
        let glow = self.look.glow;
        self.circle(x, y, 8.0, fade(t.glow, 0.3 * glow));
        self.circle(x, y, 4.5, mix(t.unlit, t.glow, glow.min(0.5) * 2.0));
    }

    fn title_bar(&self) {
        let t = &self.theme;
        self.lamp(LEFT + 5.0, 27.0);
        let rect = area(LEFT + 20.0, 13.0, 150.0, 28.0);
        self.text("keylight", &self.fonts.name, rect, t.text);

        let switch = place(Control::DayNight);
        self.day_night_switch(switch.left, switch.top, self.look.night);
        for (control, icon) in [
            (Control::Minimise, "\u{E921}"),
            (Control::Close, "\u{E8BB}"),
        ] {
            let rect = place(control);
            let hover = self.look.hover[control as usize];
            self.fill(rect, 7.0, fade(t.text, 0.10 * hover));
            let ink = mix(t.quiet_text, t.text, hover);
            self.text(icon, &self.fonts.small_icon, rect, ink);
        }
    }

    /// The day/night switch: a small sky with the sun or the moon in it.
    fn day_night_switch(&self, x: f32, y: f32, night: f32) {
        let sky = mix(hex(0x8CCBEA), hex(0x2A2C5A), night);
        let slide = |from: f32, to: f32| from + (to - from) * night;
        self.fill(area(x, y, 56.0, 26.0), 13.0, sky);

        // Stars fade in at night, a cloud fades in by day.
        let star = fade(hex(0xFFFFFF), night);
        for (sx, sy, size) in [(12.0, 8.0, 1.2), (19.0, 17.0, 1.5), (26.0, 8.0, 1.0)] {
            self.circle(x + sx, y + sy, size, star);
        }
        let cloud = fade(hex(0xFFFFFF), 1.0 - night);
        for (cx, cy, size) in [(35.0, 16.0, 4.0), (40.5, 13.0, 5.0), (46.0, 16.0, 4.0)] {
            self.circle(x + cx, y + cy, size, cloud);
        }

        // The sun turns into the moon while it slides across.
        let cx = x + slide(13.0, 43.0);
        let cy = y + 13.0;
        self.circle(cx, cy, 9.0, mix(hex(0xFFD25A), hex(0xF3EBDD), night));
        // A piece of sky slides over it to leave a crescent.
        if night > 0.5 {
            let gap = slide(22.0, 4.5);
            self.circle(cx - gap, cy - gap * 0.6, 7.5, sky);
        }
    }

    /// The keyboard at the top. Its light copies the real one.
    fn little_keyboard(&self, x: f32, y: f32) {
        let t = &self.theme;
        let glow = self.look.glow;
        const UNIT: f32 = 27.0; // the width of a normal key, including the gap
        const PAD: f32 = 13.0;
        let height = 5.0 * UNIT + 2.0 * PAD - 3.0;
        let deck = area(x, y, FULL, height);
        self.fill(area(x, y + 5.0, FULL, height), 16.0, t.key_side);
        self.fill(deck, 16.0, t.deck);

        // The light sits under the keys, so it shows through the gaps.
        let under = grow(deck, -7.0);
        self.fill(under, 10.0, fade(t.glow, 0.75 * glow));

        // Keys catch some of the light, and their letters light up.
        let face = mix(t.key_face, t.glow, 0.08 * glow);
        let ink = mix(t.quiet_text, t.legend, glow.min(0.5) * 2.0);
        let place_of = |kx: f32, row: usize, width: f32| {
            let ky = y + PAD + UNIT * row as f32;
            area(kx, ky, width * UNIT - 3.0, UNIT - 3.0)
        };
        // While you hold Ctrl, the keys with a shortcut are lit.
        let mut shortcuts = [0.0; KEYS];
        for control in CONTROLS {
            if let Some(place) = place_of_letter(shortcut(control)) {
                shortcuts[place] = self.look.shortcuts;
            }
        }
        // Go over the keys twice: first the light around the ones you are typing,
        // then the keys. Otherwise that light would cover their neighbours.
        for only_halos in [true, false] {
            let mut typed = self.look.typed.iter().zip(&shortcuts);
            for (i, row) in ROWS.iter().enumerate() {
                let mut kx = x + PAD + 1.5;
                // `zip` walks through several lists side by side, as in Python.
                for ((width, letter), (&typed, &shortcut)) in
                    row.widths.iter().zip(row.letters.chars()).zip(&mut typed)
                {
                    let mut rect = place_of(kx, i, *width);
                    kx += width * UNIT;
                    if only_halos {
                        if typed > 0.0 {
                            self.halo(rect, 4.5, 6, 0.9 * typed);
                        }
                        continue;
                    }
                    rect.top += typed; // a key you press goes down a little
                    rect.bottom += typed;
                    let lit = typed.max(shortcut);
                    self.fill(rect, 4.5, mix(face, t.lit_face, lit));
                    if letter != '_' {
                        let ink = mix(ink, t.lit_text, lit);
                        self.text(&letter.to_string(), &self.fonts.tiny_key, rect, ink);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(mode: Mode) -> Model {
        Model {
            settings: Settings::default(),
            mode,
            light: Level::Off,
            contact: Contact::Fine,
            night: false,
            focus: None,
            shortcut_works: false,
            shortcuts: false,
        }
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(spoken_time(5), "5 s");
        assert_eq!(spoken_time(60), "1 min");
        assert_eq!(spoken_time(120), "2 min");
        assert_eq!(spoken_time(150), "2 min 30 s");
    }

    #[test]
    fn slider_positions_stay_between_the_ends() {
        assert_eq!(fraction(1, 1, 60), 0.0);
        assert_eq!(fraction(60, 1, 60), 1.0);
        assert_eq!(fraction(999, 1, 60), 1.0);
    }

    #[test]
    fn every_control_can_be_clicked_and_none_overlap() {
        for (i, control) in CONTROLS.into_iter().enumerate() {
            assert_eq!(control as usize, i, "CONTROLS must follow the enum's order");
            let r = place(control);
            let middle = control_at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            assert_eq!(middle, Some(control));
        }
        assert_eq!(control_at(2.0, 2.0), None);
    }

    #[test]
    fn slider_ends_can_be_reached() {
        assert_eq!(slider_fraction(LEFT), 0.0);
        assert_eq!(slider_fraction(RIGHT), 1.0);
    }

    #[test]
    fn animations_reach_their_goal() {
        let mut model = model(Mode::Automatic);
        let mut look = Look::goal(&model, None, None, &Held::NONE);
        model.night = true;
        model.mode = Mode::Paused;
        model.shortcuts = true;
        model.light = Level::Bright;
        let goal = Look::goal(&model, Some(Control::Mouse), None, &Held::NONE);
        let mut steps = 0;
        while look.step(&goal, 0.016) {
            steps += 1;
            assert!(steps < 200, "the animation never ends");
        }
        assert!(look == goal);
    }

    #[test]
    fn the_menu_offers_only_what_makes_sense() {
        let mut model = model(Mode::Automatic);
        assert_eq!(choice_at(&model, 100.0, 40.0), Some(Choice::Pause));
        assert_eq!(choice_at(&model, 100.0, 15.0), None);
        model.mode = Mode::Paused;
        assert_eq!(choice_at(&model, 100.0, 40.0), Some(Choice::Resume));
        assert!(!choices(&model).contains(&Choice::Pause));
        model.mode = Mode::ManualOff;
        assert!(choices(&model).contains(&Choice::Pause));
        assert!(choices(&model).contains(&Choice::Resume));
        // The last choice must fit inside the menu, however many there are.
        for contact in [Contact::Fine, Contact::Unsupported] {
            model.contact = contact;
            let last = place_choice(choices(&model).len() - 1);
            assert!(last.bottom + 3.0 < menu_height(&model));
        }
    }

    #[test]
    fn the_lit_key_says_what_keylight_is_doing() {
        let lit = |model: &Model| [Control::Automatic, Control::Paused].map(|c| model.is_on(c));
        assert_eq!(lit(&model(Mode::Automatic)), [true, false]);
        assert_eq!(lit(&model(Mode::Paused)), [false, true]);
        assert_eq!(lit(&model(Mode::ManualOn)), [false, false]);
        assert_eq!(lit(&model(Mode::ManualOff)), [false, false]);
        // On a laptop we can't control, there is nothing to choose.
        let mut model = model(Mode::Paused);
        model.contact = Contact::Unsupported;
        assert_eq!(lit(&model), [false, false]);
        assert!(!model.can_use(Control::Paused) && model.can_use(Control::Close));
    }

    #[test]
    fn it_says_so_when_nothing_wakes_the_light() {
        let mut model = model(Mode::Automatic);
        assert_eq!(headline(&model).0, "Following your typing");
        model.settings.sources = Sources::NONE;
        assert_eq!(headline(&model).0, "Nothing wakes the light");
        assert_eq!(
            notice_text(&model, Notice::Automatic).1,
            "Nothing wakes the light"
        );
        // While paused that isn't the reason why nothing happens, so don't mention it.
        model.mode = Mode::Paused;
        assert_eq!(headline(&model).0, "Paused");
    }

    #[test]
    fn every_control_has_its_own_shortcut_on_the_little_keyboard() {
        for control in CONTROLS {
            assert_eq!(control_for(shortcut(control)), Some(control));
            assert!(place_of_letter(shortcut(control)).is_some(), "{control:?}");
        }
        assert_eq!(control_for('Z'), None);
    }

    #[test]
    fn arrow_keys_reach_everything() {
        use Direction::*;
        assert_eq!(neighbour(Control::Dim, Right), Some(Control::Bright));
        assert_eq!(neighbour(Control::Bright, Right), None);
        assert_eq!(neighbour(Control::Bright, Up), Some(Control::Paused));
        assert_eq!(neighbour(Control::Dim, Down), Some(Control::TypingTime));
        assert_eq!(
            neighbour(Control::OverrideTime, Down),
            Some(Control::ThisLaptop)
        );
        assert_eq!(neighbour(Control::StartWithWindows, Down), None);
        // Start somewhere and keep going to every neighbour we haven't seen yet.
        let mut seen = vec![Control::Automatic];
        let mut i = 0;
        while i < seen.len() {
            for direction in [Left, Right, Up, Down] {
                if let Some(next) = neighbour(seen[i], direction) {
                    if !seen.contains(&next) {
                        seen.push(next);
                    }
                }
            }
            i += 1;
        }
        assert_eq!(seen.len(), CONTROLS.len());
    }

    /// How well a colour stands out: 1 = not at all, 21 = black on white. This is the
    /// official formula (WCAG), which asks for at least 4.5 for normal text.
    fn contrast(a: Colour, b: Colour) -> f32 {
        let part = |x: f32| {
            if x <= 0.03928 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        let light = |c: Colour| 0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b);
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn faded_text_can_still_be_read() {
        for t in [Theme::at(0.0), Theme::at(1.0)] {
            let faded = |colour| mix(colour, t.background, ASLEEP);
            assert!(contrast(faded(t.text), t.background) >= 4.5);
            assert!(contrast(faded(t.lit_text), faded(t.lit_face)) >= 4.5);
            assert!(contrast(t.quiet_text, t.background) >= 4.5);
        }
    }
}
