// Direct3D 9, which SDL prefers on Windows.
use super::*;
use bear_player::com::{Object, Pointer, compile, good};
use bear_player::com_call as call;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
unsafe extern "C" {
    fn SDL_RenderGetD3D9Device(renderer: *mut sys::SDL_Renderer) -> Pointer;
}
pub struct Device {
    // The planes and the program go before the device.
    textures: Vec<Object>,
    program: Object,
    device: Object,
}

fn shader_text() -> String {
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
    text
}
#[repr(C)]
struct Creation {
    adapter: u32,
    kind: u32,
    window: Pointer,
    flags: u32,
}

// Keep the root interface alive through shader creation.
fn check_formats(device: &Object) -> Result<Object, String> {
    // SAFETY: device is the renderer's live IDirect3DDevice9.
    unsafe {
        // Planes with 16 bits have to be interpolated.
        let mut root = Object(null_mut());
        good(call!(device.0, 6, &mut root.0 => *mut Pointer), "answer")?;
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

        Ok(root)
    }
}
impl Device {
    pub fn new(c: &WindowCanvas) -> Result<Self, String> {
        let text = shader_text();
        // SAFETY: the renderer is the one for Direct3D 9. The numbers and
        // types are those of d3d9.h.
        unsafe {
            let device = Object(SDL_RenderGetD3D9Device(c.raw()));
            if device.0.is_null() {
                return Err(sdl2::get_error());
            }
            let _root = check_formats(&device)?;
            let code = compile(&text, c"ps_3_0")?;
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

    fn allocate(&mut self, list: &[(usize, usize, usize)], format: u32) -> Result<(), String> {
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
        Ok(())
    }

    fn write_plane(texture: &Object, data: &[u8], line_bytes: usize) -> Result<(), String> {
        #[repr(C)]
        struct Locked {
            pitch: i32,
            bits: *mut u8,
        }
        let mut locked = Locked {
            pitch: 0,
            bits: null_mut(),
        };
        // SAFETY: load slices exactly the allocated plane, and each locked
        // row can store at least line_bytes bytes.
        unsafe {
            let result = call!(texture.0, 19,
                    0 => u32, &mut locked => *mut Locked, null() => *const c_void, 0 => u32);
            good(result, "open planes")?;
            for (y, line) in data.chunks_exact(line_bytes).enumerate() {
                let to = locked.bits.offset(y as isize * locked.pitch as isize);
                std::ptr::copy_nonoverlapping(line.as_ptr(), to, line.len())
            }
            good(call!(texture.0, 20, 0 => u32), "close planes")?
        }
        Ok(())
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
            self.allocate(list, format)?;
        }
        for (&(at, w, h), texture) in list.iter().zip(&self.textures) {
            let data = &picture[at..][..w * h * sample];
            Self::write_plane(texture, data, w * sample)?;
        }
        Ok(())
    }

    fn bind_planes(&self) {
        let d = self.device.0;
        // SAFETY: all textures belong to this device. The caller saved
        // the SDL state and restores it immediately after drawing.
        unsafe {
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
        }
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
            self.bind_planes();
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
