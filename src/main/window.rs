//! Choose a video-capable renderer before opening the first file.
use super::*;
use sdl2::{VideoSubsystem, video::Window};

pub(super) fn canvas(video: &VideoSubsystem) -> Result<WindowCanvas, String> {
    let window = create(video)?;
    #[cfg(not(windows))]
    let mut window = window;
    // Windows takes the icon of the program file, which has more sizes.
    #[cfg(not(windows))]
    if let Some((mut rgba, n)) = desktop::icon()
        && let Ok(s) = sdl2::surface::Surface::from_data(
            &mut rgba,
            n as u32,
            n as u32,
            4 * n as u32,
            sdl2::pixels::PixelFormatEnum::RGBA32,
        )
    {
        window.set_icon(s)
    }
    let mut c = window.into_canvas().build().map_err(|e| e.to_string())?;
    c.set_blend_mode(sdl2::render::BlendMode::BLEND);

    Ok(c)
}

fn base(video: &VideoSubsystem, (w, h): (u32, u32)) -> sdl2::video::WindowBuilder {
    let mut b = video.window("Bear Player", w, h);
    b.position_centered().resizable().allow_highdpi();
    // Register the UI Automation adapter before the first window show.
    #[cfg(windows)]
    if video.current_video_driver() == "windows" {
        b.hidden();
    }
    b
}

fn create(video: &VideoSubsystem) -> Result<Window, String> {
    #[cfg(windows)]
    if sharing_enabled() && sdl2::hint::get("SDL_RENDER_DRIVER").is_none() {
        sdl2::hint::set("SDL_RENDER_DRIVER", "direct3d11");
    }
    let (w, h) = desktop::zoom::first(video);
    #[cfg(not(windows))]
    if std::env::var_os("BEAR_HDR10").as_deref() == Some("1".as_ref()) {
        let attr = video.gl_attr();
        attr.set_red_size(10);
        attr.set_green_size(10);
        attr.set_blue_size(10);
        if let Ok(window) = base(video, (w, h)).opengl().build() {
            return Ok(window);
        }
        attr.set_red_size(8);
        attr.set_green_size(8);
        attr.set_blue_size(8);
    }
    base(video, (w, h)).build().map_err(|e| e.to_string())
}

#[cfg(windows)]
pub(super) fn sharing_enabled() -> bool {
    let flag = std::env::var_os("BEAR_D3D11_SHARE");
    flag.as_deref() != Some("0".as_ref())
}
