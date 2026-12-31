//! THE LIGHT: what every keyboard light can do, whatever the brand.
//!
//! Windows has no single way to control a laptop's keyboard light. Every brand
//! has its own. So each kind of light gets a small file of its own, a LIGHT
//! DRIVER, in the folder `src/light`. All the brand-specific code is in there.
//!
//! The rest of KeyLight only knows the short list of abilities below, called
//! `Light`. It never finds out which brand it is talking to.
//!
//! TO ADD A BRAND:
//!   1. copy light/lenovo.rs to a new file and change what is inside
//!   2. add a `mod` line for it below
//!   3. add its `connect` function to `DRIVERS`

mod asus;
mod lenovo;

use crate::logic::Level;
use windows::core::{Error, Result};
use windows::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
};

/// What KeyLight needs from a keyboard light.
///
/// A TRAIT is a list of abilities, like an abstract base class in Python or C++.
/// Any type can have it by writing `impl Light for ...` and filling in the
/// functions. The tests in worker.rs do that with a pretend light.
pub trait Light {
    /// What is the light showing right now?
    fn get(&self) -> Result<Level>;
    /// Changes the light.
    fn set(&self, level: Level) -> Result<()>;
}

/// Some light, of a kind that is only known while the program runs.
///
/// `dyn Light` means "anything that has the abilities of `Light`". Different
/// types can have different sizes, so Rust can't put one straight in a variable.
/// A `Box` solves that: the light itself is stored elsewhere in memory, and the box
/// is a pointer to it that also cleans it up. (C++: `std::unique_ptr<Light>`.)
pub type AnyLight = Box<dyn Light>;

/// The function that every light driver starts with. It has three answers:
///
///   Ok(Some(light))   this PC has my kind of light, and here it is
///   Ok(None)          this PC doesn't have my kind of light
///   Err(problem)      it does, or it might, but something went wrong
type Connect = fn() -> Result<Option<AnyLight>>;

/// All the light drivers we have, in the order in which we try them.
const DRIVERS: &[Connect] = &[lenovo::connect, asus::connect];

/// Finds the light of this PC. `Ok(None)` means that no driver knows it.
pub fn connect() -> Result<Option<AnyLight>> {
    first_that_fits(DRIVERS)
}

fn first_that_fits(drivers: &[Connect]) -> Result<Option<AnyLight>> {
    let mut problem = None;
    for connect in drivers {
        match connect() {
            Ok(Some(light)) => return Ok(Some(light)),
            Ok(None) => {}
            // Remember it, but let the other drivers have their turn first.
            Err(error) => problem = Some(error),
        }
    }
    match problem {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

/// Did a laptop maker's driver say "I don't know that question"? Then this PC doesn't
/// have the light we asked about. For the light drivers in `src/light`.
fn means_no_such_light(error: &Error) -> bool {
    [
        ERROR_INVALID_FUNCTION,
        ERROR_INVALID_PARAMETER,
        ERROR_NOT_SUPPORTED,
    ]
    .iter()
    .any(|code| error.code() == code.to_hresult())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::E_FAIL;

    struct Lamp;
    impl Light for Lamp {
        fn get(&self) -> Result<Level> {
            Ok(Level::Dim)
        }
        fn set(&self, _: Level) -> Result<()> {
            Ok(())
        }
    }

    fn fits() -> Result<Option<AnyLight>> {
        Ok(Some(Box::new(Lamp)))
    }
    fn other_brand() -> Result<Option<AnyLight>> {
        Ok(None)
    }
    fn broken() -> Result<Option<AnyLight>> {
        Err(E_FAIL.into())
    }

    #[test]
    fn the_driver_that_fits_is_used() {
        assert!(first_that_fits(&[other_brand, fits]).unwrap().is_some());
        // One that fails doesn't stand in the way of one that works.
        assert!(first_that_fits(&[broken, fits]).unwrap().is_some());
    }

    #[test]
    fn unsupported_and_broken_are_different_answers() {
        assert!(first_that_fits(&[other_brand]).unwrap().is_none());
        assert!(first_that_fits(&[]).unwrap().is_none());
        assert!(first_that_fits(&[broken, other_brand]).is_err());
    }
}
