//! Checks if KeyLight knows this PC's keyboard light, using the same code as the
//! real app. The light goes dim, bright and off, and then back to how it was.
//! Useful when you add a light driver for another brand.
//!
//! Choose Exit in KeyLight's tray menu first, or the two will fight over the light.
//! Run it with:  cargo run --example check_light

use keylight::light;
use keylight::logic::Level;
use std::thread;
use std::time::{Duration, Instant};

fn main() -> windows::core::Result<()> {
    let Some(light) = light::connect()? else {
        println!("KeyLight doesn't know this PC's light.");
        return Ok(());
    };
    let before = light.get()?;
    println!("The light is now: {before:?}");
    for level in [Level::Dim, Level::Bright, Level::Off] {
        let start = Instant::now();
        light.set(level)?;
        let sent = start.elapsed();
        // How long until the light itself says that it has changed?
        while light.get()? != level {
            if start.elapsed() > Duration::from_secs(2) {
                println!("{level:?}: nothing happened within 2 seconds");
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        println!(
            "{level:?}: sent in {sent:.1?}, done after {:.1?}",
            start.elapsed()
        );
        thread::sleep(Duration::from_millis(1200));
    }
    light.set(before)
}
