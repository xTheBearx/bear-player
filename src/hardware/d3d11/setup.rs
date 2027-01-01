//! Choose the Direct3D video profile, configure a decoder and bind output views.
use super::*;

type Create = unsafe extern "system" fn(
    Pointer,
    u32,
    Pointer,
    u32,
    *const u32,
    u32,
    u32,
    *mut Pointer,
    *mut u32,
    *mut Pointer,
) -> i32;

impl Card {
    /// # Safety
    /// The adapter and D3D11CreateDevice entry point must be live.
    unsafe fn create(adapter: &Object, create: Pointer) -> Option<(Object, Object)> {
        // SAFETY: the loaded system function has the documented Create signature.
        unsafe {
            let create = std::mem::transmute::<Pointer, Create>(create);
            let mut device = Object(null_mut());
            let mut context = Object(null_mut());
            const VIDEO: u32 = 0x800;
            good(create(
                adapter.0,
                0,
                null_mut(),
                VIDEO,
                null(),
                0,
                7,
                &mut device.0,
                null_mut(),
                &mut context.0,
            ))?;
            Some((device, context))
        }
    }
    pub(super) fn open(adapter: &Object) -> Option<Self> {
        let create = function("d3d11.dll", c"D3D11CreateDevice")?;
        // SAFETY: documented functions and structures.
        unsafe {
            let mut about: Adapter = std::mem::zeroed();
            good(call!(adapter.0, 10, &mut about => *mut Adapter))?;
            // Not the device that only replaces a card.
            if about.flags & 2 != 0 || about.ids[0] == 0x1414 {
                return None;
            }
            let (device, context) = Self::create(adapter, create)?;
            let video = face(&device, &VIDEO_DEVICE)?;
            let decoding = face(&context, &VIDEO_CONTEXT)?;
            // Drivers have threads of their own.
            if let Some(t) = face(&device, &THREADS) {
                call!(t.0, 5, 1 => i32; i32);
            }
            let end = about.name.iter().position(|&c| c == 0).unwrap_or(128);
            let name = String::from_utf16_lossy(&about.name[..end]);
            Some(Self {
                name: format!("Direct3D 11: {name}"),
                device,
                context,
                video,
                decoding,
                lock: Mutex::new(()),
            })
        }
    }

    fn decoder(&self, shape: &Shape, profile: Guid, format: u32, raw: u32) -> Option<Object> {
        let want = Want {
            profile,
            w: shape.w as u32,
            h: shape.h as u32,
            format,
        };

        // SAFETY: documented methods and structures.
        unsafe {
            let v = self.video.0;
            let mut n = 0;
            good(call!(v, 14, &want => *const Want, &mut n => *mut u32))?;
            let mut config: Config = std::mem::zeroed();
            let found = (0..n).any(|i| {
                call!(v, 15, &want => *const Want, i => u32, &mut config => *mut Config) >= 0
                    && config.raw == raw
                    && config.encryption[0] == OPEN
            });
            if !found {
                return None;
            }
            object(|out| {
                call!(v, 3, &want => *const Want, &config => *const Config,
                    out => *mut Pointer)
            })
        }
    }
    fn views(&self, pictures: &Object, profile: Guid, count: usize) -> Option<Vec<Object>> {
        let v = self.video.0;
        let view = |slot| {
            let want = View {
                profile,
                dimension: 1,
                slice: slot as u32,
            };

            // SAFETY: each slice index is in the output texture and View has the documented layout.
            object(|out| unsafe {
                call!(v, 7, pictures.0 => Pointer, &want => *const View,
                        out => *mut Pointer)
            })
        };
        (0..count).map(view).collect()
    }
}
fn profile(format: Format, wide: bool) -> Option<(Guid, u32, usize)> {
    Some(match (format, wide) {
        (Format::Avc, false) => (AVC, 2, 16),
        (Format::Hevc, false) => (HEVC, 1, 128),
        (Format::Hevc, true) => (HEVC10, 1, 128),
        (Format::Vp9, false) => (VP9, 1, 64),
        (Format::Vp9, true) => (VP9_10, 1, 64),
        (Format::Av1, _) => (AV1, 1, 128),
        _ => return None,
    })
}
impl Device for One {
    fn name(&self) -> String {
        self.0.name.clone()
    }
    fn make(&self, shape: &Shape, count: usize) -> Option<Box<dyn Machine>> {
        let wide = shape.depth > 8;
        let (profile, raw, unit) = profile(shape.format, wide)?;
        let format = if wide { 104 } else { 103 };
        let card = self.0.clone();
        if !card.knows(&profile, format) {
            return None;
        }
        let decoder = card.decoder(shape, profile, format, raw)?;
        let size = [shape.w, shape.h].map(|v| v.next_multiple_of(unit) as u32);
        let pictures = card.texture(size, count as u32, format, false)?;
        let views = card.views(&pictures, profile, count)?;
        let blocks = match shape.format {
            Format::Avc => (shape.w / 16 * (shape.h / 16)) as u32,
            _ => 0,
        };
        Some(Box::new(Decoder {
            decoder,
            views,
            pictures,
            size,
            format,
            blocks,
            depth: shape.depth,
            copies: Default::default(),
            shared: Default::default(),
            card,
        }))
    }
}

#[test]
fn profile_rejects_high_depth_avc_and_aligns_hevc_slices() {
    assert!(profile(Format::Avc, true).is_none());
    let (p, raw, unit) = profile(Format::Hevc, true).unwrap();
    assert!(p == HEVC10);
    assert_eq!((raw, unit), (1, 128));
}
