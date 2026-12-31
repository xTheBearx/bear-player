// OpenGL 2 or later.
use super::*;
#[cfg(target_os = "linux")]
mod dma;
use std::ffi::{CString, c_char, c_int, c_uint, c_void};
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
    tex_image: c"glTexImage2D"(
        c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void
    );
    tex_sub_image: c"glTexSubImage2D"(
        c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void
    );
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
    flush: c"glFlush"();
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
fn texture_format(sample: usize) -> (i32, u32, u32, usize) {
    match sample {
        1 => (0x8229, 0x1401, RED, 8),
        8 => (0x805b, 0x1403, 0x1908, 16), // RGBA16, unsigned short
        _ => (0x822a, 0x1403, RED, 16),
    }
}

fn extension(name: &std::ffi::CStr) -> bool {
    // SAFETY: SDL made this renderer’s context current.
    let supported = unsafe { sys::SDL_GL_ExtensionSupported(name.as_ptr()) };
    supported == sys::SDL_bool::SDL_TRUE
}

fn clear_errors(mut next: impl FnMut() -> u32) -> Result<(), String> {
    // A lost or reset device may keep reporting errors indefinitely.
    for _ in 0..16 {
        match next() {
            0 => return Ok(()),
            0x0507 => break, // GL_CONTEXT_LOST
            _ => (),
        }
    }
    Err("OpenGL context unavailable".into())
}

pub struct Device {
    f: Functions,
    program: c_uint,
    places: [c_int; 6],
    textures: [c_uint; 3],
    count: usize,
    #[cfg(target_os = "linux")]
    dma: Option<dma::Importer>,
}
impl Functions {
    fn clear_errors(&self) -> Result<(), String> {
        // SAFETY: the card's OpenGL context is current.
        clear_errors(|| unsafe { (self.error)() })
    }

    fn parameters(&self) {
        // SAFETY: a GL_TEXTURE_2D object is bound on the current context.
        unsafe {
            for (name, value) in [
                (0x2800, 0x2601),
                (0x2801, 0x2601),
                (0x2802, 0x812f),
                (0x2803, 0x812f),
            ] {
                (self.tex_parameter)(TEXTURE_2D, name, value)
            }
        }
    }

    fn enough_bits(&self, required: usize) -> bool {
        // Some cards keep fewer bits than asked for.
        let mut bits = 0;
        // SAFETY: the currently bound texture has just been allocated.
        unsafe { (self.level)(TEXTURE_2D, 0, 0x805c, &mut bits) };
        bits as usize >= required
    }

    fn link_program(&self) -> Result<c_uint, String> {
        let f = self;
        let (vertex, fragment) = shader_text();
        // SAFETY: the functions belong to the current context, and all
        // pointers are valid during the calls.
        unsafe {
            f.clear_errors()?;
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
            Ok(program)
        }
    }
    fn uniforms(&self, program: c_uint) -> [c_int; 6] {
        // SAFETY: the linked program and names belong to the active context.
        let f = self;
        unsafe {
            let mut before = 0;
            (f.get)(0x8b8d, &mut before);
            (f.use_program)(program);
            for (i, name) in [c"plane_a", c"plane_b", c"plane_c"].iter().enumerate() {
                (f.set_int)((f.uniform)(program, name.as_ptr()), i as c_int)
            }
            (f.use_program)(before as c_uint);
            NAMES.map(|name| {
                let name = CString::new(name).unwrap();
                (f.uniform)(program, name.as_ptr())
            })
        }
    }
}

fn shader_text() -> (&'static str, String) {
    let vertex = "#version 120\nvarying vec2 at;\n\
            void main() { gl_Position = gl_Vertex; at = gl_MultiTexCoord0.xy; }";
    let mut fragment = String::from("#version 120\n#define SAMPLE texture2D\nvarying vec2 at;\n");
    for name in ["plane_a", "plane_b", "plane_c"] {
        fragment += &format!("uniform sampler2D {name};\n")
    }
    for name in NAMES {
        fragment += &format!("uniform vec4 {name};\n")
    }
    fragment += PROGRAM;
    fragment += "void main() { gl_FragColor = vec4(shown(at), 1.); }";
    (vertex, fragment)
}

impl Device {
    fn bind_planes(&self) {
        let f = &self.f;
        // SAFETY: all names belong to the current context.
        unsafe {
            for i in (0..3).rev() {
                (f.active_texture)(TEXTURE0 + i as c_uint);
                // Without colours their weights are zero.
                let texture = self.textures[if i < self.count { i } else { 0 }];
                (f.bind_texture)(TEXTURE_2D, texture)
            }
        }
    }

    pub fn new(_: &WindowCanvas) -> Result<Self, String> {
        if !extension(c"GL_ARB_texture_rg") {
            return Err("Planes are not supported".into());
        }
        let f = Functions::load()?;
        let program = f.link_program()?;
        let places = f.uniforms(program);
        let mut textures = [0; 3];
        // SAFETY: gen_textures writes three names to our fixed-size array.
        unsafe { (f.gen_textures)(3, textures.as_mut_ptr()) };
        Ok(Self {
            f,
            program,
            places,
            textures,
            count: 0,
            #[cfg(target_os = "linux")]
            dma: None,
        })
    }
    pub fn load(
        &mut self,
        picture: &[u8],
        list: &[(usize, usize, usize)],
        sample: usize,
        same: bool,
    ) -> Result<(), String> {
        let f = &self.f;
        // A two-plane upload uses shared read-only storage. Always
        // redefine it before the first subsequent CPU upload.
        f.clear_errors()?;
        let same = same && self.count != 2;
        self.count = list.len();
        // SAFETY: save and restore the current context's pixel store state.
        let good = unsafe {
            (f.push)(0x40000);
            (f.push_client)(1);
            for (name, value) in [(0xcf5, 1), (0xcf2, 0), (0xcf3, 0), (0xcf4, 0)] {
                (f.pixel_store)(name, value)
            }
            (f.active_texture)(TEXTURE0);
            let good = self.upload(picture, list, sample, same);
            let error = (f.error)();
            (f.pop_client)();
            (f.pop)();
            good && error == 0
        };
        good.then_some(())
            .ok_or("The card does not take the picture".into())
    }

    fn upload(
        &self,
        picture: &[u8],
        list: &[(usize, usize, usize)],
        sample: usize,
        same: bool,
    ) -> bool {
        let f = &self.f;
        let (inside, kind, layout, required) = texture_format(sample);
        let mut good = true;
        // SAFETY: as above. The planes lie within the picture, which the
        // slices below check.
        unsafe {
            for (&(at, w, h), &texture) in list.iter().zip(&self.textures) {
                let data = picture[at..][..w * h * sample].as_ptr().cast();
                let (w, h) = (w as c_int, h as c_int);
                (f.bind_texture)(TEXTURE_2D, texture);
                let gl = TEXTURE_2D;
                if same {
                    (f.tex_sub_image)(gl, 0, 0, 0, w, h, layout, kind, data);
                    continue;
                }
                f.parameters();
                (f.tex_image)(gl, 0, inside, w, h, 0, layout, kind, data);
                good &= f.enough_bits(required)
            }
        }
        good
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
            f.clear_errors()?;
            let mut before = 0;
            (f.get)(0x8b8d, &mut before);
            (f.push)(0xfffff);
            self.draw_planes((width, height), corners, values);
            (f.use_program)(before as c_uint);
            (f.pop)();
            match (f.error)() {
                0 => Ok(()),
                n => Err(format!("OpenGL error {n}")),
            }
        }
    }

    fn draw_planes(&self, screen: (u32, u32), corners: [[f32; 4]; 4], values: &[[f32; 4]; 6]) {
        let (width, height) = screen;
        let f = &self.f;
        // SAFETY: draw saved the active context's state. All bound resources
        // stay alive until after the final draw call.
        unsafe {
            for name in [0xbe2, 0xc11, 0xb71, 0xb44, 0xbc0, 0xb90] {
                (f.disable)(name)
            }
            (f.viewport)(0, 0, width as c_int, height as c_int);
            (f.use_program)(self.program);
            for (place, value) in self.places.iter().zip(values) {
                (f.set_vector)(*place, 1, value.as_ptr())
            }
            self.bind_planes();
            (f.begin)(5);
            for [x, y, u, v] in corners {
                (f.coordinate)(u, v);
                let x = 2. * x / width as f32 - 1.;
                (f.vertex)(x, 1. - 2. * y / height as f32)
            }
            (f.end)();
            if self.count == 2 {
                // Submit reads for implicit DMA-BUF synchronization.
                (f.flush)();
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

#[test]
fn stop_draining_gl_errors_on_reset_or_persistent_failure() {
    let mut count = 0;
    assert!(
        clear_errors(|| {
            count += 1;
            0x0507
        })
        .is_err()
    );
    assert_eq!(count, 1);
    assert!(clear_errors(|| 0x0502).is_err());
    let mut errors = [0x0502, 0].into_iter();
    clear_errors(|| errors.next().unwrap()).unwrap();
}

#[test]
fn shaders_agree_on_coordinates_and_color_inputs() {
    let (vertex, fragment) = shader_text();
    for stage in [vertex, &fragment] {
        assert!(stage.contains("varying vec2 at;"));
    }
    for name in NAMES {
        assert!(fragment.contains(&format!("uniform vec4 {name};")));
    }
    for plane in ["plane_a", "plane_b", "plane_c"] {
        assert!(fragment.contains(&format!("uniform sampler2D {plane};")));
    }
}
