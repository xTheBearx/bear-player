// Colours that SDL cannot convert, such as high dynamic range, are converted
// by a program on the graphics card. It draws between the commands of SDL and
// leaves the state of the card as it was. Without support for it the
// processor converts, see `Playback::keep_planes`.
use super::*;
mod deep;
#[cfg(any(windows, target_os = "linux"))]
mod direct;
use bear_player::{Planes, Recipe};
use picture::Place;
use sdl2::sys;
#[cfg(windows)]
mod direct3d11;
#[cfg(windows)]
mod direct3d9;
#[cfg(not(windows))]
mod opengl;
#[cfg(not(windows))]
use opengl::Device;
/// Names of SDL for what can run the program.
#[cfg(not(windows))]
const RENDERERS: [&str; 1] = ["opengl"];
#[cfg(windows)]
const RENDERERS: [&str; 2] = ["direct3d", "direct3d11"];
/// Whichever SDL uses.
#[cfg(windows)]
enum Device {
    Nine(direct3d9::Device),
    Eleven(direct3d11::Device),
}
#[cfg(windows)]
impl Device {
    fn new(c: &WindowCanvas) -> Result<Self, String> {
        Ok(match c.info().name {
            "direct3d11" => Self::Eleven(direct3d11::Device::new(c)?),
            _ => Self::Nine(direct3d9::Device::new(c)?),
        })
    }
    fn load(
        &mut self,
        picture: &[u8],
        list: &[(usize, usize, usize)],
        sample: usize,
        same: bool,
    ) -> Result<(), String> {
        match self {
            Self::Nine(d) => d.load(picture, list, sample, same),
            Self::Eleven(d) => d.load(picture, list, sample, same),
        }
    }
    fn draw(
        &self,
        screen: (u32, u32),
        corners: [[f32; 4]; 4],
        values: &[[f32; 4]; 6],
    ) -> Result<(), String> {
        match self {
            Self::Nine(d) => d.draw(screen, corners, values),
            Self::Eleven(d) => d.draw(screen, corners, values),
        }
    }
}
/// The program for both languages: samples of three planes to a colour. It
/// does the same as `Signal::lines` and `Signal::tone`. Wine compiles no
/// branches and no `step`.
const PROGRAM: &str = "
vec3 above(vec3 x, float edge) {
    return clamp((x - edge) * 1000000., 0., 1.);
}
vec3 linear_pq(vec3 x) {
    vec3 v = pow(max(x, 0.0000001),
        vec3(0.01268331351565596, 0.01268331351565596, 0.01268331351565596));
    vec3 n = max(v - 0.8359375, 0.) / (18.8515625 - 18.6875 * v);
    return 10000. * pow(n, vec3(6.277394636015326, 6.277394636015326, 6.277394636015326));
}
vec3 linear_hlg(vec3 x) {
    vec3 low = x * x / 3.;
    vec3 high = (exp((x - 0.55991073) / 0.17883277) + 0.28466892) / 12.;
    return mix(low, high, above(x, 0.5));
}
vec3 stored(vec3 x) {
    vec3 low = 12.92 * x;
    vec3 high = 1.055 * pow(max(x, 0.0001), vec3(0.4166667, 0.4166667, 0.4166667)) - 0.055;
    return mix(low, high, above(x, 0.0031308));
}
vec3 shown(vec2 at) {
    vec2 tint = min(at * size.xy, size.zw);
    vec4 s = vec4(SAMPLE(plane_a, at).r, SAMPLE(plane_b, tint).r, SAMPLE(plane_c, tint).r, 1.);
    if (kind.w < -0.5) s.z = SAMPLE(plane_b, tint).g;
    vec3 v = clamp(vec3(dot(s, red), dot(s, green), dot(s, blue)), 0., 1.);
    if (kind.w > 0.5) v = SAMPLE(plane_a, at).rgb;
    vec3 hlg = linear_hlg(v);
    hlg *= 1000. * pow(max(dot(hlg, luma.xyz), 0.0000001), 0.2);
    vec3 light = mix(linear_pq(v), hlg, kind.y);
    vec3 near = vec3(dot(light, vec3(1.66049, -0.58764, -0.07285)),
                     dot(light, vec3(-0.12455, 1.13290, -0.00835)),
                     dot(light, vec3(-0.01815, -0.10058, 1.11873)));
    light = mix(light, near, kind.z);
    float peak = max(max(light.x, light.y), max(light.z, 0.));
    light = stored(clamp(light / (peak + 50.75), 0., 1.));
    return mix(v, light, kind.x);
}
";
/// Values of the program, in this order.
const NAMES: [&str; 6] = ["red", "green", "blue", "luma", "kind", "size"];
fn values(r: &Recipe, planes: Planes, w: usize, h: usize) -> [[f32; 4]; 6] {
    let list = planes.list(w, h);
    let (_, cw, ch) = *list.last().unwrap();
    // Colours of an odd size reach beyond the picture.
    let (x, y) = planes.factors();
    let [x, y] = [w as f32 / (x * cw) as f32, h as f32 / (y * ch) as f32];
    let [red, green, blue] = r.rows;
    let [a, b, c] = r.luma;
    let wide = r.wide as u8 as f32;
    let luma = [a, b, c, 0.];
    [
        red,
        green,
        blue,
        luma,
        [
            (r.transfer > 0.) as u8 as f32,
            (r.transfer > 1.) as u8 as f32,
            wide,
            0.,
        ],
        [x, y, 1., 1.],
    ]
}
/// The planes of a picture and how to show them.
struct Loaded {
    size: (usize, usize),
    planes: Option<Planes>,
    values: [[f32; 4]; 6],
    #[cfg(any(windows, target_os = "linux"))]
    direct: Option<bear_player::DirectFrame>,
}
pub(super) struct Card {
    device: Device,
    loaded: Option<Loaded>,
}
impl Card {
    /// Whether it is worth a try.
    pub fn likely(c: &WindowCanvas) -> bool {
        RENDERERS.contains(&c.info().name)
    }
    pub fn new(c: &WindowCanvas) -> Result<Self, String> {
        flush(c)?;
        Ok(Self {
            device: Device::new(c)?,
            loaded: None,
        })
    }
    /// Whether SDL has started anew with another device.
    pub fn lost(&self, _c: &WindowCanvas) -> bool {
        #[cfg(windows)]
        if let Device::Eleven(d) = &self.device {
            return d.lost(_c);
        }
        false
    }
    /// Take over a picture.
    pub fn load(
        &mut self,
        c: &WindowCanvas,
        picture: &[u8],
        planes: Planes,
        (w, h): (usize, usize),
    ) -> Result<(), String> {
        flush(c)?;
        let max = c.info();
        let most = max.max_texture_width.min(max.max_texture_height) as usize;
        if most > 0 && w.max(h) > most {
            return Err("The picture is too large for the card".into());
        }
        let list = planes.list(w, h);
        let same = self
            .loaded
            .as_ref()
            .is_some_and(|l| (l.size, l.planes) == ((w, h), Some(planes)));
        self.device.load(picture, &list, planes.sample(), same)?;
        self.loaded = Some(Loaded {
            size: (w, h),
            planes: Some(planes),
            values: values(&planes.recipe(), planes, w, h),
            #[cfg(any(windows, target_os = "linux"))]
            direct: None,
        });
        Ok(())
    }
    pub fn draw(&self, c: &mut WindowCanvas, place: Place, area: Rect) -> Result<(), String> {
        let Some(l) = &self.loaded else {
            return Ok(());
        };
        // SDL prepares the card for its window only when it draws itself. The
        // picture covers this.
        c.fill_rect(Rect::new(area.x(), area.y(), 1, 1))?;
        flush(c)?;
        let screen = c.output_size()?;
        // The area is counted from the corner of the viewport.
        let view = c.viewport();
        let area = Rect::new(
            view.x() + area.x(),
            view.y() + area.y(),
            area.width(),
            area.height(),
        );
        let corners = place.corners(l.size, area);
        self.device.draw(screen, corners, &l.values)
    }
}
/// Let SDL finish what it has collected.
pub(super) fn flush(c: &WindowCanvas) -> Result<(), String> {
    // SAFETY: the canvas owns a valid renderer.
    match unsafe { sys::SDL_RenderFlush(c.raw()) } {
        0 => Ok(()),
        _ => Err(sdl2::get_error()),
    }
}
