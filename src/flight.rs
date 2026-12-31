//! THE FLIGHT: how the settings window rises from the taskbar and sinks back.
//!
//! This file only does the sums: "where should the window be now, and how solid?"
//! It never touches a window, so it is easy to test. settings_window.rs asks it every time
//! the screen shows a new picture, and does what it says.

use windows::Win32::Foundation::{POINT, RECT};

/// How long the way takes, in seconds. Longer looks nice once, and is annoying every time
/// after that. Leaving is quicker, because by then you are done with the window.
const TIME_TO_COME: f32 = 0.22;
const TIME_TO_LEAVE: f32 = 0.14;
/// One step never covers more time than this. If the computer is busy for a moment, the
/// window would otherwise jump to catch up.
const LONGEST_STEP: f32 = 0.025;
/// How far the window rises, in DIPs. It is only a short way: the smaller the steps, the
/// smoother it looks, and your eye fills in the rest.
const DISTANCE: f32 = 40.0;
/// The window is solid after this part of the time. If it stayed see-through all the way,
/// you would see a ghost moving.
const SOLID_AFTER: f32 = 0.6;
/// If it isn't clear where the taskbar is, it is probably at the bottom or the top. So that
/// direction counts a little more.
const UPRIGHT_BONUS: f32 = 1.1;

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

/// Which way the taskbar is, seen from the window: down is (0, 1) and left is (-1, 0).
///
/// It is always exactly one of the four directions. Flying in a straight line to the icon
/// sounds better, but the window has to stay on the screen, so it is rarely right above
/// the icon. It would come out at an angle, and that looks crooked.
pub fn towards_taskbar(window: RECT, icon: POINT) -> (f32, f32) {
    // How far the icon is from the middle of the window. 1.0 = as far as the window's edge.
    let part = |start: i32, end: i32, icon: i32| {
        let half = ((end - start) as f32 / 2.0).max(1.0);
        (icon as f32 - (start + end) as f32 / 2.0) / half
    };
    let across = part(window.left, window.right, icon.x);
    let down = part(window.top, window.bottom, icon.y);
    // `signum` leaves only the sign: -1.0 or 1.0.
    if down.abs() * UPRIGHT_BONUS >= across.abs() {
        (0.0, down.signum())
    } else {
        (across.signum(), 0.0)
    }
}

impl Flight {
    /// `way` comes from `towards_taskbar`. `scale` says how many pixels one DIP is.
    pub fn new(home: POINT, way: (f32, f32), scale: f32, leaving: bool) -> Flight {
        let distance = DISTANCE * scale;
        Flight {
            home,
            away: (way.0 * distance, way.1 * distance),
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
        let seconds = seconds.min(LONGEST_STEP);
        if self.leaving {
            self.progress = (self.progress - seconds / TIME_TO_LEAVE).max(0.0);
        } else {
            self.progress = (self.progress + seconds / TIME_TO_COME).min(1.0);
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
        let still_to_go = (1.0 - self.progress).powi(3);
        let shift = |away: f32| (away * still_to_go).round() as i32;
        Moment {
            place: POINT {
                x: self.home.x + shift(self.away.0),
                y: self.home.y + shift(self.away.1),
            },
            alpha: (255.0 * (self.progress / SOLID_AFTER).min(1.0)).round() as u8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: POINT = POINT { x: 700, y: 100 };
    const DOWN: (f32, f32) = (0.0, 1.0);
    /// The time between two pictures on a normal screen.
    const PICTURE: f32 = 1.0 / 60.0;

    /// A window of 400 x 600 with its top left corner here.
    fn window(left: i32, top: i32) -> RECT {
        RECT {
            left,
            top,
            right: left + 400,
            bottom: top + 600,
        }
    }

    #[test]
    fn it_finds_the_taskbar_on_every_side() {
        // A screen of 1920 x 1080, with the window as close to the icon as it can get.
        let way = |left, top, x, y| towards_taskbar(window(left, top), POINT { x, y });
        assert_eq!(way(1508, 420, 1700, 1056), DOWN);
        assert_eq!(way(1508, 420, 1900, 1056), DOWN); // far off to the side
        assert_eq!(way(1508, 60, 1700, 24), (0.0, -1.0));
        assert_eq!(way(60, 468, 24, 1000), (-1.0, 0.0));
        assert_eq!(way(1460, 468, 1896, 1000), (1.0, 0.0));
    }

    #[test]
    fn a_taskbar_that_hides_itself_still_counts() {
        // It takes no space, so the window may cover the icon.
        let way = |x, y| towards_taskbar(window(1508, 468), POINT { x, y });
        assert_eq!(way(1700, 1056), DOWN);
        // We don't know where the icon is, and use the corner of the screen.
        assert_eq!(way(1920, 1080), DOWN);
    }

    #[test]
    fn it_rises_straight_up_and_ends_at_home() {
        let mut flight = Flight::new(HOME, DOWN, 1.5, false);
        let start = flight.moment();
        assert_eq!(start.alpha, 0);
        assert_eq!((start.place.x, start.place.y), (HOME.x, HOME.y + 60));
        let mut before = start;
        while flight.step(PICTURE) == Stage::Flying {
            let now = flight.moment();
            // Never sideways, always closer to home and never fainter.
            assert_eq!(now.place.x, HOME.x);
            assert!(now.place.y <= before.place.y);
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
    fn it_leaves_the_same_way_but_quicker() {
        let steps = |leaving| {
            let mut flight = Flight::new(HOME, DOWN, 1.0, leaving);
            let mut steps = 1;
            while flight.step(PICTURE) == Stage::Flying {
                steps += 1;
            }
            (steps, flight.moment())
        };
        let (coming, home) = steps(false);
        let (leaving, gone) = steps(true);
        assert!(leaving < coming);
        assert_eq!(home, Flight::new(HOME, DOWN, 1.0, true).moment());
        assert_eq!(gone, Flight::new(HOME, DOWN, 1.0, false).moment());
    }

    #[test]
    fn it_can_turn_around_without_a_jump() {
        let mut flight = Flight::new(HOME, DOWN, 1.0, true);
        for _ in 0..4 {
            flight.step(PICTURE);
        }
        let halfway = flight.moment();
        flight.turn(false);
        assert_eq!(flight.moment(), halfway);
        while flight.step(PICTURE) == Stage::Flying {}
        assert_eq!(flight.moment().place, HOME);
    }

    #[test]
    fn a_long_pause_does_not_make_it_jump() {
        let mut flight = Flight::new(HOME, DOWN, 1.0, false);
        assert_eq!(flight.step(100.0), Stage::Flying);
        assert!(flight.moment().alpha < 80);
    }
}
