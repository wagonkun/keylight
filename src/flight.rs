//! THE FLIGHT: how the settings window comes out of the tray icon and goes back.
//!
//! This file only does the sums: "where should the window be now, and how solid?"
//! It never touches a window, so it is easy to test. settings_window.rs asks it about
//! 60 times a second and does what it says.

use windows::Win32::Foundation::POINT;

/// How long the whole flight takes, in seconds. Longer looks nice once, and is
/// annoying every time after that.
const TIME: f32 = 0.22;
/// One step never covers more time than this. Drawing a new window for the first time
/// takes a moment, and without this limit the window would jump to catch up.
const LONGEST_STEP: f32 = 0.025;
/// The window doesn't fly all the way to the icon, only this part of it. By then it has
/// faded away, and your eye fills in the rest.
const PART_OF_THE_WAY: f32 = 0.3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Flight {
    /// Where the window belongs: its top left corner.
    home: POINT,
    /// How far from home the flight starts, or ends.
    away: (f32, f32),
    /// 0.0 = at the far end and invisible, 1.0 = at home.
    progress: f32,
    leaving: bool,
}

/// What the window should look like at one moment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Moment {
    pub place: POINT,
    /// 0 = invisible, 255 = solid.
    pub alpha: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Flying,
    /// The window is at home. It can stay.
    Arrived,
    /// The window is invisible. It can be closed.
    Gone,
}

impl Flight {
    /// `middle` is the middle of the window when it is at home.
    pub fn new(home: POINT, middle: POINT, icon: POINT, leaving: bool) -> Flight {
        let part = |from: i32, to: i32| (to - from) as f32 * PART_OF_THE_WAY;
        Flight {
            home,
            away: (part(middle.x, icon.x), part(middle.y, icon.y)),
            progress: if leaving { 1.0 } else { 0.0 },
            leaving,
        }
    }

    pub fn is_leaving(&self) -> bool {
        self.leaving
    }

    /// Changes direction, even halfway. The window turns around where it is.
    pub fn turn(&mut self, leaving: bool) {
        self.leaving = leaving;
    }

    /// Moves on by this many seconds.
    pub fn step(&mut self, seconds: f32) -> Stage {
        let change = seconds.min(LONGEST_STEP) / TIME;
        if self.leaving {
            self.progress = (self.progress - change).max(0.0);
        } else {
            self.progress = (self.progress + change).min(1.0);
        }
        match (self.leaving, self.progress) {
            (true, p) if p <= 0.0 => Stage::Gone,
            (false, p) if p >= 1.0 => Stage::Arrived,
            _ => Stage::Flying,
        }
    }

    pub fn moment(&self) -> Moment {
        // Moving at a constant speed looks like a machine. Real things slow down before
        // they stop. This curve, called EASING, starts fast and arrives gently. On the
        // way back we follow the same curve the other way: slow first, then fast.
        let eased = 1.0 - (1.0 - self.progress).powi(2);
        let shift = |away: f32| (away * (1.0 - eased)).round() as i32;
        Moment {
            place: POINT {
                x: self.home.x + shift(self.away.0),
                y: self.home.y + shift(self.away.1),
            },
            alpha: (255.0 * eased).round() as u8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: POINT = POINT { x: 700, y: 100 };
    const MIDDLE: POINT = POINT { x: 960, y: 500 };
    const ICON: POINT = POINT { x: 1760, y: 1060 };

    #[test]
    fn it_comes_from_the_icon_and_ends_at_home() {
        let mut flight = Flight::new(HOME, MIDDLE, ICON, false);
        let start = flight.moment();
        assert_eq!(start.alpha, 0);
        assert!(start.place.x > HOME.x && start.place.y > HOME.y);
        let mut before = start;
        while flight.step(0.015) == Stage::Flying {
            let now = flight.moment();
            // Always closer to home and never fainter.
            assert!(now.place.x <= before.place.x && now.place.y <= before.place.y);
            assert!(now.alpha >= before.alpha);
            before = now;
        }
        let end = Moment {
            place: HOME,
            alpha: 255,
        };
        assert_eq!(flight.moment(), end);
    }

    #[test]
    fn it_leaves_the_same_way() {
        let mut flight = Flight::new(HOME, MIDDLE, ICON, true);
        assert_eq!(flight.moment().place, HOME);
        while flight.step(0.015) == Stage::Flying {}
        let start = Flight::new(HOME, MIDDLE, ICON, false).moment();
        assert_eq!(flight.moment(), start);
    }

    #[test]
    fn it_can_turn_around_without_a_jump() {
        let mut flight = Flight::new(HOME, MIDDLE, ICON, true);
        for _ in 0..7 {
            flight.step(0.015);
        }
        let halfway = flight.moment();
        flight.turn(false);
        assert_eq!(flight.moment(), halfway);
        while flight.step(0.015) == Stage::Flying {}
        assert_eq!(flight.moment().place, HOME);
    }

    #[test]
    fn a_long_pause_does_not_make_it_jump() {
        let mut flight = Flight::new(HOME, MIDDLE, ICON, false);
        assert_eq!(flight.step(100.0), Stage::Flying);
        assert!(flight.moment().alpha < 80);
    }
}
