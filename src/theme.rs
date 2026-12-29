//! THE COLOURS: one set for day and one for night.
//!
//! KeyLight has its own palette, "Ice": pale grey by day, dark grey by night (not
//! quite black, which is easier on the eyes). Keys that are on turn white at night
//! and dark by day.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

/// A colour: red, green, blue and alpha (how solid it is), each from 0.0 to 1.0.
pub type Colour = D2D1_COLOR_F;

/// Makes a colour from the usual web notation: 0xFFB347 is red FF, green B3, blue 47.
pub const fn hex(rgb: u32) -> Colour {
    D2D1_COLOR_F {
        // `>>` shifts bits to the right and `&` keeps the last 8, as in Python and C++.
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

/// The same colour, but see-through.
pub fn fade(colour: Colour, alpha: f32) -> Colour {
    // `..colour` copies the fields we didn't mention.
    D2D1_COLOR_F { a: alpha, ..colour }
}

/// Mixes two colours: 0.0 gives `from`, 1.0 gives `to`.
pub fn mix(from: Colour, to: Colour, amount: f32) -> Colour {
    let part = |a: f32, b: f32| a + (b - a) * amount;
    D2D1_COLOR_F {
        r: part(from.r, to.r),
        g: part(from.g, to.g),
        b: part(from.b, to.b),
        a: part(from.a, to.a),
    }
}

/// Every colour the window uses, named after its job and not after its looks.
/// That way the drawing code never has to ask "is it night?".
#[derive(Clone, Copy)]
pub struct Theme {
    pub background: Colour,
    pub text: Colour,
    pub quiet_text: Colour,
    /// The body of the little keyboard at the top.
    pub deck: Colour,
    /// A key has a top (`face`) and a visible front edge (`side`).
    pub key_face: Colour,
    pub key_side: Colour,
    /// The same key when it is switched on.
    pub lit_face: Colour,
    pub lit_side: Colour,
    pub lit_text: Colour,
    /// The part of a light strip that is off.
    pub unlit: Colour,
    /// The light under the keys.
    pub glow: Colour,
    /// The lit part of a light strip, and the handle you drag.
    pub strip: Colour,
    pub handle: Colour,
    /// The letters on the little keyboard while it is lit.
    pub legend: Colour,
}

pub const DAY: Theme = Theme {
    background: hex(0xEEF0F3),
    text: hex(0x1B1E24),
    quiet_text: hex(0x5F6672),
    deck: hex(0xD0D5DC),
    key_face: hex(0xFFFFFF),
    key_side: hex(0xBBC1CB),
    lit_face: hex(0x23262D),
    lit_side: hex(0x0B0C0F),
    lit_text: hex(0xFFFFFF),
    unlit: hex(0xCFD4DB),
    glow: hex(0xA3BAD6),
    strip: hex(0x23262D),
    handle: hex(0x0B0C0F),
    legend: hex(0x1B1E24),
};

pub const NIGHT: Theme = Theme {
    background: hex(0x26282C),
    text: hex(0xF2F4F7),
    quiet_text: hex(0xA9AEB8),
    deck: hex(0x1A1C1F),
    key_face: hex(0x3A3D43),
    key_side: hex(0x191A1D),
    lit_face: hex(0xE8EEF6),
    lit_side: hex(0x8A94A3),
    lit_text: hex(0x15181D),
    unlit: hex(0x474B53),
    glow: hex(0xDCE9FF),
    strip: hex(0xDCE9FF),
    handle: hex(0xFFFFFF),
    legend: hex(0xFFFFFF),
};

impl Theme {
    /// A mix of day and night: 0.0 is day, 1.0 is night, and anything between is
    /// a moment in the animation from one to the other.
    pub fn at(night: f32) -> Theme {
        let m = |day: Colour, dark: Colour| mix(day, dark, night);
        Theme {
            background: m(DAY.background, NIGHT.background),
            text: m(DAY.text, NIGHT.text),
            quiet_text: m(DAY.quiet_text, NIGHT.quiet_text),
            deck: m(DAY.deck, NIGHT.deck),
            key_face: m(DAY.key_face, NIGHT.key_face),
            key_side: m(DAY.key_side, NIGHT.key_side),
            lit_face: m(DAY.lit_face, NIGHT.lit_face),
            lit_side: m(DAY.lit_side, NIGHT.lit_side),
            lit_text: m(DAY.lit_text, NIGHT.lit_text),
            unlit: m(DAY.unlit, NIGHT.unlit),
            glow: m(DAY.glow, NIGHT.glow),
            strip: m(DAY.strip, NIGHT.strip),
            handle: m(DAY.handle, NIGHT.handle),
            legend: m(DAY.legend, NIGHT.legend),
        }
    }
}
