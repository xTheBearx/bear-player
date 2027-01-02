// The size of the interface. All places are counted in units, and a unit is a
// pixel at 100%. What draws turns them into pixels, so that text and lines
// are as sharp as the screen allows. A picture is not measured in units.
use sdl2::{event::Event, rect::Rect, render::WindowCanvas};
use std::cell::Cell;
thread_local! {
    /// Pixels of a unit.
    static ZOOM: Cell<f32> = const { Cell::new(1.) };
    /// Pixels for each unit of the desktop. Only Wayland has more than one.
    static DENSITY: Cell<f32> = const { Cell::new(1.) };
}
/// Sizes to choose from, in percent.
pub(super) const SIZES: [usize; 7] = [100, 125, 150, 175, 200, 250, 300];
/// The smallest window that has room for everything.
const LEAST: (u32, u32) = (860, 480);
const FIRST: (u32, u32) = (1100, 680);
/// The title bar above the window is not part of its size.
const TITLE: u32 = 40;
const MINI: (u32, u32) = (200, 120);

pub(crate) fn get() -> f32 {
    ZOOM.get()
}
/// Where a unit begins, in pixels.
pub(crate) fn at(v: i32) -> i32 {
    (v as f32 * get()).round() as i32
}
/// Pixels of a line that is this thick.
pub(super) fn thick(v: i32) -> u32 {
    at(v).max(1) as u32
}
/// Neighbours touch each other at every size.
pub(crate) fn area(r: Rect) -> Rect {
    let (x, y) = (at(r.x()), at(r.y()));
    let (right, bottom) = (at(r.right()), at(r.bottom()));
    Rect::new(x, y, (right - x) as u32, (bottom - y) as u32)
}
/// The units around some pixels.
pub(super) fn units(r: Rect) -> Rect {
    let back = |v: i32| (v as f32 / get()).round() as i32;
    let (x, y) = (back(r.x()), back(r.y()));
    let (right, bottom) = (back(r.right()), back(r.bottom()));
    Rect::new(x, y, (right - x).max(1) as u32, (bottom - y).max(1) as u32)
}
/// Size of the window in units. The last ones may be cut off.
pub(super) fn size(c: &WindowCanvas) -> Result<(i32, i32), String> {
    let (w, h) = c.output_size()?;
    let units = |v: u32| (v as f32 / get()).ceil() as i32;
    Ok((units(w), units(h)))
}
/// Size of a window with this many units.
fn window((w, h): (u32, u32)) -> (u32, u32) {
    let scale = get() / DENSITY.get();
    [w, h].map(|v| (v as f32 * scale).round() as u32).into()
}
/// What the settings of a screen ask for.
fn wanted(video: &sdl2::VideoSubsystem, screen: i32) -> f32 {
    #[cfg(windows)]
    let dpi = video.display_dpi(screen).map(|d| d.0).ok();
    // What SDL knows here is how many pixels an inch really has.
    #[cfg(not(windows))]
    let (dpi, _) = (desktop_dpi(), (video, screen));
    let zoom = dpi.filter(|d| d.is_finite()).map_or(1., |d| d / 96.);
    // Small differences would only cost sharpness.
    (zoom * 20.).round() / 20.
}
#[cfg(target_os = "linux")]
mod xft {
    pub(super) fn dpi_of(resources: &str) -> Option<f32> {
        let mut lines = resources.lines().filter_map(|l| l.split_once(':'));
        let (_, dpi) = lines.find(|(name, _)| name.trim() == "Xft.dpi")?;
        dpi.trim().parse().ok()
    }

    #[test]
    fn reads_only_xft_dpi() {
        let text = "Xft.antialias:\t1\nXft.dpi:\t192\nXcursor.size:\t48\n";
        assert_eq!(dpi_of(text), Some(192.));
        assert_eq!(dpi_of("Xft.hinting: 1"), None);
    }
}

/// The desktop tells programs under X11 with `Xft.dpi` how large they should
/// be. SDL has loaded the library already.
#[cfg(all(target_os = "linux", not(test)))]
fn desktop_dpi() -> Option<f32> {
    static FOUND: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(xresources::read)
}
#[cfg(all(target_os = "linux", not(test)))]
#[allow(
    unsafe_code,
    reason = "Xlib is called through the library that SDL has loaded"
)]
mod xresources {
    use super::xft::dpi_of;
    use std::ffi::{CStr, c_char, c_int, c_void};
    type Open = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type Text = unsafe extern "C" fn(*mut c_void) -> *const c_char;
    type Close = unsafe extern "C" fn(*mut c_void) -> c_int;
    pub(super) fn read() -> Option<f32> {
        // SAFETY: these are the types of Xlib. The display is not shared, and the
        // text belongs to it, so it is read before the display is closed.
        unsafe {
            let mode = libc::RTLD_NOLOAD | libc::RTLD_LAZY;
            let library = libc::dlopen(c"libX11.so.6".as_ptr(), mode);
            if library.is_null() {
                return None;
            }
            let find = |name: &CStr| {
                let f = libc::dlsym(library, name.as_ptr());
                (!f.is_null()).then_some(f)
            };
            let open: Open = std::mem::transmute(find(c"XOpenDisplay")?);
            let text: Text = std::mem::transmute(find(c"XResourceManagerString")?);
            let close: Close = std::mem::transmute(find(c"XCloseDisplay")?);
            let display = open(std::ptr::null());
            if display.is_null() {
                return None;
            }
            let all = text(display);
            let dpi = if all.is_null() {
                None
            } else {
                dpi_of(&CStr::from_ptr(all).to_string_lossy())
            };
            close(display);
            dpi
        }
    }
}
#[cfg(any(all(unix, test), not(any(windows, target_os = "linux"))))]
fn desktop_dpi() -> Option<f32> {
    None
}
/// The first window, on the first screen.
pub(crate) fn first(video: &sdl2::VideoSubsystem) -> (u32, u32) {
    let room = video.display_usable_bounds(0).ok();
    ZOOM.set(fitting(wanted(video, 0), room.map(|r| r.size())));
    let (w, h) = window(FIRST);
    room.map_or((w, h), |r| {
        (
            w.min(r.width()),
            h.min(r.height().saturating_sub(window((0, TITLE)).1).max(1)),
        )
    })
}
/// Everything has to fit on the screen.
fn fitting(zoom: f32, room: Option<(u32, u32)>) -> f32 {
    let most = room.map_or(f32::MAX, |(w, h)| {
        let scale = DENSITY.get();
        (w as f32 * scale / LEAST.0 as f32).min(h as f32 * scale / (LEAST.1 + TITLE) as f32)
    });
    zoom.min(most).clamp(1., 8.)
}
/// What the window was told last.
#[derive(Default)]
pub(super) struct Fit {
    least: Option<(u32, u32)>,
}
impl Fit {
    /// Follow the setting and the screen that the window is on.
    pub fn update(&mut self, c: &mut WindowCanvas, percent: Option<usize>, mini: bool) {
        let video = c.window().subsystem().clone();
        let pixels = c.output_size().map_or(0, |s| s.0);
        let points = c.window().size().0;
        DENSITY.set(if points > 0 && pixels > points {
            pixels as f32 / points as f32
        } else {
            1.
        });
        let screen = c.window().display_index().unwrap_or(0);
        let own = || wanted(&video, screen).max(DENSITY.get());
        let zoom = percent.map_or_else(own, |p| p as f32 / 100.);
        let room = video.display_usable_bounds(screen).ok().map(|r| r.size());
        ZOOM.set(fitting(zoom, room));
        let least = window(if mini { MINI } else { LEAST });
        if self.least != Some(least) && c.window_mut().set_minimum_size(least.0, least.1).is_ok() {
            self.least = Some(least)
        }
    }
}
/// The size of the small window.
pub(super) fn mini() -> (u32, u32) {
    window((400, 225))
}
// Match the rounded edges in area(). At fractional zoom the first pixel
// of a new control may lie before the unrounded start of that control.
fn hit_unit(point: i32) -> i32 {
    let pixel = (point as f32 * DENSITY.get()).floor() as i32;
    let unit = (pixel as f32 / get()).floor() as i32;
    let next = unit.saturating_add(1);
    if at(next) <= pixel { next } else { unit }
}

/// An event with its place in units.
pub(super) fn event(mut e: Event) -> Event {
    if let Event::MouseMotion { x, y, .. }
    | Event::MouseButtonDown { x, y, .. }
    | Event::MouseButtonUp { x, y, .. } = &mut e
    {
        for v in [x, y] {
            *v = hit_unit(*v);
        }
    }
    e
}
#[cfg(test)]
pub(crate) fn with<T>(zoom: f32, run: impl FnOnce() -> T) -> T {
    let old = ZOOM.replace(zoom);
    let result = run();
    ZOOM.set(old);
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neighbours_touch_at_every_size() {
        for percent in SIZES {
            with(percent as f32 / 100., || {
                for x in -40..200 {
                    let (a, b) = (Rect::new(x, 3, 5, 1), Rect::new(x + 5, 4, 9, 7));
                    let (a, b) = (area(a), area(b));
                    assert_eq!((a.right(), a.bottom()), (b.left(), b.top()));
                    let r = Rect::new(x, 3, 17, 29);
                    assert_eq!(units(area(r)), r);
                }
            })
        }
    }
    #[test]
    fn every_pixel_of_the_layout_strip_hits_its_drawn_unit() {
        for percent in SIZES {
            with(percent as f32 / 100., || {
                for unit in -30..350 {
                    for pixel in at(unit)..at(unit + 1) {
                        assert_eq!(hit_unit(pixel), unit, "{percent}% at {pixel}");
                    }
                }
            })
        }
    }

    #[test]
    fn clicks_hit_what_is_drawn() {
        for percent in SIZES {
            with(percent as f32 / 100., || {
                let button = Rect::new(37, 53, 31, 17);
                let shown = area(button);
                for x in 0..300 {
                    for y in [shown.top(), shown.bottom() - 1] {
                        let e = event(Event::MouseButtonUp {
                            timestamp: 0,
                            window_id: 0,
                            which: 0,
                            mouse_btn: sdl2::mouse::MouseButton::Left,
                            clicks: 1,
                            x,
                            y,
                        });
                        let Event::MouseButtonUp { x: u, y: v, .. } = e else {
                            panic!()
                        };
                        assert_eq!(button.contains_point((u, v)), shown.contains_point((x, y)));
                    }
                }
            })
        }
    }
    #[test]
    fn the_window_fits_on_the_screen() {
        assert_eq!(fitting(1.5, None), 1.5);
        assert_eq!(fitting(1.5, Some((1920, 1040))), 1.5);
        assert_eq!(fitting(3., Some((1720, 1040))), 2.);
        assert_eq!(fitting(2., Some((800, 400))), 1.);
    }
}
