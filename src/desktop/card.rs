// Colours that SDL cannot convert, such as high dynamic range, are converted
// by a program on the graphics card. It draws between the commands of SDL and
// leaves the state of the card as it was. Without support for it the
// processor converts, see `Playback::keep_planes`.
use super::*;
use bear_player::{Planes, Recipe};
use picture::Place;
use sdl2::sys;
/// The program for both languages: samples of three planes to a colour. It
/// does the same as `Signal::lines` and `Signal::tone`. Wine compiles no
/// branches and no `step`.
const PROGRAM: &str = "
vec3 above(vec3 x, float edge) {
    return clamp((x - edge) * 1000000., 0., 1.);
}
vec3 linear_pq(vec3 x) {
    vec3 v = pow(max(x, 0.0000001), vec3(0.01268331351565596, 0.01268331351565596, 0.01268331351565596));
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
    vec3 v = clamp(vec3(dot(s, red), dot(s, green), dot(s, blue)), 0., 1.);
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
    planes: Planes,
    values: [[f32; 4]; 6],
}
pub(super) struct Card {
    device: device::Device,
    loaded: Option<Loaded>,
}
impl Card {
    /// Whether it is worth a try.
    pub fn likely(c: &WindowCanvas) -> bool {
        c.info().name == device::RENDERER
    }
    pub fn new(c: &WindowCanvas) -> Result<Self, String> {
        flush(c)?;
        Ok(Self {
            device: device::Device::new(c)?,
            loaded: None,
        })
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
            .is_some_and(|l| (l.size, l.planes) == ((w, h), planes));
        self.device.load(picture, &list, planes.sample(), same)?;
        self.loaded = Some(Loaded {
            size: (w, h),
            planes,
            values: values(&planes.recipe(), planes, w, h),
        });
        Ok(())
    }
    pub fn draw(&self, c: &WindowCanvas, place: Place, area: Rect) -> Result<(), String> {
        let Some(l) = &self.loaded else {
            return Ok(());
        };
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
fn flush(c: &WindowCanvas) -> Result<(), String> {
    // SAFETY: the canvas owns a valid renderer.
    match unsafe { sys::SDL_RenderFlush(c.raw()) } {
        0 => Ok(()),
        _ => Err(sdl2::get_error()),
    }
}
/// OpenGL 2 or later.
#[cfg(not(windows))]
mod device {
    use super::*;
    use std::ffi::{CString, c_char, c_int, c_uint, c_void};
    pub const RENDERER: &str = "opengl";
    macro_rules! functions {
        ($($name:ident: $symbol:literal ($($t:ty),*) $(-> $r:ty)?;)*) => {
            struct Functions { $($name: unsafe extern "C" fn($($t),*) $(-> $r)?,)* }
            impl Functions {
                fn load() -> Result<Self, String> {
                    $(let $name = {
                        // SAFETY: the name ends with a zero.
                        let f = unsafe { sys::SDL_GL_GetProcAddress($symbol.as_ptr()) };
                        if f.is_null() {
                            return Err(format!("{:?} is missing", $symbol))
                        }
                        // SAFETY: OpenGL defines these types.
                        unsafe {
                            std::mem::transmute::<
                                *mut c_void,
                                unsafe extern "C" fn($($t),*) $(-> $r)?,
                            >(f)
                        }
                    };)*
                    Ok(Self { $($name),* })
                }
            }
        }
    }
    functions! {
        gen_textures: c"glGenTextures"(c_int, *mut c_uint);
        delete_textures: c"glDeleteTextures"(c_int, *const c_uint);
        bind_texture: c"glBindTexture"(c_uint, c_uint);
        active_texture: c"glActiveTexture"(c_uint);
        tex_parameter: c"glTexParameteri"(c_uint, c_uint, c_int);
        tex_image: c"glTexImage2D"(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
        tex_sub_image: c"glTexSubImage2D"(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
        level: c"glGetTexLevelParameteriv"(c_uint, c_int, c_uint, *mut c_int);
        pixel_store: c"glPixelStorei"(c_uint, c_int);
        push: c"glPushAttrib"(c_uint);
        pop: c"glPopAttrib"();
        push_client: c"glPushClientAttrib"(c_uint);
        pop_client: c"glPopClientAttrib"();
        get: c"glGetIntegerv"(c_uint, *mut c_int);
        error: c"glGetError"() -> c_uint;
        disable: c"glDisable"(c_uint);
        viewport: c"glViewport"(c_int, c_int, c_int, c_int);
        begin: c"glBegin"(c_uint);
        end: c"glEnd"();
        coordinate: c"glTexCoord2f"(f32, f32);
        vertex: c"glVertex2f"(f32, f32);
        create_shader: c"glCreateShader"(c_uint) -> c_uint;
        shader_source: c"glShaderSource"(c_uint, c_int, *const *const c_char, *const c_int);
        compile: c"glCompileShader"(c_uint);
        delete_shader: c"glDeleteShader"(c_uint);
        create_program: c"glCreateProgram"() -> c_uint;
        attach: c"glAttachShader"(c_uint, c_uint);
        link: c"glLinkProgram"(c_uint);
        program: c"glGetProgramiv"(c_uint, c_uint, *mut c_int);
        delete_program: c"glDeleteProgram"(c_uint);
        use_program: c"glUseProgram"(c_uint);
        uniform: c"glGetUniformLocation"(c_uint, *const c_char) -> c_int;
        set_int: c"glUniform1i"(c_int, c_int);
        set_vector: c"glUniform4fv"(c_int, c_int, *const f32);
    }
    const TEXTURE_2D: c_uint = 0x0de1;
    const TEXTURE0: c_uint = 0x84c0;
    const RED: c_uint = 0x1903;
    pub struct Device {
        f: Functions,
        program: c_uint,
        places: [c_int; 6],
        textures: [c_uint; 3],
        count: usize,
    }
    impl Device {
        pub fn new(_: &WindowCanvas) -> Result<Self, String> {
            // Planes of one value came with these.
            // SAFETY: the renderer has made its context current.
            let known = |name: &std::ffi::CStr| unsafe {
                sys::SDL_GL_ExtensionSupported(name.as_ptr()) == sys::SDL_bool::SDL_TRUE
            };
            if !known(c"GL_ARB_texture_rg") {
                return Err("Planes are not supported".into());
            }
            let f = Functions::load()?;
            let vertex = "#version 120\nvarying vec2 at;\n\
                void main() { gl_Position = gl_Vertex; at = gl_MultiTexCoord0.xy; }";
            let mut fragment =
                String::from("#version 120\n#define SAMPLE texture2D\nvarying vec2 at;\n");
            for name in ["plane_a", "plane_b", "plane_c"] {
                fragment += &format!("uniform sampler2D {name};\n")
            }
            for name in NAMES {
                fragment += &format!("uniform vec4 {name};\n")
            }
            fragment += PROGRAM;
            fragment += "void main() { gl_FragColor = vec4(shown(at), 1.); }";
            // SAFETY: the functions belong to the current context, and all
            // pointers are valid during the calls.
            unsafe {
                while (f.error)() != 0 {}
                let program = (f.create_program)();
                for (kind, text) in [(0x8b31, vertex), (0x8b30, fragment.as_str())] {
                    let shader = (f.create_shader)(kind);
                    let text = CString::new(text).unwrap();
                    (f.shader_source)(shader, 1, &text.as_ptr(), std::ptr::null());
                    (f.compile)(shader);
                    (f.attach)(program, shader);
                    // It lives as long as the program.
                    (f.delete_shader)(shader)
                }
                (f.link)(program);
                let mut good = 0;
                (f.program)(program, 0x8b82, &mut good);
                if good == 0 || (f.error)() != 0 {
                    (f.delete_program)(program);
                    return Err("The card does not take the program".into());
                }
                let mut before = 0;
                (f.get)(0x8b8d, &mut before);
                (f.use_program)(program);
                for (i, name) in [c"plane_a", c"plane_b", c"plane_c"].iter().enumerate() {
                    (f.set_int)((f.uniform)(program, name.as_ptr()), i as c_int)
                }
                (f.use_program)(before as c_uint);
                let places = NAMES.map(|name| {
                    let name = CString::new(name).unwrap();
                    (f.uniform)(program, name.as_ptr())
                });
                let mut textures = [0; 3];
                (f.gen_textures)(3, textures.as_mut_ptr());
                Ok(Self {
                    f,
                    program,
                    places,
                    textures,
                    count: 0,
                })
            }
        }
        pub fn load(
            &mut self,
            picture: &[u8],
            list: &[(usize, usize, usize)],
            sample: usize,
            same: bool,
        ) -> Result<(), String> {
            let f = &self.f;
            let (inside, kind) = if sample == 1 {
                (0x8229, 0x1401)
            } else {
                (0x822a, 0x1403)
            };
            self.count = list.len();
            let mut good = true;
            // SAFETY: as above. The planes lie within the picture, which the
            // slices below check.
            unsafe {
                (f.push)(0x40000);
                (f.push_client)(1);
                for (name, value) in [(0xcf5, 1), (0xcf2, 0), (0xcf3, 0), (0xcf4, 0)] {
                    (f.pixel_store)(name, value)
                }
                (f.active_texture)(TEXTURE0);
                while (f.error)() != 0 {}
                for (&(at, w, h), &texture) in list.iter().zip(&self.textures) {
                    let data = picture[at..][..w * h * sample].as_ptr().cast();
                    let (w, h) = (w as c_int, h as c_int);
                    (f.bind_texture)(TEXTURE_2D, texture);
                    if same {
                        (f.tex_sub_image)(TEXTURE_2D, 0, 0, 0, w, h, RED, kind, data);
                        continue;
                    }
                    for (name, value) in [
                        (0x2800, 0x2601),
                        (0x2801, 0x2601),
                        (0x2802, 0x812f),
                        (0x2803, 0x812f),
                    ] {
                        (f.tex_parameter)(TEXTURE_2D, name, value)
                    }
                    (f.tex_image)(TEXTURE_2D, 0, inside, w, h, 0, RED, kind, data);
                    // Some cards keep fewer bits than asked for.
                    let mut bits = 0;
                    (f.level)(TEXTURE_2D, 0, 0x805c, &mut bits);
                    good &= bits as usize >= 8 * sample
                }
                good &= (f.error)() == 0;
                (f.pop_client)();
                (f.pop)()
            }
            good.then_some(())
                .ok_or("The card does not take the picture".into())
        }
        pub fn draw(
            &self,
            (width, height): (u32, u32),
            corners: [[f32; 4]; 4],
            values: &[[f32; 4]; 6],
        ) -> Result<(), String> {
            let f = &self.f;
            // SAFETY: as above.
            unsafe {
                while (f.error)() != 0 {}
                let mut before = 0;
                (f.get)(0x8b8d, &mut before);
                (f.push)(0xfffff);
                for name in [0xbe2, 0xc11, 0xb71, 0xb44, 0xbc0, 0xb90] {
                    (f.disable)(name)
                }
                (f.viewport)(0, 0, width as c_int, height as c_int);
                (f.use_program)(self.program);
                for (place, value) in self.places.iter().zip(values) {
                    (f.set_vector)(*place, 1, value.as_ptr())
                }
                for i in (0..3).rev() {
                    (f.active_texture)(TEXTURE0 + i as c_uint);
                    // Without colours their weights are zero.
                    let texture = self.textures[if i < self.count { i } else { 0 }];
                    (f.bind_texture)(TEXTURE_2D, texture)
                }
                (f.begin)(5);
                for [x, y, u, v] in corners {
                    (f.coordinate)(u, v);
                    (f.vertex)(2. * x / width as f32 - 1., 1. - 2. * y / height as f32)
                }
                (f.end)();
                (f.use_program)(before as c_uint);
                (f.pop)();
                match (f.error)() {
                    0 => Ok(()),
                    n => Err(format!("OpenGL error {n}")),
                }
            }
        }
    }
    impl Drop for Device {
        fn drop(&mut self) {
            // SAFETY: the surface that owns this goes before the renderer.
            unsafe {
                (self.f.delete_textures)(3, self.textures.as_ptr());
                (self.f.delete_program)(self.program)
            }
        }
    }
}
/// Direct3D 9, which SDL prefers on Windows.
#[cfg(windows)]
mod device {
    use super::*;
    use std::ffi::{c_char, c_void};
    use std::ptr::{null, null_mut};
    pub const RENDERER: &str = "direct3d";
    type Pointer = *mut c_void;
    unsafe extern "C" {
        fn SDL_RenderGetD3D9Device(renderer: *mut sys::SDL_Renderer) -> Pointer;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Pointer, flags: u32) -> Pointer;
        fn GetProcAddress(module: Pointer, name: *const c_char) -> Pointer;
    }
    type Compile = unsafe extern "system" fn(
        *const u8,
        usize,
        *const c_char,
        *const c_void,
        *const c_void,
        *const c_char,
        *const c_char,
        u32,
        u32,
        *mut Pointer,
        *mut Pointer,
    ) -> i32;
    /// Call a method of an interface by its number in d3d9.h.
    macro_rules! call {
        ($object:expr, $number:literal $(, $value:expr => $type:ty)* ; $result:ty) => {{
            let object: Pointer = $object;
            let table = *(object as *const *const Pointer);
            let method = std::mem::transmute::<
                Pointer,
                unsafe extern "system" fn(Pointer $(, $type)*) -> $result,
            >(*table.add($number));
            method(object $(, $value)*)
        }};
        ($object:expr, $number:literal $(, $value:expr => $type:ty)*) => {
            call!($object, $number $(, $value => $type)* ; i32)
        };
    }
    /// A counted reference.
    struct Object(Pointer);
    impl Drop for Object {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: this owns one reference. Release is number 2.
                unsafe { call!(self.0, 2; u32) };
            }
        }
    }
    fn good(result: i32, what: &str) -> Result<(), String> {
        if result < 0 {
            return Err(format!("Direct3D cannot {what} ({result:#x})"));
        }
        Ok(())
    }
    pub struct Device {
        // The planes and the program go before the device.
        textures: Vec<Object>,
        program: Object,
        device: Object,
    }
    fn compile(text: &str) -> Result<Object, String> {
        let name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
        // SAFETY: a file of the system with a documented function. The module
        // is never unloaded.
        unsafe {
            let module = LoadLibraryExW(name.as_ptr(), null_mut(), 0x800);
            if module.is_null() {
                return Err("Windows has no compiler for programs".into());
            }
            let f = GetProcAddress(module, c"D3DCompile".as_ptr());
            if f.is_null() {
                return Err("Windows has no compiler for programs".into());
            }
            let f = std::mem::transmute::<Pointer, Compile>(f);
            let (mut code, mut errors) = (Object(null_mut()), Object(null_mut()));
            let result = f(
                text.as_ptr(),
                text.len(),
                null(),
                null(),
                null(),
                c"main".as_ptr(),
                c"ps_3_0".as_ptr(),
                0,
                0,
                &mut code.0,
                &mut errors.0,
            );
            if result < 0 && !errors.0.is_null() {
                // It ends with a zero.
                let text = call!(errors.0, 3; *const c_char);
                let text = std::ffi::CStr::from_ptr(text).to_string_lossy();
                return Err(format!("Direct3D: {}", text.trim()));
            }
            good(result, "compile the program")?;
            Ok(code)
        }
    }
    impl Device {
        pub fn new(c: &WindowCanvas) -> Result<Self, String> {
            let mut text = String::from(
                "#define vec2 float2\n#define vec3 float3\n#define vec4 float4\n\
                 #define mix lerp\n#define SAMPLE tex2D\n",
            );
            for (i, name) in ["plane_a", "plane_b", "plane_c"].iter().enumerate() {
                text += &format!("sampler {name} : register(s{i});\n")
            }
            for (i, name) in NAMES.iter().enumerate() {
                text += &format!("float4 {name} : register(c{i});\n")
            }
            text += PROGRAM;
            text += "float4 main(float2 at : TEXCOORD0) : COLOR0 { return float4(shown(at), 1.); }";
            // SAFETY: the renderer is the one for Direct3D 9. The numbers and
            // types are those of d3d9.h.
            unsafe {
                let device = Object(SDL_RenderGetD3D9Device(c.raw()));
                if device.0.is_null() {
                    return Err(sdl2::get_error());
                }
                // Planes with 16 bits have to be interpolated.
                let mut root = Object(null_mut());
                good(call!(device.0, 6, &mut root.0 => *mut Pointer), "answer")?;
                #[repr(C)]
                struct Creation {
                    adapter: u32,
                    kind: u32,
                    window: Pointer,
                    flags: u32,
                }
                let mut made = Creation {
                    adapter: 0,
                    kind: 1,
                    window: null_mut(),
                    flags: 0,
                };
                good(call!(device.0, 9, &mut made => *mut Creation), "answer")?;
                for format in [50, 81] {
                    let result = call!(root.0, 10,
                        made.adapter => u32, made.kind => u32, 22 => u32,
                        0x20000 => u32, 3 => u32, format => u32);
                    good(result, "interpolate planes")?
                }
                let code = compile(&text)?;
                let mut program = Object(null_mut());
                let bytes = call!(code.0, 3; *const c_void);
                let result = call!(device.0, 106,
                    bytes => *const c_void, &mut program.0 => *mut Pointer);
                good(result, "take the program")?;
                Ok(Self {
                    textures: vec![],
                    program,
                    device,
                })
            }
        }
        pub fn load(
            &mut self,
            picture: &[u8],
            list: &[(usize, usize, usize)],
            sample: usize,
            same: bool,
        ) -> Result<(), String> {
            let format = if sample == 1 { 50 } else { 81 };
            if !same {
                self.textures.clear();
                for &(_, w, h) in list {
                    let mut texture = Object(null_mut());
                    // Managed textures outlast a reset, which SDL does when
                    // the window changes its size.
                    // SAFETY: as above.
                    let result = unsafe {
                        call!(self.device.0, 23,
                            w as u32 => u32, h as u32 => u32, 1 => u32, 0 => u32,
                            format => u32, 1 => u32,
                            &mut texture.0 => *mut Pointer, null_mut() => Pointer)
                    };
                    good(result, "store planes")?;
                    self.textures.push(texture)
                }
            }
            #[repr(C)]
            struct Locked {
                pitch: i32,
                bits: *mut u8,
            }
            for (&(at, w, h), texture) in list.iter().zip(&self.textures) {
                let data = &picture[at..][..w * h * sample];
                let mut locked = Locked {
                    pitch: 0,
                    bits: null_mut(),
                };
                // SAFETY: as above. A locked texture has `h` lines of at
                // least `w` samples.
                unsafe {
                    let result = call!(texture.0, 19,
                        0 => u32, &mut locked => *mut Locked, null() => *const c_void, 0 => u32);
                    good(result, "open planes")?;
                    for (y, line) in data.chunks_exact(w * sample).enumerate() {
                        let to = locked.bits.offset(y as isize * locked.pitch as isize);
                        std::ptr::copy_nonoverlapping(line.as_ptr(), to, line.len())
                    }
                    good(call!(texture.0, 20, 0 => u32), "close planes")?
                }
            }
            Ok(())
        }
        pub fn draw(
            &self,
            _: (u32, u32),
            corners: [[f32; 4]; 4],
            values: &[[f32; 4]; 6],
        ) -> Result<(), String> {
            // Pixels have their middle at whole numbers.
            let corners = corners.map(|[x, y, u, v]| [x - 0.5, y - 0.5, 0., 1., u, v]);
            let d = self.device.0;
            // SAFETY: as above. The block restores the state for SDL and is
            // gone before the device can be reset.
            unsafe {
                let mut state = Object(null_mut());
                let result = call!(d, 59, 1 => u32, &mut state.0 => *mut Pointer);
                good(result, "keep its state")?;
                for (name, value) in [
                    (7, 0),
                    (15, 0),
                    (22, 1),
                    (27, 0),
                    (28, 0),
                    (52, 0),
                    (174, 0),
                    (194, 0),
                ] {
                    call!(d, 57, name => u32, value => u32);
                }
                for i in 0..3 {
                    // Without colours their weights are zero.
                    let texture = self.textures.get(i).unwrap_or(&self.textures[0]);
                    call!(d, 65, i as u32 => u32, texture.0 => Pointer);
                    for (name, value) in [(1, 3), (2, 3), (5, 2), (6, 2), (7, 0), (11, 0)] {
                        call!(d, 69, i as u32 => u32, name => u32, value => u32);
                    }
                }
                call!(d, 92, null_mut() => Pointer);
                call!(d, 107, self.program.0 => Pointer);
                call!(d, 109, 0 => u32, values.as_ptr().cast() => *const f32, 6 => u32);
                call!(d, 89, 0x104 => u32);
                let result = call!(d, 83,
                    5 => u32, 2 => u32, corners.as_ptr().cast() => *const c_void, 24 => u32);
                call!(state.0, 5);
                good(result, "draw")
            }
        }
    }
}
