//! Read Windows appearance settings and request a native light or dark frame.
use std::ptr::{from_mut, from_ref, null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    Graphics::{
        Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
        Gdi::{RDW_FRAME, RDW_INVALIDATE, RedrawWindow},
    },
    System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{
            ANIMATIONINFO, SPI_GETANIMATION, SPI_GETHIGHCONTRAST, SystemParametersInfoW,
        },
    },
};
use windows_sys::core::w;

static HIGH_CONTRAST: AtomicBool = AtomicBool::new(false);

pub(super) fn high_contrast() -> bool {
    HIGH_CONTRAST.load(Ordering::Relaxed)
}

fn light() -> Option<bool> {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let mut value = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: both names are terminated and the output fits one DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            from_mut(&mut value).cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_SUCCESS => Some(value != 0),
        ERROR_FILE_NOT_FOUND => Some(true),
        _ => None,
    }
}

pub(super) fn read() -> (Option<bool>, Option<bool>) {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let mut animation = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: 0,
    };
    // SAFETY: each GET operation receives its initialized, correctly sized
    // output structure. Only the flags are used, never the scheme pointer.
    unsafe {
        let flags = from_mut(&mut contrast).cast();
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST, contrast.cbSize, flags, 0) != 0 {
            let active = contrast.dwFlags & HCF_HIGHCONTRASTON != 0;
            HIGH_CONTRAST.store(active, Ordering::Relaxed);
        }
        let data = from_mut(&mut animation).cast();
        let ok = SystemParametersInfoW(SPI_GETANIMATION, animation.cbSize, data, 0);
        (light(), (ok != 0).then_some(animation.iMinAnimate == 0))
    }
}

pub(super) fn set_title_bar(window: &sdl2::video::Window, dark: bool) -> bool {
    let Some(hwnd) = crate::desktop::window::hwnd(window) else {
        return false;
    };
    let value = i32::from(dark);
    let attr = DWMWA_USE_IMMERSIVE_DARK_MODE as u32;
    // SAFETY: SDL owns this live window on the calling thread. DWM copies
    // the four-byte BOOL during the call. A null update region means all.
    unsafe {
        let set = |id| DwmSetWindowAttribute(hwnd, id, from_ref(&value).cast(), 4);
        // Early Windows 10 builds used attribute 19. Older systems can
        // reject both requests and retain their native frame.
        if set(attr) >= 0 || set(19) >= 0 {
            RedrawWindow(hwnd, null(), null_mut(), RDW_FRAME | RDW_INVALIDATE);
            return true;
        }
        false
    }
}

#[test]
#[ignore = "requires a native Windows desktop with DWM dark mode support"]
fn windows_native_theme_switch() {
    let sdl = sdl2::init().unwrap();
    let video = sdl.video().unwrap();
    let window = video
        .window("Bear Player", 480, 320)
        .hidden()
        .build()
        .unwrap();
    assert!(crate::desktop::window::hwnd(&window).is_some());
    for dark in [true, false, true] {
        assert!(set_title_bar(&window, dark));
    }
}
