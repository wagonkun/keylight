//! THE BRAIN: decides when the keyboard light should go on or off.
//!
//! This file never touches the real keyboard or the real light. Other parts of
//! the app tell the brain what happened ("a key was pressed", "Fn+Space was
//! pressed", "time has passed"). The brain replies with what to do about it.
//!
//! In this code, "Fn+Space" stands for the laptop's own key for the keyboard light. It
//! is Fn+Space on a Lenovo, and another key on other brands (often F7 on an ASUS).
//!
//! Keeping the rules separate like this means we can test them in milliseconds,
//! without a keyboard and without really waiting 120 seconds.
//!
//! (Lines starting with `//!` describe the whole file. Lines starting with
//! `///` describe the item right below them. `//` is an ordinary comment.)

// `Duration` is a length of time ("5 seconds").
// `Instant` is a moment in time ("right now"), like a reading on a stopwatch.
use std::time::{Duration, Instant};

/// How bright the keyboard light is.
///
/// An `enum` is a type that can only be ONE of the listed options. The light
/// can't be "purple" or "7" by mistake, because the compiler won't allow it.
///
/// (Like Python's `Enum`, or `enum class` in C++, but Rust checks it everywhere.)
///
/// `derive` asks Rust to write some common abilities for us:
/// - `Clone, Copy`: the value can be duplicated freely, like a number.
/// - `PartialEq, Eq`: two values can be compared with `==`.
/// - `Debug`: the value can be printed with `{:?}`, which is handy in tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Off,
    Dim,
    Bright,
}

/// Who is in charge of the light right now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// KeyLight is in charge: typing turns the light on, a short rest turns it off.
    Automatic,
    /// You turned the light on with Fn+Space. It stays on until a long rest.
    ManualOn,
    /// You turned the light off with Fn+Space. It stays off, even while you type.
    ManualOff,
    /// You paused KeyLight from the tray menu. It leaves the light alone.
    Paused,
}

/// Can KeyLight control the light at the moment?
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Contact {
    Fine,
    /// Something went wrong. The worker keeps trying.
    Lost,
    /// None of our light drivers knows this PC's light.
    Unsupported,
}

/// The choices you can change in the settings window.
///
/// A `struct` groups related values together under one name.
/// It is like a Python `@dataclass`: just data, with a fixed type for each field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rules {
    /// How bright the light should be when typing turns it on.
    pub brightness: Level,
    /// Automatic mode: turn off after this long without typing.
    pub typing_timeout: Duration,
    /// After a manual "on": take over again after this long without typing.
    pub override_timeout: Duration,
}

/// `Default` gives a type its starting values. Here: the defaults we agreed on.
impl Default for Rules {
    fn default() -> Self {
        Rules {
            brightness: Level::Dim,
            typing_timeout: Duration::from_secs(5),
            override_timeout: Duration::from_secs(120),
        }
    }
}

/// Everything the brain has to remember between events.
///
/// The fields have no `pub`, so code in other files can't change them directly.
/// It has to use the functions below, which keeps the rules in one place.
///
/// `Clone, Copy` lets the worker keep a copy, in case it has to undo something.
#[derive(Clone, Copy)]
pub struct Brain {
    rules: Rules,
    mode: Mode,
    /// What we believe the light is showing right now.
    light: Level,
    /// When the last key press happened. Rest time is measured from here.
    last_activity: Instant,
    /// When typing last turned the light on. `None` = it hasn't yet.
    typing_lit_it: Option<Instant>,
}

/// If typing turned the light on less than this long before you paused, then it was the
/// pausing itself that did it. See `Brain::pause`.
const JUST_NOW: Duration = Duration::from_secs(1);

// `impl Brain` holds the functions that belong to `Brain`.
//
// Most of them return `Option<Level>`. An `Option` is either:
//   Some(level) = "please set the light to this level"
//   None        = "leave the light as it is"
//
// `&mut self` means the function may change the brain. `&self` means it only reads it.
//
// The current time is always passed in as `now`. The brain never looks at the
// clock itself, so tests can pretend that two minutes have gone by.
impl Brain {
    /// Creates the brain when the app starts. `light` is what the light shows at that moment.
    pub fn new(rules: Rules, light: Level, now: Instant) -> Self {
        // A light that is already on is treated as if you turned it on yourself.
        let mode = if light == Level::Off {
            Mode::Automatic
        } else {
            Mode::ManualOn
        };
        Brain {
            rules,
            mode,
            light,
            last_activity: now,
            typing_lit_it: None,
        }
    }

    /// Which mode are we in? The tray icon and settings window will show this.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// What the brain believes the light is showing.
    pub fn light(&self) -> Level {
        self.light
    }

    /// A key was pressed (or another wake source you switched on was used).
    pub fn activity(&mut self, now: Instant) -> Option<Level> {
        // Every key press restarts the countdown.
        self.last_activity = now;

        // `match` picks a branch based on the value. Rust insists that every
        // possible mode is handled, so we can't forget one.
        match self.mode {
            Mode::Automatic => {
                if self.light == Level::Off {
                    self.typing_lit_it = Some(now);
                }
                self.set_light(self.rules.brightness)
            }
            // In the other modes, typing doesn't change the light.
            Mode::ManualOn | Mode::ManualOff | Mode::Paused => None,
        }
    }

    /// Fn+Space was pressed. The laptop has already changed the light by itself,
    /// so `light` is the NEW level and we only have to respect your choice.
    pub fn fn_space(&mut self, light: Level, now: Instant) {
        self.light = light;
        self.last_activity = now;

        // While paused we remember the new level but stay paused.
        if self.mode != Mode::Paused {
            self.mode = if light == Level::Off {
                Mode::ManualOff
            } else {
                Mode::ManualOn
            };
        }
    }

    /// Checks whether the light has been on long enough without typing.
    pub fn tick(&mut self, now: Instant) -> Option<Level> {
        // `?` after an Option means: if this is None, stop here and return None.
        let deadline = self.next_deadline()?;
        if now < deadline {
            return None; // Not time yet.
        }
        // Time is up. If this was a manual "on", KeyLight now takes over again.
        self.mode = Mode::Automatic;
        self.set_light(Level::Off)
    }

    /// When does `tick` next have something to do? `None` means there is no countdown.
    ///
    /// This lets the worker turn the light off at exactly the right moment.
    pub fn next_deadline(&self) -> Option<Instant> {
        // If the light is off, there is nothing to turn off later.
        if self.light == Level::Off {
            return None;
        }
        match self.mode {
            Mode::Automatic => Some(self.last_activity + self.rules.typing_timeout),
            Mode::ManualOn => Some(self.last_activity + self.rules.override_timeout),
            Mode::ManualOff | Mode::Paused => None,
        }
    }

    /// You chose "Pause". The light stays as it was.
    ///
    /// "As it WAS", because pausing with the keyboard is typing too. Imagine the light is
    /// off and you press Ctrl+Alt+K. The Ctrl key turns the light on, a moment later the K
    /// pauses, and the light would stay on until you resume. So if typing turned it on only
    /// just now, it goes off again.
    pub fn pause(&mut self, now: Instant) -> Option<Level> {
        let by_pausing = self.mode == Mode::Automatic
            && self
                .typing_lit_it
                .is_some_and(|lit| now.saturating_duration_since(lit) < JUST_NOW);
        self.mode = Mode::Paused;
        if by_pausing {
            self.set_light(Level::Off)
        } else {
            None
        }
    }

    /// You chose "Resume automatic" in the tray menu.
    pub fn resume_automatic(&mut self, now: Instant) {
        self.mode = Mode::Automatic;
        // Start a fresh countdown, so a light that is on doesn't vanish instantly.
        self.last_activity = now;
    }

    /// The laptop woke from sleep. The light may have changed in the meantime,
    /// so the caller tells us what it shows now.
    pub fn woke_from_sleep(&mut self, light: Level, now: Instant) {
        // Still as we left it? Then nothing happened and everything carries on.
        if light == self.light {
            return;
        }
        self.light = light;
        self.last_activity = now;
        self.mode = match (self.mode, light) {
            // `_` means "anything". Paused stays paused, whatever the light shows.
            (Mode::Paused, _) => Mode::Paused,
            // It went off while asleep: carry on as normal.
            (_, Level::Off) => Mode::Automatic,
            // It came on without us: treat it like a manual "on", as at startup.
            (_, Level::Dim | Level::Bright) => Mode::ManualOn,
        };
    }

    /// You changed something in the settings window.
    pub fn change_rules(&mut self, rules: Rules) -> Option<Level> {
        self.rules = rules;
        // If automatic mode has the light on, show the new brightness right away.
        if self.mode == Mode::Automatic && self.light != Level::Off {
            self.set_light(rules.brightness)
        } else {
            None
        }
    }

    /// Small helper: remembers the new level, and only asks for a change if it
    /// really is different. Without this, every key press would send a pointless
    /// command to the hardware. (No `pub`, so only this file can use it.)
    fn set_light(&mut self, level: Level) -> Option<Level> {
        if self.light == level {
            return None;
        }
        self.light = level;
        Some(level)
    }
}

// ---------------------------------------------------------------------------
// TESTS
//
// Each test acts out a small story and checks that the brain reacts correctly.
// `#[cfg(test)]` means this part is only compiled when you run `cargo test`,
// so it adds nothing to the finished app.
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    // Bring everything from the code above into the tests.
    use super::*;

    /// Shortcut, so the tests can say `secs(5)`.
    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// Most stories start like this: default settings and the light off.
    /// Returns the brain and the starting moment.
    fn start_dark() -> (Brain, Instant) {
        let t = Instant::now();
        (Brain::new(Rules::default(), Level::Off, t), t)
    }

    #[test]
    fn typing_turns_the_light_on_and_resting_turns_it_off() {
        let (mut brain, t) = start_dark();
        // `assert_eq!` fails the test if the two values are not equal.
        assert_eq!(brain.activity(t), Some(Level::Dim));
        assert_eq!(brain.tick(t + secs(4)), None); // too early
        assert_eq!(brain.tick(t + secs(5)), Some(Level::Off));
    }

    #[test]
    fn each_key_press_restarts_the_countdown() {
        let (mut brain, t) = start_dark();
        brain.activity(t);
        // The light is already on, so there is nothing new to send.
        assert_eq!(brain.activity(t + secs(4)), None);
        assert_eq!(brain.tick(t + secs(8)), None);
        assert_eq!(brain.tick(t + secs(9)), Some(Level::Off));
    }

    #[test]
    fn manual_on_lasts_until_a_long_rest_then_automatic_returns() {
        let (mut brain, t) = start_dark();
        brain.fn_space(Level::Bright, t);
        assert_eq!(brain.mode(), Mode::ManualOn);
        // Typing doesn't change your brightness, but it does restart the 120 s.
        assert_eq!(brain.activity(t + secs(60)), None);
        assert_eq!(brain.tick(t + secs(179)), None);
        assert_eq!(brain.tick(t + secs(180)), Some(Level::Off));
        assert_eq!(brain.mode(), Mode::Automatic);
        // Back in automatic mode, typing uses the saved brightness (Dim).
        assert_eq!(brain.activity(t + secs(181)), Some(Level::Dim));
    }

    #[test]
    fn manual_off_stays_off_while_typing() {
        let (mut brain, t) = start_dark();
        brain.fn_space(Level::Off, t);
        assert_eq!(brain.activity(t + secs(1)), None);
        assert_eq!(brain.tick(t + secs(9999)), None);
        assert_eq!(brain.mode(), Mode::ManualOff);
    }

    #[test]
    fn two_presses_turn_off_a_dim_automatic_light() {
        let (mut brain, t) = start_dark();
        brain.activity(t); // automatic: Dim
        brain.fn_space(Level::Bright, t + secs(1)); // the laptop goes Dim -> Bright
        assert_eq!(brain.mode(), Mode::ManualOn);
        brain.fn_space(Level::Off, t + secs(2)); // and then Bright -> Off
        assert_eq!(brain.mode(), Mode::ManualOff);
    }

    #[test]
    fn resume_automatic_ends_a_manual_off() {
        let (mut brain, t) = start_dark();
        brain.fn_space(Level::Off, t);
        brain.resume_automatic(t + secs(1));
        assert_eq!(brain.activity(t + secs(2)), Some(Level::Dim));
    }

    #[test]
    fn a_light_that_is_on_at_startup_counts_as_manual_on() {
        let t = Instant::now();
        let mut brain = Brain::new(Rules::default(), Level::Bright, t);
        assert_eq!(brain.mode(), Mode::ManualOn);
        assert_eq!(brain.tick(t + secs(119)), None);
        assert_eq!(brain.tick(t + secs(120)), Some(Level::Off));
    }

    #[test]
    fn paused_means_hands_off() {
        let (mut brain, t) = start_dark();
        brain.activity(t);
        assert_eq!(brain.pause(t + secs(3)), None); // the light stays on
        assert_eq!(brain.tick(t + secs(9999)), None);
        assert_eq!(brain.activity(t + secs(9999)), None);
        // Fn+Space still works on the laptop, but KeyLight stays paused.
        brain.fn_space(Level::Bright, t + secs(9999));
        assert_eq!(brain.mode(), Mode::Paused);
    }

    #[test]
    fn waking_from_sleep_follows_what_the_light_shows() {
        let (mut brain, t) = start_dark();
        brain.woke_from_sleep(Level::Dim, t);
        assert_eq!(brain.mode(), Mode::ManualOn);
        brain.woke_from_sleep(Level::Off, t);
        assert_eq!(brain.mode(), Mode::Automatic);
        // But if YOU turned it off, it stays off after sleep.
        brain.fn_space(Level::Off, t);
        brain.woke_from_sleep(Level::Off, t);
        assert_eq!(brain.mode(), Mode::ManualOff);
    }

    #[test]
    fn waking_up_changes_nothing_if_the_light_did_not_change() {
        let (mut brain, t) = start_dark();
        // The key press that wakes the screen may already have turned the light on.
        brain.activity(t);
        brain.woke_from_sleep(Level::Dim, t + secs(1));
        assert_eq!(brain.mode(), Mode::Automatic);
        assert_eq!(brain.tick(t + secs(5)), Some(Level::Off));
    }

    #[test]
    fn a_dark_start_is_automatic() {
        let (brain, _) = start_dark();
        assert_eq!(brain.mode(), Mode::Automatic);
    }

    #[test]
    fn fn_space_restarts_the_long_countdown() {
        let (mut brain, t) = start_dark();
        brain.fn_space(Level::Dim, t);
        brain.fn_space(Level::Bright, t + secs(100));
        assert_eq!(brain.next_deadline(), Some(t + secs(220)));
    }

    #[test]
    fn resuming_gives_a_light_that_is_on_a_fresh_countdown() {
        let (mut brain, t) = start_dark();
        brain.fn_space(Level::Bright, t);
        brain.resume_automatic(t + secs(50));
        assert_eq!(brain.tick(t + secs(54)), None);
        assert_eq!(brain.tick(t + secs(55)), Some(Level::Off));
    }

    #[test]
    fn pausing_with_the_keyboard_does_not_leave_the_light_on() {
        let (mut brain, t) = start_dark();
        let soon = t + Duration::from_millis(300);
        // It was off, and the Ctrl key of the shortcut turned it on.
        assert_eq!(brain.activity(t), Some(Level::Dim));
        assert_eq!(brain.pause(soon), Some(Level::Off));
        assert_eq!(brain.mode(), Mode::Paused);

        // It was on already: then it stays on, however fast you are.
        brain.resume_automatic(t + secs(10));
        brain.activity(t + secs(10));
        brain.activity(t + secs(12));
        assert_eq!(brain.pause(t + secs(12)), None);
        assert_eq!(brain.light(), Level::Dim);

        // And if YOU turned it on with Fn+Space, pausing never touches it.
        let (mut brain, t) = start_dark();
        brain.activity(t);
        brain.fn_space(Level::Bright, t);
        assert_eq!(brain.pause(t), None);
    }

    #[test]
    fn waking_up_does_not_end_a_pause() {
        let (mut brain, t) = start_dark();
        brain.pause(t);
        brain.woke_from_sleep(Level::Bright, t);
        assert_eq!(brain.mode(), Mode::Paused);
    }

    #[test]
    fn new_settings_respect_your_manual_choice() {
        let (mut brain, t) = start_dark();
        let rules = Rules {
            brightness: Level::Bright,
            ..Rules::default()
        };
        brain.fn_space(Level::Dim, t);
        assert_eq!(brain.change_rules(rules), None);
        brain.fn_space(Level::Off, t);
        assert_eq!(brain.change_rules(rules), None);
    }

    #[test]
    fn new_settings_apply_immediately() {
        let (mut brain, t) = start_dark();
        brain.activity(t);
        let rules = Rules {
            brightness: Level::Bright,
            typing_timeout: secs(10),
            // `..` means "take the remaining fields from here".
            ..Rules::default()
        };
        assert_eq!(brain.change_rules(rules), Some(Level::Bright));
        assert_eq!(brain.tick(t + secs(9)), None);
        assert_eq!(brain.tick(t + secs(10)), Some(Level::Off));
    }

    #[test]
    fn no_countdown_while_the_light_is_off() {
        let (mut brain, t) = start_dark();
        assert_eq!(brain.next_deadline(), None);
        brain.activity(t);
        assert_eq!(brain.next_deadline(), Some(t + secs(5)));
    }
}
