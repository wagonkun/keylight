//! THE CANVAS: what our settings window and our tray menu have in common.
//!
//! Both have their own frame and draw everything themselves, so the tools for
//! that live here instead of being written twice.

use crate::theme::{Colour, Theme};
use std::mem::size_of;
use windows::core::{Interface, Result, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
use windows::Win32::System::SystemServices::HEAP_OPTIMIZE_RESOURCES_INFORMATION;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_RETURN, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Something to draw on, using Direct2D.
pub struct Canvas {
    factory: ID2D1Factory,
    /// How wide the design is, in DIPs. It is stretched to fill the window.
    design_width: f32,
    /// Where Direct2D draws. `None` until needed, and again if it has to be remade.
    ///
    /// Direct2D also has a target made for windows (`ID2D1HwndRenderTarget`). This one
    /// draws a picture that we then put in the window ourselves, and it needs about
    /// 4 MB less.
    target: Option<ID2D1DCRenderTarget>,
}

#[derive(PartialEq, Eq)]
pub enum Painted {
    Yes,
    /// Nothing appeared this time. Ask for a redraw.
    TryAgain,
}

impl Canvas {
    pub fn new(design_width: f32) -> Result<Canvas> {
        let factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        Ok(Canvas {
            factory,
            design_width,
            target: None,
        })
    }

    /// Draws a window. `job` does the actual drawing.
    pub fn paint(
        &mut self,
        window: HWND,
        job: impl FnOnce(&ID2D1RenderTarget) -> Result<()>,
    ) -> Painted {
        let had_target = self.target.is_some();
        if self.try_paint(window, job).is_ok() {
            return Painted::Yes;
        }
        // Windows sometimes says that a target is no longer usable. A new one
        // helps then. If even a new one fails, don't keep trying forever.
        self.target = None;
        if had_target {
            Painted::TryAgain
        } else {
            Painted::Yes
        }
    }

    fn try_paint(
        &mut self,
        window: HWND,
        job: impl FnOnce(&ID2D1RenderTarget) -> Result<()>,
    ) -> Result<()> {
        let canvas = match &self.target {
            Some(target) => target.clone(), // only copies the reference
            None => self.target.insert(create_target(&self.factory)?).clone(),
        };
        // Our target is a special kind of ID2D1RenderTarget; `cast` asks COM for
        // the general interface, which is what view.rs works with.
        let target: ID2D1RenderTarget = canvas.cast()?;
        // Direct2D multiplies every size by DPI / 96. So a higher DPI makes the whole
        // design larger, and text stays perfectly sharp.
        let dpi = 96.0 * scale(window, self.design_width);
        let whole = client_area(window);
        unsafe {
            target.SetDpi(dpi, dpi);
            // A DEVICE CONTEXT is Windows' older idea of "something to draw on", here
            // the inside of our window. It is only on loan, so whatever happens, we
            // have to give it back. That is why there is no `?` before ReleaseDC.
            let screen = GetDC(Some(window));
            let result = canvas.BindDC(screen, &whole).and_then(|()| {
                target.BeginDraw();
                let drawn = job(&target);
                // EndDraw must always follow BeginDraw, even if drawing failed. It
                // also puts the finished picture in the window.
                target.EndDraw(None, None).and(drawn)
            });
            ReleaseDC(Some(window), screen);
            result
        }
    }
}

fn create_target(factory: &ID2D1Factory) -> Result<ID2D1DCRenderTarget> {
    let properties = D2D1_RENDER_TARGET_PROPERTIES {
        // Let the processor draw, not the graphics card. For a window this small it is
        // fast enough, and it saves loading the graphics driver, which takes far more
        // memory than all of KeyLight.
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE, // nothing is see-through
        },
        ..Default::default()
    };
    unsafe { factory.CreateDCRenderTarget(&properties) }
}

/// Gives memory back to Windows. Call this after closing a window.
///
/// KeyLight spends nearly all its life as only a tray icon, but the parts of Windows
/// that draw and show a window stay in our memory once they have been used.
pub fn tidy_memory() {
    unsafe {
        // Freed memory isn't returned at once: the HEAP, which hands out memory, keeps
        // it for next time. This asks every heap in our program to really let go.
        let wish = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
            Version: 1, // HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION
            Flags: 0,
        };
        let size = size_of_val(&wish);
        let _ = HeapSetInformation(
            None,
            HeapOptimizeResources,
            Some(&wish as *const _ as *const _),
            size,
        );
        // Our WORKING SET is the part of our memory that is in the RAM chips right now.
        // This takes everything out, so that other programs can use the space. What we
        // still need comes back by itself, piece by piece. (MAX twice means "empty it".)
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Asks Windows for rounded corners and a shadow around our own design.
pub fn style_frame(window: HWND) {
    // Older versions of Windows can't do this. The window still works then, so
    // we ignore any errors.
    let _ = set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND);
    // Keeping one pixel of the original frame is what gives us the shadow.
    let margins = MARGINS {
        cyTopHeight: 1,
        ..Default::default()
    };
    let _ = unsafe { DwmExtendFrameIntoClientArea(window, &margins) };
}

/// Windows has its own little animation for windows that open, close or are minimised.
/// This switches it off while we do ours, so that you don't see both at once.
pub fn let_windows_animate(window: HWND, yes: bool) {
    let off = BOOL::from(!yes);
    let _ = set_attribute(window, DWMWA_TRANSITIONS_FORCEDISABLED, &off);
}

/// Colours the thin line around the window.
pub fn colour_edge(window: HWND, night: bool) {
    let edge: Colour = Theme::at(if night { 1.0 } else { 0.0 }).key_side;
    // Windows wants it as 0x00BBGGRR: blue, green and red in one number.
    let part = |x: f32| (x * 255.0).round() as u32;
    let number = part(edge.r) | part(edge.g) << 8 | part(edge.b) << 16;
    let _ = set_attribute(window, DWMWA_BORDER_COLOR, &number);
}

/// `<T>` makes this work for any type of value, like a template in C++.
fn set_attribute<T>(window: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) -> Result<()> {
    let pointer = value as *const T as *const _;
    unsafe { DwmSetWindowAttribute(window, attribute, pointer, size_of::<T>() as u32) }
}

/// Mouse messages pack two 16-bit numbers into `lparam`: x and y.
pub fn position(lparam: LPARAM) -> POINT {
    POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    }
}

/// Whether a `WM_KEYDOWN` message should do something.
///
/// While you hold a key, Windows sends the same message again and again. That is
/// handy for an arrow key that moves a slider. But a switch would flip back and forth,
/// and an Enter you are still holding would answer a window that has just opened. So
/// the keys that press something count only once.
pub fn key_counts(key: VIRTUAL_KEY, lparam: LPARAM) -> bool {
    !(is_repeat(lparam) && matches!(key, VK_SPACE | VK_RETURN | VK_ESCAPE))
}

/// Is this `WM_KEYDOWN` message only a repeat, because you are holding the key?
pub fn is_repeat(lparam: LPARAM) -> bool {
    // One bit of `lparam`, number 30, says that the key was already down.
    lparam.0 >> 30 & 1 != 0
}

/// The inside of the window, in real pixels. `left` and `top` are always 0.
fn client_area(window: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut rect) };
    // Never empty, not even when the window is minimised: we divide by the size.
    rect.right = rect.right.max(1);
    rect.bottom = rect.bottom.max(1);
    rect
}

/// How many real pixels one DIP of our design takes up in this window.
fn scale(window: HWND, design_width: f32) -> f32 {
    client_area(window).right as f32 / design_width
}

/// Turns real pixels into the DIPs that view.rs works with.
pub fn to_dips(window: HWND, design_width: f32, spot: POINT) -> (f32, f32) {
    let scale = scale(window, design_width);
    (spot.x as f32 / scale, spot.y as f32 / scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RIGHT, VK_TAB};

    #[test]
    fn holding_a_key_presses_a_button_only_once() {
        let first = LPARAM(0x0039_0001);
        let repeated = LPARAM(0x4039_0001); // the same, with bit 30 set
        for key in [VK_SPACE, VK_RETURN, VK_ESCAPE] {
            assert!(key_counts(key, first));
            assert!(!key_counts(key, repeated));
        }
        // Holding these is useful: they move along.
        for key in [VK_RIGHT, VK_TAB] {
            assert!(key_counts(key, first) && key_counts(key, repeated));
        }
    }
}
