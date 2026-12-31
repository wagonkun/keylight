//! The list of KeyLight's parts.
//!
//! Rust projects are often split in two: a LIBRARY (this file and the modules it
//! lists) that holds the real code, and a small PROGRAM (main.rs) that starts it.
//! That way the examples in the `examples` folder can use the same code.

// `mod` includes another file of this project. It is close to Python's `import`,
// except that each file is listed once, here, for the whole project.
// `pub` makes the module usable from main.rs.
pub mod admin_typing;
pub mod canvas;
pub mod dialog;
pub mod flight;
pub mod input;
pub mod install;
pub mod light;
pub mod little_keyboard;
pub mod logic;
pub mod notice;
pub mod restart;
pub mod screen_clock;
pub mod settings;
pub mod settings_window;
pub mod shortcut;
pub mod startup;
pub mod theme;
pub mod tray;
pub mod tray_menu;
pub mod ui;
pub mod view;
pub mod worker;
