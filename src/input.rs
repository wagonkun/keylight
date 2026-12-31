//! THE KEYS: notices that you are typing, and on which device.
//!
//! It uses RAW INPUT, a Windows feature that reports input together with the
//! device it came from. That is how KeyLight can react to the laptop's own
//! keyboard and ignore an external one.
//!
//! PRIVACY: KeyLight only cares THAT a key was pressed. This file never stores,
//! prints or passes on WHICH key it was.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, size_of_val};
use windows::core::{Result, GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_Locate_DevNodeW,
    CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_ContainerId, DEVPKEY_Device_InstanceId, DEVPROPTYPE, DEVPROP_TYPE_GUID,
};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, RegisterRawInputDevices, HRAWINPUT, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RIDI_DEVICENAME, RID_HEADER, RID_INPUT, RIM_TYPEHID, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::RI_KEY_BREAK;

/// Every device belongs to a "container": the thing you would hold in your hand. The
/// keys and the volume knob of one keyboard share a container. Windows has this
/// special number for the PC itself, so it marks everything that is built in.
const THIS_PC: GUID = GUID::from_u128(0x00000000_0000_0000_ffff_ffffffffffff);

/// Where a sign of activity came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    BuiltInKeyboard,
    ExternalKeyboard,
    Touchpad,
    Mouse,
}

/// Which sources may turn the light on: the switches in the settings window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sources {
    pub built_in_keyboard: bool,
    pub external_keyboards: bool,
    pub touchpad: bool,
    pub mouse: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Sources {
            built_in_keyboard: true,
            external_keyboards: false,
            touchpad: false,
            mouse: false,
        }
    }
}

impl Sources {
    /// Everything switched off.
    pub const NONE: Sources = Sources {
        built_in_keyboard: false,
        external_keyboards: false,
        touchpad: false,
        mouse: false,
    };

    /// Is this source switched on?
    pub fn allow(&self, source: Source) -> bool {
        match source {
            Source::BuiltInKeyboard => self.built_in_keyboard,
            Source::ExternalKeyboard => self.external_keyboards,
            Source::Touchpad => self.touchpad,
            Source::Mouse => self.mouse,
        }
    }
}

/// Asks Windows to send raw input to our window. Call it again when `sources`
/// changes: devices we no longer need are switched off, so a moving mouse
/// doesn't wake KeyLight hundreds of times a second for nothing.
pub fn listen(window: HWND, sources: Sources) -> Result<()> {
    // Windows groups devices by two numbers, a "usage page" and a "usage".
    let keyboards = sources.built_in_keyboard || sources.external_keyboards;
    subscribe(window, 0x01, 0x06, keyboards)?;
    subscribe(window, 0x01, 0x02, sources.mouse)?;
    subscribe(window, 0x0D, 0x05, sources.touchpad)
}

/// Switches one kind of device on or off.
fn subscribe(window: HWND, usage_page: u16, usage: u16, wanted: bool) -> Result<()> {
    let request = |flags: RAWINPUTDEVICE_FLAGS, target: HWND| {
        let device = RAWINPUTDEVICE {
            usUsagePage: usage_page,
            usUsage: usage,
            dwFlags: flags,
            hwndTarget: target,
        };
        // `size_of::<T>()` is C++'s `sizeof(T)`. Windows uses the size to check
        // that both sides agree on what the struct looks like.
        unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) }
    };

    if wanted {
        // INPUTSINK = "also tell us when another program's window is in front".
        request(RIDEV_INPUTSINK, window)
    } else {
        // Removing something that was never added is an error we can ignore.
        let _ = request(RIDEV_REMOVE, HWND::default());
        Ok(())
    }
}

/// Works out where one raw input message came from.
///
/// Returns `None` for things that don't count: a key being released, or input
/// made by software rather than by a real device.
pub fn source_of(message: LPARAM) -> Option<Source> {
    let input = HRAWINPUT(message.0 as *mut c_void);

    // First read only the header: what kind of device, and which one?
    let mut header = RAWINPUTHEADER::default();
    // `&mut header as *mut _ as *mut c_void` turns a safe reference into the
    // untyped pointer Windows expects (`void*` in C++). `_` = "work the type out".
    let target = &mut header as *mut _ as *mut c_void;
    read(input, RID_HEADER, target, size_of::<RAWINPUTHEADER>())?;

    // Input that no device sent, for example from an on-screen keyboard.
    if header.hDevice.is_invalid() {
        return None;
    }

    // `if x == ...` after a match pattern is a "guard", an extra condition.
    match header.dwType {
        kind if kind == RIM_TYPEKEYBOARD.0 => {
            if !is_key_down(input)? {
                return None;
            }
            Some(keyboard_source(is_built_in(&device_name(header.hDevice)?)))
        }
        kind if kind == RIM_TYPEMOUSE.0 => {
            Some(pointer_source(is_built_in(&device_name(header.hDevice)?)))
        }
        // The only other device type we ever ask for is the touchpad.
        kind if kind == RIM_TYPEHID.0 => Some(Source::Touchpad),
        _ => None,
    }
}

/// Was the key pressed (true) or released (false)?
fn is_key_down(input: HRAWINPUT) -> Option<bool> {
    let mut data = RAWINPUT::default();
    let target = &mut data as *mut _ as *mut c_void;
    read(input, RID_INPUT, target, size_of::<RAWINPUT>())?;
    // `data.data` is a union, as in C++: the same bytes can mean a key press OR a
    // mouse movement. Rust can't know which, so reading it needs `unsafe`. We
    // checked the type before calling this function.
    let flags = unsafe { data.data.keyboard.Flags };
    // `&` keeps only the bits both numbers share. The "break" bit means released.
    Some(u32::from(flags) & RI_KEY_BREAK == 0)
}

/// Copies part of a raw input message to `target`. `None` means it failed.
fn read(
    input: HRAWINPUT,
    part: windows::Win32::UI::Input::RAW_INPUT_DATA_COMMAND_FLAGS,
    target: *mut c_void,
    room: usize,
) -> Option<()> {
    let mut size = room as u32;
    let header_size = size_of::<RAWINPUTHEADER>() as u32;
    let copied = unsafe { GetRawInputData(input, part, Some(target), &mut size, header_size) };
    // Windows reports failure here as the largest possible number.
    (copied != u32::MAX && copied > 0).then_some(())
}

/// Asks Windows for a device's name, for example
/// `\\?\HID#VID_048D&PID_C986&Col02#8&bfdf326&0&0001#{884b96c3-...}`.
fn device_name(device: HANDLE) -> Option<String> {
    // `[0u16; 512]` is a list of 512 zeros, each a 16-bit number (UTF-16 text).
    let mut buffer = [0u16; 512];
    let mut length = buffer.len() as u32;
    let target = buffer.as_mut_ptr() as *mut c_void;
    let copied =
        unsafe { GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, Some(target), &mut length) };
    if copied == u32::MAX {
        return None;
    }
    // The text ends at the first zero. `position` finds it, using a closure.
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    // `[..end]` is a slice, the same idea as `buffer[:end]` in Python.
    Some(String::from_utf16_lossy(&buffer[..end]))
}

fn keyboard_source(built_in: bool) -> Source {
    if built_in {
        Source::BuiltInKeyboard
    } else {
        Source::ExternalKeyboard
    }
}

/// A touchpad can also present itself as a mouse. A "mouse" that is built into the
/// laptop must be the touchpad (or the little stick that some laptops have).
fn pointer_source(built_in: bool) -> Source {
    if built_in {
        Source::Touchpad
    } else {
        Source::Mouse
    }
}

/// Is this device part of the laptop? Works for every brand.
///
/// Finding out takes a few questions to Windows, and we need the answer at every
/// key press. So we remember it for each device. Remembering answers like this
/// is called a CACHE.
fn is_built_in(name: &str) -> bool {
    // A `HashMap` is Python's dictionary. `RefCell` lets us change it here.
    thread_local! {
        static KNOWN: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
    }
    KNOWN.with_borrow_mut(|known| {
        if let Some(answer) = known.get(name) {
            return *answer;
        }
        let Some(container) = container_of(name) else {
            return false; // Windows doesn't know. Ask again next time.
        };
        let answer = container == THIS_PC;
        known.insert(name.to_string(), answer);
        answer
    })
}

/// Asks Windows which container a device is in. `None` if it doesn't know.
fn container_of(name: &str) -> Option<GUID> {
    // Windows gives a device several names. Raw input uses the name of its
    // "interface", the door through which programs reach it. The container belongs
    // to the device itself, so first look up that name.
    let interface = HSTRING::from(name);
    let mut device_id = [0u16; 512];
    let mut kind = DEVPROPTYPE::default();
    let mut size = size_of_val(&device_id) as u32;
    let mut device = 0;
    let mut container = GUID::zeroed();
    unsafe {
        let found = CM_Get_Device_Interface_PropertyW(
            &interface,
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            Some(device_id.as_mut_ptr() as *mut u8),
            &mut size,
            0,
        );
        if found != CR_SUCCESS {
            return None;
        }
        let device_id = PCWSTR(device_id.as_ptr());
        if CM_Locate_DevNodeW(&mut device, device_id, CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
            return None;
        }
        size = size_of::<GUID>() as u32;
        let found = CM_Get_DevNode_PropertyW(
            device,
            &DEVPKEY_Device_ContainerId,
            &mut kind,
            Some(&mut container as *mut GUID as *mut u8),
            &mut size,
            0,
        );
        (found == CR_SUCCESS && kind == DEVPROP_TYPE_GUID).then_some(container)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_devices_are_told_from_the_others() {
        assert_eq!(keyboard_source(true), Source::BuiltInKeyboard);
        assert_eq!(keyboard_source(false), Source::ExternalKeyboard);
        assert_eq!(pointer_source(true), Source::Touchpad);
        assert_eq!(pointer_source(false), Source::Mouse);
    }

    #[test]
    fn a_device_that_does_not_exist_is_not_built_in() {
        let unplugged =
            r"\\?\HID#VID_FFFF&PID_FFFF#0&0&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";
        assert_eq!(container_of(unplugged), None);
        assert!(!is_built_in(unplugged));
    }

    #[test]
    fn only_the_built_in_keyboard_counts_by_default() {
        let sources = Sources::default();
        assert!(sources.allow(Source::BuiltInKeyboard));
        assert!(!sources.allow(Source::ExternalKeyboard));
        assert!(!sources.allow(Source::Touchpad));
        assert!(!sources.allow(Source::Mouse));
    }
}
