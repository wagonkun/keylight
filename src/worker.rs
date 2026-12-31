//! THE WORKER: connects the brain (logic.rs) to the real light (light.rs).
//!
//! It runs on its own THREAD, a separate line of work inside the same program.
//! If the hardware is slow to answer, only this thread waits, and the settings
//! window will never freeze.
//!
//! Other parts of the app send it `Event`s through a CHANNEL. A channel is like
//! a letterbox: anyone holding a `Sender` can drop a message in, and the worker
//! takes them out of the `Receiver` one at a time. (Python: `queue.Queue`.)
//!
//! HOW IT NOTICES Fn+Space (or whichever key the laptop has for its light): the
//! laptop handles that key by itself and doesn't
//! report it as a key press. But the light changes. So the worker looks at the
//! light 4 times a second. Does it show something else than what we asked for?
//! Then it was you. This works for every brand of laptop.

use crate::admin_typing::AdminTyping;
use crate::light::{self, Light};
use crate::logic::{Brain, Level, Mode, Rules};
use std::collections::VecDeque; // a list that is fast at both ends (Python: deque)
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::Result;

/// Messages TO the worker.
///
/// Rust enums can carry data, unlike Python's or C++'s. `ChangeRules` comes with
/// the new rules inside it.
pub enum Event {
    Activity,
    Pause,
    ResumeAutomatic,
    /// The screen went off, at this moment.
    ScreenOff(Instant),
    ScreenOn,
    /// Are you the one using the PC? Not if another user has taken over the screen.
    OurTurn(bool),
    ChangeRules(Rules),
    /// Should typing in admin windows count? See admin_typing.rs.
    NoticeAdminTyping(bool),
    Quit,
}

/// Messages FROM the worker, so the rest of the app can show what is going on.
#[derive(Debug)]
pub enum Update {
    State {
        mode: Mode,
        light: Level,
    },
    /// The light can't be reached. The next `State` means it works again.
    Problem,
    /// None of our light drivers knows this PC's light.
    Unsupported,
}

/// How long to wait before trying again after a hardware error.
const RETRY_DELAY: Duration = Duration::from_secs(2);
/// An unsupported PC rarely becomes a supported one, though it can happen: Windows
/// may still be installing the laptop's drivers.
const UNSUPPORTED_DELAY: Duration = Duration::from_secs(60);
/// How often to look at the light. One look takes about 0.1 ms.
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// After we change the light, give the laptop a moment to really do it.
const SETTLING: Duration = Duration::from_millis(250);
/// How close together "the light went off" and "the screen went off" must be to
/// belong together, and how long after waking the laptop may still change things.
const AROUND_SLEEP: Duration = Duration::from_secs(3);

/// Starts the worker. Returns the sending end of its letterbox, and a handle
/// that can be used to wait until the worker has finished.
///
/// About the type of `report`: it must be a function that takes an `Update`
/// (`Fn(Update)`), may be moved to another thread (`Send`), and doesn't borrow
/// anything that could disappear while the thread still runs (`'static`).
pub fn start(
    rules: Rules,
    report: impl Fn(Update) + Send + 'static,
) -> (Sender<Event>, JoinHandle<()>) {
    // "mpsc" = multiple producers, single consumer: many senders, one receiver.
    let (sender, receiver) = mpsc::channel();
    // `move` hands the variables a closure uses over to it for good. The new
    // thread now OWNS them, so two threads can never fight over the same variable.
    let handle = thread::spawn(move || run(rules, &receiver, &report));
    (sender, handle)
}

/// The worker's outer loop: work until told to quit, reconnecting after errors.
fn run(rules: Rules, events: &Receiver<Event>, report: &impl Fn(Update)) {
    // There is no state until we know what the light is showing.
    let mut state: Option<State> = None;
    let mut backlog = VecDeque::new();

    loop {
        // `work` only comes back if it can't go on, or has to stop.
        let delay = match work(rules, &mut state, &mut backlog, events, report) {
            Ok(End::Quit) => return,
            Ok(End::Unsupported) => {
                report(Update::Unsupported);
                UNSUPPORTED_DELAY
            }
            Err(_) => {
                report(Update::Problem);
                RETRY_DELAY
            }
        };
        if wait_to_retry(&mut backlog, events, delay) == Next::Quit {
            return;
        }
    }
}

/// Why `work` stopped, when nothing went wrong.
enum End {
    Quit,
    Unsupported,
}

/// Should we carry on or stop? Clearer to read than a bare true or false.
#[derive(PartialEq, Eq)]
enum Next {
    Continue,
    Quit,
}

/// Waits a moment before reconnecting, while still listening for messages.
fn wait_to_retry(backlog: &mut VecDeque<Event>, events: &Receiver<Event>, delay: Duration) -> Next {
    let retry_at = Instant::now() + delay;
    loop {
        let wait = retry_at.saturating_duration_since(Instant::now());
        match events.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => return Next::Continue,
            Ok(Event::Quit) | Err(RecvTimeoutError::Disconnected) => return Next::Quit,
            // Typing that happened while the light was unreachable is old news.
            Ok(Event::Activity) => {}
            // Everything else still matters, so keep it for after the reconnect.
            Ok(event) => backlog.push_back(event),
        }
    }
}

/// Connects to the light and handles events until told to quit (`Ok`) or
/// something goes wrong (`Err`).
fn work(
    rules: Rules,
    saved_state: &mut Option<State>,
    backlog: &mut VecDeque<Event>,
    events: &Receiver<Event>,
    report: &impl Fn(Update),
) -> Result<End> {
    let Some(light) = light::connect()? else {
        return Ok(End::Unsupported);
    };
    // `light` is a box with a light in it. `as_ref` borrows the light itself.
    let light = light.as_ref();
    let showing = light.get()?;

    // First time: create the state. After an error: keep the one we have.
    let state =
        saved_state.get_or_insert_with(|| State::new(Brain::new(rules, showing, Instant::now())));
    state.catch_up(light, backlog, Instant::now())?;

    let mut admin_typing = AdminTyping::new();
    let mut next_look = Instant::now() + LOOK_EVERY;
    let mut last_reported = None;
    loop {
        // Tell the rest of the app, but only when something really changed.
        let current = (state.brain.mode(), state.brain.light());
        if last_reported != Some(current) {
            last_reported = Some(current);
            report(Update::State {
                mode: current.0,
                light: current.1,
            });
        }

        // Sleep until a message arrives, the brain's countdown runs out, or it is
        // time to look at the light. While the screen is off we don't look, so that
        // a sleeping laptop isn't disturbed.
        let look_at = state.is_watching().then_some(next_look);
        // While another user has the screen, the light is theirs.
        let deadline = state.brain.next_deadline().filter(|_| state.our_turn);
        // Two `Option`s in a list; `flatten` skips the empty ones.
        let wake_at = [deadline, look_at].into_iter().flatten().min();
        let event = match wake_at {
            Some(moment) => events.recv_timeout(moment.saturating_duration_since(Instant::now())),
            // Nothing planned: wait as long as it takes, using no processor time.
            None => events.recv().map_err(RecvTimeoutError::from),
        };

        match event {
            // `Disconnected` means every sender is gone, so nobody needs us.
            Ok(Event::Quit) | Err(RecvTimeoutError::Disconnected) => return Ok(End::Quit),
            // No message arrived in time. See below for what is.
            Err(RecvTimeoutError::Timeout) => {}
            // Events go through the backlog, so that one which fails halfway is
            // still there after the reconnect and gets another chance.
            Ok(event) => {
                backlog.push_back(event);
                state.work_through(light, backlog, Instant::now())?;
            }
        }

        let now = Instant::now();
        if state.is_watching() && now >= next_look {
            next_look = now + LOOK_EVERY;
            if state.notice_admin_typing && admin_typing.noticed() {
                state.handle(light, &Event::Activity, now)?;
            }
            state.look(light, now)?;
        }
        // Does nothing if the countdown hasn't ended yet.
        state.countdown(light, now)?;
    }
}

/// A change to the light that the brain asked for and that isn't finished yet.
struct Order {
    /// What the light should be showing before the change.
    before: Level,
    wanted: Level,
    /// Have we already sent it? If that failed, it may or may not have worked.
    sent: bool,
}

/// What the worker remembers, even while the connection to the light is broken.
struct State {
    brain: Brain,
    order: Option<Order>,
    screen_is_on: bool,
    notice_admin_typing: bool,
    /// The last time we changed the light ourselves.
    our_change: Option<Change>,
    /// When the screen last came on.
    woke_at: Option<Instant>,
    /// The light went off without us. This is when, and what the brain was like just
    /// before. See `someone_changed_it`.
    before_it_went_off: Option<(Instant, Brain)>,
    /// When you last turned the light on, or made it brighter, with Fn+Space.
    you_turned_it_on_at: Option<Instant>,
    /// See `Event::OurTurn`.
    our_turn: bool,
}

/// One change of the light.
#[derive(Clone, Copy)]
struct Change {
    at: Instant,
    from: Level,
    to: Level,
}

impl State {
    fn new(brain: Brain) -> Self {
        State {
            brain,
            order: None,
            screen_is_on: true,
            notice_admin_typing: false,
            our_change: None,
            woke_at: None,
            before_it_went_off: None,
            you_turned_it_on_at: None,
            our_turn: true,
        }
    }

    /// Should we keep an eye on the light?
    fn is_watching(&self) -> bool {
        self.screen_is_on && self.our_turn
    }

    /// Reads what the light is showing.
    ///
    /// Some lights may need a moment to change. If we just asked for a change and
    /// still see the old level, then it is on its way, so we answer with the new one.
    fn read(&self, lamp: &dyn Light, now: Instant) -> Result<Level> {
        let showing = lamp.get()?;
        Ok(match self.our_change {
            Some(change) if showing == change.from && is_recent(Some(change.at), now, SETTLING) => {
                change.to
            }
            _ => showing,
        })
    }

    /// After (re)connecting: finish what was interrupted and accept what changed.
    fn catch_up(
        &mut self,
        lamp: &dyn Light,
        backlog: &mut VecDeque<Event>,
        now: Instant,
    ) -> Result<()> {
        self.finish_order(lamp, now)?;
        self.work_through(lamp, backlog, now)?;

        // Still different from what we believe? Then it wasn't us.
        let showing = self.read(lamp, now)?;
        if self.is_watching() && showing != self.brain.light() {
            self.someone_changed_it(showing, now);
        }
        Ok(())
    }

    /// Looks at the light. Does it show something we didn't ask for?
    fn look(&mut self, lamp: &dyn Light, now: Instant) -> Result<()> {
        let showing = self.read(lamp, now)?;
        if showing != self.brain.light() {
            self.someone_changed_it(showing, now);
        }
        Ok(())
    }

    /// The light changed and it wasn't us. Normally that means you pressed Fn+Space.
    ///
    /// But a laptop that goes to sleep can turn the light off as well. At that
    /// moment we can't tell the difference: the news that the screen went off may
    /// arrive a little later. So we assume it was you, but keep a copy of the
    /// brain. If the screen does go off, `it_was_only_sleep` puts the copy back.
    fn someone_changed_it(&mut self, showing: Level, now: Instant) {
        // Fn+Space goes dim, bright, off. So if you turned the light on a moment
        // ago and now it goes off, that was you as well, and there is no doubt.
        let surely_you = is_recent(self.you_turned_it_on_at, now, AROUND_SLEEP);
        self.before_it_went_off = None;
        self.our_change = None; // what we asked for no longer matters
        if showing != Level::Off {
            self.you_turned_it_on_at = Some(now);
        } else if !surely_you {
            if is_recent(self.woke_at, now, AROUND_SLEEP) {
                // Just awake: the laptop may still be putting its light in order.
                self.brain.woke_from_sleep(showing, now);
                return;
            }
            self.before_it_went_off = Some((now, self.brain));
        }
        self.brain.fn_space(showing, now);
    }

    /// The screen went off at `screen_off`. If the light did so just before, undo
    /// what `someone_changed_it` thought.
    fn it_was_only_sleep(&mut self, screen_off: Instant) {
        // `take` empties the Option and hands us what was inside.
        if let Some((moment, brain)) = self.before_it_went_off.take() {
            if is_recent(Some(moment), screen_off, AROUND_SLEEP) {
                self.brain = brain;
            }
        }
    }

    /// Handles waiting events, oldest first. One is only removed once it succeeded.
    fn work_through(
        &mut self,
        lamp: &dyn Light,
        backlog: &mut VecDeque<Event>,
        now: Instant,
    ) -> Result<()> {
        // `front` looks at the first item without taking it out.
        while let Some(event) = backlog.front() {
            self.handle(lamp, event, now)?;
            backlog.pop_front();
        }
        Ok(())
    }

    fn handle(&mut self, lamp: &dyn Light, event: &Event, now: Instant) -> Result<()> {
        let before = self.brain.light();
        let wanted = match event {
            Event::Activity => self.brain.activity(now),
            Event::ChangeRules(rules) => {
                // The copy has to know as well, or an undo would bring back the old rules.
                if let Some((_, copy)) = &mut self.before_it_went_off {
                    copy.change_rules(*rules);
                }
                self.brain.change_rules(*rules)
            }
            Event::ScreenOff(moment) => {
                // This event may have had to wait, if there was a problem with the
                // light. So use the moment when it really happened.
                self.it_was_only_sleep(*moment);
                self.screen_is_on = false;
                None
            }
            // Windows also says "on" when the screen was only dimmed. Then nothing
            // has happened to the light.
            Event::ScreenOn if self.screen_is_on => None,
            Event::ScreenOn => {
                let showing = lamp.get()?;
                self.screen_is_on = true;
                self.woke_at = Some(now);
                self.our_change = None;
                self.brain.woke_from_sleep(showing, now);
                None
            }
            Event::OurTurn(ours) => {
                if *ours && !self.our_turn {
                    // The other user may have left the light in any state.
                    self.brain.woke_from_sleep(lamp.get()?, now);
                    self.woke_at = Some(now);
                    self.our_change = None;
                }
                self.our_turn = *ours;
                None
            }
            Event::NoticeAdminTyping(wanted) => {
                self.notice_admin_typing = *wanted;
                None
            }
            Event::Pause => {
                // You made a new choice, so there is nothing left to undo.
                self.before_it_went_off = None;
                self.brain.pause(now)
            }
            Event::ResumeAutomatic => {
                self.before_it_went_off = None;
                self.brain.resume_automatic(now);
                None
            }
            // This one never reaches the backlog; the loops above deal with it.
            Event::Quit => None,
        };
        self.carry_out(lamp, before, wanted, now)
    }

    /// Turns the light off if the brain's countdown has ended.
    fn countdown(&mut self, lamp: &dyn Light, now: Instant) -> Result<()> {
        if !self.our_turn {
            return Ok(());
        }
        let before = self.brain.light();
        let wanted = self.brain.tick(now);
        self.carry_out(lamp, before, wanted, now)
    }

    /// Carries out what the brain asked for, if it asked for anything.
    fn carry_out(
        &mut self,
        lamp: &dyn Light,
        before: Level,
        wanted: Option<Level>,
        now: Instant,
    ) -> Result<()> {
        if let Some(wanted) = wanted {
            // Write it down first. If something fails, we can finish it later.
            self.order = Some(Order {
                before,
                wanted,
                sent: false,
            });
        }
        self.finish_order(lamp, now)
    }

    /// Changes the light, unless you got there first.
    ///
    /// Imagine you press Fn+Space at the very moment the countdown ends. The
    /// light has changed, but we haven't looked at it since. Without this check
    /// we would overwrite your choice and never notice.
    /// (Bugs that depend on exact timing are called RACE CONDITIONS.)
    fn finish_order(&mut self, lamp: &dyn Light, now: Instant) -> Result<()> {
        if self.order.is_none() {
            return Ok(());
        }
        let showing = self.read(lamp, now)?;
        // `as_mut` lets us change the order while it stays inside `self`.
        let Some(order) = self.order.as_mut() else {
            return Ok(());
        };
        if showing == order.before {
            order.sent = true;
            lamp.set(order.wanted)?;
            self.our_change = Some(Change {
                at: now,
                from: order.before,
                to: order.wanted,
            });
        } else if order.sent && showing == order.wanted {
            // An earlier attempt reported an error but did work. Nothing to do.
        } else if !self.screen_is_on && showing == order.wanted {
            // The laptop is asleep and turned the light off itself. Fine.
        } else {
            self.someone_changed_it(showing, now); // your choice wins
        }
        self.order = None;
        Ok(())
    }
}

/// Did this happen less than `limit` ago?
fn is_recent(moment: Option<Instant>, now: Instant, limit: Duration) -> bool {
    moment.is_some_and(|moment| now.saturating_duration_since(moment) < limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Foundation::E_FAIL;

    /// A pretend light. The tests can change it "by Fn+Space" and make it fail.
    struct FakeLamp {
        level: Cell<Level>,
        get_fails: Cell<bool>,
        set_fails: Cell<bool>,
    }

    impl FakeLamp {
        fn new(level: Level) -> Self {
            FakeLamp {
                level: Cell::new(level),
                get_fails: Cell::new(false),
                set_fails: Cell::new(false),
            }
        }
    }

    impl Light for FakeLamp {
        fn get(&self) -> Result<Level> {
            if self.get_fails.get() {
                return Err(E_FAIL.into());
            }
            Ok(self.level.get())
        }
        fn set(&self, level: Level) -> Result<()> {
            if self.set_fails.get() {
                return Err(E_FAIL.into());
            }
            self.level.set(level);
            Ok(())
        }
    }

    /// Automatic mode with the light off, using the default rules.
    fn start_dark() -> (State, FakeLamp, VecDeque<Event>, Instant) {
        let now = Instant::now();
        let state = State::new(Brain::new(Rules::default(), Level::Off, now));
        (state, FakeLamp::new(Level::Off), VecDeque::new(), now)
    }

    const AFTER_TIMEOUT: Duration = Duration::from_secs(5);

    #[test]
    fn typing_then_resting_changes_the_real_light() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        assert_eq!(lamp.level.get(), Level::Dim);
        state.countdown(&lamp, now + AFTER_TIMEOUT).unwrap();
        assert_eq!(lamp.level.get(), Level::Off);
    }

    #[test]
    fn pausing_with_the_keyboard_puts_the_real_light_back() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap(); // the Ctrl key
        let soon = now + Duration::from_millis(300);
        state.handle(&lamp, &Event::Pause, soon).unwrap();
        assert_eq!(lamp.level.get(), Level::Off);
        state.look(&lamp, soon + SETTLING).unwrap();
        assert_eq!(state.brain.mode(), Mode::Paused);
    }

    #[test]
    fn fn_space_wins_when_the_countdown_ends_at_the_same_moment() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        lamp.level.set(Level::Bright); // Fn+Space, and we haven't looked yet
        state.countdown(&lamp, now + AFTER_TIMEOUT).unwrap();
        assert_eq!(lamp.level.get(), Level::Bright);
        assert_eq!(state.brain.mode(), Mode::ManualOn);
    }

    #[test]
    fn fn_space_wins_when_you_type_at_the_same_moment() {
        let (mut state, lamp, _, now) = start_dark();
        lamp.level.set(Level::Dim); // Fn+Space, but the key press is handled first
        state.handle(&lamp, &Event::Activity, now).unwrap();
        assert_eq!(state.brain.mode(), Mode::ManualOn);
    }

    #[test]
    fn looking_notices_fn_space() {
        let (mut state, lamp, _, now) = start_dark();
        lamp.level.set(Level::Dim);
        state.look(&lamp, now).unwrap();
        assert_eq!(state.brain.mode(), Mode::ManualOn);
        lamp.level.set(Level::Off);
        state.look(&lamp, now).unwrap();
        assert_eq!(state.brain.mode(), Mode::ManualOff);
    }

    #[test]
    fn a_light_that_is_slow_to_change_is_not_fn_space() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        lamp.level.set(Level::Off); // we asked for Dim, but it isn't there yet
        state.look(&lamp, now + SETTLING / 2).unwrap();
        assert_eq!(state.brain.mode(), Mode::Automatic);
        lamp.level.set(Level::Dim);
        state.look(&lamp, now + SETTLING).unwrap();
        assert_eq!(state.brain.mode(), Mode::Automatic);
    }

    /// Falling asleep, in both orders: the light first or the screen first.
    #[test]
    fn a_light_that_went_off_during_sleep_is_not_your_choice() {
        for light_first in [true, false] {
            let (mut state, lamp, _, now) = start_dark();
            state.handle(&lamp, &Event::Activity, now).unwrap();
            let asleep = now + Duration::from_secs(1);
            lamp.level.set(Level::Off); // the laptop did this
            if light_first {
                state.look(&lamp, asleep).unwrap();
                assert_eq!(state.brain.mode(), Mode::ManualOff); // for now
            }
            state
                .handle(&lamp, &Event::ScreenOff(asleep), asleep)
                .unwrap();
            state.countdown(&lamp, asleep + AFTER_TIMEOUT).unwrap();
            let awake = now + Duration::from_secs(60);
            state.handle(&lamp, &Event::ScreenOn, awake).unwrap();
            assert_eq!(state.brain.mode(), Mode::Automatic);
            state.handle(&lamp, &Event::Activity, awake).unwrap();
            assert_eq!(lamp.level.get(), Level::Dim); // typing still works
        }
    }

    #[test]
    fn a_light_you_turned_off_stays_off_after_sleep() {
        let (mut state, lamp, _, now) = start_dark();
        lamp.level.set(Level::Bright);
        state.look(&lamp, now).unwrap();
        lamp.level.set(Level::Off);
        state.look(&lamp, now + Duration::from_secs(10)).unwrap();
        let later = now + Duration::from_secs(60);
        state
            .handle(&lamp, &Event::ScreenOff(later), later)
            .unwrap();
        state.handle(&lamp, &Event::ScreenOn, later).unwrap();
        assert_eq!(state.brain.mode(), Mode::ManualOff);
    }

    /// Off by Fn+Space, just before the lid closes or just after waking up.
    #[test]
    fn fn_space_close_to_sleep_is_still_your_choice() {
        for after_waking in [false, true] {
            let (mut state, lamp, _, now) = start_dark();
            if after_waking {
                state.handle(&lamp, &Event::ScreenOff(now), now).unwrap();
                state.handle(&lamp, &Event::ScreenOn, now).unwrap();
            }
            for level in [Level::Dim, Level::Bright, Level::Off] {
                lamp.level.set(level);
                state.look(&lamp, now).unwrap();
            }
            state.handle(&lamp, &Event::ScreenOff(now), now).unwrap();
            state.handle(&lamp, &Event::ScreenOn, now).unwrap();
            assert_eq!(state.brain.mode(), Mode::ManualOff);
        }
    }

    #[test]
    fn typing_while_the_light_is_still_going_out_is_not_fn_space() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        let end = now + AFTER_TIMEOUT;
        state.countdown(&lamp, end).unwrap();
        lamp.level.set(Level::Dim); // a slow light: still on
        let soon = end + SETTLING / 5;
        state.handle(&lamp, &Event::Activity, soon).unwrap();
        assert_eq!(lamp.level.get(), Level::Dim);
        state.look(&lamp, soon + SETTLING).unwrap();
        assert_eq!(state.brain.mode(), Mode::Automatic);
    }

    #[test]
    fn going_to_sleep_is_recognised_even_if_the_news_is_late() {
        let (mut state, lamp, mut backlog, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        let asleep = now + Duration::from_secs(1);
        lamp.level.set(Level::Off); // the laptop did this
        state.look(&lamp, asleep).unwrap();
        // The light can't be reached for a while, so these had to wait.
        backlog.push_back(Event::ScreenOff(asleep));
        backlog.push_back(Event::ScreenOn);
        let much_later = now + Duration::from_secs(60);
        state.catch_up(&lamp, &mut backlog, much_later).unwrap();
        assert_eq!(state.brain.mode(), Mode::Automatic);
    }

    #[test]
    fn choices_made_just_before_sleep_are_kept() {
        let rules = Rules {
            brightness: Level::Bright,
            ..Rules::default()
        };
        for (event, mode, light) in [
            (Event::Pause, Mode::Paused, Level::Off),
            (Event::ChangeRules(rules), Mode::Automatic, Level::Bright),
        ] {
            let (mut state, lamp, _, now) = start_dark();
            state.handle(&lamp, &Event::Activity, now).unwrap();
            lamp.level.set(Level::Off); // the laptop did this
            let asleep = now + Duration::from_secs(1);
            state.look(&lamp, asleep).unwrap();
            state.handle(&lamp, &event, asleep).unwrap();
            state
                .handle(&lamp, &Event::ScreenOff(asleep), asleep)
                .unwrap();
            let awake = now + Duration::from_secs(60);
            state.handle(&lamp, &Event::ScreenOn, awake).unwrap();
            state.handle(&lamp, &Event::Activity, awake).unwrap();
            assert_eq!((state.brain.mode(), lamp.level.get()), (mode, light));
        }
    }

    #[test]
    fn the_light_is_left_alone_while_another_user_has_the_screen() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        state.handle(&lamp, &Event::OurTurn(false), now).unwrap();
        assert!(!state.is_watching());
        let later = now + Duration::from_secs(60);
        state.countdown(&lamp, later).unwrap();
        assert_eq!(lamp.level.get(), Level::Dim); // it is theirs now
        lamp.level.set(Level::Off);
        state.handle(&lamp, &Event::OurTurn(true), later).unwrap();
        state.handle(&lamp, &Event::Activity, later).unwrap();
        assert_eq!(state.brain.mode(), Mode::Automatic);
        assert_eq!(lamp.level.get(), Level::Dim);
    }

    #[test]
    fn a_screen_that_was_only_dimmed_changes_nothing() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        lamp.level.set(Level::Off); // Fn+Space, which also undims the screen
        state.look(&lamp, now + SETTLING).unwrap();
        state
            .handle(&lamp, &Event::ScreenOn, now + SETTLING)
            .unwrap();
        assert_eq!(state.brain.mode(), Mode::ManualOff);
    }

    #[test]
    fn turning_it_off_just_as_the_countdown_ends_is_your_choice() {
        let (mut state, lamp, _, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        lamp.level.set(Level::Off); // Fn+Space, and we haven't looked yet
        state.countdown(&lamp, now + AFTER_TIMEOUT).unwrap();
        assert_eq!(state.brain.mode(), Mode::ManualOff);
    }

    #[test]
    fn an_order_that_failed_is_finished_after_reconnecting() {
        let (mut state, lamp, mut backlog, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        lamp.set_fails.set(true);
        assert!(state.countdown(&lamp, now + AFTER_TIMEOUT).is_err());
        lamp.set_fails.set(false);
        state.catch_up(&lamp, &mut backlog, now).unwrap();
        assert_eq!(lamp.level.get(), Level::Off);
        assert_eq!(state.brain.mode(), Mode::Automatic);
    }

    #[test]
    fn fn_space_is_not_lost_when_reading_the_light_fails() {
        let (mut state, lamp, mut backlog, now) = start_dark();
        lamp.level.set(Level::Dim);
        lamp.get_fails.set(true);
        assert!(state.look(&lamp, now).is_err());
        lamp.get_fails.set(false);
        state.catch_up(&lamp, &mut backlog, now).unwrap();
        assert_eq!(lamp.level.get(), Level::Dim);
        assert_eq!(state.brain.mode(), Mode::ManualOn);
    }

    #[test]
    fn waking_up_is_not_lost_when_reading_the_light_fails() {
        let (mut state, lamp, mut backlog, now) = start_dark();
        state.handle(&lamp, &Event::Activity, now).unwrap();
        state.handle(&lamp, &Event::ScreenOff(now), now).unwrap();
        lamp.level.set(Level::Off); // went off while the laptop slept
        lamp.get_fails.set(true);
        backlog.push_back(Event::ScreenOn);
        assert!(state.work_through(&lamp, &mut backlog, now).is_err());
        lamp.get_fails.set(false);
        state.catch_up(&lamp, &mut backlog, now).unwrap();
        // Off because of sleep, not because of you: typing must still work.
        assert_eq!(state.brain.mode(), Mode::Automatic);
    }

    #[test]
    fn quit_works_while_the_light_is_unreachable() {
        let (sender, receiver) = mpsc::channel();
        let mut backlog = VecDeque::new();
        sender.send(Event::Activity).unwrap();
        sender.send(Event::Pause).unwrap();
        sender.send(Event::Quit).unwrap();
        assert!(wait_to_retry(&mut backlog, &receiver, RETRY_DELAY) == Next::Quit);
        // Typing was dropped and the pause was kept.
        assert_eq!(backlog.len(), 1);
    }
}
