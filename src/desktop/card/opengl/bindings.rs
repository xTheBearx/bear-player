//! Load OpenGL functions and configure 2D textures for uploads and EGL imports.
use sdl2::sys;
use std::ffi::{c_char, c_int, c_uint, c_void};

macro_rules! functions {
    ($($name:ident: $symbol:literal ($($t:ty),*) $(-> $r:ty)?;)*) => {
        pub(super) struct Functions {
            $(pub(super) $name: unsafe extern "C" fn($($t),*) $(-> $r)?,)*
        }
        impl Functions {
            pub(super) fn load() -> Result<Self, String> {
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
pub(super) const TEXTURE_2D: c_uint = 0x0de1;
pub(super) const TEXTURE0: c_uint = 0x84c0;

pub(super) fn extension(name: &std::ffi::CStr) -> bool {
    // SAFETY: SDL made this renderer’s context current.
    let supported = unsafe { sys::SDL_GL_ExtensionSupported(name.as_ptr()) };
    supported == sys::SDL_bool::SDL_TRUE
}

impl Functions {
    pub(super) fn parameters(&self) {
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
}
