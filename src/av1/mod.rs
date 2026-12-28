//! AV1 low-overhead bitstream inspection and tile entropy decoding.
mod ac_tables;
mod blend;
mod compound;
mod dct;
mod directional;
mod gaussian;
mod grain;
use grain::Grain;
mod filters;
mod inter;
mod intra;
mod intrabc;
mod modes;
mod motion;
mod overlap;
mod palette;
mod partition;
mod quant;
mod quant_inter;
mod residual;
mod restoration;
mod subpel;
mod symbol;
mod tables;
mod tiles;
mod tx4;
mod warp;
pub use symbol::Symbols;

#[derive(Debug, PartialEq, Eq)]
pub struct Obu<'a> {
    pub kind: u8,
    pub temporal_id: u8,
    pub spatial_id: u8,
    pub payload: &'a [u8],
}
impl<'a> Obu<'a> {
    /// Parse a single open bitstream unit from a bounded sample, returning
    /// the remaining units. Without an explicit length the sample ends here.
    pub fn parse(mut data: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let (&h, rest) = data.split_first()?;
        if h & 0x81 != 0 {
            return None;
        }
        data = rest;
        let ext = if h & 4 != 0 {
            let (&v, tail) = data.split_first()?;
            if v & 7 != 0 {
                return None;
            }
            data = tail;
            v
        } else {
            0
        };
        let size = if h & 2 != 0 {
            let mut value = 0u64;
            for i in 0..8 {
                let (&v, tail) = data.split_first()?;
                data = tail;
                value |= ((v & 127) as u64) << (i * 7);
                if v & 128 == 0 {
                    break;
                }
                if i == 7 {
                    return None;
                }
            }
            u32::try_from(value).ok()? as usize
        } else {
            data.len()
        };
        let (payload, remaining) = data.split_at_checked(size)?;
        Some((
            Self {
                kind: h >> 3,
                temporal_id: ext >> 5,
                spatial_id: (ext >> 3) & 3,
                payload,
            },
            remaining,
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    // Native-plane checksums from FFmpeg decoding libaom key frames with
    // horizontal, vertical and two-dimensional gradients, including chroma.
    #[test]
    fn quantized_ac_samples() {
        for (packet, expected) in [
            // 16x16 blocks with Paeth, vertical, horizontal and smooth modes.
            (
                &[
                    18, 0, 10, 11, 0, 0, 0, 3, 188, 252, 249, 181, 242, 128, 128, 50, 84, 16, 0,
                    140, 128, 0, 0, 144, 0, 0, 10, 208, 126, 228, 18, 174, 147, 80, 237, 109, 12,
                    217, 54, 82, 222, 252, 149, 120, 105, 114, 36, 147, 160, 166, 55, 121, 82, 199,
                    173, 251, 209, 82, 95, 184, 217, 210, 92, 207, 125, 149, 107, 210, 115, 89,
                    162, 196, 176, 246, 160, 192, 122, 208, 88, 30, 104, 210, 214, 115, 101, 79,
                    219, 216, 129, 76, 22, 77, 184, 185, 55, 225, 129, 172, 201, 161, 61,
                ][..],
                11609026815676179529u64,
            ),
            // 16x16 blocks with Paeth, vertical, horizontal and smooth modes.
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 3, 53, 251, 230, 215, 200, 2, 50, 49, 16, 0, 140, 128,
                    8, 32, 0, 9, 2, 0, 10, 208, 126, 228, 19, 240, 158, 107, 72, 122, 77, 237, 183,
                    76, 151, 13, 222, 0, 197, 28, 222, 254, 6, 30, 227, 155, 141, 30, 152, 127, 4,
                    159, 27, 182, 131, 11, 126, 216, 173,
                ][..],
                699904422510158270u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 2, 175, 255, 155, 95, 32, 8, 50, 15, 20, 0, 44, 128, 0,
                    0, 144, 0, 0, 19, 42, 157, 71, 215, 239,
                ][..],
                18115708821640548608u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 3, 55, 255, 230, 215, 202, 2, 50, 32, 20, 0, 35, 32, 2,
                    8, 0, 2, 75, 0, 0, 15, 38, 246, 2, 80, 130, 211, 87, 254, 218, 124, 38, 139,
                    92, 244, 79, 148, 13, 240, 124, 24,
                ][..],
                6405817099208377213u64,
            ),
            (
                &[
                    18, 0, 10, 10, 64, 0, 0, 2, 175, 255, 155, 95, 44, 97, 50, 15, 16, 0, 208, 0,
                    0, 2, 128, 0, 0, 19, 176, 107, 142, 19, 64,
                ][..],
                11937064026927843520u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 2, 39, 254, 109, 124, 128, 32, 50, 17, 20, 0, 44, 128,
                    0, 0, 144, 0, 0, 2, 142, 241, 28, 115, 110, 87, 32,
                ][..],
                15449820364831793952u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 2, 175, 255, 155, 95, 40, 8, 50, 22, 20, 0, 44, 128, 0,
                    0, 146, 192, 0, 15, 38, 246, 2, 80, 130, 104, 17, 4, 186, 117, 18, 236,
                ][..],
                15665679691958882812u64,
            ),
            (
                &[
                    18, 0, 10, 10, 64, 0, 0, 2, 175, 255, 155, 95, 44, 97, 50, 22, 16, 0, 178, 0,
                    0, 2, 64, 0, 0, 10, 208, 126, 228, 18, 18, 3, 9, 190, 158, 222, 130, 32,
                ][..],
                18211942408957340864u64,
            ),
        ] {
            let mut d = Decoder::default();
            d.packet(&mut Media::default(), packet).unwrap();
            let samples = d.frames[0].as_ref().unwrap();
            assert_eq!(
                samples
                    .iter()
                    .fold(0u64, |n, &v| n.wrapping_mul(31).wrapping_add(v as u64)),
                expected
            );
        }
    }
    // libaom 12-bit 128x128 CRF 12, 25 and 50. Compare the native
    // reference samples against FFmpeg before conversion to 8-bit RGB.
    #[test]
    fn filtered_key_pictures() {
        for (packet, expected) in [
            (
                &[
                    18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 21, 16, 0, 134,
                    0, 0, 0, 128, 11, 128, 0, 226, 56, 129, 214, 66, 123, 227, 106, 119, 155, 202,
                ][..],
                10332282709355786209u64,
            ),
            (
                &[
                    18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 22, 16, 0, 140,
                    128, 2, 8, 1, 9, 0, 184, 3, 186, 29, 167, 193, 234, 185, 149, 198, 90, 3, 128,
                ][..],
                17790515502791556164u64,
            ),
            (
                &[
                    18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 20, 16, 0, 153,
                    0, 2, 8, 0, 139, 46, 184, 10, 1, 178, 169, 28, 180, 30, 66, 10, 64,
                ][..],
                7522998322765708859u64,
            ),
        ] {
            let mut d = Decoder::default();
            d.packet(&mut Media::default(), packet).unwrap();
            let samples = d.frames[0].as_ref().unwrap();
            assert_eq!(samples.len(), 128 * 128 * 3 / 2);
            assert_eq!(
                samples
                    .iter()
                    .fold(0u64, |n, &v| n.wrapping_mul(31).wrapping_add(v as u64)),
                expected
            );
        }
    }
    #[test]
    fn packet_bounds_and_layer_ids() {
        let (first, rest) = Obu::parse(&[0x12, 0, 0x36, 0x68, 0x81, 0, 5]).unwrap();
        assert_eq!(first.kind, 2);
        let (second, rest) = Obu::parse(rest).unwrap();
        assert_eq!(
            (second.kind, second.temporal_id, second.spatial_id),
            (6, 3, 1)
        );
        assert_eq!(second.payload, &[5]);
        assert!(rest.is_empty());
        assert!(Obu::parse(&[0x32, 2, 1]).is_none());
        assert!(Obu::parse(&[0x32, 128, 128, 128, 128, 128, 128, 128, 128, 0]).is_none());
    }
    #[test]
    fn protect_probability_state_and_trailing_bits() {
        let mut s = Symbols::new(&[0x80], false).unwrap();
        assert!(s.read(&mut [40000, 32768, 0]).is_none());
        let mut cdf = [16384, 32768, 0];
        assert_eq!(s.read(&mut cdf), Some(1));
        assert_eq!(cdf, [16384, 32768, 0]);
        assert!(s.finish().is_none());
        assert!(Symbols::new(&[0x80], true).unwrap().finish().is_some());
    }
}

use crate::{Media, bits::Bits};
struct Sequence {
    cdef: bool,
    restoration: bool,
    inter_intra: bool,
    dual: bool,
    masked: bool,
    joint: bool,
    grain: bool,
    warped: bool,
    ref_mvs: bool,
    integer: bool,
    display: (usize, usize),
    depth: usize,
    sb: usize,
    reduced: bool,
    width: usize,
    height: usize,
    hint: usize,
    edge: bool,
    filter: bool,
    screen: usize,
    choose_integer: bool,
    superres: bool,
    separate: bool,
}
impl Sequence {
    fn read(data: &[u8]) -> Option<Self> {
        let mut b = Bits::new(data);
        let profile = b.get(3)?;
        if !matches!(profile, 0 | 2) {
            return None;
        }
        let still = b.flag()?;
        let reduced = b.flag()?;
        if reduced {
            if !still {
                return None;
            }
            b.skip(5)?;
        } else {
            if b.flag()? {
                return None;
            }
            let delay = b.flag()?;
            for _ in 0..=b.get(5)? {
                if b.get(12)? != 0 {
                    return None;
                }
                if b.get(5)? > 7 {
                    b.skip(1)?
                }
                if delay && b.flag()? {
                    b.skip(4)?
                }
            }
        }
        let x = b.get(4)? + 1;
        let y = b.get(4)? + 1;
        let width = b.get(x)? + 1;
        let height = b.get(y)? + 1;
        let display = (width, height);
        let width = width.next_multiple_of(8);
        let height = height.next_multiple_of(8);
        if width > 4096 || height > 4096 || width * height > 4096 * 2304 {
            return None;
        }
        if !reduced && b.flag()? {
            return None;
        }
        let sb = if b.flag()? { 128 } else { 64 };
        let filter = b.flag()?;
        let edge = b.flag()?;
        let mut hint = 0;
        let (mut warped, mut ref_mvs, mut integer) = (false, false, false);
        let mut screen = 2;
        let mut choose_integer = true;
        let inter_intra = !reduced && b.flag()?;
        let mut dual = false;
        let mut joint = false;
        let mut masked = false;
        if !reduced {
            masked = b.flag()?;
            warped = b.flag()?;
            dual = b.flag()?;
            let order = b.flag()?;
            if order {
                joint = b.flag()?;
                ref_mvs = b.flag()?
            }
            if !b.flag()? {
                screen = b.get(1)?
            }
            if screen != 0 && !b.flag()? {
                choose_integer = false;
                integer = b.flag()?
            }
            if order {
                hint = b.get(3)? + 1
            }
        }
        let superres = b.flag()?;
        let cdef = b.flag()?;
        let restoration = b.flag()?;
        let high = b.flag()?;
        let depth = if profile == 2 {
            if !high || !b.flag()? {
                return None;
            }
            12
        } else if high {
            10
        } else {
            8
        };
        if b.flag()? {
            return None;
        }
        if b.flag()? {
            b.skip(16)?;
            if !matches!(b.get(8)?, 2 | 5 | 6) {
                return None;
            }
        }
        if b.flag()? {
            return None;
        }
        if profile == 2 && b.get(2)? != 3 {
            return None;
        }
        b.skip(2)?;
        let separate = b.flag()?;
        let grain = b.flag()?;
        if !b.flag()? || b.get(b.end - b.pos)? != 0 {
            return None;
        }
        Some(Self {
            inter_intra,
            dual,
            joint,
            masked,
            grain,
            warped,
            ref_mvs,
            integer,
            display,
            depth,
            sb,
            reduced,
            width,
            height,
            hint,
            edge,
            filter,
            screen,
            choose_integer,
            superres,
            cdef,
            restoration,
            separate,
        })
    }
    fn frame(
        &self,
        data: &[u8],
        groups: &[&[u8]],
        order: &mut usize,
        saved: &mut filters::Deltas,
        grain: &mut Grain,
        model: &mut Option<Box<inter::Model>>,
    ) -> Option<Vec<u16>> {
        let mut b = Bits::new(data);
        // Visible key frame, no override dimensions, no inter references.
        if !self.reduced && b.get(4)? != 1 {
            return None;
        }
        let update = !b.flag()?;
        let screen = self.screen == 1 || self.screen == 2 && b.flag()?;
        if screen && self.choose_integer {
            b.skip(1)?
        }
        if !self.reduced && b.flag()? {
            return None;
        }
        *order = b.get(self.hint)?;
        if self.superres && b.flag()? || b.flag()? {
            return None;
        }
        let intrabc = screen && b.flag()?;
        let keep = !self.reduced && update && !b.flag()?;

        let tiles = tiles::Tiles::parse(&mut b, self)?;
        let mut q = quant::Indices::read(&mut b, self.separate)?;
        if let Some(m) = model.as_deref_mut() {
            if q.lossy() && !keep {
                m.quant = Some(quant_inter::State::new(Box::new(quant::Coeff::new(
                    q, self.depth, false,
                ))))
            }
        }
        let model = if keep { model.as_deref_mut() } else { None };

        let mut select = false;
        let mut filters = filters::Filters::default();
        if q.lossy() {
            if intrabc {
                return None;
            }
            q.delta_params(&mut b)?;
            filters = filters::Filters::read(&mut b, self.cdef, Default::default())?;
            *saved = filters.saved;
            if self.restoration {
                filters.restore = restoration::Header::read(&mut b, self.sb, self.display)?;
            }
            select = b.flag()?;
        }
        let reduced_tx = b.flag()?;
        *grain = Grain::read(&mut b, self.grain, None)?;
        if !groups.is_empty() {
            if !b.flag()? || b.get(b.end - b.pos)? != 0 {
                return None;
            }
            return tiles.decode(
                self, groups, update, screen, intrabc, model, q, select, reduced_tx, filters,
            );
        }
        if b.get((8 - b.pos % 8) % 8)? != 0 {
            return None;
        }
        tiles.decode(
            self,
            &[data.get(b.pos / 8..)?],
            update,
            screen,
            intrabc,
            model,
            q,
            select,
            reduced_tx,
            filters,
        )
    }
}

#[derive(Default)]
pub(crate) struct Decoder {
    seq: Option<Sequence>,
    grains: [Grain; 8],
    frames: [Option<std::sync::Arc<Vec<u16>>>; 8],
    models: [Option<Box<inter::Model>>; 8],
    adjustments: [filters::Deltas; 8],
    transforms: [[motion::Global; 7]; 8],
    fields: [Option<std::sync::Arc<Vec<motion::Sample>>>; 8],
    order: [usize; 8],
    saved_alt: [usize; 8],
    showable: [bool; 8],
}
impl Decoder {
    fn inter_frame(
        &mut self,
        data: &[u8],
        groups: &[&[u8]],
        grain: &mut Grain,
    ) -> Option<Vec<u16>> {
        let seq = self.seq.as_ref()?;
        let mut b = Bits::new(data);
        if b.get(3)? != 1 {
            return None;
        }
        let visible = b.flag()?;
        let showable = visible || b.flag()?;
        if b.flag()? {
            return None;
        }
        let update = !b.flag()?;
        let screen = seq.screen == 1 || seq.screen == 2 && b.flag()?;
        let integer = screen
            && if seq.choose_integer {
                b.flag()?
            } else {
                seq.integer
            };
        if b.flag()? {
            return None;
        }
        let order = b.get(seq.hint)?;
        let primary = b.get(3)?;
        let refresh = b.get(8)?;
        if seq.hint > 0 && b.flag()? {
            return None;
        }
        let mut refs = [0usize; 7];
        for r in &mut refs {
            *r = b.get(3)?
        }
        if seq.superres && b.flag()? || b.flag()? {
            return None;
        }
        let precision = if integer {
            0
        } else if b.flag()? {
            3
        } else {
            2
        };
        let filter = if b.flag()? { 4 } else { b.get(2)? };
        let switchable = b.flag()?;
        let use_field = seq.ref_mvs && b.flag()?;
        let distance = refs.map(|i| {
            if seq.hint == 0 {
                return 0;
            }
            let modulus = 1i32 << seq.hint;
            (order as i32 - self.order[i] as i32 + modulus / 2).rem_euclid(modulus) - modulus / 2
        });
        let mut field = motion::Field::new(seq.width, seq.height, distance, use_field);
        if use_field {
            if self.saved_alt[refs[0]] != self.order[refs[3]]
                && let Some(source) = &self.fields[refs[0]]
            {
                field.project(source, distance[0]);
            }
            // AV1 7.9.1 projects at most two additional fields. Future
            // references move in the opposite direction in the current grid.
            let mut left = 2;
            for r in [4, 5, 6, 1] {
                if left > 0
                    && (r == 1 || distance[r] < 0)
                    && let Some(source) = &self.fields[refs[r]]
                {
                    field.project(source, distance[r]);
                    left -= 1;
                }
            }
        }
        let keep = update && !b.flag()?;
        let tiles = tiles::Tiles::parse(&mut b, seq)?;
        let mut q = quant::Indices::read(&mut b, seq.separate)?;
        if !tiles.single() {
            return None;
        }
        let mut select = false;
        let mut post = filters::Filters::default();
        if q.lossy() {
            q.delta_params(&mut b)?;
            post = filters::Filters::read(
                &mut b,
                seq.cdef,
                if primary == 7 {
                    Default::default()
                } else {
                    self.adjustments[refs[primary]]
                },
            )?;
            if seq.restoration {
                post.restore = restoration::Header::read(&mut b, seq.sb, seq.display)?;
            }
            select = b.flag()?;
        }
        let compound = b.flag()?;
        let mut skip_pair = None;
        if compound && seq.hint != 0 {
            let nearest = |low| {
                (0..7)
                    .filter(|&i| distance[i] > low)
                    .min_by_key(|&i| distance[i])
            };
            if let Some(a) = nearest(0)
                && let Some(c) = (0..7)
                    .filter(|&i| distance[i] < 0)
                    .min_by_key(|&i| -distance[i])
                    .or_else(|| nearest(distance[a]))
                && b.flag()?
            {
                skip_pair = Some([a.min(c), a.max(c)]);
            }
        }
        let warped = seq.warped && b.flag()? && !integer;
        let reduced = b.flag()?;
        let mut global = [motion::Global::default(); 7];
        for i in 0..7 {
            let prev = if primary == 7 {
                Default::default()
            } else {
                self.transforms[refs[primary]][i]
            };
            global[i] = motion::Global::read(&mut b, prev, precision == 3)?;
        }
        *grain = Grain::read(&mut b, seq.grain && showable, Some((&self.grains, &refs)))?;
        let tile = if groups.is_empty() {
            if b.get((8 - b.pos % 8) % 8)? != 0 {
                return None;
            }
            data.get(b.pos / 8..)?
        } else {
            if groups.len() != 1 || !b.flag()? || b.get(b.end - b.pos)? != 0 {
                return None;
            }
            groups[0]
        };
        let mut model = if primary == 7 {
            Box::default()
        } else {
            self.models[refs[primary]].clone()?
        };
        if q.lossy() {
            let state = model.quant.get_or_insert_with(|| {
                quant_inter::State::new(Box::new(quant::Coeff::new(q, seq.depth, reduced)))
            });
            state.coeff.configure(q, reduced);
        } else if model.quant.is_some() {
            return None;
        }
        let original = (!keep).then(|| model.clone());
        let frame = model.decode(
            tile,
            update,
            seq.width,
            seq.height,
            seq.sb,
            &mut field,
            &global,
            precision,
            filter,
            switchable,
            warped,
            &refs,
            &self.frames,
            seq.depth,
            screen,
            seq.filter,
            seq.edge,
            seq.inter_intra,
            seq.dual,
            seq.joint,
            seq.masked,
            post,
            select,
            compound,
            skip_pair,
        )?;
        let saved = std::sync::Arc::new(field.saved);
        let alt = self.order[refs[6]];
        for i in 0..8 {
            if refresh & (1 << i) != 0 {
                self.showable[i] = showable;
                self.grains[i] = grain.clone();
                self.frames[i] = Some(frame.clone());
                self.transforms[i] = global;
                self.adjustments[i] = post.saved;
                self.fields[i] = Some(saved.clone());
                self.order[i] = order;
                self.saved_alt[i] = alt;
                self.models[i] = Some(original.as_ref().unwrap_or(&model).clone());
            }
        }
        Some(if visible {
            (*frame).clone()
        } else {
            Vec::new()
        })
    }
    pub(crate) fn packet(&mut self, m: &mut Media, mut data: &[u8]) -> Option<()> {
        let mut seq = None;
        let mut header: Option<&[u8]> = None;
        let mut hidden = 0;
        let mut separate = false;
        let mut groups = vec![];
        while !data.is_empty() {
            let (obu, tail) = Obu::parse(data)?;
            data = tail;
            if obu.temporal_id != 0 || obu.spatial_id != 0 {
                return None;
            }
            // Each temporal unit can decode reference pictures before the
            // displayed picture. Only the latter consumes a playback slot.
            if matches!(obu.kind, 3 | 6)
                && let Some(previous) = header.take()
            {
                if seq.is_some()
                    || self.seq.as_ref()?.reduced
                    || previous.first()? >> 4 != 2
                    || (separate && groups.is_empty())
                    || hidden >= 32
                {
                    return None;
                }
                self.inter_frame(previous, &groups, &mut Grain::default())?;
                hidden += 1;
                groups.clear();
            }
            match obu.kind {
                1 if seq.is_none() && header.is_none() && hidden == 0 => {
                    seq = Some(Sequence::read(obu.payload)?)
                }
                2 if obu.payload.is_empty() => {}
                5 | 15 => {}
                3 | 6 if header.is_none() && (seq.is_some() || self.seq.is_some()) => {
                    header = Some(obu.payload);
                    separate = obu.kind == 3
                }
                4 if separate && groups.len() < 512 => groups.push(obu.payload),
                _ => return None,
            }
        }
        let fresh = seq.is_some();
        if fresh {
            self.seq = seq;
        }
        let seq = self.seq.as_ref()?;
        if m.w != 0 && seq.display != (m.w, m.h) {
            return None;
        }
        (m.w, m.h) = seq.display;
        m.room()?;
        let header = header?;
        let mut grain = Grain::default();
        let tag = *header.first()? >> 4;
        let mut planes = if !seq.reduced && tag >= 8 {
            // No frame IDs or decoder-model timing in supported sequences.
            let slot = (tag & 7) as usize;
            if fresh
                || !separate
                || !groups.is_empty()
                || !self.showable[slot]
                || header.len() != 1
                || header[0] & 15 != 8
            {
                return None;
            }
            grain = self.grains[slot].clone();
            self.frames[slot].as_deref()?.clone()
        } else if separate && groups.is_empty() {
            return None;
        } else if !seq.reduced && tag == 3 {
            if fresh {
                return None;
            }
            self.inter_frame(header, &groups, &mut grain)?
        } else {
            if !fresh {
                return None;
            }
            let mut order = 0;
            let mut model = Some(Box::default());
            let mut saved = Default::default();
            let frame = seq.frame(
                header, &groups, &mut order, &mut saved, &mut grain, &mut model,
            )?;
            self.showable.fill(false);
            self.grains.fill(grain.clone());
            self.order.fill(order);
            self.saved_alt.fill(order);
            self.frames.fill(Some(std::sync::Arc::new(frame.clone())));
            self.transforms.fill(Default::default());
            self.adjustments.fill(saved);
            self.fields.fill(None);
            self.models.fill(model);
            frame
        };
        let seq = self.seq.as_ref()?;
        // Coded dimensions round up to pairs of 4x4 units. Crop each plane
        // independently so odd visible sizes retain the final chroma sample.
        if seq.display != (seq.width, seq.height) {
            let mut src = 0;
            let mut dst = 0;
            for scale in [1, 2, 2] {
                let stride = seq.width / scale;
                let n = m.w.div_ceil(scale);
                for row in 0..m.h.div_ceil(scale) {
                    let start = src + row * stride;
                    planes.copy_within(start..start + n, dst);
                    dst += n;
                }
                src += stride * (seq.height / scale);
            }
            planes.truncate(dst);
        }
        grain.apply(&mut planes, m.w, m.h, seq.depth);
        let shift = seq.depth - 8;
        if shift > 0 && m.signal.custom() {
            let bytes = planes
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            m.frames.push(m.signal.rgb(&bytes, m.w, m.h, shift)?);
        } else {
            let bytes = planes
                .into_iter()
                .map(|v| (v >> shift) as u8)
                .collect::<Vec<_>>();
            m.yuv(&bytes, b"420")?;
        }
        Some(())
    }
}
