//! Choose a video-capable renderer before opening the first file.
use super::*;
use sdl2::{VideoSubsystem, video::Window};

pub(super) fn canvas(video: &VideoSubsystem) -> Result<WindowCanvas, String> {
    #[cfg(target_os = "linux")]
    configure_framebuffer(video);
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

#[cfg(target_os = "linux")]
fn configure_framebuffer(video: &VideoSubsystem) {
    if native_framebuffer(
        video.current_video_driver(),
        &std::env::var("DISPLAY").unwrap_or_default(),
        sdl2::hint::get("SDL_RENDER_DRIVER").as_deref(),
        sdl2::hint::get("SDL_FRAMEBUFFER_ACCELERATION").as_deref(),
    ) {
        sdl2::hint::set("SDL_FRAMEBUFFER_ACCELERATION", "0");
    }
}

// Avoid an extra OpenGL upload when software rendering is requested. The
// native X11 path can use MIT-SHM, which is unsafe to assume over TCP.
#[cfg(target_os = "linux")]
fn native_framebuffer(
    driver: &str,
    display: &str,
    renderer: Option<&str>,
    framebuffer: Option<&str>,
) -> bool {
    let Some(local) = display.strip_prefix(':') else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    driver == "x11"
        && renderer.is_some_and(|r| r.eq_ignore_ascii_case("software"))
        && framebuffer.is_none()
        && local.split_once('.').map_or_else(
            || digits(local),
            |(number, screen)| digits(number) && digits(screen),
        )
}

#[cfg(target_os = "linux")]
#[test]
fn native_framebuffer_respects_x11_transport_and_explicit_settings() {
    let software = Some("software");
    for local in [":0", ":99.0"] {
        assert!(native_framebuffer("x11", local, software, None));
    }
    for forwarded in ["", ":", "::0", "localhost:10.0", "127.0.0.1:99", "tcp/:1"] {
        assert!(!native_framebuffer("x11", forwarded, software, None));
    }
    assert!(!native_framebuffer("wayland", ":0", software, None));
    assert!(!native_framebuffer("x11", ":0", Some("opengl"), None));
    assert!(!native_framebuffer("x11", ":0", None, None));
    assert!(!native_framebuffer("x11", ":0", software, Some("1")));
}
