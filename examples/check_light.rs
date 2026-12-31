//! Checks if KeyLight knows this PC's keyboard light, using the same code as the
//! real app. The light goes dim, bright and off, and then back to how it was. (KeyLight
//! only knows off, dim and bright. A laptop with more levels gets the nearest one.) After
//! that you press the laptop's own key for the light, to see if KeyLight would notice.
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
    let start = Instant::now();
    let before = light.get()?;
    println!(
        "The light is now: {before:?} (reading it took {:.2?})",
        start.elapsed()
    );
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
    light.set(before)?;

    // KeyLight only knows about the laptop's own key if the light then reports another
    // level. Look 4 times a second, just like the real app.
    println!("Now press the laptop's own key for the light a few times (15 seconds).");
    println!("If your laptop has more than 3 levels, not every step shows up here.");
    let start = Instant::now();
    let mut showing = before;
    let mut changes = 0;
    while start.elapsed() < Duration::from_secs(15) {
        thread::sleep(Duration::from_millis(250));
        let now = light.get()?;
        if now != showing {
            println!("It went from {showing:?} to {now:?}");
            showing = now;
            changes += 1;
        }
    }
    println!("Done. KeyLight noticed {changes} changes.");
    Ok(())
}
