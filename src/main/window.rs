//! Ask for a ten-bit OpenGL window only on a configured HDR10 desktop.
use super::*;
use sdl2::{VideoSubsystem, video::Window};

pub(super) fn create(video: &VideoSubsystem) -> Result<Window, String> {
    let (w, h) = desktop::zoom::first(video);
    let base = || {
        let mut b = video.window("Bear Player", w, h);
        b.position_centered().resizable().allow_highdpi();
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
