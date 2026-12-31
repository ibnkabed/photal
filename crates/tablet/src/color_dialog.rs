//! IbnKabed build: the Windows colour window (`ChooseColorW`), for Preferences ›
//! General › Color Picker: System. It lives in this crate because this is the one that may call the
//! system; it runs on its own thread, so the app keeps drawing while the window is open.
#![allow(unsafe_code, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};

/// `CHOOSECOLORW` (commdlg.h).
#[repr(C)]
struct CHOOSECOLORW {
    struct_size: u32,
    owner: *mut c_void,
    instance: *mut c_void,
    result: u32,
    custom: *mut u32,
    flags: u32,
    data: isize,
    hook: *const c_void,
    template: *const u16,
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn ChooseColorW(choose: *mut CHOOSECOLORW) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetActiveWindow() -> *mut c_void;
}

const CC_RGBINIT: u32 = 0x1;
const CC_FULLOPEN: u32 = 0x2;
const CC_ANYCOLOR: u32 = 0x100;

/// The window's sixteen custom colours, kept while the app runs. Held while a window is open, so
/// only one is at a time.
static CUSTOM: Mutex<[u32; 16]> = Mutex::new([0x00ff_ffff; 16]);

/// A `COLORREF` (0x00BBGGRR) and back.
fn to_colorref([r, g, b]: [u8; 3]) -> u32 {
    u32::from_le_bytes([r, g, b, 0])
}

fn from_colorref(c: u32) -> [u8; 3] {
    let [r, g, b, _] = c.to_le_bytes();
    [r, g, b]
}

/// Opens the window on `rgb` over the calling thread's active window. The colour chosen arrives
/// once, `None` for Cancel; nothing arrives (the sender is gone) when it could not open.
pub fn choose(rgb: [u8; 3]) -> Receiver<Option<[u8; 3]>> {
    let (tx, rx) = channel();
    // SAFETY: takes no arguments and only reads this thread's window state; null when there is none.
    let owner = unsafe { GetActiveWindow() } as usize;
    let opened = std::thread::Builder::new().name("system-color".into()).spawn(move || {
        // Already open: drop the sender, so the app shows its own picker.
        let Ok(mut custom) = CUSTOM.try_lock() else { return };
        let mut choose = CHOOSECOLORW {
            struct_size: std::mem::size_of::<CHOOSECOLORW>() as u32,
            owner: owner as *mut c_void,
            instance: std::ptr::null_mut(),
            result: to_colorref(rgb),
            custom: custom.as_mut_ptr(),
            flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR,
            data: 0,
            hook: std::ptr::null(),
            template: std::ptr::null(),
        };
        // SAFETY: `choose` is a correctly sized, fully initialised CHOOSECOLORW that lives on this
        // stack for the whole call; `custom` points to the sixteen COLORREFs the locked static
        // holds; no hook or template is given, and a stale owner handle only makes the call fail.
        let picked = unsafe { ChooseColorW(&raw mut choose) } != 0;
        let _ = tx.send(picked.then(|| from_colorref(choose.result)));
    });
    if let Err(e) = opened {
        log::warn!("the system colour window could not start: {e}");
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_the_struct_match_the_system_layout() {
        assert_eq!(to_colorref([0x11, 0x22, 0x33]), 0x0033_2211);
        assert_eq!(from_colorref(0x0033_2211), [0x11, 0x22, 0x33]);
        // commdlg.h: 72 bytes on 64-bit Windows.
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<CHOOSECOLORW>(), 72);
    }
}
