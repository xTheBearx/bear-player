//! Choose a video-capable renderer before opening the first file.
use super::*;
use sdl2::{VideoSubsystem, video::Window};

pub(super) fn create(video: &VideoSubsystem) -> Result<Window, String> {
    #[cfg(windows)]
    if sharing_enabled() && sdl2::hint::get("SDL_RENDER_DRIVER").is_none() {
        sdl2::hint::set("SDL_RENDER_DRIVER", "direct3d11");
    }
    let (w, h) = desktop::zoom::first(video);
    let base = || {
        let mut b = video.window("Bear Player", w, h);
        b.position_centered().resizable().allow_highdpi();
        // Register the UI Automation adapter before the first window show.
        #[cfg(windows)]
        if video.current_video_driver() == "windows" {
            b.hidden();
        }
        b
    };
    #[cfg(not(windows))]
    if std::env::var_os("BEAR_HDR10").as_deref() == Some("1".as_ref()) {
        let attr = video.gl_attr();
        attr.set_red_size(10);
        attr.set_green_size(10);
        attr.set_blue_size(10);
        if let Ok(window) = base().opengl().build() {
            return Ok(window);
        }
        attr.set_red_size(8);
        attr.set_green_size(8);
        attr.set_blue_size(8);
    }
    base().build().map_err(|e| e.to_string())
}

#[cfg(windows)]
pub(super) fn sharing_enabled() -> bool {
    let flag = std::env::var_os("BEAR_D3D11_SHARE");
    flag.as_deref() != Some("0".as_ref())
}
