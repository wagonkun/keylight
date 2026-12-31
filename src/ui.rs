//! THE CENTRE: a hidden window that receives messages from Windows and connects
//! all the parts: keys, tray icon, settings window and worker.
//!
//! When something happens, Windows sends a MESSAGE to one of our windows. Most
//! messages wait in a queue until we fetch them; a few are delivered directly
//! while we are fetching. The settings window isn't always open, so this window
//! exists for the messages that must always arrive. It is never made visible.

use crate::dialog::{self, Mood, Question};
use crate::input::{self, Sources};
use crate::install;
use crate::logic::{Contact, Level, Mode};
use crate::notice;
use crate::settings::Settings;
use crate::settings_window::{self, Action};
use crate::shortcut;
use crate::startup;
use crate::tray::{self, Tray, TrayEvent, WM_TRAY};
use crate::tray_menu;
use crate::view::{Choice, Model, Notice};
use crate::worker::{self, Event, Update};
use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSGetActiveConsoleSessionId, WTSRegisterSessionNotification,
    NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The hidden window's class. A second copy of KeyLight uses it to find the first.
pub const CLASS_NAME: PCWSTR = w!("KeyLightWindow");
/// Our own messages. The worker has news / please open the settings window.
const WM_NEWS: u32 = WM_APP + 2;
pub const WM_OPEN_SETTINGS: u32 = WM_APP + 3;
/// Our name for the timer that tries to add the tray icon again.
const TRAY_RETRY: usize = 1;

/// Holding a key down produces a stream of messages. The countdowns are counted
/// in seconds, so telling the worker at most 20 times a second is plenty.
const MIN_GAP: Duration = Duration::from_millis(50);

/// What the app needs to remember.
///
/// `Cell` lets us replace a value even though the rest of `App` is read-only. It
/// is only allowed when a single thread uses the value, as here.
struct App {
    window: HWND,
    events: Sender<Event>,
    news: Receiver<Update>,
    tray: Tray,
    /// The number of the "taskbar was restarted" message.
    taskbar_created: u32,
    settings: Cell<Settings>,
    mode: Cell<Mode>,
    light: Cell<Level>,
    contact: Cell<Contact>,
    /// Do we have the keys Ctrl+Alt+K now? What you WANT is in `settings`.
    shortcut_works: Cell<bool>,
    last_sent: Cell<Option<Instant>>,
    /// When you last clicked the tray icon.
    last_click: Cell<Option<Instant>>,
}

// Windows calls `window_procedure` directly and we can't add our own arguments
// to it. So the app's data lives here, where the function can find it.
// `thread_local!` = every thread has its own copy; only the window's thread fills it.
// `OnceCell` = empty at first, and can be filled exactly once.
thread_local! {
    static APP: OnceCell<App> = const { OnceCell::new() };
}

/// Runs `job` with the app's data, if it is ready.
fn with_app(job: impl FnOnce(&App)) {
    APP.with(|app| {
        if let Some(app) = app.get() {
            job(app);
        }
    });
}

/// Starts all the parts and handles messages until you choose Exit.
pub fn run(show_settings: bool) -> Result<()> {
    let settings = Settings::load();
    let window = create_hidden_window()?;

    // The worker is on another thread and may not touch our window. It drops its
    // news in a letterbox and rings the bell by posting a message, which is
    // allowed from any thread. An HWND can't be sent to a thread, but the
    // number inside it can.
    let (news_sender, news) = mpsc::channel();
    let address = window.0 as usize;
    let report = move |update| {
        let _ = news_sender.send(update);
        let window = HWND(address as *mut _);
        let _ = unsafe { PostMessageW(Some(window), WM_NEWS, WPARAM(0), LPARAM(0)) };
    };
    let (events, worker) = worker::start(settings.rules(), report);

    // Windows announces a new taskbar with a message whose number we have to look
    // up. (It does so when the taskbar restarts or the screen scaling changes.)
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

    // Did you start KeyLight with "Run as administrator"? Then Windows blocks messages
    // from normal programs, such as the taskbar and our own desktop icon. Allow the
    // three we need. All that another program can do with them is open our windows.
    for message in [taskbar_created, WM_TRAY, WM_OPEN_SETTINGS] {
        let _ = unsafe { ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, None) };
    }
    // Tell us when another user takes over the screen. If that fails, KeyLight still
    // works fine for a single user.
    let _ = unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) };

    let app = App {
        window,
        events: events.clone(),
        news,
        tray: Tray::new(window),
        taskbar_created,
        settings: Cell::new(settings),
        mode: Cell::new(Mode::Automatic),
        light: Cell::new(Level::Off),
        contact: Cell::new(Contact::Fine),
        shortcut_works: Cell::new(false),
        last_sent: Cell::new(None),
        last_click: Cell::new(None),
    };
    APP.with(|place| {
        let _ = place.set(app);
    });
    input::listen(window, settings.sources)?;
    watch_the_screen(window)?;
    with_app(|app| {
        app.notice_admin_typing(settings.sources);
        app.send(Event::OurTurn(we_have_the_screen()));
        app.show_state();
        app.start_shortcut();
        if show_settings {
            app.open_settings(true);
        }
    });

    let result = message_loop();

    // Ask the worker to stop, and give it a moment to finish what it was doing.
    // Not longer than 2 seconds, in case the hardware doesn't answer: threads
    // that are still running end together with the program.
    let _ = events.send(Event::Quit);
    let give_up = Instant::now() + Duration::from_secs(2);
    while !worker.is_finished() && Instant::now() < give_up {
        thread::sleep(Duration::from_millis(10));
    }
    result
}

/// THE MESSAGE LOOP, the heart of every Windows program with a window.
fn message_loop() -> Result<()> {
    let mut message = MSG::default();
    loop {
        // Sleeps until there is a message. No processor time is used meanwhile.
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            0 => return Ok(()),                     // "quit" message: we are done
            -1 => return Err(Error::from_thread()), // something went wrong
            _ => unsafe {
                let _ = TranslateMessage(&message); // turns key presses into characters
                DispatchMessageW(&message); // calls the right window procedure
            },
        }
    }
}

/// Asks Windows to tell us when the screen turns on or off.
///
/// This laptop uses "Modern Standby": like a phone, it never sleeps completely.
/// Windows' older "the computer woke up" message isn't reliable then, but the
/// screen always comes on when you start using the laptop again.
pub fn watch_the_screen(window: HWND) -> Result<()> {
    unsafe {
        RegisterPowerSettingNotification(
            HANDLE(window.0),
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        )?;
    }
    Ok(())
}

/// Is this power message about the screen? Then: is the screen on?
pub fn screen_is_on(wparam: WPARAM, lparam: LPARAM) -> Option<bool> {
    if wparam.0 as u32 != PBT_POWERSETTINGCHANGE || lparam.0 == 0 {
        return None;
    }
    // For this message, `lparam` is the address of a struct with the details.
    let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
    // 0 = off, 1 = on, 2 = dimmed, which still counts as on
    (setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE).then_some(setting.Data[0] != 0)
}

/// Several people can be logged in at once, each with a SESSION of their own and
/// their own KeyLight. Only one session at a time has the screen and keyboard.
/// (When you use the PC from a distance, through Remote Desktop, nobody does.)
fn we_have_the_screen() -> bool {
    let mut ours = 0;
    unsafe {
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut ours).is_err() {
            return true;
        }
        WTSGetActiveConsoleSessionId() == ours
    }
}

fn create_hidden_window() -> Result<HWND> {
    unsafe {
        let program = GetModuleHandleW(None)?;
        // A "window class" describes a kind of window. The important part is
        // which function should handle its messages.
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: program.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_thread());
        }
        // We never call ShowWindow, so it stays invisible.
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS_NAME,
            w!("KeyLight"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(program.into()),
            None,
        )
    }
}

/// Windows calls this function for every message sent to our hidden window.
///
/// `extern "system"` makes it callable from Windows' own (C) code.
/// `wparam` and `lparam` are two numbers whose meaning depends on the message.
extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_INPUT => with_app(|app| app.on_input(lparam)),
        WM_NEWS => with_app(App::read_news),
        WM_TRAY => with_app(|app| app.on_tray(wparam, lparam)),
        // Ctrl+Alt+K, in any program. It is the only shortcut we have, so there is no
        // need to check which one it was.
        WM_HOTKEY => with_app(App::on_shortcut),
        WM_OPEN_SETTINGS => with_app(|app| app.open_settings(true)),
        WM_TIMER if wparam.0 == TRAY_RETRY => with_app(App::show_state),
        // The laptop may be going to sleep, or may just have woken up.
        WM_POWERBROADCAST => match screen_is_on(wparam, lparam) {
            Some(true) => with_app(|app| app.send(Event::ScreenOn)),
            Some(false) => with_app(|app| app.send(Event::ScreenOff(Instant::now()))),
            None => {}
        },
        WM_WTSSESSION_CHANGE => with_app(|app| app.send(Event::OurTurn(we_have_the_screen()))),
        // You chose Exit. Tidy up while our windows still exist, then end the
        // message loop.
        WM_DESTROY => {
            with_app(|app| app.tray.remove());
            settings_window::close_now();
            notice::close();
            tray_menu::close();
            unsafe { PostQuitMessage(0) }
        }
        _ => with_app(|app| {
            if message == app.taskbar_created {
                app.tray.forget();
                app.show_state();
            }
        }),
    }
    // Let Windows do its normal work for every message, including clean-up.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

impl App {
    /// Switches "Start with Windows" on or off.
    ///
    /// This is always about the INSTALLED program, even if you are running
    /// another copy: that one may be in a folder you will tidy up some day. If
    /// KeyLight isn't installed, the installer uses your choice later.
    fn start_with_windows(&self, on: bool) {
        let result = match install::installed_program() {
            Ok(program) if !program.exists() => return,
            Ok(program) => startup::set(&program, on),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            // The settings window is the "owner" of this message, so it can't be
            // used until you close it.
            let owner = settings_window::window();
            let title = "That didn't work";
            dialog::tell(owner, Mood::Problem, title, &error.message());
            // It didn't work, so put the switch back.
            let mut settings = self.settings.get();
            settings.start_with_windows = !on;
            self.settings.set(settings);
            settings_window::show_settings(settings);
            let _ = settings.save();
        }
    }

    /// You clicked the switch for Ctrl+Alt+K.
    fn pause_shortcut(&self, on: bool) {
        let owner = settings_window::window();
        if let Some(letter) = shortcut::letter_it_would_take().filter(|_| on) {
            let text = format!(
                "On your keyboard, AltGr+K types \"{letter}\". Windows can't tell AltGr from \
                 Ctrl+Alt, so you couldn't type that letter any more."
            );
            let question = Question {
                mood: Mood::Fine,
                title: "You would lose a letter",
                text: &text,
                switches: &[],
                buttons: &["Leave it off", "Switch it on anyway"],
            };
            if dialog::ask(owner, &question).button != Some(1) {
                return;
            }
        }
        if self.take_the_keys(on) {
            return self.want_shortcut(on);
        }
        // Did you want it already? Then KeyLight tries at every start, and says so if it
        // fails. That could go on forever, so here you can put an end to it.
        let wanted = self.settings.get().pause_shortcut;
        let buttons: &[&str] = if wanted {
            &["Try again at the next start", "Stop trying"]
        } else {
            &["OK"]
        };
        let question = Question {
            mood: Mood::Problem,
            title: "Ctrl+Alt+K is taken",
            text: "Another program already uses these keys. Close that program or change its \
                   shortcut, and then switch this on again.",
            switches: &[],
            buttons,
        };
        if dialog::ask(owner, &question).button == Some(1) {
            self.want_shortcut(false);
        }
    }

    /// Saves whether you want the shortcut.
    fn want_shortcut(&self, wanted: bool) {
        let mut settings = self.settings.get();
        settings.pause_shortcut = wanted;
        self.settings.set(settings);
        let _ = settings.save();
    }

    /// Switches the shortcut on when KeyLight starts, if you want it.
    fn start_shortcut(&self) {
        // Another program may have been first. Then the switch in the window is off, because
        // it shows what is really going on. But your choice stays saved, so we try again the
        // next time KeyLight starts.
        if self.settings.get().pause_shortcut && !self.take_the_keys(true) {
            notice::show(Notice::ShortcutTaken, self.model(), self.tray.place());
        }
    }

    /// Asks Windows for the keys, or gives them back. Returns false if that didn't work.
    fn take_the_keys(&self, on: bool) -> bool {
        let worked = shortcut::listen(self.window, on).is_ok();
        self.shortcut_works.set(on && worked);
        settings_window::show_shortcut(on && worked);
        worked
    }

    /// You pressed Ctrl+Alt+K.
    fn on_shortcut(&self) {
        if self.contact.get() == Contact::Unsupported {
            return; // there is nothing to pause
        }
        let result = if self.mode.get() == Mode::Paused {
            self.resume();
            Notice::Automatic
        } else {
            self.pause();
            Notice::Paused
        };
        // In the settings window you can see it happen, so then a message is too much.
        if !settings_window::is_in_sight() {
            notice::show(result, self.model(), None);
        }
    }

    /// Remembers that you know about the tray icon. Returns true if that is new.
    fn learn_about_the_tray(&self) -> bool {
        let mut settings = self.settings.get();
        if settings.knows_the_tray {
            return false;
        }
        settings.knows_the_tray = true;
        self.settings.set(settings);
        let _ = settings.save();
        true
    }

    /// Sends the worker a message. This only fails once the worker has stopped,
    /// and then it doesn't matter any more.
    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// Tells the worker whether typing in admin windows should count. input.rs can't
    /// notice that, and we can't tell which keyboard it is, so either one will do.
    fn notice_admin_typing(&self, sources: Sources) {
        let wanted = sources.built_in_keyboard || sources.external_keyboards;
        self.send(Event::NoticeAdminTyping(wanted));
    }

    /// Something was typed, moved or touched.
    fn on_input(&self, message: LPARAM) {
        let now = Instant::now();
        let last = self.last_sent.get();
        if last.is_some_and(|last| now.duration_since(last) < MIN_GAP) {
            return;
        }
        // `let ... else` leaves early when there is no source.
        let Some(source) = input::source_of(message) else {
            return;
        };
        if self.settings.get().sources.allow(source) {
            self.last_sent.set(Some(now));
            self.send(Event::Activity);
        }
    }

    /// Takes everything the worker reported out of the letterbox.
    fn read_news(&self) {
        let unsupported = || self.contact.get() == Contact::Unsupported;
        let before = unsupported();
        while let Ok(update) = self.news.try_recv() {
            match update {
                Update::State { mode, light } => {
                    self.mode.set(mode);
                    self.light.set(light);
                    self.contact.set(Contact::Fine);
                }
                Update::Problem => self.contact.set(Contact::Lost),
                Update::Unsupported => self.contact.set(Contact::Unsupported),
            }
        }
        // Without a light there is nothing to pause, so other programs can have the keys.
        // If it turns out that there is one after all, ask for them again.
        if unsupported() && !before {
            self.take_the_keys(false);
        } else if before && !unsupported() {
            self.start_shortcut();
        }
        self.show_state();
    }

    /// Shows the current state in the tray and in the settings window.
    fn show_state(&self) {
        let (mode, light, contact) = (self.mode.get(), self.light.get(), self.contact.get());
        settings_window::show_state(mode, light, contact);
        unsafe {
            if self.tray.show(&self.model()) {
                let _ = KillTimer(Some(self.window), TRAY_RETRY);
            } else {
                // Right after logging in the taskbar may not be ready. Try again in 2 s.
                SetTimer(Some(self.window), TRAY_RETRY, 2000, None);
            }
        }
    }

    fn on_tray(&self, wparam: WPARAM, lparam: LPARAM) {
        let event = tray::decode(wparam, lparam);
        if event.is_some() {
            self.learn_about_the_tray(); // you have found it by yourself
        }
        match event {
            Some(TrayEvent::Click) => self.on_tray_click(),
            Some(TrayEvent::Menu { x, y }) => {
                let on_choice = Rc::new(|choice| with_app(|app| app.on_choice(choice)));
                let _ = tray_menu::open(x, y, self.model(), on_choice);
            }
            None => {}
        }
    }

    /// A click on the tray icon shows the settings window, or puts it away again if you
    /// can already see it.
    fn on_tray_click(&self) {
        let now = Instant::now();
        // How fast a double-click has to be is a setting in Windows.
        let limit = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
        if tray::is_double(self.last_click.get(), now, limit) {
            return;
        }
        self.last_click.set(Some(now));
        if settings_window::is_in_sight() {
            settings_window::close();
        } else {
            self.open_settings(false);
        }
    }

    /// You chose something from the tray menu.
    fn on_choice(&self, choice: Choice) {
        match choice {
            Choice::Pause => self.pause(),
            Choice::Resume => self.resume(),
            Choice::Settings => self.open_settings(false),
            Choice::Exit => {
                let _ = unsafe { DestroyWindow(self.window) };
            }
        }
    }

    /// Everything our windows need to know to draw themselves.
    fn model(&self) -> Model {
        let settings = self.settings.get();
        Model {
            settings,
            mode: self.mode.get(),
            light: self.light.get(),
            contact: self.contact.get(),
            night: settings
                .night
                .unwrap_or_else(settings_window::windows_uses_dark_mode),
            focus: None,
            shortcut_works: self.shortcut_works.get(),
            shortcuts: false,
        }
    }

    fn pause(&self) {
        self.send(Event::Pause);
        self.expect(Mode::Paused);
    }

    fn resume(&self) {
        self.send(Event::ResumeAutomatic);
        self.expect(Mode::Automatic);
    }

    /// Shows the mode you just chose, without waiting for the worker to confirm it.
    /// While it can't reach the light, that could take a while, and it would look as if
    /// your click did nothing.
    fn expect(&self, mode: Mode) {
        self.mode.set(mode);
        self.show_state();
    }

    /// `stays`: see `settings_window::open`. A window you open from the tray doesn't.
    fn open_settings(&self, stays: bool) {
        // The window calls this closure when you change something.
        let on_action = Rc::new(|action| with_app(|app| app.on_action(action)));
        let _ = settings_window::open(self.model(), self.tray.place(), stays, on_action);
    }

    /// You did something in the settings window.
    fn on_action(&self, action: Action) {
        match action {
            Action::Pause => self.pause(),
            Action::Resume => self.resume(),
            Action::PauseShortcut(on) => self.pause_shortcut(on),
            Action::Closed => {
                // The first time, you may think that KeyLight has ended.
                if self.learn_about_the_tray() {
                    notice::show(Notice::StillRunning, self.model(), self.tray.place());
                }
            }
            Action::Change {
                mut settings,
                finished,
                show_light,
            } => {
                // The window got its copy of the settings when it opened. It never changes
                // these two itself, so ours are newer.
                let ours = self.settings.get();
                settings.knows_the_tray = ours.knows_the_tray;
                settings.pause_shortcut = ours.pause_shortcut;
                let old = self.settings.replace(settings);
                if old.rules() != settings.rules() {
                    self.send(Event::ChangeRules(settings.rules()));
                }
                if show_light {
                    // To the brain this is the same as a key press: the light comes on and
                    // goes off again after the usual time. And if you paused KeyLight or
                    // used Fn+Space, it leaves the light alone, as it should.
                    self.send(Event::Activity);
                }
                if old.sources != settings.sources {
                    let _ = input::listen(self.window, settings.sources);
                    self.notice_admin_typing(settings.sources);
                    self.show_state(); // perhaps nothing wakes the light any more
                }
                // Don't write the file a hundred times while a slider moves.
                if finished {
                    let _ = settings.save();
                }
                if old.start_with_windows != settings.start_with_windows {
                    self.start_with_windows(settings.start_with_windows);
                }
            }
        }
    }
}
