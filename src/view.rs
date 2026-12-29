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

use crate::little_keyboard::{Held, KEYS, ROWS};
use crate::logic::{Contact, Level, Mode};
use crate::settings::{Settings, OVERRIDE_LIMITS, TYPING_LIMITS};
use crate::theme::{fade, hex, mix, Colour, Theme};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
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
pub const HEIGHT: f32 = 664.0;
/// The strip at the top that you can drag the window by.
pub const TITLE_BAR: f32 = 48.0;

/// From here to the right, that strip holds buttons instead.
pub const TITLE_BUTTONS: f32 = RIGHT - 132.0;

const LEFT: f32 = 28.0;
const RIGHT: f32 = WIDTH - 28.0;
const FULL: f32 = RIGHT - LEFT;
/// How far a key sticks up above its base.
const KEY_DEPTH: f32 = 4.0;
/// How many lights a slider has.
const LAMPS: usize = 40;

/// Everything in the window that you can click or reach with the Tab key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Pause,
    Dim,
    Bright,
    TypingTime,
    OverrideTime,
    ThisLaptop,
    OtherKeys,
    Touchpad,
    Mouse,
    StartWithWindows,
    DayNight,
    Minimise,
    Close,
}

/// All controls, in the order the Tab key visits them.
pub const CONTROLS: [Control; 13] = [
    Control::Pause,
    Control::Dim,
    Control::Bright,
    Control::TypingTime,
    Control::OverrideTime,
    Control::ThisLaptop,
    Control::OtherKeys,
    Control::Touchpad,
    Control::Mouse,
    Control::StartWithWindows,
    Control::DayNight,
    Control::Minimise,
    Control::Close,
];

/// Where a control is. Drawing and clicking both use this, so they always agree.
pub fn place(control: Control) -> D2D_RECT_F {
    let source_width = (FULL - 3.0 * 12.0) / 4.0;
    let source = |i: f32| area(LEFT + (source_width + 12.0) * i, 512.0, source_width, 70.0);
    match control {
        Control::DayNight => area(RIGHT - 128.0, 14.0, 56.0, 26.0),
        Control::Minimise => area(RIGHT - 54.0, 13.0, 28.0, 28.0),
        Control::Close => area(RIGHT - 20.0, 13.0, 28.0, 28.0),
        Control::Pause => area(RIGHT - 84.0, 240.0, 84.0, 38.0),
        Control::Dim => area(RIGHT - 180.0, 304.0, 84.0, 38.0),
        Control::Bright => area(RIGHT - 84.0, 304.0, 84.0, 38.0),
        Control::TypingTime => area(LEFT, 386.0, FULL, 24.0),
        Control::OverrideTime => area(LEFT, 446.0, FULL, 24.0),
        Control::ThisLaptop => source(0.0),
        Control::OtherKeys => source(1.0),
        Control::Touchpad => source(2.0),
        Control::Mouse => source(3.0),
        Control::StartWithWindows => area(LEFT, 602.0, FULL, 38.0),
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
}

impl Model {
    /// Is this control switched on, and should it be lit?
    fn is_on(&self, control: Control) -> bool {
        let settings = &self.settings;
        match control {
            Control::Dim => settings.brightness == Level::Dim,
            Control::Bright => settings.brightness == Level::Bright,
            Control::ThisLaptop => settings.sources.built_in_keyboard,
            Control::OtherKeys => settings.sources.external_keyboards,
            Control::Touchpad => settings.sources.touchpad,
            Control::Mouse => settings.sources.mouse,
            Control::StartWithWindows => settings.start_with_windows,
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

/// Fonts are slow to look up, so we do that once and keep them.
pub struct Fonts {
    name: IDWriteTextFormat,
    status: IDWriteTextFormat,
    label: IDWriteTextFormat,
    small: IDWriteTextFormat,
    value: IDWriteTextFormat,
    key: IDWriteTextFormat,
    small_key: IDWriteTextFormat,
    tiny_key: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    small_icon: IDWriteTextFormat,
    menu_icon: IDWriteTextFormat,
    menu_status: IDWriteTextFormat,
    title: IDWriteTextFormat,
    paragraph: IDWriteTextFormat,
    logo: IDWriteTextFormat,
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
            tiny_key: make(text, 9.5, bold, centre)?,
            icon: make(icons, 20.0, normal, centre)?,
            small_icon: make(icons, 11.0, normal, centre)?,
            menu_icon: make(icons, 12.0, normal, centre)?,
            menu_status: make(text, 11.5, normal, left)?,
            title: make(text, 20.0, bold, centre)?,
            paragraph: make(text, 13.5, normal, centre)?,
            logo: make(text, 36.0, bold, centre)?,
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
    pen.text(
        headline,
        &fonts.status,
        area(LEFT, 236.0, 300.0, 28.0),
        text,
    );
    pen.text(detail, &fonts.small, area(LEFT, 264.0, 300.0, 20.0), quiet);
    let action = if model.mode == Mode::Automatic {
        "Pause"
    } else {
        "Resume"
    };
    pen.key_with_text(Control::Pause, action);

    // --- Brightness ---
    pen.text("Glow", &fonts.label, area(LEFT, 306.0, 150.0, 38.0), text);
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
        "After Fn+Space, wait",
        settings.override_seconds,
        OVERRIDE_LIMITS,
    );

    // --- Wake sources ---
    pen.text(
        "Wakes up for",
        &fonts.label,
        area(LEFT, 484.0, 200.0, 20.0),
        text,
    );
    pen.key_with_icon(Control::ThisLaptop, "\u{E7F8}", "This laptop");
    pen.key_with_icon(Control::OtherKeys, "\u{E765}", "Other keys");
    pen.key_with_icon(Control::Touchpad, "\u{EFA5}", "Touchpad");
    pen.key_with_icon(Control::Mouse, "\u{E962}", "Mouse");

    // --- The space bar ---
    let (top, _) = pen.key_with_text(Control::StartWithWindows, "Start with Windows");
    pen.indicator(
        RIGHT - 16.0,
        (top.top + top.bottom) / 2.0,
        Control::StartWithWindows,
    );

    if let Some(control) = model.focus {
        pen.focus_ring(control);
    }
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

pub const CHOICES: [Choice; 4] = [
    Choice::Pause,
    Choice::Resume,
    Choice::Settings,
    Choice::Exit,
];

pub const MENU_WIDTH: f32 = 176.0;
pub const MENU_HEIGHT: f32 = 150.0;

/// Some choices make no sense at the moment. They are shown faintly instead of
/// being left out, so the others never change places.
pub fn can_choose(choice: Choice, mode: Mode) -> bool {
    match choice {
        Choice::Pause => mode != Mode::Paused,
        Choice::Resume => mode != Mode::Automatic,
        Choice::Settings | Choice::Exit => true,
    }
}

fn place_choice(choice: Choice) -> D2D_RECT_F {
    let row = choice as usize as f32;
    area(6.0, 30.0 + 29.0 * row, MENU_WIDTH - 12.0, 26.0)
}

pub fn choice_at(x: f32, y: f32) -> Option<Choice> {
    CHOICES.into_iter().find(|&choice| {
        let r = place_choice(choice);
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    })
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
    pen.text(headline, &fonts.menu_status, line, t.quiet_text);

    for choice in CHOICES {
        let (icon, label) = match choice {
            Choice::Pause => ("\u{E769}", "Pause"),
            Choice::Resume => ("\u{E768}", "Resume automatic"),
            Choice::Settings => ("\u{E713}", "Settings"),
            Choice::Exit => ("\u{E7E8}", "Exit"),
        };
        let rect = place_choice(choice);
        let ink = if !can_choose(choice, model.mode) {
            fade(t.quiet_text, 0.45)
        } else if pointed_at == Some(choice) {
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
fn headline(model: &Model) -> (&'static str, &'static str) {
    match model.contact {
        Contact::Fine => {} // then the mode is what matters; see below
        Contact::Lost => return ("Can't reach the light", "Trying again every 2 seconds"),
        Contact::Unsupported => return ("Not supported yet", "KeyLight doesn't know this light"),
    }
    match model.mode {
        Mode::Automatic => ("Following your typing", "Automatic"),
        Mode::ManualOn => ("Staying on, as you asked", "Switched on by you"),
        Mode::ManualOff => ("Lights out, as you asked", "Switched off by you"),
        Mode::Paused => ("Taking a break", "The light is all yours"),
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

    fn key_with_icon(&self, control: Control, icon: &str, label: &str) {
        let (top, ink) = self.key(control);
        let width = top.right - top.left;
        self.indicator(top.right - 12.0, top.top + 11.0, control);
        let line = |y: f32, height: f32| area(top.left, top.top + y, width, height);
        self.text(icon, &self.fonts.icon, line(7.0, 32.0), ink);
        self.text(label, &self.fonts.small_key, line(39.0, 22.0), ink);
    }

    /// The small lamp on a key, like the one on Caps Lock. It means you can tell
    /// on from off without relying on colour alone.
    fn indicator(&self, x: f32, y: f32, control: Control) {
        self.key_lamp(x, y, self.look.on[control as usize]);
    }

    fn key_lamp(&self, x: f32, y: f32, on: f32) {
        let t = &self.theme;
        self.circle(x, y, 5.5, fade(t.lit_text, 0.18 * on));
        self.circle(x, y, 3.0, mix(fade(t.quiet_text, 0.45), t.lit_text, on));
    }

    /// Shows where the keyboard focus is.
    fn focus_ring(&self, control: Control) {
        let mut rect = place(control);
        // Sliders have text right above them, so their ring stays tight.
        if !matches!(control, Control::TypingTime | Control::OverrideTime) {
            rect.bottom += KEY_DEPTH;
            rect = grow(rect, 4.0);
        }
        self.outline(rect);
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

    /// Our logo: a lit key with a K. When there is a problem, the light is off.
    pub fn logo_key(&self, middle: f32, top: f32, lit: bool) {
        let t = &self.theme;
        let rect = area(middle - 38.0, top, 76.0, 68.0);
        let base = D2D_RECT_F {
            bottom: rect.bottom + 7.0,
            ..rect
        };
        if !lit {
            self.fill(base, 16.0, t.key_side);
            self.fill(rect, 16.0, t.key_face);
            self.text("!", &self.fonts.logo, rect, t.text);
            return;
        }
        // The same colours as in tools/make_icon.ps1.
        // Its light fades out smoothly: the larger a layer, the fainter it is.
        for by in (1..=30).rev() {
            let layer = fade(t.glow, 0.0035 * (31 - by) as f32);
            self.fill(grow(base, by as f32), 16.0 + by as f32, layer);
        }
        self.fill(base, 16.0, hex(0x7F8CA0));
        self.fill(rect, 16.0, hex(0xF1F6FF));
        let letter = D2D_RECT_F {
            bottom: rect.bottom - 10.0,
            ..rect
        };
        self.text("K", &self.fonts.logo, letter, hex(0x23262D));
        self.fill(
            area(middle - 15.0, top + 52.0, 30.0, 5.0),
            2.5,
            hex(0x8FB2E6),
        );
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
        // Go over the keys twice: first the light around the ones you are typing,
        // then the keys. Otherwise that light would cover their neighbours.
        for only_halos in [true, false] {
            let mut typed = self.look.typed.iter();
            for (i, row) in ROWS.iter().enumerate() {
                let mut kx = x + PAD + 1.5;
                // `zip` walks through several lists side by side, as in Python.
                for ((width, letter), &lit) in
                    row.widths.iter().zip(row.letters.chars()).zip(&mut typed)
                {
                    let mut rect = place_of(kx, i, *width);
                    kx += width * UNIT;
                    if only_halos {
                        if lit > 0.0 {
                            self.halo(rect, 4.5, 6, 0.9 * lit);
                        }
                        continue;
                    }
                    rect.top += lit; // a key you press goes down a little
                    rect.bottom += lit;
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
        let mut model = Model {
            settings: Settings::default(),
            mode: Mode::Automatic,
            light: Level::Off,
            contact: Contact::Fine,
            night: false,
            focus: None,
        };
        let mut look = Look::goal(&model, None, None, &Held::NONE);
        model.night = true;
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
        assert!(can_choose(Choice::Pause, Mode::Automatic));
        assert!(!can_choose(Choice::Resume, Mode::Automatic));
        assert!(!can_choose(Choice::Pause, Mode::Paused));
        assert!(can_choose(Choice::Resume, Mode::ManualOff));
        assert_eq!(choice_at(100.0, 40.0), Some(Choice::Pause));
        assert_eq!(choice_at(100.0, 15.0), None);
        // The last choice must fit inside the menu.
        assert!(place_choice(Choice::Exit).bottom + 3.0 < MENU_HEIGHT);
    }
}
