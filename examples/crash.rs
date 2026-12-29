//! Crashes on purpose, to check that restart.rs starts a fresh copy.
//! It needs no administrator rights and has nothing to do with the light.
//!
//! Run it with:  cargo run --example crash panic
//!          or:  cargo run --example crash memory
//! The fresh copy writes the time to target\crash-test.txt.

use keylight::restart;
use std::time::Duration;

fn main() {
    let asked_for = |wanted: &str| std::env::args().any(|word| word == wanted);
    if asked_for(restart::AFTER_CRASH) {
        std::fs::write("target/crash-test.txt", "the fresh copy ran").unwrap();
        return;
    }
    // Zero seconds: allow a restart immediately.
    restart::after_a_crash(Duration::ZERO);
    if asked_for("memory") {
        // This address never belongs to us. Reading it is a real crash.
        let bad = std::hint::black_box(std::ptr::dangling::<u64>());
        println!("{}", unsafe { bad.read_volatile() });
    } else {
        // On another thread, like a mistake in the worker.
        let _ = std::thread::spawn(|| panic!("on purpose")).join();
    }
    println!("still alive, which is wrong");
}
