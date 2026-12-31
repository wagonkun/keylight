//! THE SETTINGS: your choices, and how they are saved and loaded.
//!
//! They live in a small text file you can open in Notepad:
//!   C:\Users\<you>\AppData\Roaming\KeyLight\settings.txt

use crate::input::Sources;
use crate::logic::{Level, Rules};
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

/// The smallest and largest value of each slider, in seconds.
pub const TYPING_LIMITS: (u32, u32) = (1, 60);
pub const OVERRIDE_LIMITS: (u32, u32) = (10, 600);
/// How small and large you can make the settings window, in percent.
pub const WINDOW_LIMITS: (u32, u32) = (70, 200);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub brightness: Level,
    pub typing_seconds: u32,
    pub override_seconds: u32,
    pub sources: Sources,
    /// startup.rs makes this one work.
    pub start_with_windows: bool,
    /// Do you WANT Ctrl+Alt+K to pause and resume in every program? See shortcut.rs.
    /// (Whether it works at the moment is something else: `Model::shortcut_works`.)
    pub pause_shortcut: bool,
    /// `None` = follow Windows. Otherwise what you chose with the day/night switch.
    pub night: Option<bool>,
    /// The size of the settings window. 100 = the normal size.
    pub window_percent: u32,
    /// Do you know that KeyLight stays next to the clock? If not, it says so once.
    pub knows_the_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            brightness: Level::Dim,
            typing_seconds: 5,
            override_seconds: 120,
            sources: Sources::default(),
            start_with_windows: true,
            // Off, because the keys are then taken away from every other program.
            pause_shortcut: false,
            night: None,
            window_percent: 100,
            knows_the_tray: false,
        }
    }
}

impl Settings {
    /// The part of the settings that the brain needs.
    pub fn rules(&self) -> Rules {
        Rules {
            brightness: self.brightness,
            typing_timeout: Duration::from_secs(self.typing_seconds.into()),
            override_timeout: Duration::from_secs(self.override_seconds.into()),
        }
    }

    /// Loads the saved settings, or the defaults if there are none yet.
    pub fn load() -> Settings {
        // Three things can fail here and the answer is the same each time.
        file()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| Settings::from_text(&text))
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let path = file().ok_or(io::ErrorKind::NotFound)?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Write to a second file first, then swap them. If the power fails
        // halfway through, the old settings are still complete.
        let draft = path.with_extension("tmp");
        let mut file = std::fs::File::create(&draft)?;
        file.write_all(self.to_text().as_bytes())?;
        file.sync_all()?; // wait until it is really on the disk
        drop(file); // closes the file
        std::fs::rename(&draft, &path)
    }

    /// Deletes the saved settings, when KeyLight is uninstalled.
    pub fn delete() -> io::Result<()> {
        let Some(path) = file() else { return Ok(()) };
        // The second one is only there if saving was once interrupted.
        for file in [&path, &path.with_extension("tmp")] {
            match std::fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        if let Some(folder) = path.parent() {
            let _ = std::fs::remove_dir(folder); // only if it is empty
        }
        Ok(())
    }

    fn to_text(self) -> String {
        let night = match self.night {
            None => "auto",
            Some(true) => "night",
            Some(false) => "day",
        };
        let bright = self.brightness == Level::Bright;
        // `{name}` in the text is replaced by the variable, like a Python f-string.
        format!(
            "brightness = {}\ntyping_seconds = {}\noverride_seconds = {}\n\
             built_in_keyboard = {}\nexternal_keyboards = {}\ntouchpad = {}\nmouse = {}\n\
             start_with_windows = {}\npause_shortcut = {}\ntheme = {night}\n\
             window_percent = {}\nknows_the_tray = {}\n",
            if bright { "bright" } else { "dim" },
            self.typing_seconds,
            self.override_seconds,
            self.sources.built_in_keyboard,
            self.sources.external_keyboards,
            self.sources.touchpad,
            self.sources.mouse,
            self.start_with_windows,
            self.pause_shortcut,
            self.window_percent,
            self.knows_the_tray,
        )
    }

    /// Reads the text back. Anything missing or misspelt keeps its default, so
    /// a damaged file can never stop KeyLight from starting.
    fn from_text(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            // "a = b" becomes ("a", "b"). Lines without "=" are skipped.
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            // Two helpers: each returns the old value if the new one makes no sense.
            let yes_no = |old: bool| value.parse().unwrap_or(old);
            let number = |old: u32, (min, max): (u32, u32)| {
                value.parse().map_or(old, |n: u32| n.clamp(min, max))
            };
            match name.trim() {
                "brightness" if value == "bright" => s.brightness = Level::Bright,
                "brightness" => s.brightness = Level::Dim,
                "typing_seconds" => s.typing_seconds = number(s.typing_seconds, TYPING_LIMITS),
                "override_seconds" => {
                    s.override_seconds = number(s.override_seconds, OVERRIDE_LIMITS)
                }
                "built_in_keyboard" => {
                    s.sources.built_in_keyboard = yes_no(s.sources.built_in_keyboard)
                }
                "external_keyboards" => {
                    s.sources.external_keyboards = yes_no(s.sources.external_keyboards)
                }
                "touchpad" => s.sources.touchpad = yes_no(s.sources.touchpad),
                "mouse" => s.sources.mouse = yes_no(s.sources.mouse),
                "start_with_windows" => s.start_with_windows = yes_no(s.start_with_windows),
                "pause_shortcut" => s.pause_shortcut = yes_no(s.pause_shortcut),
                "knows_the_tray" => s.knows_the_tray = yes_no(s.knows_the_tray),
                "window_percent" => s.window_percent = number(s.window_percent, WINDOW_LIMITS),
                "theme" => {
                    s.night = match value {
                        "night" => Some(true),
                        "day" => Some(false),
                        _ => None,
                    }
                }
                _ => {}
            }
        }
        s
    }
}

/// Where the settings file belongs. `None` if Windows doesn't tell us.
fn file() -> Option<PathBuf> {
    // APPDATA is an "environment variable", a named value Windows gives programs.
    let folder = PathBuf::from(std::env::var_os("APPDATA")?);
    Some(folder.join("KeyLight").join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_and_loading_gives_the_same_settings() {
        let mut settings = Settings {
            brightness: Level::Bright,
            typing_seconds: 12,
            override_seconds: 300,
            start_with_windows: false,
            pause_shortcut: true,
            night: Some(true),
            window_percent: 135,
            knows_the_tray: true,
            ..Settings::default()
        };
        settings.sources.mouse = true;
        settings.sources.built_in_keyboard = false;
        assert_eq!(Settings::from_text(&settings.to_text()), settings);
        let defaults = Settings::default();
        assert_eq!(Settings::from_text(&defaults.to_text()), defaults);
    }

    #[test]
    fn both_sets_of_defaults_agree() {
        assert_eq!(Settings::default().rules(), Rules::default());
    }

    #[test]
    fn a_damaged_file_falls_back_to_the_defaults() {
        let text = "typing_seconds = lots\nmouse = maybe\nhello\n= =\n";
        assert_eq!(Settings::from_text(text), Settings::default());
    }

    #[test]
    fn numbers_outside_the_limits_are_corrected() {
        let settings =
            Settings::from_text("typing_seconds = 0\noverride_seconds = 99999\nwindow_percent = 5");
        assert_eq!(settings.window_percent, 70);
        assert_eq!(settings.typing_seconds, 1);
        assert_eq!(settings.override_seconds, 600);
    }
}
