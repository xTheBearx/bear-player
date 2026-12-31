//! Render local uploads and shared decoder textures on SDL's D3D11 device.
#[cfg(test)]
mod playback;
mod shared;
use super::*;
use bear_player::com::{Object, Pointer, compile, good};
use bear_player::com_call as call;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
unsafe extern "C" {
    fn SDL_RenderGetD3D11Device(renderer: *mut sys::SDL_Renderer) -> Pointer;
}
/// Slots for the planes, their sampler and the values. SDL remembers what it
/// has put into its own ones, which are lower.
const PLANES: u32 = 4;
const VALUES: u32 = 1;
/// Bytes of the corners and values.
const SIZE: u32 = 160;
fn texture_format(sample: usize) -> u32 {
    match sample {
        1 => 61,
        8 => 11,
        _ => 56,
    }
}
pub struct Device {
    shared: Option<shared::Picture>,
    planes: Vec<[Object; 2]>,
    vertex: Object,
    pixel: Object,
    values: Object,
    sampler: Object,
    raster: Object,
    context: Object,
    device: Object,
}
fn object(make: impl FnOnce(*mut Pointer) -> i32, what: &str) -> Result<Object, String> {
    let mut out = Object(null_mut());
    good(make(&mut out.0), what)?;
    if out.0.is_null() {
        return Err(format!("Direct3D returned no object to {what}"));
    }
    Ok(out)
}
#[repr(C)]
struct Mapped {
    data: *mut u8,
    row: u32,
    depth: u32,
}
fn immediate(device: Pointer) -> Result<Object, String> {
    object(
        |out| {
            // SAFETY: GetImmediateContext returns one reference, or null.
            unsafe { call!(device, 40, out => *mut Pointer; ()) };
            0
        },
        "open the immediate context",
    )
}

impl Device {
    pub fn new(c: &WindowCanvas) -> Result<Self, String> {
        let mut text = format!(
            "#define vec2 float2\n#define vec3 float3\n#define vec4 float4\n#define mix lerp\n\
             #define SAMPLE(plane, at) plane.Sample(even, at)\n\
             SamplerState even : register(s{PLANES});\n"
        );
        for (i, name) in ["plane_a", "plane_b", "plane_c"].iter().enumerate() {
            text += &format!("Texture2D {name} : register(t{});\n", PLANES as usize + i)
        }
        let corners = ["corner_a", "corner_b", "corner_c", "corner_d"];
        text += &format!("cbuffer Values : register(b{VALUES}) {{\n");
        for name in corners.iter().chain(&NAMES) {
            text += &format!("float4 {name};\n")
        }
        text += "};\n";
        let vertex = text.clone()
            + "void main(uint i : SV_VertexID, out float4 to : SV_Position,
                out float2 at : TEXCOORD0) {
                float4 v = lerp(lerp(corner_a, corner_b, i == 1),
                    lerp(corner_c, corner_d, i == 3), i > 1);
                to = float4(v.xy, 0., 1.);
                at = v.zw;
            }";
        let pixel = text
            + PROGRAM
            + "float4 main(float4 to : SV_Position, float2 at : TEXCOORD0) : SV_Target {
                return float4(shown(at), 1.);
            }";
        // SAFETY: the renderer is the one for Direct3D 11. The numbers and
        // types are those of d3d11.h.
        unsafe {
            let device = Object(SDL_RenderGetD3D11Device(c.raw()));
            let d = device.0;
            if d.is_null() {
                return Err(sdl2::get_error());
            }
            if call!(d, 37; u32) < 0xa000 {
                return Err("The card is too old for the program".into());
            }
            let context = immediate(d)?;
            let shader = |text: &str, vertex: bool| {
                let code = compile(text, if vertex { c"vs_4_0" } else { c"ps_4_0" })?;
                let bytes = call!(code.0, 3; *const c_void);
                let size = call!(code.0, 4; usize);
                object(
                    |out| {
                        if vertex {
                            call!(d, 12, bytes => *const c_void, size => usize,
                                null_mut() => Pointer, out => *mut Pointer)
                        } else {
                            call!(d, 15, bytes => *const c_void, size => usize,
                                null_mut() => Pointer, out => *mut Pointer)
                        }
                    },
                    "take the program",
                )
            };
            let (vertex, pixel) = (shader(&vertex, true)?, shader(&pixel, false)?);
            // Written by the processor for every use.
            let buffer = [SIZE, 2, 4, 0x10000, 0, 0];
            let values = object(
                |out| {
                    call!(
                        d, 3, buffer.as_ptr() => *const u32,
                        null() => *const c_void, out => *mut Pointer
                    )
                },
                "store values",
            )?;
            // Linear, without coordinates beyond the edges.
            let one = 1f32.to_bits();
            let sampler = [0x14, 3, 3, 3, 0, 1, 1, one, one, one, one, 0, 0];
            let sampler = object(
                |out| call!(d, 23, sampler.as_ptr() => *const u32, out => *mut Pointer),
                "interpolate planes",
            )?;
            // Filled, visible from both sides and without clipping.
            let raster = [3, 1, 0, 0, 0, 0, 1, 0, 0, 0];
            let raster = object(
                |out| call!(d, 22, raster.as_ptr() => *const u32, out => *mut Pointer),
                "fill",
            )?;
            Ok(Self {
                shared: None,
                planes: vec![],
                vertex,
                pixel,
                values,
                sampler,
                raster,
                context,
                device,
            })
        }
    }
    /// SDL makes a new device if the old one was lost.
    pub fn lost(&self, c: &WindowCanvas) -> bool {
        // SAFETY: as above. The new reference is given back.
        unsafe { Object(SDL_RenderGetD3D11Device(c.raw())).0 != self.device.0 }
    }
    /// Replace the content of a plane or of the values.
    fn write(&self, to: &Object, data: &[u8], line: usize) -> Result<(), String> {
        let mut mapped = Mapped {
            data: null_mut(),
            row: 0,
            depth: 0,
        };
        // SAFETY: as above. The memory has room for as many lines as were
        // asked for, which have `row` bytes each.
        unsafe {
            let result = call!(self.context.0, 14, to.0 => Pointer, 0 => u32, 4 => u32,
                0 => u32, &mut mapped => *mut Mapped);
            good(result, "open planes")?;
            for (y, data) in data.chunks_exact(line).enumerate() {
                let to = mapped.data.add(y * mapped.row as usize);
                std::ptr::copy_nonoverlapping(data.as_ptr(), to, line)
            }
            call!(self.context.0, 15, to.0 => Pointer, 0 => u32; ())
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
        let d = self.device.0;
        if !self.resume_upload(same) {
            self.planes.clear();
            for &(_, w, h) in list {
                let format = texture_format(sample);
                let form = [w as u32, h as u32, 1, 1, format, 1, 0, 2, 8, 0x10000, 0];
                // SAFETY: as above.
                let texture = object(
                    |out| unsafe {
                        call!(
                            d, 5, form.as_ptr() => *const u32,
                            null() => *const c_void, out => *mut Pointer
                        )
                    },
                    "store planes",
                )?;
                let view = object(
                    |out| unsafe {
                        call!(
                            d, 7, texture.0 => Pointer,
                            null() => *const c_void, out => *mut Pointer
                        )
                    },
                    "show planes",
                )?;
                self.planes.push([texture, view])
            }
        }
        for (&(at, w, h), [texture, _]) in list.iter().zip(&self.planes) {
            self.write(texture, &picture[at..][..w * h * sample], w * sample)?
        }
        Ok(())
    }
    pub fn draw(
        &self,
        (width, height): (u32, u32),
        corners: [[f32; 4]; 4],
        values: &[[f32; 4]; 6],
    ) -> Result<(), String> {
        let corners = corners.map(|[x, y, u, v]| {
            [
                2. * x / width as f32 - 1.,
                1. - 2. * y / height as f32,
                u,
                v,
            ]
        });
        let all: Vec<u8> = corners
            .iter()
            .chain(values)
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        self.write(&self.values, &all, all.len())?;
        let x = self.context.0;
        // SAFETY: as above. What SDL relies on is put back.
        unsafe {
            let [mut vertex, mut pixel, mut layout, mut blend, mut raster] =
                [const { Object(null_mut()) }; 5];
            let (none, zero) = (null_mut::<Pointer>(), null_mut::<u32>());
            call!(x, 76, &mut vertex.0 => *mut Pointer, none => *mut Pointer, zero => *mut u32; ());
            call!(x, 74, &mut pixel.0 => *mut Pointer, none => *mut Pointer, zero => *mut u32; ());
            call!(x, 78, &mut layout.0 => *mut Pointer; ());
            let (mut factor, mut mask) = ([0f32; 4], 0);
            call!(x, 91, &mut blend.0 => *mut Pointer, factor.as_mut_ptr() => *mut f32,
                &mut mask => *mut u32; ());
            call!(x, 94, &mut raster.0 => *mut Pointer; ());
            let (mut count, mut views) = (16, [0f32; 6 * 16]);
            call!(x, 95, &mut count => *mut u32, views.as_mut_ptr() => *mut f32; ());

            let view = [0., 0., width as f32, height as f32, 0., 1.];
            let planes = self.views()?;
            call!(x, 44, 1 => u32, view.as_ptr() => *const f32; ());
            call!(x, 43, self.raster.0 => Pointer; ());
            call!(x, 35, null_mut() => Pointer, null() => *const f32, u32::MAX => u32; ());
            call!(x, 17, null_mut() => Pointer; ());
            call!(x, 24, 5 => u32; ());
            call!(x, 11, self.vertex.0 => Pointer, none => *mut Pointer, 0 => u32; ());
            call!(x, 9, self.pixel.0 => Pointer, none => *mut Pointer, 0 => u32; ());
            call!(x, 7, VALUES => u32, 1 => u32, &self.values.0 => *const Pointer; ());
            call!(x, 16, VALUES => u32, 1 => u32, &self.values.0 => *const Pointer; ());
            call!(x, 8, PLANES => u32, 3 => u32, planes.as_ptr() => *const Pointer; ());
            call!(x, 10, PLANES => u32, 1 => u32, &self.sampler.0 => *const Pointer; ());
            call!(x, 13, 4 => u32, 0 => u32; ());
            self.unbind_shared();

            call!(x, 11, vertex.0 => Pointer, none => *mut Pointer, 0 => u32; ());
            call!(x, 9, pixel.0 => Pointer, none => *mut Pointer, 0 => u32; ());
            call!(x, 17, layout.0 => Pointer; ());
            call!(x, 35, blend.0 => Pointer, factor.as_ptr() => *const f32, mask => u32; ());
            call!(x, 43, raster.0 => Pointer; ());
            call!(x, 44, count => u32, views.as_ptr() => *const f32; ())
        }
        Ok(())
    }
}
