// VC-1, SMPTE ST 421 sections 6, 7.1, 8.1 and Annex A.
// The legacy WMV decoder shares prefix codes, but the integer transform,
// quantizers, boundary predictors and sequence syntax differ.
use super::{Bits, FROM_LEFT, FROM_TOP, SCAN, table};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Advanced {
    width: usize,
    height: usize,
    post: bool,
    counter: bool,
    pulldown: bool,
    interlace: bool,
}
// Start codes delimit independently escaped units. Do not carry a changed
// entry point across a seek until the index records its full state.
fn unit(bytes: &mut &[u8]) -> Option<(u8, Vec<u8>)> {
    let raw = bytes.strip_prefix(&[0, 0, 1])?;
    let (&kind, rest) = raw.split_first()?;
    let end = rest
        .windows(3)
        .position(|v| v == [0, 0, 1])
        .unwrap_or(rest.len());
    *bytes = &rest[end..];
    let mut out = Vec::with_capacity(end);
    let mut zeros = 0;
    for i in 0..end {
        if zeros >= 2 && rest[i] == 3 {
            if i + 1 >= end || rest[i + 1] > 3 {
                return None;
            }
            zeros = 0;
            continue;
        }
        zeros = if rest[i] == 0 { zeros + 1 } else { 0 };
        out.push(rest[i]);
    }
    Some((kind, out))
}
fn dimensions(b: &mut Bits) -> Option<(usize, usize)> {
    Some((2 + 2 * b.get(12)?, 2 + 2 * b.get(12)?))
}
impl Advanced {
    fn parse(data: &[u8]) -> Option<Self> {
        let mut b = Bits::new(data);
        if b.get(2)? != 3 || b.get(3)? > 4 || b.get(2)? != 1 {
            return None;
        }
        b.skip(8)?;
        let post = b.flag()?;
        let (width, height) = dimensions(&mut b)?;
        let pulldown = b.flag()?;
        let interlace = b.flag()?;
        let counter = b.flag()?;
        let interp = b.flag()?;
        if !b.flag()? || b.flag()? || interp {
            return None;
        }
        if b.flag()? {
            b.skip(28)?;
            if b.flag()? && b.get(4)? == 15 {
                b.skip(16)?
            }
            if b.flag()? {
                let bits = if b.flag()? { 16 } else { 12 };
                b.skip(bits)?
            }
            if b.flag()? {
                b.skip(24)?
            }
        }
        if b.flag()? {
            return None;
        } // HRD
        Some(Self {
            width,
            height,
            post,
            counter,
            pulldown,
            interlace,
        })
    }
    fn entry(self, data: &[u8], w: usize, h: usize) -> Option<Sequence> {
        let mut b = Bits::new(data);
        b.skip(2)?;
        if b.flag()? {
            return None;
        } // pan-scan
        let refdist = b.flag()?;
        let filter = b.flag()?;
        let fast_uv = b.flag()?;
        let extended = b.flag()?;
        let dquant = b.get(2)?;
        if dquant == 3 {
            return None;
        }
        let variable_transform = b.flag()?;
        let overlap = b.flag()?;
        let quantizer = b.get(2)?;
        let size = if b.flag()? {
            dimensions(&mut b)?
        } else {
            (self.width, self.height)
        };
        let extended_dmv = extended && b.flag()?;
        if size != (w, h) || w > self.width || h > self.height || b.flag()? || b.flag()? {
            return None;
        }
        Some(Sequence {
            advanced: Some(self),
            refdist,
            extended_dmv,
            filter,
            overlap,
            quantizer,
            interp: false,
            bframes: false,
            fast_uv,
            extended,
            dquant,
            variable_transform,
            range: false,
            multires: false,
        })
    }
}
// The six-bit tile VLC was checked against all 64 equivalent RAW masks
// on a 3x2 macroblock picture. Two-set-bit masks occur in numeric order.
fn tile(b: &mut Bits) -> Option<u8> {
    const PAIRS: [u8; 15] = [3, 5, 6, 9, 10, 12, 17, 18, 20, 24, 33, 34, 36, 40, 48];
    if b.flag()? {
        return Some(0);
    }
    match b.get(3)? {
        0 => PAIRS.get(b.get(4)?).copied(),
        1 => match b.get(2)? {
            3 => Some(63),
            2 => {
                let i = b.get(3)?;
                if i >= 2 {
                    Some(63 ^ (1 << (i - 2)))
                } else if i == 0 {
                    Some(63 ^ PAIRS.get(b.get(4)?)?)
                } else {
                    None
                }
            }
            v => {
                let x = ((v << 4) | b.get(4)?) as u8;
                match x.count_ones() {
                    2 => Some(x | 32),
                    3 => Some(x),
                    _ => None,
                }
            }
        },
        code => Some(1 << (code - 2)),
    }
}
fn group(b: &mut Bits, flags: &mut [bool], start: usize, step: usize, count: usize) -> Option<()> {
    if b.flag()? {
        for i in 0..count {
            flags[start + i * step] ^= b.flag()?
        }
    }
    Some(())
}
// None denotes RAW coding, which stores the flags inside macroblocks.
fn bitplane(b: &mut Bits, mw: usize, mh: usize) -> Option<Option<Vec<bool>>> {
    let invert = b.flag()?;
    let (mode, diff) = match b.get(2)? {
        0 if b.flag()? => (2, true),
        0 if b.flag()? => (3, true),
        0 => return Some(None),
        1 => (b.get(1)?, false),
        n => (n, false),
    };
    let mut flags = vec![invert && !diff; mw * mh];
    match mode {
        0 => {
            for y in 0..mh {
                group(b, &mut flags, y * mw, 1, mw)?
            }
        }
        1 => {
            for x in 0..mw {
                group(b, &mut flags, x, mw, mh)?
            }
        }
        2 => {
            let first = flags.len() % 2;
            if first == 1 {
                flags[0] ^= b.flag()?
            }
            for pair in flags[first..].chunks_exact_mut(2) {
                if b.flag()? {
                    if b.flag()? {
                        pair[0] ^= true;
                        pair[1] ^= true
                    } else {
                        pair[b.get(1)?] ^= true
                    }
                }
            }
        }
        _ => {
            let (tw, th) = if mh % 3 == 0 && mw % 3 != 0 {
                (2, 3)
            } else {
                (3, 2)
            };
            let (rx, ry) = (mw % tw, mh % th);
            for y in (ry..mh).step_by(th) {
                for x in (rx..mw).step_by(tw) {
                    let mask = tile(b)?;
                    for k in 0..6 {
                        flags[(y + k / tw) * mw + x + k % tw] ^= mask & (1 << k) != 0
                    }
                }
            }
            for x in 0..rx {
                group(b, &mut flags, x, mw, mh)?
            }
            if ry != 0 && mw > rx {
                group(b, &mut flags, rx, 1, mw - rx)?
            }
        }
    }
    if diff {
        for i in 0..flags.len() {
            let pred = if i == 0 {
                invert
            } else if i < mw {
                flags[i - 1]
            } else if i % mw == 0 {
                flags[i - mw]
            } else if flags[i - 1] == flags[i - mw] {
                flags[i - 1]
            } else {
                invert
            };
            flags[i] ^= pred;
        }
    }
    Some(Some(flags))
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sequence {
    advanced: Option<Advanced>,
    refdist: bool,
    extended_dmv: bool,
    dquant: usize,
    variable_transform: bool,
    quantizer: usize,
    interp: bool,
    bframes: bool,
    fast_uv: bool,
    extended: bool,
    range: bool,
    multires: bool,
    filter: bool,
    overlap: bool,
}
fn compensate_intensity(frame: &mut [u8], area: usize, scale: i32, shift: i32) {
    let (gain, bias) = if scale == 0 {
        (-64, 255 - 2 * shift)
    } else {
        (scale + 32, shift)
    };
    let convert = |v: i32| (v + 32) >> 6;
    let (luma, chroma) = frame.split_at_mut(area);
    for v in luma {
        *v = (convert(gain * i32::from(*v)) + bias).clamp(0, 255) as u8;
    }
    for v in chroma {
        *v = (convert(gain * (i32::from(*v) - 128)) + 128).clamp(0, 255) as u8;
    }
}
const B_SCALE: [i32; 21] = [
    128, 85, 170, 64, 192, 51, 102, 153, 204, 43, 215, 37, 74, 111, 148, 185, 222, 32, 96, 160, 224,
];
impl Sequence {
    pub(crate) fn wmv3(header: &[u8]) -> Option<Self> {
        let mut b = Bits::new(header);
        if b.get(2)? > 1 || b.get(2)? != 0 {
            return None;
        }
        b.skip(8)?;
        let filter = b.flag()?;
        if b.flag()? {
            return None;
        } // reserved
        let multires = b.flag()?;
        if !b.flag()? {
            return None;
        }
        let fast_uv = b.flag()?;
        let extended = b.flag()?;
        let dquant = b.get(2)?;
        let variable_transform = b.flag()?;
        if b.flag()? {
            return None;
        }
        let overlap = b.flag()?;
        if b.flag()? {
            return None;
        }
        let range = b.flag()?;
        let bframes = b.get(3)? != 0;
        let quantizer = b.get(2)?;
        let interp = b.flag()?;
        if !b.flag()? {
            return None;
        }
        Some(Self {
            advanced: None,
            refdist: false,
            extended_dmv: false,
            dquant,
            variable_transform,
            quantizer,
            interp,
            bframes,
            fast_uv,
            extended,
            range,
            multires,
            filter,
            overlap,
        })
    }
    pub(crate) fn wvc1(header: &[u8], w: usize, h: usize) -> Option<Self> {
        let mut bytes = if header.starts_with(&[0, 0, 1]) {
            header
        } else {
            header.get(1..)?
        };
        let (15, seq) = unit(&mut bytes)? else {
            return None;
        };
        let (14, entry) = unit(&mut bytes)? else {
            return None;
        };
        if !bytes.is_empty() {
            return None;
        }
        Advanced::parse(&seq)?.entry(&entry, w, h)
    }
    fn payload(&self, mut data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        let advanced = self.advanced?;
        while !data.is_empty() {
            let (kind, value) = unit(&mut data)?;
            match kind {
                15 if Advanced::parse(&value)? == advanced => {}
                14 if advanced.entry(&value, w, h)? == *self => {}
                13 if data.is_empty() || data == [0, 0, 1, 10] => return Some(value),
                _ => return None,
            }
        }
        None
    }
    pub(crate) fn needs_pair(self) -> bool {
        self.bframes || self.advanced.is_some()
    }
    fn advanced_type(self, data: &[u8]) -> Option<u8> {
        // A sequence header and entry point can precede the frame start code.
        let at = data.windows(4).position(|v| v == [0, 0, 1, 13])?;
        self.picture_type(*data.get(at + 4)?)
    }
    pub(crate) fn picture_type(self, byte: u8) -> Option<u8> {
        if self.advanced?.interlace {
            if byte & 0x80 != 0 {
                // FCM=10 precedes PTYPE. FCM=11 uses a field pair type.
                return if byte & 0x40 == 0 {
                    Some((byte >> 2) & 15)
                } else {
                    match (byte >> 3) & 7 {
                        0 | 1 => Some(12),
                        2 | 3 => Some(0),
                        4..=6 => Some(8),
                        7 => Some(14),
                        _ => None,
                    }
                };
            }
            Some((byte >> 3) & 15)
        } else {
            Some(byte >> 4)
        }
    }
    pub(crate) fn b_picture(self, data: &[u8]) -> bool {
        if self.advanced.is_some() {
            return matches!(self.advanced_type(data), Some(8..=11 | 14));
        }
        self.bframes
            && data
                .first()
                .is_some_and(|v| v & (48 >> (self.range as usize + self.interp as usize)) == 0)
    }
    pub(crate) fn predicted_header(self, data: &[u8]) -> bool {
        if self.advanced.is_some() {
            return matches!(self.advanced_type(data), Some(0..=7 | 15));
        }
        data.first()
            .is_some_and(|v| v & (32 >> (self.range as usize + self.interp as usize)) != 0)
    }
    // ST 421 tables 91 and 92. Even with every SKIPMB set, the B
    // picture still selects a prediction direction per macroblock.
    fn interlaced_prediction(
        &self,
        mut b: Bits,
        w: usize,
        h: usize,
        decoder: &mut super::Decoder,
        bidir: bool,
    ) -> Option<Vec<u8>> {
        let adv = self.advanced?;
        b.skip(8 * adv.counter as usize + 2 * adv.pulldown as usize)?;
        let rounding = b.flag()?;
        b.skip(1)?;
        let (q, index, half, uniform) = self.quant(&mut b)?;
        if adv.post {
            b.skip(2)?;
        }
        let fraction = if bidir {
            let code = b.get(3)?;
            let code = if code == 7 { 7 + b.get(4)? } else { code };
            *B_SCALE.get(code)?
        } else {
            0
        };
        let mut ranges = [0usize; 2];
        for (level, enabled) in ranges.iter_mut().zip([self.extended, self.extended_dmv]) {
            if enabled {
                for _ in 0..3 {
                    if !b.flag()? {
                        break;
                    }
                    *level += 1;
                }
            }
        }
        let [range, extend] = ranges;
        let four = bidir || b.flag()?;
        let intensity = if b.flag()? {
            if bidir {
                return None;
            }
            let scale = b.get(6)? as i32;
            let shift = b.get(6)? as i32;
            Some((scale, if shift >= 32 { shift - 64 } else { shift }))
        } else {
            None
        };
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        let direct = if bidir {
            bitplane(&mut b, mw, mh)?
        } else {
            None
        };
        let skip = bitplane(&mut b, mw, mh)?;
        let modebook = b.get(2)?;
        let mvbook = b.get(2)?;
        let cbpbook = b.get(3)?;
        let pair_book = b.get(2)?;
        let quad_book = if four { b.get(2)? } else { 0 };
        let quant_map = QuantMap::read(&mut b, self.dquant, q)?;
        let fixed = if self.variable_transform {
            if b.flag()? { Some(b.get(2)?) } else { None }
        } else {
            Some(0)
        };
        let selector = table(&mut b)?;
        let book = if index <= 8 && selector == 0 {
            114
        } else {
            97 + 2 * selector
        };
        let dc = 92 + 2 * b.get(1)?;
        let mut edges = [2 * mw, mw, mw].map(|n| vec![None::<Neighbor>; n * 3]);
        let mut escape = Escape::new(q, quant_map);
        escape.interlaced = true;
        let mut fields = vec![false; mw * mh];
        let mut splits = vec![[0u8; 6]; if self.filter { mw * mh } else { 0 }];
        let area = mw * mh * 256;
        if !bidir {
            if let Some((scale, shift)) = intensity {
                let frame = decoder.reference.as_mut()?;
                if frame.len() != area * 3 / 2 {
                    return None;
                }
                compensate_intensity(frame, area, scale, shift);
            }
        }
        let future = decoder.reference.as_deref()?;
        if future.len() != area * 3 / 2 {
            return None;
        }
        let mut out = future.to_vec();
        let past = if bidir {
            decoder
                .past
                .as_deref()
                .filter(|p| p.len() == future.len())?
        } else {
            future
        };
        let mut motion = [
            vec![FrameMotion::default(); mw * mh],
            vec![FrameMotion::default(); if bidir { mw * mh } else { 0 }],
        ];
        for k in 0..mw * mh {
            let skipped = match &skip {
                Some(v) => v[k],
                None => b.flag()?,
            };
            let kind = if skipped {
                2
            } else {
                inter_symbol(
                    &mut b,
                    if four && !bidir {
                        &INTER_FOUR[modebook]
                    } else {
                        &INTER_ONE[modebook]
                    },
                )?
            };
            let intra = kind == if four && !bidir { 14 } else { 8 };
            if intra {
                fields[k] = b.flag()?;
                let mask = if b.flag()? {
                    inter_symbol(&mut b, &INTER_CBP[cbpbook])?
                } else {
                    0
                };
                let ac = b.flag()?;
                let mq = quant_map.block(&mut b, q, k % mw, k / mw, mw, mh)?;
                for dir in 0..=bidir as usize {
                    motion[dir][k].intra = true;
                }
                intra_refresh(
                    &mut b,
                    &mut escape,
                    &mut edges,
                    &mut out,
                    k,
                    mw,
                    mq,
                    half && mq == q && !matches!(quant_map, QuantMap::Explicit),
                    uniform,
                    dc,
                    mask,
                    book,
                    ac,
                    fields[k],
                    None,
                )?;
                continue;
            }
            clear_neighbors(&mut edges, k, mw);
            let quad = kind >= 8;
            let two = matches!(kind,5..=7 | 11..=13);
            fields[k] = matches!(kind, 1 | 4 | 6 | 7 | 9 | 12);
            let both = bidir
                && match &direct {
                    Some(v) => v[k],
                    None => b.flag()?,
                };
            let mode = if !bidir {
                0
            } else if both {
                2
            } else if !b.flag()? {
                usize::from(fraction >= 128)
            } else if !b.flag()? {
                usize::from(fraction < 128)
            } else {
                2
            };
            let flip = two && bidir && mode != 2 && b.flag()?;
            let cbp = if matches!(kind, 2 | 7 | 10 | 13) {
                0
            } else {
                inter_symbol(&mut b, &INTER_CBP[cbpbook])?
            };
            let mask = if skipped || both || matches!(kind, 3 | 4) {
                0
            } else if quad || mode == 2 && two {
                inter_symbol(&mut b, &QUAD_MASK[quad_book])?
            } else if mode == 2 || two {
                // ST 421 tables 120-123. Forward precedes backward.
                let codes =
                    [[6, 5, 4, 7], [3, 4, 10, 11], [10, 4, 11, 3], [3, 11, 10, 4]][pair_book];
                let mut prefix = 1;
                loop {
                    if prefix >= 8 {
                        return None;
                    }
                    prefix = prefix * 2 + b.get(1)?;
                    if let Some(mask) = codes.iter().position(|&v| v == prefix) {
                        break mask;
                    }
                }
            } else {
                2 >> mode
            };
            for block in 0..if quad {
                4
            } else if two {
                2
            } else {
                1
            } {
                let field = if quad { block / 2 } else { block };
                for dir in 0..=bidir as usize {
                    let slot = if quad { block } else { field * 2 };
                    let mut mv = motion_predictor(&motion[dir], k, mw, slot, two);
                    let present = if quad {
                        mask & (8 >> block) != 0
                    } else if !two {
                        mask & (2 >> dir) != 0
                    } else if mode == 2 {
                        mask & (8 >> (field * 2 + dir)) != 0
                    } else {
                        dir == (mode ^ (field * flip as usize)) && mask & (2 >> field) != 0
                    };
                    if both {
                        let scale = fraction - 256 * dir as i32;
                        let top = decoder.colocated.get(k)?;
                        let v = if field == 1 {
                            decoder.colocated.get(k + mw * mh).unwrap_or(top)
                        } else {
                            top
                        };
                        mv = v.map(|d| (d * scale + 128) >> 8);
                    } else if present {
                        let delta = interlace_delta(&mut b, mvbook, range, extend)?;
                        for a in 0..2 {
                            let limit = 1 << (WIDTHS[range][a] - 1);
                            mv[a] = (mv[a] + delta[a] + limit).rem_euclid(2 * limit) - limit;
                        }
                    }
                    let current = &mut motion[dir][k];
                    current.field = two;
                    let count = if quad {
                        1
                    } else if two {
                        2
                    } else {
                        4
                    };
                    current.mv[slot..slot + count].fill(mv);
                }
            }
            let vectors = [
                motion[0][k].mv[0],
                if bidir { motion[1][k].mv[0] } else { [0; 2] },
            ];
            if !quad
                && !two
                && cbp == 0
                && !self.filter
                && mode != 2
                && (!bidir || mode == 1)
                && vectors[mode] == [0, 0]
            {
                continue;
            }

            for (base, size) in [(0, 16), (area, 8), (area + area / 4, 8)] {
                let stride = mw * size;
                let luma = base == 0;
                let mvs = if luma {
                    vectors
                } else {
                    vectors.map(|mv| mv.map(|v| (v + i32::from(v & 3 == 3)) >> 1))
                };
                let bounds = if luma {
                    [w, h]
                } else {
                    [w.div_ceil(2), h.div_ceil(2)]
                };
                for y in k / mw * size..(k / mw + 1) * size {
                    for x in k % mw * size..(k % mw + 1) * size {
                        if two {
                            let sample = |dir: usize| -> Option<i32> {
                                let mut mv =
                                    motion[dir][k].mv[2 * (y % 2) + x % (size) / (size / 2)];
                                if !luma {
                                    mv[0] = (mv[0] + i32::from(mv[0] & 3 == 3)) >> 1;
                                    let d = mv[1];
                                    mv[1] = (d >> 4) * 8
                                        + [0, 0, 1, 2, 4, 4, 5, 6, 2, 2, 3, 8, 6, 6, 7, 12]
                                            [(d & 15) as usize];
                                }
                                let line = y as i32 + (mv[1] >> 2);
                                let parity = (line & 1) as usize;
                                let rows = (bounds[1] + 1 - parity) / 2;
                                if rows == 0 {
                                    return None;
                                }
                                mv[1] = ((line >> 1) << 2) + (mv[1] & 3);
                                Some(interpolate(
                                    &[past, future][dir][base + stride * parity..],
                                    stride * 2,
                                    [bounds[0], rows],
                                    [x, 0],
                                    mv,
                                    rounding,
                                    luma,
                                ))
                            };
                            out[base + y * stride + x] = if mode == 2 {
                                ((sample(0)? + sample(1)? + 1) >> 1) as u8
                            } else {
                                sample(mode ^ ((y % 2) * flip as usize))? as u8
                            };
                            continue;
                        }
                        let sample = |dir: usize| {
                            interpolate_with_parity(
                                &[past, future][dir][base..],
                                stride,
                                bounds,
                                [x, y],
                                if quad {
                                    let v = motion[dir][k].mv
                                        [2 * (y % size / (size / 2)) + x % size / (size / 2)];
                                    if luma {
                                        v
                                    } else {
                                        v.map(|d| (d + i32::from(d & 3 == 3)) >> 1)
                                    }
                                } else {
                                    mvs[dir]
                                },
                                rounding,
                                luma,
                                true,
                            )
                        };
                        out[base + y * stride + x] = if mode == 2 {
                            ((sample(0) + sample(1) + 1) >> 1) as u8
                        } else {
                            sample(mode) as u8
                        };
                    }
                }
            }
            if cbp != 0 {
                let mq = quant_map.block(&mut b, q, k % mw, k / mw, mw, mh)?;
                let mut fixed = fixed;
                let mut initial = None;
                if fixed.is_none() {
                    let code = transform_code(&mut b, q, true)?;
                    initial = Some(code % 8);
                    if code >= 8 {
                        fixed = Some(SHAPE[code % 8].0);
                    }
                }
                for j in 0..6 {
                    if cbp & (32 >> j) == 0 {
                        continue;
                    }
                    let (residual, _, split) = coefficients(
                        &mut b,
                        &mut escape,
                        book,
                        mq,
                        half && q == mq && !matches!(quant_map, QuantMap::Explicit),
                        uniform,
                        true,
                        &mut initial,
                        fixed,
                    )?;
                    if self.filter {
                        splits[k][j] = split as u8;
                    }
                    let (base, size) = if j < 4 {
                        (0, 16)
                    } else {
                        (area + (j - 4) * area / 4, 8)
                    };
                    let stride = mw * size;
                    let origin = base + k / mw * size * stride + k % mw * size;
                    for (i, value) in residual.into_iter().enumerate() {
                        let y = if j >= 4 {
                            i / 8
                        } else if fields[k] {
                            2 * (i / 8) + j / 2
                        } else {
                            8 * (j / 2) + i / 8
                        };
                        let x = if j >= 4 { i % 8 } else { 8 * (j % 2) + i % 8 };
                        let px = &mut out[origin + y * stride + x];
                        *px = (i32::from(*px) + value).clamp(0, 255) as u8;
                    }
                }
            }
        }
        if self.filter {
            for (start, len, stride) in [
                (0, area, mw * 16),
                (area, area / 4, mw * 8),
                (area + area / 4, area / 4, mw * 8),
            ] {
                field_deblock(
                    &mut out[start..start + len],
                    stride,
                    q,
                    &fields,
                    &splits,
                    if start == 0 {
                        0
                    } else if start == area {
                        4
                    } else {
                        5
                    },
                );
            }
        }
        if !bidir {
            // ST 421 Fig. 149 buffers the left column for direct B prediction.
            decoder.colocated = motion[0].iter().map(|m| m.mv[0]).collect();
            if motion[0].iter().any(|m| m.mv[0] != m.mv[2]) {
                decoder.colocated.extend(motion[0].iter().map(|m| m.mv[2]));
            }
        }
        self.finish(&mut b)?;
        if bidir {
            super::Decoder::crop(&out, w, h)
        } else {
            decoder.past = decoder.reference.take();
            decoder.present(out, w, h)
        }
    }
    pub(crate) fn render(
        self,
        data: &[u8],
        w: usize,
        h: usize,
        decoder: &mut super::Decoder,
        distance: usize,
    ) -> Option<Vec<u8>> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        if !self.b_picture(data) {
            decoder.field_anchors = Default::default();
            decoder.field_distance = 0;
        }
        if self.advanced.is_some_and(|a| a.interlace)
            && data
                .windows(5)
                .find(|v| v[..4] == [0, 0, 1, 13])
                .is_some_and(|v| v[4] & 0xc0 == 0x80 && v[4] & 0x30 != 0x30)
        {
            let payload = self.payload(data, w, h)?;
            let mut bits = Bits::new(&payload);
            if bits.get(2)? == 2 {
                let bidir = bits.flag()?;
                if bidir && bits.flag()? {
                    return None;
                }
                return self.interlaced_prediction(bits, w, h, decoder, bidir);
            }
        }
        if self.advanced.is_some_and(|a| a.interlace)
            && matches!(self.advanced_type(data), Some(0 | 12))
            && let Some(pos) = data.windows(4).position(|v| v == [0, 0, 1, 12])
        {
            let (frame, refdist, anchors, adjusted) =
                self.field_pair(data, pos, w, h, Some(decoder))?;
            decoder.field_distance = refdist;
            decoder.field_anchors = anchors;
            decoder.past = adjusted.or(decoder.reference.take());
            decoder.colocated = vec![[0; 2]; w.div_ceil(16) * h.div_ceil(16)];
            return decoder.present(frame, w, h);
        }
        if self.b_picture(data) {
            let payload;
            let mut rounding = distance % 2 == 0;
            let mut b = if let Some(adv) = self.advanced {
                if adv.interlace
                    && let Some(pos) = data.windows(4).position(|v| v == [0, 0, 1, 12])
                {
                    return super::Decoder::crop(
                        &self.field_pair(data, pos, w, h, Some(decoder))?.0,
                        w,
                        h,
                    );
                }
                if self.advanced_type(data) == Some(14) {
                    return super::Decoder::crop(&self.decode(data, w, h)?, w, h);
                }
                payload = self.payload(data, w, h)?;
                let mut bits = Bits::new(&payload);
                if (adv.interlace && bits.flag()?) || bits.get(2)? != 2 {
                    return None;
                }
                bits.skip(8 * adv.counter as usize + 2 * adv.pulldown as usize)?;
                rounding = bits.flag()?;
                bits.skip(adv.interlace as usize)?;
                bits
            } else {
                let mut bits = Bits::new(data);
                bits.skip(2 + self.interp as usize)?;
                if self.range && bits.flag()? {
                    return None;
                }
                bits.skip(2)?;
                bits
            };
            let code = b.get(3)?;
            let code = if code == 7 { 7 + b.get(4)? } else { code };
            let frame = if code == 22 && self.advanced.is_none() {
                self.decode(data, w, h)?
            } else {
                self.bidirectional(b, w, h, code, decoder, rounding)?
            };
            return super::Decoder::crop(&frame, w, h);
        }
        if self.needs_pair() {
            if distance == 0 {
                decoder.past = decoder.reference.take();
            }
            decoder.colocated = vec![[0; 2]; w.div_ceil(16) * h.div_ceil(16)];
        }
        let frame = if distance == 0 {
            self.decode(data, w, h)?
        } else {
            let mut frame = decoder.reference.take()?;
            self.predicted(data, w, h, Some((&mut frame, distance, decoder)))?;
            frame
        };
        decoder.present(frame, w, h)
    }
    // A P picture whose entire skip plane is set has no residuals and
    // its motion predictors start and remain zero. Index it as an alias
    // only after checking every flag and the end of the picture.
    pub(crate) fn repeats(&self, data: &[u8], w: usize, h: usize) -> Option<()> {
        self.predicted(data, w, h, None)
    }
    // ST 421 section 8.4.5, figures 68-70. Direct motion scales the
    // collocated vector from the later anchor in quarter-sample units.
    fn bidirectional(
        &self,
        mut b: Bits,
        w: usize,
        h: usize,
        code: usize,
        decoder: &super::Decoder,
        rounding: bool,
    ) -> Option<Vec<u8>> {
        let scale = *B_SCALE.get(code)?;
        let (past, future) = (decoder.past.as_deref()?, decoder.reference.as_deref()?);
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        let area = mw * mh * 256;
        if past.len() != area * 3 / 2 || future.len() != past.len() {
            return None;
        }
        let (q, index, half, uniform) = self.quant(&mut b)?;
        if self.advanced.is_some_and(|a| a.post) {
            b.skip(2)?;
        }
        let mut range = 0;
        if self.extended {
            for _ in 0..3 {
                if !b.flag()? {
                    break;
                }
                range += 1;
            }
        }
        let cubic = b.flag()?;
        let direct = bitplane(&mut b, mw, mh)?;
        let skip = bitplane(&mut b, mw, mh)?;
        let mvbook = 115 + b.get(2)?;
        let cbpbook = 119 + b.get(2)?;
        let quant_map = QuantMap::read(&mut b, self.dquant, q)?;
        let frame_kind = if !self.variable_transform {
            Some(0)
        } else if b.flag()? {
            Some(b.get(2)?)
        } else {
            None
        };
        let selector = table(&mut b)?;
        let book = if index <= 8 && selector == 0 {
            114
        } else {
            97 + 2 * selector
        };
        let dc = 92 + 2 * b.get(1)?;
        let mut edges = [2 * mw, mw, mw].map(|cols| vec![None::<Neighbor>; 3 * cols]);
        let mut history = vec![[[0i32; 2]; 2]; mw * mh];
        let mut escape = Escape::new(q, quant_map);
        let mut out = vec![0; past.len()];
        for k in 0..mw * mh {
            let flag = |b: &mut Bits, plane: &Option<Vec<bool>>| match plane {
                Some(flags) => Some(flags[k]),
                None => b.flag(),
            };
            let both = flag(&mut b, &direct)?;
            let skipped = flag(&mut b, &skip)?;
            let first = if !skipped && !both {
                b.code(mvbook)? + 1
            } else {
                0
            };
            let intra = first % 37 == 36;
            let delta = if intra {
                [0; 2]
            } else {
                difference(&mut b, first % 37, range, !cubic)?
            };
            let mode = if intra {
                3
            } else if both {
                2
            } else if !b.flag()? {
                usize::from(scale >= 128)
            } else if !b.flag()? {
                usize::from(scale < 128)
            } else {
                2
            };
            let (x, y) = (k % mw, k / mw);
            let mut vectors = [[0; 2]; 2];
            // ST 421 section 8.4.5.6. A one-direction macroblock still
            // supplies the scaled direct vector to the other predictor.
            if !intra {
                for (a, pos, extent) in [(0, x, mw), (1, y, mh)] {
                    let v = decoder.colocated.get(k)?[a];
                    let offset = pos as i32 * 8;
                    let v = if self.advanced.is_some() {
                        v
                    } else {
                        4 * (v >> 2).clamp(-8 - offset, extent as i32 * 8 - offset) + (v & 3)
                    };
                    for i in 0..2 {
                        let product = v * (scale - 256 * i as i32);
                        let d = if cubic {
                            (product + 128) >> 8
                        } else {
                            2 * ((product + 255) >> 9)
                        };
                        vectors[i][a] =
                            d.clamp(-60 - 8 * offset, 64 * extent as i32 - 4 - 8 * offset);
                    }
                }
            }
            let mut coded = both && !skipped || intra && first >= 37;
            if !both && !intra {
                let mut diffs = [[0; 2]; 2];
                diffs[mode.min(1)] = delta;
                coded = first >= 37;
                if mode == 2 && coded {
                    let second = b.code(mvbook)? + 1;
                    diffs[0] = difference(&mut b, second % 37, range, !cubic)?;
                    coded = second >= 37;
                }
                for dir in 0..2 {
                    if mode != 2 && mode != dir {
                        continue;
                    }
                    for (axis, pos, extent) in [(0, x, mw), (1, y, mh)] {
                        let left = if x == 0 { 0 } else { history[k - 1][dir][axis] };
                        let predictor = if y == 0 {
                            left
                        } else {
                            let up = history[k - mw][dir][axis];
                            if mw == 1 {
                                up
                            } else {
                                let side = history
                                    [if x + 1 == mw { k - mw - 1 } else { k - mw + 1 }][dir][axis];
                                up.clamp(side.min(left), side.max(left))
                            }
                        };
                        let step = if self.advanced.is_some() { 64 } else { 32 };
                        let origin = pos as i32 * step;
                        let v =
                            predictor.clamp(4 - step - origin, extent as i32 * step - 4 - origin);
                        let limit = 1 << (WIDTHS[range][axis] - 1);
                        vectors[dir][axis] =
                            (v + diffs[dir][axis] + limit).rem_euclid(2 * limit) - limit;
                    }
                }
            }
            history[k] = vectors;
            let mut mq = q;
            if intra && !coded {
                mq = quant_map.block(&mut b, q, x, y, mw, mh)?;
            }
            let ac = intra && b.flag()?;
            let mask = if coded { b.code(cbpbook)? } else { 0 };
            if coded {
                mq = quant_map.block(&mut b, q, x, y, mw, mh)?;
            }
            let mut fixed = frame_kind;
            let mut initial = None;
            if !intra && mask != 0 && fixed.is_none() {
                let code = transform_code(&mut b, q, true)?;
                initial = Some(code % 8);
                if code >= 8 {
                    fixed = Some(SHAPE[code % 8].0);
                }
            }
            if !intra {
                for p in 0..3 {
                    let size = if p == 0 { 16 } else { 8 };
                    let stride = mw * size;
                    let base = [0, area, area + area / 4][p];
                    let mv: [[i32; 2]; 2] = std::array::from_fn(|i| {
                        let v = vectors[i];
                        if p == 0 {
                            v
                        } else {
                            v.map(|t| {
                                let d = (t + i32::from(t & 3 == 3)) >> 1;
                                // Match the legacy WMV3 decoder convention on the second
                                // pass of bidirectional compensation.
                                if self.fast_uv && mode == 2 && i == 1 {
                                    d.signum() * ((d.abs() + 1) & !1)
                                } else if self.fast_uv {
                                    d / 2 * 2
                                } else {
                                    d
                                }
                            })
                        }
                    });
                    for py in y * size..(y + 1) * size {
                        for px in x * size..(x + 1) * size {
                            let sample = |i: usize| {
                                interpolate(
                                    &[past, future][i][base..],
                                    stride,
                                    if self.advanced.is_none() {
                                        [stride, mh * size]
                                    } else if p == 0 {
                                        [w, h]
                                    } else {
                                        [w.div_ceil(2), h.div_ceil(2)]
                                    },
                                    [px, py],
                                    mv[i],
                                    rounding,
                                    p == 0 && cubic,
                                )
                            };
                            out[base + py * stride + px] = if mode == 2 {
                                (sample(0) + sample(1) + 1) >> 1
                            } else {
                                sample(mode)
                            } as u8;
                        }
                    }
                }
            }
            for j in 0..6 {
                let (base, stride) = if j < 4 {
                    (
                        (16 * y + 8 * (j / 2)) * mw * 16 + 16 * x + 8 * (j % 2),
                        mw * 16,
                    )
                } else {
                    (area + (j - 4) * area / 4 + 8 * y * mw * 8 + 8 * x, mw * 8)
                };
                let plane = if j < 4 { 0 } else { j - 3 };
                let start = [0, area, area + area / 4][plane];
                let col = (base - start) % stride / 8;
                let row = (base - start) / stride / 8;
                let cols = stride / 8;
                let slot = row % 3 * cols + col;
                let (residual, coded, _) = if intra {
                    let a = intra_coefficients(
                        &mut b,
                        &mut escape,
                        &mut edges[plane],
                        cols,
                        col,
                        row,
                        slot,
                        mq,
                        half && mq == q && !matches!(quant_map, QuantMap::Explicit),
                        uniform,
                        dc,
                        j,
                        mask,
                        book,
                        ac,
                    )?;
                    (inverse(a), 15, 0)
                } else {
                    edges[plane][slot] = None;
                    if mask & (32 >> j) != 0 {
                        coefficients(
                            &mut b,
                            &mut escape,
                            book,
                            mq,
                            half && mq == q && !matches!(quant_map, QuantMap::Explicit),
                            uniform,
                            self.advanced.is_some(),
                            &mut initial,
                            fixed,
                        )?
                    } else {
                        ([0; 64], 0, 0)
                    }
                };
                if coded != 0 {
                    for (i, r) in residual.into_iter().enumerate() {
                        let dst = &mut out[base + i / 8 * stride + i % 8];
                        *dst = ((if intra { 128 } else { *dst as i32 }) + r).clamp(0, 255) as u8;
                    }
                }
            }
        }
        // B pictures filter all eight-sample boundaries, as in I pictures.
        if self.filter {
            for (start, len, stride) in [
                (0, area, mw * 16),
                (area, area / 4, mw * 8),
                (area + area / 4, area / 4, mw * 8),
            ] {
                deblock(&mut out[start..start + len], stride, q, &[]);
            }
        }
        self.finish(&mut b)?;
        Some(out)
    }
    fn predicted(
        &self,
        data: &[u8],
        w: usize,
        h: usize,
        target: Option<(&mut Vec<u8>, usize, &mut super::Decoder)>,
    ) -> Option<()> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        let mut rounding = target.as_ref().is_some_and(|(_, n, _)| n % 2 == 0);
        let payload;
        let mut b = if let Some(adv) = self.advanced {
            payload = self.payload(data, w, h)?;
            let mut b = Bits::new(&payload);
            // FCM=0 selects a progressive picture in an interlaced sequence.
            if adv.interlace && b.flag()? {
                return None;
            }
            let skipped = b.flag()?;
            if skipped && b.get(3)? != 7 {
                return None;
            }
            if adv.counter {
                b.skip(8)?
            }
            if adv.pulldown {
                b.skip(2)?
            }
            if skipped {
                if let Some((frame, _, decoder)) = target {
                    decoder.past = Some(frame.clone());
                }
                return self.finish(&mut b);
            }
            rounding = b.flag()?;
            if adv.interlace {
                b.skip(1)?;
            } // UVSAMP
            b
        } else {
            let mut b = Bits::new(data);
            b.skip(2 + self.interp as usize)?;
            if self.range && b.flag()? || !b.flag()? {
                return None;
            }
            b
        };
        let (q, index, half, uniform) = self.quant(&mut b)?;
        if self.advanced.is_some_and(|a| a.post) {
            b.skip(2)?
        }
        let mut range = 0;
        if self.extended {
            for _ in 0..3 {
                if !b.flag()? {
                    break;
                }
                range += 1;
            }
        }
        if self.multires && b.get(2)? != 0 {
            return None;
        }
        let mut mode = 0;
        while mode < 4 && !b.flag()? {
            mode += 1
        }
        let intensity = if mode == 3 {
            // Even a fully skipped picture can change every pixel.
            if target.is_none() {
                return None;
            }
            mode = 0;
            while mode < 3 && !b.flag()? {
                mode += 1
            }
            if mode == 3 {
                mode = 4
            }
            let scale = b.get(6)? as i32;
            let shift = b.get(6)? as i32;
            Some((scale, if shift > 31 { shift - 64 } else { shift }))
        } else {
            None
        };
        let mixed = mode == if q <= 12 { 1 } else { 4 };
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        // Mixed-mode skipped macroblocks can still consume raw type bits.
        if mixed && target.is_none() {
            return None;
        }
        let types = if mixed {
            bitplane(&mut b, mw, mh)?
        } else {
            None
        };
        let skips = bitplane(&mut b, mw, mh)?;
        let mvbook = 115 + b.get(2)?;
        let cbpbook = 119 + b.get(2)?;
        let quant_map = QuantMap::read(&mut b, self.dquant, q)?;
        let frame_kind = if !self.variable_transform {
            Some(0)
        } else if b.flag()? {
            Some(b.get(2)?)
        } else {
            None
        };
        let selector = table(&mut b)?;
        let dc = 92 + 2 * b.get(1)?;
        if let Some((frame, _, decoder)) = target {
            let colocated = &mut decoder.colocated;
            let bilinear = mode == if q <= 12 { 4 } else { 0 };
            let halfpel = bilinear || mode == 2;
            let book = if index <= 8 && selector == 0 {
                114
            } else {
                97 + 2 * selector
            };
            let (width, height) = (mw * 16, mh * 16);
            let area = width * height;
            if frame.len() != area * 3 / 2 {
                return None;
            }
            // Remap before interpolation. The decoder owns this reference
            // exclusively until the reconstructed P picture replaces it.
            if let Some((scale, shift)) = intensity {
                compensate_intensity(frame, area, scale, shift);
            }
            let mut output = vec![0; frame.len()];
            let mut predictions =
                vec![Prediction::default(); if self.filter { frame.len() / 64 } else { 0 }];
            let mut vectors = vec![[[0i32, 0]; 4]; mw + 2];
            let mut escape = Escape::new(q, quant_map);
            // Three rows retain the top predictors while both rows of
            // the new macroblock overwrite the previous macroblock row.
            let mut history = [2 * mw, mw, mw].map(|cols| vec![None::<Neighbor>; 3 * cols]);
            let mut intra_map = vec![false; frame.len() / 64];
            let mut wide = Vec::new();
            for y in 0..mh {
                let mut diagonal = [0, 0];
                for x in 0..mw {
                    let four = match &types {
                        Some(flags) => flags[y * mw + x],
                        None if mixed => b.flag()?,
                        None => false,
                    };
                    let skip = match &skips {
                        Some(flags) => flags[y * mw + x],
                        None => b.flag()?,
                    };
                    let mut mq = q;
                    let mut pattern = if four && !skip { b.code(cbpbook)? } else { 0 };
                    let mut current = [[0i32; 2]; 4];
                    let mut local = [false; 6];
                    let mut ac = false;
                    let above = vectors[x + 1];
                    let previous = vectors[x];
                    let right = vectors[x + 2];
                    for j in 0..if four { 4 } else { 1 } {
                        let symbol = if skip || (four && pattern & (32 >> j) == 0) {
                            0
                        } else {
                            b.code(mvbook)? + 1
                        };
                        if symbol % 37 == 36 {
                            if four {
                                local[j] = true;
                                if symbol < 37 {
                                    pattern &= !(32 >> j)
                                }
                                continue;
                            }
                            local.fill(true);
                            if symbol < 37 {
                                mq = quant_map.block(&mut b, q, x, y, mw, mh)?;
                            }
                            ac = b.flag()?;
                            if symbol >= 37 {
                                pattern = b.code(cbpbook)?;
                                mq = quant_map.block(&mut b, q, x, y, mw, mh)?;
                            }
                            break;
                        }
                        let delta = difference(&mut b, symbol % 37, range, halfpel)?;
                        // Neighbours are indexed in raster order within each
                        // macroblock. For a single vector, use its top-left cell.
                        let (top, left, side) = match j {
                            0 => (
                                above[2],
                                previous[1],
                                if four {
                                    if x == 0 { above[3] } else { diagonal }
                                } else if x + 1 == mw {
                                    diagonal
                                } else {
                                    right[2]
                                },
                            ),
                            1 => (
                                above[3],
                                current[0],
                                if x + 1 == mw { above[2] } else { right[2] },
                            ),
                            2 => (current[0], previous[3], current[1]),
                            _ => (current[1], current[2], current[0]),
                        };
                        let bx = 2 * x + j % 2;
                        let by = 2 * y + j / 2;
                        let mut mv = left;
                        if by != 0 {
                            for i in 0..2 {
                                mv[i] = if mw == 1 && !four {
                                    top[i]
                                } else {
                                    top[i].clamp(left[i].min(side[i]), left[i].max(side[i]))
                                };
                            }
                        }
                        // ST 421 section 8.3.5.3.4, in quarter-pixel units.
                        let border = if four { 28 } else { 60 };
                        for (i, pos, extent) in [(0, bx, width), (1, by, height)] {
                            let origin = 32 * pos as i32;
                            mv[i] = mv[i].clamp(-border - origin, 4 * extent as i32 - 4 - origin);
                        }
                        if bx > 0
                            && by > 0
                            && [top, left]
                                .iter()
                                .any(|p| (mv[0] - p[0]).abs() + (mv[1] - p[1]).abs() > 32)
                        {
                            mv = if b.flag()? { top } else { left };
                        }
                        for i in 0..2 {
                            let limit = 1 << (WIDTHS[range][i] - 1);
                            mv[i] = (mv[i] + delta[i] + limit).rem_euclid(limit * 2) - limit;
                        }
                        if four {
                            current[j] = mv;
                            if symbol < 37 {
                                pattern &= !(32 >> j)
                            }
                        } else {
                            current.fill(mv);
                            if symbol >= 37 {
                                pattern = b.code(cbpbook)?;
                                mq = quant_map.block(&mut b, q, x, y, mw, mh)?;
                            }
                        }
                    }
                    let count = local[..4].iter().filter(|&&v| !v).count();
                    local[4] = count < 2;
                    local[5] = count < 2;
                    let mut can_predict = false;
                    let mut fixed = frame_kind;
                    let mut initial = None;
                    for (j, &intra) in local.iter().enumerate() {
                        if !intra {
                            continue;
                        }
                        let (start, bx, by, cols) = if j < 4 {
                            (0, 2 * x + j % 2, 2 * y + j / 2, 2 * mw)
                        } else {
                            ((j - 3) * mw * mh + 3 * mw * mh, x, y, mw)
                        };
                        let pos = start + by * cols + bx;
                        can_predict |=
                            (bx > 0 && intra_map[pos - 1]) || (by > 0 && intra_map[pos - cols]);
                        intra_map[pos] = true;
                    }
                    if four && (count < 4 || pattern != 0) {
                        mq = quant_map.block(&mut b, q, x, y, mw, mh)?;
                    }
                    if four && can_predict {
                        ac = b.flag()?;
                    }
                    if fixed.is_none()
                        && local
                            .iter()
                            .enumerate()
                            .any(|(j, &intra)| !intra && pattern & (32 >> j) != 0)
                    {
                        let code = transform_code(&mut b, q, true)?;
                        initial = Some(code % 8);
                        if code >= 8 {
                            fixed = Some(SHAPE[code % 8].0);
                        }
                    }
                    if count < 4 && self.overlap && q >= 9 && wide.is_empty() {
                        wide.resize(frame.len(), 0i16);
                    }
                    diagonal = above[3];
                    vectors[x + 1] = current;
                    let mask = pattern;
                    // Take the median only over inter-coded luma blocks.
                    let chroma: [i32; 2] = std::array::from_fn(|axis| {
                        if count < 2 {
                            return 0;
                        }
                        let mut a = std::array::from_fn::<_, 4, _>(|j| {
                            if local[j] { i32::MAX } else { current[j][axis] }
                        });
                        a.sort_unstable();
                        (a[(count - 1) / 2] + a[count / 2]) / 2
                    });
                    if self.needs_pair() {
                        colocated[y * mw + x] = chroma;
                    }
                    // Deblocking compares the nominal chroma vector before
                    // FASTUVMC rounds it for sample interpolation.
                    let nominal = chroma.map(|d| (d + i32::from(d & 3 == 3)) >> 1);
                    for j in 0..6 {
                        let intra = local[j];
                        let mut residual = [0; 64];
                        let mut coded = if intra { 15 } else { 0 };
                        let mut split = 0;
                        if !intra && mask & (32 >> j) != 0 {
                            (residual, coded, split) = coefficients(
                                &mut b,
                                &mut escape,
                                book,
                                mq,
                                half && mq == q && !matches!(quant_map, QuantMap::Explicit),
                                uniform,
                                self.advanced.is_some(),
                                &mut initial,
                                fixed,
                            )?;
                        }
                        let (start, stride, rows, bx, by, v) = if j < 4 {
                            (
                                0,
                                width,
                                height,
                                x * 16 + (j % 2) * 8,
                                y * 16 + (j / 2) * 8,
                                current[j],
                            )
                        } else {
                            let uv = nominal.map(|t| if self.fast_uv { t / 2 * 2 } else { t });
                            (
                                area + (j - 4) * area / 4,
                                width / 2,
                                height / 2,
                                x * 8,
                                y * 8,
                                uv,
                            )
                        };
                        if self.filter {
                            predictions[start / 64 + by / 8 * (stride / 8) + bx / 8] = Prediction {
                                vector: if j < 4 { v } else { nominal }.map(|c| c as i16),
                                coded,
                                split,
                            };
                        }
                        let cache = &mut history[if j < 4 { 0 } else { j - 3 }];
                        let cols = stride / 8;
                        let (col, row) = (bx / 8, by / 8);
                        let slot = (row % 3) * cols + col;
                        if intra {
                            let a = intra_coefficients(
                                &mut b,
                                &mut escape,
                                cache,
                                cols,
                                col,
                                row,
                                slot,
                                mq,
                                half && mq == q && !matches!(quant_map, QuantMap::Explicit),
                                uniform,
                                dc,
                                j,
                                mask,
                                book,
                                ac,
                            )?;
                            for (i, v) in inverse(a).iter().enumerate() {
                                let pos = start + (by + i / 8) * stride + bx + i % 8;
                                if wide.is_empty() {
                                    output[pos] = (v + 128).clamp(0, 255) as u8;
                                } else {
                                    wide[pos] = *v as i16;
                                }
                            }
                            continue;
                        }
                        cache[slot] = None;
                        let src = &frame[start..start + stride * rows];
                        // Advanced profile extends the coded picture edges,
                        // not the macroblock padding used by Simple and Main.
                        let bounds = if self.advanced.is_none() {
                            [stride, rows]
                        } else if j < 4 {
                            [w, h]
                        } else {
                            [w.div_ceil(2), h.div_ceil(2)]
                        };
                        // Simple/Main use a one-macroblock repeated border.
                        // Bound the integer origin, retaining the subpixel phase
                        // and the original predictor for subsequent blocks.
                        let mut v = v;
                        if self.advanced.is_none() && j < 4 && !four {
                            for (i, pos, extent) in [(0, x, width), (1, y, height)] {
                                let origin = 16 * pos as i32;
                                v[i] = 4 * (v[i] >> 2).clamp(-16 - origin, extent as i32 - origin)
                                    + (v[i] & 3);
                            }
                        }
                        for (i, r) in residual.iter().enumerate() {
                            let px = bx + i % 8;
                            let py = by + i / 8;
                            let pred = interpolate(
                                src,
                                stride,
                                bounds,
                                [px, py],
                                v,
                                rounding,
                                j < 4 && !bilinear,
                            );
                            output[start + py * stride + px] = (pred + r).clamp(0, 255) as u8;
                        }
                    }
                }
            }
            self.finish(&mut b)?;
            if !wide.is_empty() {
                for (start, len, stride) in [
                    (0, area, width),
                    (area, area / 4, width / 2),
                    (area + area / 4, area / 4, width / 2),
                ] {
                    let map = &intra_map[start / 64..(start + len) / 64];
                    overlap_edges(&mut wide[start..start + len], stride, 8, map, false);
                    for (i, v) in wide[start..start + len].iter().enumerate() {
                        if map[i / stride / 8 * (stride / 8) + (i % stride) / 8] {
                            output[start + i] = (v + 128).clamp(0, 255) as u8;
                        }
                    }
                }
            }
            if self.filter {
                for (start, len, stride) in [
                    (0, area, width),
                    (area, area / 4, width / 2),
                    (area + area / 4, area / 4, width / 2),
                ] {
                    deblock(
                        &mut output[start..start + len],
                        stride,
                        q,
                        &predictions[start / 64..(start + len) / 64],
                    );
                }
            }
            // B pictures use the same intensity-compensated past anchor as
            // this P picture. Keep its buffer after motion compensation.
            let past = std::mem::replace(frame, output);
            if self.needs_pair() {
                decoder.past = Some(past);
            }
            return Some(());
        }
        if let Some(map) = skips {
            if !map.iter().all(|f| *f) {
                return None;
            }
        } else {
            for _ in 0..mw * mh {
                if !b.flag()? {
                    return None;
                }
            }
        }
        self.finish(&mut b)
    }
    fn finish(&self, b: &mut Bits) -> Option<()> {
        if self.advanced.is_some() && !b.flag()? {
            return None;
        }
        let n = b.end - b.pos;
        (n < 8 && b.get(n)? == 0).then_some(())
    }
    fn quant(&self, b: &mut Bits) -> Option<(usize, usize, bool, bool)> {
        let index = b.get(5)?;
        if index == 0 {
            return None;
        }
        let half = index <= 8 && b.flag()?;
        let uniform = match self.quantizer {
            0 => index <= 8,
            1 => b.flag()?,
            2 => false,
            _ => true,
        };
        let q = if self.quantizer == 0 {
            [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
                21, 22, 23, 24, 25, 27, 29, 31,
            ][index]
        } else {
            index
        };
        Some((q, index, half, uniform))
    }
    pub(crate) fn decode(&self, data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        if self.advanced.is_some_and(|adv| adv.interlace) {
            if let Some(pos) = data.windows(4).position(|v| v == [0, 0, 1, 12]) {
                return Some(self.field_pair(data, pos, w, h, None)?.0);
            }
        }
        let mut interlaced = false;
        let payload;
        let b = if let Some(adv) = self.advanced {
            payload = self.payload(data, w, h)?;
            let mut b = Bits::new(&payload);
            interlaced = adv.interlace && b.flag()?;
            if interlaced && b.flag()? {
                return None;
            }
            if b.get(2)? != 3 || (b.flag()? && b.flag()?) {
                return None;
            }
            if adv.counter {
                b.skip(8)?
            }
            if adv.pulldown {
                b.skip(2)?
            }
            b.skip(1 + usize::from(adv.interlace))?; // RNDCTRL and optional UVSAMP
            b
        } else {
            let mut b = Bits::new(data);
            b.skip(2 + self.interp as usize)?;
            if self.range && b.flag()?
                || b.flag()?
                || self.bframes && !b.flag()? && b.get(7)? != 127
            {
                return None;
            }
            b.skip(7)?;
            b
        };
        self.intra_plane_set(b, w, h, interlaced)
    }
    // ST 421 tables 86 and 87. The field start code resets quantization,
    // predictor rows and coefficient escape lengths for the second field.
    fn field_pair(
        &self,
        data: &[u8],
        pos: usize,
        w: usize,
        h: usize,
        decoder: Option<&super::Decoder>,
    ) -> Option<(Vec<u8>, usize, super::FieldAnchors, Option<Vec<u8>>)> {
        let adv = self.advanced?;
        let first = self.payload(&data[..pos], w, h)?;
        let mut rest = &data[pos..];
        let (12, second) = unit(&mut rest)? else {
            return None;
        };
        if !rest.is_empty() && rest != [0, 0, 1, 10] {
            return None;
        }
        let mut b = Bits::new(&first);
        if b.get(2)? != 3 {
            return None;
        }
        let pair = b.get(3)?;
        if adv.counter {
            b.skip(8)?;
        }
        let top_first = if adv.pulldown {
            let t = b.flag()?;
            b.skip(1)?;
            t
        } else {
            true
        };
        let rounding = b.flag()?;
        b.skip(1)?;
        let mut refdist = 0;
        let mut adjusted = None;
        let mut anchors: super::FieldAnchors = Default::default();
        let mut distances = [0; 2];
        let mut fraction = 0;
        if pair >= 4 {
            let code = b.get(3)?;
            let code = if code == 7 { 7 + b.get(4)? } else { code };
            fraction = *B_SCALE.get(code)? as usize;
            let span = decoder.map_or(0, |d| d.field_distance);
            distances[0] = (span * fraction) >> 8;
            distances[1] = span.saturating_sub(distances[0] + 1);
        } else if self.refdist {
            refdist = b.get(2)?;
            if refdist == 3 {
                while b.flag()? {
                    refdist += 1;
                    if refdist > 16 {
                        return None;
                    }
                }
            }
        }
        let fh = h.div_ceil(2);
        let first = if matches!(pair, 2 | 3) {
            self.predict_field(
                b,
                w,
                fh,
                !top_first,
                rounding,
                None,
                decoder.and_then(|d| d.reference.as_deref()),
                &mut adjusted,
                refdist,
                &mut anchors[usize::from(!top_first)],
            )?
        } else if matches!(pair, 4 | 5) {
            self.b_field(
                b,
                w,
                h,
                !top_first,
                rounding,
                None,
                decoder?,
                distances,
                fraction as i32,
            )?
        } else {
            self.intra_plane_set(b, w, fh, false)?
        };
        let second = if matches!(pair, 4 | 6) {
            self.b_field(
                Bits::new(&second),
                w,
                h,
                top_first,
                rounding,
                Some(&first),
                decoder?,
                distances,
                fraction as i32,
            )?
        } else if matches!(pair, 1 | 3) {
            self.predict_field(
                Bits::new(&second),
                w,
                fh,
                top_first,
                rounding,
                Some(&first),
                decoder.and_then(|d| d.reference.as_deref()),
                &mut adjusted,
                refdist,
                &mut anchors[usize::from(top_first)],
            )?
        } else {
            self.intra_plane_set(Bits::new(&second), w, fh, false)?
        };
        let fields = [first, second];
        let width = w.next_multiple_of(16);
        let height = h.next_multiple_of(16);
        let mut output = Vec::with_capacity(width * height * 3 / 2);
        let mut start = 0;
        for factor in [1, 2, 2] {
            let stride = width / factor;
            for row in 0..height / factor {
                let idx = start + (row / 2) * stride;
                output.extend_from_slice(
                    fields[(row % 2) ^ usize::from(!top_first)].get(idx..idx + stride)?,
                );
            }
            start += stride * (fh.next_multiple_of(16) / factor);
        }
        Some((output, refdist, anchors, adjusted))
    }
    // ST 421 Tables 89, 95 and 110. Direct B fields without residuals
    // can average same-parity anchors when the future motion is zero.
    fn b_field(
        &self,
        mut b: Bits,
        w: usize,
        h: usize,
        bottom: bool,
        rounding: bool,
        paired: Option<&[u8]>,
        decoder: &super::Decoder,
        distances: [usize; 2],
        fraction: i32,
    ) -> Option<Vec<u8>> {
        let (q, index, half, uniform) = self.quant(&mut b)?;
        if self.advanced?.post {
            b.skip(2)?;
        }
        let mut ranges = [0; 2];
        for (level, enabled) in ranges.iter_mut().zip([self.extended, self.extended_dmv]) {
            if enabled {
                while *level < 3 && b.flag()? {
                    *level += 1;
                }
            }
        }
        let mut mode = 0;
        while mode < 3 && !b.flag()? {
            mode += 1;
        }
        let mixed = mode == if q <= 12 { 1 } else { 3 };
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(32));
        let forward = bitplane(&mut b, mw, mh)?;
        let mut codes = FieldCodes::read(self, &mut b, q, index, half, uniform, true, mixed)?;
        #[derive(Clone, Copy, PartialEq)]
        enum Prediction {
            Forward,
            Backward,
            Direct,
            Interpolated,
        }
        let (past, future) = (decoder.past.as_deref()?, decoder.reference.as_deref()?);
        let height = h.next_multiple_of(16);
        let size = mw * 16 * height * 3 / 2;
        if past.len() != size || future.len() != size {
            return None;
        }
        let cubic = mode != if q <= 12 { 3 } else { 0 };
        let mut field = vec![0; mw * mh * 384];
        let mut polarity = [vec![None; 4 * mw * mh], vec![None; 4 * mw * mh]];
        let mut vectors = [vec![[0; 2]; 4 * mw * mh], vec![[0; 2]; 4 * mw * mh]];
        let halfpel = !cubic || mode == 2;
        let stationary = decoder.colocated.iter().all(|v| *v == [0, 0]);
        for k in 0..mw * mh {
            let symbol = codes.symbol(&mut b)?;
            if symbol < 2 {
                codes.intra(&mut b, &mut field, k, mw, mh, symbol == 1)?;
                continue;
            }
            if let Some(edges) = codes.neighbors.as_mut() {
                clear_neighbors(edges, k, mw);
            }
            let coded = matches!(symbol, 4 | 5 | 7);
            let four = symbol >= 6;

            let f = match &forward {
                Some(flags) => flags[k],
                None => b.flag()?,
            };
            let prediction = if f {
                Prediction::Forward
            } else if four || !b.flag()? {
                Prediction::Backward
            } else if !b.flag()? {
                Prediction::Direct
            } else {
                Prediction::Interpolated
            };
            let second = prediction == Prediction::Interpolated && b.flag()?;
            let direct = prediction == Prediction::Direct;
            if direct && !stationary {
                return None;
            }
            // Each direction maintains a separate reference field and vector
            // context, even if only the other direction contributes pixels.
            let mask = if four {
                inter_symbol(&mut b, &QUAD_MASK[codes.quad?])?
            } else {
                0
            };
            for block in 0..if four { 4 } else { 1 } {
                let moving = if four {
                    mask & (8 >> block) != 0
                } else {
                    symbol & 1 != 0
                };
                let idx = 4 * k + block;

                for dir in 0..2 {
                    // ST 421 §10.4.6.1 fills an unused direction with one dominant predictor.
                    let split = four && dir == usize::from(!f);
                    if block != 0 && !split {
                        continue;
                    }
                    let end = if split { idx + 1 } else { idx + 4 };
                    let coded = if dir == 0 {
                        moving && !direct && prediction != Prediction::Backward
                    } else {
                        second || moving && prediction == Prediction::Backward
                    };
                    let (delta, flip) = if coded {
                        field_delta(&mut b, codes.mv, ranges[0], ranges[1])?
                    } else {
                        ([0; 2], false)
                    };
                    let [above, left, side] = field_candidates(k, mw, block, split);
                    let votes = [above, left, side]
                        .into_iter()
                        .flatten()
                        .filter_map(|i| polarity[dir][i])
                        .map(|v| if v { 1 } else { -1 })
                        .sum::<i32>();
                    // ST 421 Figure 126. Use the co-located field, independent of decode order.
                    let (source, source_same) = decoder.field_anchors[usize::from(bottom)]
                        .get(k)
                        .copied()
                        .unwrap_or(([0; 2], true));
                    let same = if direct {
                        source_same
                    } else {
                        (votes > 0) ^ flip
                    };
                    polarity[dir][idx..end].fill(Some(same));
                    if direct {
                        let scale = fraction - 256 * dir as i32;
                        vectors[dir][idx..end].fill(source.map(|v| {
                            if halfpel {
                                (v * scale + 255) >> 9
                            } else {
                                (v * scale + 128) >> 8
                            }
                        }));
                        continue;
                    }
                    let candidate = |i: Option<usize>| {
                        let i = i?;
                        let mut mv = vectors[dir][i];
                        if polarity[dir][i]? != same {
                            for axis in 0..2 {
                                let limit = 1 << (WIDTHS[ranges[0]][axis] - 1 - axis);
                                mv[axis] = if dir == 1 && paired.is_none() {
                                    scale_backward(mv[axis], axis, same, distances[dir], limit)
                                } else {
                                    scale_field(
                                        mv[axis],
                                        axis,
                                        same,
                                        paired.is_some(),
                                        distances[dir],
                                        limit,
                                    )
                                };
                            }
                        }
                        Some(mv)
                    };
                    let mut v = match (candidate(above), candidate(left), candidate(side)) {
                        (Some(a), c, Some(d)) => {
                            let l = c.unwrap_or_default();
                            std::array::from_fn(|i| a[i].clamp(l[i].min(d[i]), l[i].max(d[i])))
                        }
                        (None, Some(l), Some(d)) => {
                            std::array::from_fn(|i| 0i32.clamp(l[i].min(d[i]), l[i].max(d[i])))
                        }
                        (a, c, d) => a.or(c).or(d).unwrap_or_default(),
                    };
                    for axis in 0..2 {
                        let limit = 1 << (WIDTHS[ranges[0]][axis] - 1 - axis);
                        let bias = i32::from(!same && bottom && axis == 1);
                        v[axis] = (v[axis] + delta[axis] + limit - bias).rem_euclid(2 * limit)
                            - limit
                            + bias;
                    }
                    vectors[dir][idx..end].fill(v);
                }
            }
            let mut base = 0;
            let mut dest = 0;
            for factor in [1, 2, 2] {
                let side = 16 / factor;
                let stride = mw * side;
                let visible = h.div_ceil(2 * factor);
                // Use doubled strides to read the opposite parity in-place.
                // The second field predicts forward from the completed first field.
                let opposite = base + usize::from(!bottom) * stride;
                let (previous, step) = match paired {
                    Some(first) => (&first[dest..], stride),
                    None => (&past[opposite..], stride * 2),
                };
                let ahead = &future[opposite..];
                for part in 0..if four && factor == 1 { 4 } else { 1 } {
                    let extent = if four { 8 } else { side };
                    let samples = [0usize, 1].map(|dir| {
                        if four && factor == 2 {
                            field_representative(&vectors[dir], &polarity[dir], k, halfpel)
                        } else {
                            (
                                vectors[dir][4 * k + part].map(|v| v << halfpel as usize),
                                polarity[dir][4 * k + part] == Some(true),
                            )
                        }
                    });
                    let offsets = [0usize, 1].map(|dir| {
                        let mut mv = samples[dir].0;
                        if factor == 2 {
                            mv = mv.map(|v| (v + i32::from(v & 3 == 3)) >> 1);
                        }
                        if !samples[dir].1 {
                            mv[1] += if bottom { 2 } else { -2 };
                        }
                        if factor == 2 && self.fast_uv {
                            mv = mv.map(|v| v / 2 * 2);
                        }
                        mv
                    });
                    let y0 = k / mw * side + 8 * (part / 2);
                    let x0 = k % mw * side + 8 * (part % 2);
                    for row in y0..y0 + extent {
                        for x in x0..x0 + extent {
                            let sample = |dir: usize| {
                                let (src, pitch) = if samples[dir].1 {
                                    (
                                        &[past, future][dir][base + usize::from(bottom) * stride..],
                                        stride * 2,
                                    )
                                } else if dir == 0 {
                                    (previous, step)
                                } else {
                                    (ahead, stride * 2)
                                };
                                interpolate(
                                    src,
                                    pitch,
                                    [w.div_ceil(factor), visible],
                                    [x, row],
                                    offsets[dir],
                                    rounding,
                                    cubic && factor == 1,
                                )
                            };
                            let value = match prediction {
                                Prediction::Forward => sample(0),
                                Prediction::Backward => sample(1),
                                Prediction::Interpolated | Prediction::Direct => {
                                    (sample(0) + sample(1) + 1) >> 1
                                }
                            };
                            field[dest + row * stride + x] = value as u8;
                        }
                    }
                }
                base += stride * (height / factor);
                dest += stride * side * mh;
            }
            if coded {
                codes.add(&mut b, &mut field, k, mw, mh)?;
            }
        }
        self.finish(&mut b)?;
        codes.filter(&mut field, mw * 16, true);
        Some(field)
    }
    // ST 421 Table 88. REFFIELD selects the latest field (opposite
    // polarity) or the preceding same-polarity reference. The first
    // field of this picture becomes available before decoding the second.
    fn predict_field(
        &self,
        mut b: Bits,
        w: usize,
        h: usize,
        bottom: bool,
        rounding: bool,
        paired: Option<&[u8]>,
        previous: Option<&[u8]>,
        adjusted_prev: &mut Option<Vec<u8>>,
        refdist: usize,
        anchor: &mut Vec<([i32; 2], bool)>,
    ) -> Option<Vec<u8>> {
        let (q, index, half, uniform) = self.quant(&mut b)?;
        if self.advanced?.post {
            b.skip(2)?;
        }
        let two = b.flag()?;
        let selected = !two && b.flag()?;
        let mut ranges = [0; 2];
        for (level, enabled) in ranges.iter_mut().zip([self.extended, self.extended_dmv]) {
            if enabled {
                for _ in 0..3 {
                    if !b.flag()? {
                        break;
                    }
                    *level += 1;
                }
            }
        }
        let mut mode = 0;
        while mode < 4 && !b.flag()? {
            mode += 1;
        }
        let mut adjusted_pair = None;

        if mode == 3 {
            mode = 0;
            while mode < 3 && !b.flag()? {
                mode += 1;
            }
            if mode == 3 {
                mode = 4;
            }
            // Table 109. Parameters are ordered by parity, independently
            // of whether the top or bottom field is decoded first.
            let both = b.flag()?;
            let target = !both && b.flag()?;
            for parity in [false, true] {
                if !both && parity != target {
                    continue;
                }
                let gain = b.get(6)? as i32;
                let bias = (b.get(6)? as i32 + 32) % 64 - 32;
                if let Some(first) = paired.filter(|_| parity != bottom) {
                    let mut pixels = first.to_vec();
                    compensate_intensity(&mut pixels, first.len() / 3 * 2, gain, bias);
                    adjusted_pair = Some(pixels);
                } else if let Some(prev) = previous {
                    let buf = adjusted_prev.get_or_insert_with(|| prev.to_vec());
                    let mut start = 0;
                    for factor in [1, 2, 2] {
                        let stride = w.next_multiple_of(16) / factor;
                        let end = start + stride * ((h * 2).next_multiple_of(16) / factor);
                        for line in buf
                            .get_mut(start..end)?
                            .chunks_exact_mut(stride)
                            .skip(parity as usize)
                            .step_by(2)
                        {
                            compensate_intensity(
                                line,
                                if factor == 1 { stride } else { 0 },
                                gain,
                                bias,
                            );
                        }
                        start = end;
                    }
                }
            }
        }
        let paired = adjusted_pair.as_deref().or(paired);
        let previous = adjusted_prev.as_deref().or(previous);
        let mixed = mode == if q <= 12 { 1 } else { 4 };
        let cubic = mixed || mode != if q <= 12 { 4 } else { 0 };
        let mut codes = FieldCodes::read(self, &mut b, q, index, half, uniform, two, mixed)?;
        let halfpel = !cubic || mode == 2;
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        let mut vectors = vec![[0i32; 2]; 4 * mw * mh];
        let mut polarity = vec![None; 4 * mw * mh];
        anchor.resize(mw * mh, ([0; 2], true));
        let mut out = vec![0; mw * mh * 384];
        for k in 0..mw * mh {
            let symbol = codes.symbol(&mut b)?;
            if symbol < 2 {
                codes.intra(&mut b, &mut out, k, mw, mh, symbol == 1)?;
                continue;
            }
            if let Some(edges) = codes.neighbors.as_mut() {
                clear_neighbors(edges, k, mw);
            }
            let coded = matches!(symbol, 4 | 5 | 7);
            let four = symbol >= 6;
            let mask = if four {
                inter_symbol(&mut b, &QUAD_MASK[codes.quad?])?
            } else {
                0
            };
            for block in 0..if four { 4 } else { 1 } {
                let moving = if four {
                    mask & (8 >> block) != 0
                } else {
                    symbol & 1 != 0
                };
                let (delta, alternate) = if !moving {
                    ([0, 0], false)
                } else if two {
                    field_delta(&mut b, codes.mv, ranges[0], ranges[1])?
                } else {
                    (
                        interlace_delta(&mut b, codes.mv, ranges[0], ranges[1])?,
                        false,
                    )
                };
                let [above, left, side] = field_candidates(k, mw, block, four);
                let same = if two {
                    let votes = [above, left, side]
                        .into_iter()
                        .flatten()
                        .filter_map(|i| polarity[i])
                        .map(|same| if same { 1 } else { -1 })
                        .sum::<i32>();
                    (votes > 0) ^ alternate
                } else {
                    selected
                };

                let candidate = |idx: Option<usize>| {
                    let i = idx?;
                    let mut v = vectors[i];
                    if polarity[i]? != same {
                        for axis in 0..2 {
                            let limit = 1 << (WIDTHS[ranges[0]][axis] - 1 - axis);
                            v[axis] =
                                scale_field(v[axis], axis, same, paired.is_some(), refdist, limit);
                        }
                    }
                    Some(v)
                };
                let (a, c, d) = (candidate(above), candidate(left), candidate(side));
                let mut v = match (a, c, d) {
                    (Some(up), left, Some(diag)) => {
                        let l = left.unwrap_or_default();
                        std::array::from_fn(|i| up[i].clamp(diag[i].min(l[i]), diag[i].max(l[i])))
                    }
                    (None, Some(l), Some(d)) => {
                        std::array::from_fn(|i| 0i32.clamp(d[i].min(l[i]), d[i].max(l[i])))
                    }
                    _ => a.or(c).or(d).unwrap_or_default(),
                };
                if let (Some(a), Some(c)) = (a, c) {
                    if [a, c].iter().any(|p| {
                        (v[0] - p[0]).abs() + (v[1] - p[1]).abs() > if halfpel { 16 } else { 32 }
                    }) {
                        v = if b.flag()? { a } else { c };
                    }
                }
                for axis in 0..2 {
                    let limit = 1 << (WIDTHS[ranges[0]][axis] - 1 - usize::from(two && axis == 1));
                    let bias = i32::from(!same && bottom && axis == 1);
                    v[axis] =
                        (v[axis] + delta[axis] + limit - bias).rem_euclid(2 * limit) - limit + bias;
                }
                let index = 4 * k + block;
                let end = if four { index + 1 } else { index + 4 };
                vectors[index..end].fill(v);
                polarity[index..end].fill(Some(same));
            }
            let (luma, selected) = field_representative(&vectors, &polarity, k, halfpel);
            anchor[k] = (luma, selected);
            let chroma = luma.map(|d| (d + i32::from(d & 3 == 3)) >> 1);
            let mut base = 0;
            let mut prev_base = 0;
            for factor in [1, 2, 2] {
                let side = 16 / factor;
                let stride = mw * side;
                for part in 0..if four && factor == 1 { 4 } else { 1 } {
                    let idx = k * 4 + part;
                    let same = if factor == 1 {
                        polarity[idx]?
                    } else {
                        selected
                    };
                    let nominal = if factor == 1 {
                        vectors[idx].map(|v| v << halfpel as usize)
                    } else {
                        chroma
                    };
                    let extent = if four { 8 } else { side };
                    let mut mv = nominal;
                    if !same {
                        mv[1] += if bottom { 2 } else { -2 };
                    }
                    // FASTUVMC rounds the displaced sample, after the parity shift.
                    if factor == 2 && self.fast_uv {
                        mv = mv.map(|t| t / 2 * 2);
                    }
                    let x0 = k % mw * side + part % 2 * 8;
                    let y0 = k / mw * side + part / 2 * 8;
                    let (src, pitch) = if let Some(first) = paired.filter(|_| !same) {
                        (first.get(base..)?, stride)
                    } else {
                        let frame = previous?;
                        if frame.len() != mw * 16 * (h * 2).next_multiple_of(16) * 3 / 2 {
                            return None;
                        }
                        (
                            frame.get(prev_base + usize::from(bottom == same) * stride..)?,
                            2 * stride,
                        )
                    };

                    for row in y0..y0 + extent {
                        for x in x0..x0 + extent {
                            out[base + row * stride + x] = interpolate(
                                src,
                                pitch,
                                [w.div_ceil(factor), h.div_ceil(factor)],
                                [x, row],
                                mv,
                                rounding,
                                cubic && factor == 1,
                            ) as u8;
                        }
                    }
                    if let Some(edges) = &mut codes.edges {
                        if edges.is_empty() {
                            edges.resize(out.len() / 64, Prediction::default());
                        }
                        for y in (y0..y0 + extent).step_by(8) {
                            for x in (x0..x0 + extent).step_by(8) {
                                edges[base / 64 + y / 8 * (stride / 8) + x / 8].vector =
                                    nominal.map(|v| v as i16);
                            }
                        }
                    }
                }
                prev_base += stride * ((h * 2).next_multiple_of(16) / factor);
                base += stride * mh * side;
            }
            if coded {
                codes.add(&mut b, &mut out, k, mw, mh)?;
            }
        }
        self.finish(&mut b)?;
        codes.filter(&mut out, mw * 16, false);
        Some(out)
    }
    fn intra_plane_set(
        &self,
        mut b: Bits,
        w: usize,
        h: usize,
        interlaced: bool,
    ) -> Option<Vec<u8>> {
        let (q, index, half, uniform) = self.quant(&mut b)?;
        let mut overlap = self.overlap && q >= 9;
        let mut map = Vec::new();
        let mut raw = false;
        if self.extended && self.advanced.is_none() {
            for _ in 0..3 {
                if !b.flag()? {
                    break;
                }
            }
        }
        if self.multires && b.get(2)? != 0 {
            return None;
        }
        let mut field_map = None;
        let mut fields = Vec::new();
        let flags = if let Some(adv) = self.advanced {
            if adv.post {
                b.skip(2)?
            }
            if interlaced {
                field_map = bitplane(&mut b, w.div_ceil(16), h.div_ceil(16))?;
            }
            let flags = bitplane(&mut b, w.div_ceil(16), h.div_ceil(16))?;
            if self.overlap && q <= 8 && b.flag()? {
                overlap = true;
                if b.flag()? {
                    match bitplane(&mut b, w.div_ceil(16), h.div_ceil(16))? {
                        Some(flags) => map = flags,
                        None => raw = true,
                    }
                }
            }
            flags
        } else {
            None
        };
        let chroma = table(&mut b)?;
        let luma = table(&mut b)?;
        let dc = 92 + 2 * b.get(1)?;
        let quant_map = if self.advanced.is_some() {
            QuantMap::read(&mut b, self.dquant, q)?
        } else {
            QuantMap::Fixed
        };
        let step = dc_step(q);
        let default = Neighbor {
            q,
            half,
            dc: if self.advanced.is_some() || overlap {
                0
            } else {
                (1024 + step / 2) / step
            },
            coded: false,
            edges: [[0; 7]; 2],
        };
        let (w, h) = (w.next_multiple_of(16), h.next_multiple_of(16));
        let mut planes = [
            Plane::new(w, h, default),
            Plane::new(w.div_ceil(2), h.div_ceil(2), default),
            Plane::new(w.div_ceil(2), h.div_ceil(2), default),
        ];
        if overlap {
            for p in &mut planes {
                p.wide = vec![0; p.bytes.len()];
            }
        }
        let mut escape = Escape::new(q, quant_map);
        for my in 0..h.div_ceil(16) {
            for mx in 0..w.div_ceil(16) {
                let field = interlaced
                    && match &field_map {
                        Some(map) => map[my * (w / 16) + mx],
                        None => b.flag()?,
                    };
                if interlaced && self.filter {
                    fields.push(field);
                }
                let cbp = b.code(91)?;
                let ac = if let Some(flags) = &flags {
                    flags[my * w.div_ceil(16) + mx]
                } else {
                    b.flag()?
                };
                if raw {
                    map.push(b.flag()?);
                }
                let mq = quant_map.block(&mut b, q, mx, my, w / 16, h / 16)?;
                let half = half && mq == q && !matches!(quant_map, QuantMap::Explicit);
                let q = mq;
                for j in 0..6 {
                    let color = j >= 4;
                    let (plane, x, y) = if color {
                        (&mut planes[j - 3], mx, my)
                    } else {
                        (&mut planes[0], 2 * mx + j % 2, 2 * my + j / 2)
                    };
                    let row = plane.stride;
                    let pos = (if color { 1 } else { 1 + j / 2 }) * row + x + 1;
                    let [left, diag, top] = [pos - 1, pos - row - 1, pos - row]
                        .map(|k| plane.blocks[k].scaled(q, half));
                    let above = if self.advanced.is_some() && (x == 0 || y == 0) {
                        y != 0
                    } else {
                        (left.dc - diag.dc).abs() < (diag.dc - top.dc).abs()
                    };
                    let pred = if above { top } else { left };
                    let mut coded = cbp & (32 >> j) != 0;
                    if !color {
                        coded ^= if left.coded == diag.coded {
                            top.coded
                        } else {
                            left.coded
                        }
                    }
                    let selector = if color { chroma } else { luma };
                    let book = if index <= 8 && selector == 0 {
                        113
                    } else {
                        96 + 2 * selector
                    } + color as usize;
                    let (block, a) = Intra {
                        q,
                        half,
                        uniform,
                        dc,
                        in_p_picture: false,
                        interlaced,
                    }
                    .read(
                        &mut b,
                        &mut escape,
                        book,
                        color,
                        coded,
                        // The plane origin has no predictor, so ACPRED cannot
                        // select a directional scan in an interlaced frame.
                        ac && !(interlaced && x == 0 && y == 0),
                        above,
                        pred,
                    )?;
                    plane.blocks[pos] = block;
                    plane.write(
                        x,
                        y,
                        field && !color,
                        inverse(a).map(|v| {
                            v + if self.advanced.is_some() || overlap {
                                128
                            } else {
                                0
                            }
                        }),
                    );
                }
            }
            for (c, p) in planes.iter_mut().enumerate() {
                let start = if c == 0 { 2 * p.stride } else { p.stride };
                p.blocks.copy_within(start..start + p.stride, 0);
            }
        }
        if self.advanced.is_some() {
            if !b.flag()? || b.end - b.pos >= 8 || b.get(b.end - b.pos)? != 0 {
                return None;
            }
        } else if b.end - b.pos >= 8 {
            return None;
        }
        if overlap {
            for (i, p) in planes.iter_mut().enumerate() {
                overlap_edges(
                    &mut p.wide,
                    p.w,
                    if i == 0 { 16 } else { 8 },
                    &map,
                    interlaced,
                );
                for (out, value) in p.bytes.iter_mut().zip(p.wide.drain(..)) {
                    *out = value.clamp(0, 255) as u8;
                }
            }
        }
        if self.filter {
            for (i, plane) in planes.iter_mut().enumerate() {
                if interlaced {
                    field_deblock(
                        &mut plane.bytes,
                        plane.w,
                        q,
                        &fields,
                        &[],
                        if i == 0 { 0 } else { i + 3 },
                    );
                } else {
                    deblock(&mut plane.bytes, plane.w, q, &[]);
                }
            }
        }
        Some(planes.into_iter().flat_map(|p| p.bytes).collect())
    }
}
// ST 421 sections 7.1.1.31 and 7.1.3.4. Boundary bits run clockwise
// from the left. Only the two all-macroblock profiles consume MQDIFF.
#[derive(Clone, Copy)]
enum QuantMap {
    Implicit(usize),
    Fixed,
    Boundary(usize, usize),
    Binary(usize),
    Explicit,
}
impl QuantMap {
    fn read(b: &mut Bits, mode: usize, q: usize) -> Option<Self> {
        let edges = match mode {
            0 => return Some(Self::Fixed),
            1 if !b.flag()? => return Some(Self::Fixed),
            1 => match b.get(2)? {
                0 => 15,
                1 => [3, 6, 12, 9][b.get(2)?],
                2 => 1 << b.get(2)?,
                _ if b.flag()? => 0,
                _ => return Some(Self::Explicit),
            },
            2 => return Some(Self::Implicit(Self::delta(b, q + 1)?)),
            _ => return None,
        };
        let alt = Self::delta(b, q + 1)?;
        Some(if edges == 0 {
            Self::Binary(alt)
        } else {
            Self::Boundary(edges, alt)
        })
    }
    fn delta(b: &mut Bits, base: usize) -> Option<usize> {
        let diff = b.get(3)?;
        let n = if diff == 7 { b.get(5)? } else { base + diff };
        (1..=31).contains(&n).then_some(n)
    }
    fn block(
        self,
        b: &mut Bits,
        q: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> Option<usize> {
        match self {
            Self::Fixed => Some(q),
            Self::Binary(alt) => Some(if b.flag()? { alt } else { q }),
            Self::Explicit => Self::delta(b, q),
            Self::Implicit(alt) => Some(if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
                alt
            } else {
                q
            }),
            Self::Boundary(mask, alt) => {
                let edges = (x == 0) as usize
                    | ((y == 0) as usize) << 1
                    | ((x + 1 == w) as usize) << 2
                    | ((y + 1 == h) as usize) << 3;
                Some(if edges & mask != 0 { alt } else { q })
            }
        }
    }
}

// ST 421 Tables 88–89 and 94–95. Each field has an independent
// escape-length history and a half-height grid of macroblocks.
fn clear_neighbors(edges: &mut [Vec<Option<Neighbor>>; 3], k: usize, mw: usize) {
    for j in 0..2 {
        let start = (2 * (k / mw) + j) % 3 * mw * 2 + 2 * (k % mw);
        edges[0][start..start + 2].fill(None);
        edges[j + 1][k % (mw * 3)] = None;
    }
}
fn intra_refresh(
    b: &mut Bits,
    escape: &mut Escape,
    edges: &mut [Vec<Option<Neighbor>>; 3],
    out: &mut [u8],
    k: usize,
    mw: usize,
    mq: usize,
    half: bool,
    uniform: bool,
    dc: usize,
    mask: usize,
    book: usize,
    ac: bool,
    field_tx: bool,
    mut filter: Option<&mut [Prediction]>,
) -> Option<()> {
    let area = out.len() / 3 * 2;
    for j in 0..6 {
        let (plane, cols, col, row) = if j < 4 {
            (0, mw * 2, 2 * (k % mw) + j % 2, 2 * (k / mw) + j / 2)
        } else {
            (j - 3, mw, k % mw, k / mw)
        };
        let slot = row % 3 * cols + col;
        if let Some(filter) = filter.as_deref_mut() {
            let base = [0, area, area + area / 4][plane];
            filter[base / 64 + row * cols + col].coded = 15;
        }
        let r = inverse(intra_coefficients(
            b,
            escape,
            &mut edges[plane],
            cols,
            col,
            row,
            slot,
            mq,
            half,
            uniform,
            dc,
            j,
            mask,
            book,
            ac,
        )?);
        let base = [0, area, area + area / 4][plane];
        let field = j < 4 && field_tx;
        for (i, v) in r.into_iter().enumerate() {
            let y = if field {
                16 * (k / mw) + 2 * (i / 8) + j / 2
            } else {
                8 * row + i / 8
            };
            out[base + 8 * cols * y + 8 * col + i % 8] = (128 + v).clamp(0, 255) as u8;
        }
    }

    Some(())
}
// ST 421 tables 152–159. Intra modes omit the raw FORWARDMB bit.
const FIELD_ONE: [[u32; 6]; 8] = [
    [32, 33, 3, 9, 5, 17],
    [32, 33, 3, 5, 9, 17],
    [48, 49, 7, 2, 25, 13],
    [52, 53, 7, 27, 2, 12],
    [20, 21, 6, 11, 7, 4],
    [20, 21, 11, 6, 4, 7],
    [32, 33, 9, 17, 3, 5],
    [48, 49, 25, 13, 7, 2],
];
// ST 421 Tables 144–151, mixed one- and four-vector fields.
const FIELD_MIXED: [[u32; 8]; 8] = [
    [80, 81, 7, 11, 4, 21, 41, 6],
    [40, 41, 11, 14, 15, 4, 21, 6],
    [80, 81, 21, 11, 4, 7, 41, 6],
    [120, 121, 31, 12, 13, 14, 61, 2],
    [116, 117, 59, 30, 31, 6, 28, 2],
    [120, 121, 61, 13, 14, 2, 31, 12],
    [48, 49, 14, 15, 4, 5, 25, 13],
    [120, 121, 2, 13, 14, 61, 12, 31],
];
struct FieldCodes {
    quad: Option<usize>,
    dc: usize,
    neighbors: Option<[Vec<Option<Neighbor>>; 3]>,

    mv: usize,
    mode: usize,
    cbp: usize,
    quant: QuantMap,
    fixed: Option<usize>,
    book: usize,
    half: bool,
    uniform: bool,
    escape: Escape,
    edges: Option<Vec<Prediction>>,
}
impl FieldCodes {
    fn symbol(&self, b: &mut Bits) -> Option<usize> {
        if self.quad.is_some() {
            inter_symbol(b, &FIELD_MIXED[self.mode])
        } else {
            inter_symbol(b, &FIELD_ONE[self.mode])
        }
    }
    fn read(
        seq: &Sequence,
        b: &mut Bits,
        q: usize,
        index: usize,
        half: bool,
        uniform: bool,
        bidir: bool,
        mixed: bool,
    ) -> Option<Self> {
        let mode = b.get(3)?;
        let mv = b.get(2 + usize::from(bidir))?;
        let cbp = b.get(3)?;
        let quad = if mixed { Some(b.get(2)?) } else { None };
        let quant = QuantMap::read(b, seq.dquant, q)?;
        let fixed = if seq.variable_transform {
            if b.flag()? { Some(b.get(2)?) } else { None }
        } else {
            Some(0)
        };
        let selector = table(b)?;
        let book = if index <= 8 && selector == 0 {
            114
        } else {
            97 + 2 * selector
        };
        let dc = 92 + 2 * b.get(1)?;
        let mut escape = Escape::new(q, quant);
        escape.interlaced = true;
        escape.separate_field = true;
        Some(Self {
            quad,
            dc,
            neighbors: None,
            mode,
            mv,
            cbp,
            quant,
            fixed,
            book,
            half,
            uniform,
            escape,
            edges: seq.filter.then(Vec::new),
        })
    }
    fn intra(
        &mut self,
        b: &mut Bits,
        out: &mut [u8],
        k: usize,
        mw: usize,
        mh: usize,
        coded: bool,
    ) -> Option<()> {
        let q = self.escape.picture;
        let mq = self.quant.block(b, q, k % mw, k / mw, mw, mh)?;
        let ac = b.flag()?;
        let mask = if coded {
            inter_symbol(b, &INTER_CBP[self.cbp])?
        } else {
            0
        };
        let edges = self
            .neighbors
            .get_or_insert_with(|| [2 * mw, mw, mw].map(|n| vec![None; n * 3]));
        if let Some(filter) = &mut self.edges {
            filter.resize(out.len() / 64, Prediction::default());
        }
        intra_refresh(
            b,
            &mut self.escape,
            edges,
            out,
            k,
            mw,
            mq,
            self.half && mq == q && !matches!(self.quant, QuantMap::Explicit),
            self.uniform,
            self.dc,
            mask,
            self.book,
            ac,
            false,
            self.edges.as_deref_mut(),
        )?;
        Some(())
    }
    fn filter(&self, out: &mut [u8], width: usize, bidir: bool) {
        let Some(edges) = &self.edges else {
            return;
        };
        if !bidir && edges.is_empty() {
            return;
        }
        let area = out.len() / 3 * 2;
        for (start, len, stride) in [
            (0, area, width),
            (area, area / 4, width / 2),
            (area + area / 4, area / 4, width / 2),
        ] {
            let blocks = if edges.is_empty() {
                &[][..]
            } else {
                &edges[start / 64..(start + len) / 64]
            };
            filter_edges(
                &mut out[start..start + len],
                stride,
                self.escape.picture,
                blocks,
                bidir,
            );
        }
    }
    fn add(&mut self, b: &mut Bits, out: &mut [u8], k: usize, mw: usize, mh: usize) -> Option<()> {
        let cbp = inter_symbol(b, &INTER_CBP[self.cbp])?;
        let q = self.escape.picture;
        let mq = self.quant.block(b, q, k % mw, k / mw, mw, mh)?;
        let mut fixed = self.fixed;
        let mut initial = None;
        if fixed.is_none() {
            let code = transform_code(b, q, true)?;
            initial = Some(code % 8);
            if code >= 8 {
                fixed = Some(SHAPE[code % 8].0);
            }
        }
        let area = mw * mh * 256;
        for j in 0..6 {
            if cbp & (32 >> j) == 0 {
                continue;
            }
            let (residual, coded, split) = coefficients(
                b,
                &mut self.escape,
                self.book,
                mq,
                self.half && mq == q && !matches!(self.quant, QuantMap::Explicit),
                self.uniform,
                true,
                &mut initial,
                fixed,
            )?;
            let (base, size, x, y) = if j < 4 {
                (0, 16, j % 2 * 8, j / 2 * 8)
            } else {
                (area + (j - 4) * area / 4, 8, 0, 0)
            };
            let stride = mw * size;
            let origin = base + (k / mw * size + y) * stride + k % mw * size + x;
            if let Some(edges) = &mut self.edges {
                if edges.is_empty() {
                    edges.resize(out.len() / 64, Prediction::default());
                }
                let edge = &mut edges
                    [base / 64 + (k / mw * size + y) / 8 * (stride / 8) + (k % mw * size + x) / 8];
                edge.coded = coded;
                edge.split = split;
            }
            for (i, v) in residual.into_iter().enumerate() {
                let dst = out.get_mut(origin + i / 8 * stride + i % 8)?;
                *dst = (i32::from(*dst) + v).clamp(0, 255) as u8;
            }
        }
        Some(())
    }
}
// Escape widths and transform books are selected at picture level,
// independently of the quantizer used to reconstruct a particular block.
struct Escape {
    reader: super::Escape,
    separate_field: bool,
    interlaced: bool,
    picture: usize,
    short: bool,
}
impl Escape {
    fn new(picture: usize, map: QuantMap) -> Self {
        Self {
            reader: Default::default(),
            separate_field: false,
            interlaced: false,
            picture,
            short: picture < 8 || !matches!(map, QuantMap::Fixed | QuantMap::Implicit(_)),
        }
    }
    fn read(&mut self, b: &mut Bits, book: usize) -> Option<(bool, usize, i32)> {
        self.reader.read(b, book, self.short)
    }
}
// Section 8.3.6. Both P and B blocks consume the same transform
// selector and subblock masks. The coded quadrants drive deblocking.
fn coefficients(
    b: &mut Bits,
    escape: &mut Escape,
    book: usize,
    q: usize,
    half: bool,
    uniform: bool,
    advanced: bool,
    initial: &mut Option<usize>,
    fixed: Option<usize>,
) -> Option<([i32; 64], u8, usize)> {
    let mut residual = [0; 64];
    let mut coded = 0;
    let (kind, embedded) = if let Some(code) = initial.take() {
        SHAPE[code]
    } else if let Some(kind) = fixed {
        (kind, 0)
    } else {
        SHAPE[transform_code(b, escape.picture, false)?]
    };

    let order: &[usize] = if escape.interlaced {
        // Interlaced transform scans, tables 242–245.
        match kind {
            0 => INTER_SCAN,
            1 => &[
                0, 8, 16, 24, 1, 9, 2, 17, 25, 10, 3, 18, 26, 4, 11, 19, 12, 5, 13, 20, 27, 6, 21,
                28, 14, 22, 29, 7, 30, 15, 23, 31,
            ],
            2 => &[
                0, 1, 2, 4, 8, 5, 12, 9, 6, 3, 16, 20, 24, 28, 13, 10, 17, 14, 21, 18, 25, 29, 7,
                22, 11, 26, 15, 30, 19, 23, 27, 31,
            ],
            _ => &[0, 4, 8, 12, 1, 5, 9, 2, 13, 6, 10, 3, 14, 7, 11, 15],
        }
    } else {
        scan(kind, advanced)
    };
    let (tw, th) = [(8, 8), (8, 4), (4, 8), (4, 4)][kind];
    let parts = 64 / (tw * th);
    let pat = if embedded == 0 {
        submask(b, escape.picture, kind)?
    } else {
        embedded
    };
    for sub in 0..parts {
        if pat & (1 << (parts - sub - 1)) == 0 {
            continue;
        }
        let mut coeff = [0; 64];
        let mut k = 0;
        loop {
            let (last, run, v) = escape.read(b, book)?;
            k += run;
            let value =
                v * (2 * q as i32 + half as i32) + if uniform { 0 } else { v.signum() * q as i32 };
            if !(-2048..=2047).contains(&value) {
                return None;
            }
            coeff[*order.get(k)?] = value;
            if last {
                break;
            }
            k += 1;
        }
        let pixels = rect_inverse(coeff, tw, th);
        let ox = sub * tw % 8;
        let oy = (sub * tw / 8) * th;
        for row in 0..th {
            for col in 0..tw {
                let x = ox + col;
                let y = oy + row;
                coded |= 1 << (y / 4 * 2 + x / 4);
                residual[y * 8 + x] = pixels[row * tw + col];
            }
        }
    }
    Some((residual, coded, kind))
}
#[derive(Clone, Copy)]
struct Neighbor {
    dc: i32,
    coded: bool,
    edges: [[i32; 7]; 2],
    q: usize,
    half: bool,
}
impl Neighbor {
    // ST 421 section 8.1.3.9, table 74. Generate the rounded Q18
    // reciprocal directly. Leave the cached unscaled predictor intact.
    fn scaled(mut self, q: usize, half: bool) -> Self {
        if self.q == q && self.half == half {
            return self;
        }
        let scale = |v: i32, old: i32, new: i32| {
            let recip = ((1 << 18) + new / 2) / new;
            ((i64::from(v) * i64::from(old) * i64::from(recip) + 0x20000) >> 18) as i32
        };
        self.dc = scale(self.dc, dc_step(self.q), dc_step(q));
        let step = |v: usize, h: bool| 2 * v as i32 + h as i32 - 1;
        for value in self.edges.iter_mut().flatten() {
            *value = scale(*value, step(self.q, self.half), step(q, half));
        }
        self
    }
}
fn intra_coefficients(
    b: &mut Bits,
    escape: &mut Escape,
    cache: &mut [Option<Neighbor>],
    cols: usize,
    col: usize,
    row: usize,
    slot: usize,
    q: usize,
    half: bool,
    uniform: bool,
    dc: usize,
    j: usize,
    mask: usize,
    book: usize,
    ac: bool,
) -> Option<[i32; 64]> {
    let top = ((row + 2) % 3) * cols + col;
    let left = if col > 0 { cache[slot - 1] } else { None }.map(|v| v.scaled(q, half));
    let up = if row > 0 { cache[top] } else { None }.map(|v| v.scaled(q, half));
    let diag = if col > 0 && row > 0 {
        cache[top - 1].map_or(0, |v| v.scaled(q, half).dc)
    } else {
        0
    };
    let above = match (left, up) {
        (Some(l), Some(u)) => (l.dc - diag).abs() < (diag - u.dc).abs(),
        _ => up.is_some(),
    };
    let pred = if above { up } else { left };
    let active = ac && pred.is_some();
    let default = Neighbor {
        q,
        half,
        dc: 0,
        coded: false,
        edges: [[0; 7]; 2],
    };
    let (block, a) = Intra {
        q,
        half,
        uniform,
        dc,
        in_p_picture: true,
        interlaced: escape.interlaced,
    }
    .read(
        b,
        escape,
        book - usize::from(j < 4),
        j >= 4,
        mask & (32 >> j) != 0,
        active,
        above,
        pred.unwrap_or(default),
    )?;
    cache[slot] = Some(block);
    Some(a)
}
fn dc_step(q: usize) -> i32 {
    (match q {
        1 | 2 => 2 * q,
        3 | 4 => 8,
        _ => q / 2 + 6,
    }) as i32
}
struct Intra {
    q: usize,
    half: bool,
    uniform: bool,
    dc: usize,
    in_p_picture: bool,
    interlaced: bool,
}
impl Intra {
    fn read(
        &self,
        b: &mut Bits,
        escape: &mut Escape,
        book: usize,
        color: bool,
        coded: bool,
        ac: bool,
        above: bool,
        pred: Neighbor,
    ) -> Option<(Neighbor, [i32; 64])> {
        let Self {
            q,
            half,
            uniform,
            dc,
            in_p_picture,
            interlaced,
        } = *self;
        let step = dc_step(q);
        let mut delta = b.code(dc + color as usize)?;
        if delta != 0 {
            let extra = 3usize.saturating_sub(q);
            delta = if delta == 119 {
                b.get(8 + extra)?
            } else {
                ((delta - 1) << extra) + 1 + b.get(extra)?
            };
        }
        let d = pred.dc
            + if delta != 0 && b.flag()? {
                -(delta as i32)
            } else {
                delta as i32
            };
        let mut block = Neighbor {
            q,
            half,
            dc: d,
            coded,
            edges: [[0; 7]; 2],
        };
        let mut a = [0i32; 64];
        if coded {
            let scan = if in_p_picture && !interlaced {
                &super::INTER
            } else if interlaced && (!ac || escape.separate_field) {
                INTER_SCAN
            } else if !ac {
                &SCAN
            } else if above {
                &FROM_TOP
            } else {
                &FROM_LEFT
            };
            let mut k = 1;
            loop {
                let (last, run, v) = escape.read(b, book)?;
                k += run;
                a[*scan.get(k)?] = v;
                if last {
                    break;
                }
                k += 1;
            }
        }
        for i in 1..8 {
            if ac {
                a[if above { i } else { i * 8 }] += pred.edges[above as usize][i - 1]
            }
            block.edges[0][i - 1] = a[i * 8];
            block.edges[1][i - 1] = a[i];
        }

        for v in &mut a {
            *v =
                *v * (2 * q as i32 + half as i32) + if uniform { 0 } else { v.signum() * q as i32 };
        }
        a[0] = d * step;
        if a.iter().any(|v| !(-2048..=2047).contains(v)) {
            return None;
        }

        Some((block, a))
    }
}
// ST 421 progressive MVDATA and coded block patterns, books 115..122.
const WIDTHS: [[usize; 2]; 4] = [[9, 8], [10, 9], [12, 10], [13, 11]];
// ST 421 tables 124–131. CBPCY is never zero when present.
const INTER_CBP: [[u32; 64]; 8] = [
    [
        0, 44826, 44827, 22412, 656, 2728, 2729, 11207, 657, 2730, 2731, 5600, 330, 662, 663, 701,
        658, 2732, 2733, 5601, 664, 1330, 1331, 1401, 1332, 2666, 2667, 2812, 334, 320, 321, 171,
        659, 2734, 2735, 5602, 1334, 2670, 2671, 2813, 670, 1342, 1343, 1407, 336, 322, 323, 172,
        337, 676, 677, 702, 339, 324, 325, 173, 340, 326, 327, 174, 11, 8, 9, 3,
    ],
    [
        0, 193, 194, 768, 195, 392, 393, 769, 197, 396, 397, 770, 80, 162, 163, 164, 199, 144, 145,
        771, 165, 344, 345, 346, 347, 602, 603, 604, 76, 176, 177, 89, 73, 148, 149, 300, 348, 605,
        606, 607, 166, 349, 350, 351, 77, 180, 181, 91, 84, 167, 170, 171, 78, 184, 185, 93, 79,
        188, 189, 95, 13, 25, 8, 7,
    ],
    [
        0, 114, 115, 58, 102, 484, 485, 998, 103, 486, 487, 999, 46, 227, 236, 247, 104, 488, 489,
        1000, 251, 474, 475, 492, 501, 952, 953, 986, 97, 203, 212, 107, 105, 490, 491, 1001, 202,
        954, 955, 987, 96, 478, 479, 498, 98, 213, 216, 109, 47, 240, 241, 248, 99, 217, 220, 111,
        100, 221, 226, 112, 10, 63, 22, 4,
    ],
    [
        0, 104, 105, 413, 16, 1002, 1003, 1004, 17, 1005, 1006, 1007, 21, 496, 497, 187, 18, 1008,
        1009, 1010, 127, 860, 861, 409, 80, 2000, 2001, 816, 47, 414, 415, 507, 19, 1011, 1012,
        1013, 81, 2002, 2003, 817, 41, 862, 863, 412, 48, 424, 425, 184, 22, 498, 499, 205, 49,
        426, 427, 185, 50, 428, 429, 186, 14, 54, 55, 30,
    ],
    [
        0, 124, 125, 63, 42, 225, 226, 130, 43, 227, 228, 131, 39, 67, 68, 75, 44, 229, 230, 132,
        82, 138, 139, 148, 155, 280, 281, 308, 108, 231, 232, 117, 45, 233, 236, 133, 224, 282,
        283, 309, 83, 142, 143, 149, 109, 237, 238, 120, 40, 72, 73, 76, 110, 239, 242, 122, 111,
        243, 64, 123, 23, 52, 53, 12,
    ],
    [
        0, 120, 121, 413, 26, 401, 402, 403, 27, 404, 405, 406, 19, 494, 495, 182, 28, 407, 408,
        409, 40, 996, 997, 362, 88, 1996, 1997, 726, 46, 414, 415, 501, 29, 410, 411, 412, 89,
        1998, 1999, 727, 41, 1000, 1001, 400, 47, 488, 489, 502, 21, 496, 497, 183, 48, 490, 491,
        503, 49, 492, 493, 180, 8, 126, 127, 18,
    ],
    [
        0, 124, 125, 975, 8, 447, 480, 1020, 9, 481, 482, 1021, 25, 1009, 1010, 1011, 10, 483, 484,
        1022, 49, 2030, 2031, 2032, 97, 4066, 4067, 4068, 56, 2039, 2046, 2047, 11, 485, 486, 384,
        110, 4069, 4070, 4071, 54, 2036, 2037, 2038, 57, 770, 771, 772, 26, 1012, 1013, 1014, 58,
        773, 774, 775, 59, 888, 889, 974, 61, 445, 446, 1008,
    ],
    [
        0, 67, 68, 1462, 12, 174, 175, 142, 13, 176, 177, 143, 19, 266, 267, 276, 14, 178, 179,
        144, 37, 560, 561, 562, 73, 1126, 1127, 1128, 93, 1463, 1464, 1465, 15, 180, 181, 145, 86,
        1129, 1130, 1131, 42, 566, 567, 728, 94, 1466, 1467, 1468, 20, 277, 278, 279, 95, 1469,
        1470, 1471, 32, 528, 529, 530, 92, 729, 730, 531,
    ],
];
// Tables 116–119, four motion vector presence flags.
const QUAD_MASK: [[u32; 16]; 4] = [
    [
        46, 122, 123, 57, 44, 58, 47, 31, 45, 56, 59, 8, 60, 9, 10, 6,
    ],
    [
        24, 50, 51, 20, 52, 21, 62, 27, 53, 63, 22, 28, 23, 29, 30, 4,
    ],
    [
        31, 22, 23, 18, 24, 19, 60, 25, 26, 61, 20, 27, 21, 28, 29, 8,
    ],
    [
        4, 27, 28, 20, 29, 21, 62, 48, 30, 63, 22, 49, 23, 50, 51, 26,
    ],
];
// Tables 164–167 followed by 160–163.
const INTER_ONE: [[u32; 9]; 4] = [
    [25, 54, 4, 49, 48, 26, 5, 7, 55],
    [15, 16, 69, 6, 9, 5, 14, 35, 68],
    [5, 4, 26, 55, 108, 24, 7, 25, 109],
    [23, 353, 3, 10, 177, 45, 89, 4, 352],
];
const INTER_FOUR: [[u32; 15]; 4] = [
    [
        54, 49, 4, 111, 96, 26, 5, 7, 195, 389, 388, 220, 51, 221, 50,
    ],
    [
        11, 109, 8, 15, 55, 14, 9, 10, 26, 103, 108, 24, 50, 205, 204,
    ],
    [31, 14, 60, 41, 169, 22, 6, 47, 46, 40, 168, 61, 4, 85, 43],
    [
        23, 710, 3, 10, 705, 45, 89, 4, 353, 5695, 354, 1422, 2846, 704, 5694,
    ],
];
fn inter_symbol(b: &mut Bits, codes: &[u32]) -> Option<usize> {
    let mut prefix = 1;
    for _ in 0..24 {
        prefix = prefix * 2 + b.get(1)? as u32;
        if let Some(idx) = codes.iter().position(|&v| v == prefix) {
            return Some(idx);
        }
    }
    None
}

// ST 421 table 242
const INTER_SCAN: &[usize; 64] = &[
    0, 8, 1, 16, 24, 9, 2, 32, 40, 48, 56, 17, 10, 3, 25, 18, 11, 4, 33, 41, 49, 57, 26, 34, 42,
    50, 58, 19, 12, 5, 27, 20, 13, 6, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 51, 59, 60, 52, 44,
    37, 30, 23, 31, 38, 45, 53, 61, 62, 54, 46, 39, 47, 55, 63,
];
// ST 421 tables 140-143. A leading sentinel preserves zero prefixes.
const IMV: [[u32; 72]; 4] = [
    [
        13, 28, 62, 50, 44, 116, 245, 240, 4, 24, 59, 40, 93, 252, 470, 990, 943, 21, 91, 102, 94,
        82, 246, 333, 1014, 1012, 121, 383, 167, 234, 241, 181, 369, 360, 988, 103, 371, 511, 488,
        489, 382, 1017, 1013, 1021, 190, 1482, 2041, 332, 361, 1018, 991, 1015, 368, 989, 11853,
        5927, 2962, 1480, 1483, 2040, 942, 1016, 1019, 189646, 189647, 94816, 94817, 94818, 94819,
        94820, 94821, 94822,
    ],
    [
        15, 9, 23, 54, 33, 197, 280, 1718, 14, 20, 55, 48, 105, 172, 858, 1126, 4510, 25, 104, 87,
        32, 106, 68, 347, 693, 2254, 22, 196, 143, 198, 142, 428, 562, 567, 12779, 42, 282, 799,
        278, 276, 555, 1384, 1109, 25557, 215, 559, 566, 558, 1385, 1108, 3195, 4511, 27517, 398,
        6878, 3193, 3438, 6388, 13759, 3192, 25556, 110065, 55033, 1761038, 1761039, 880512,
        880513, 880514, 880515, 880516, 880517, 880518,
    ],
    [
        10, 22, 23, 29, 39, 112, 511, 1008, 6, 16, 37, 57, 62, 71, 227, 509, 291, 30, 155, 154, 70,
        73, 152, 453, 307, 1009, 34, 2043, 1011, 290, 1020, 578, 3619, 1155, 3616, 253, 576, 579,
        2020, 2021, 2449, 8169, 2309, 4616, 508, 3620, 3618, 2448, 3622, 4085, 7243, 16336, 36941,
        613, 7234, 1225, 3623, 7235, 7242, 36942, 16337, 36943, 9234, 591054, 591055, 295520,
        295521, 295522, 295523, 295524, 295525, 295526,
    ],
    [
        29, 17, 20, 16, 55, 37, 255, 205, 11, 49, 126, 123, 87, 231, 202, 451, 498, 26, 108, 114,
        125, 85, 168, 403, 460, 406, 19, 245, 96, 109, 97, 169, 400, 976, 1019, 60, 204, 224, 73,
        72, 173, 415, 1018, 829, 113, 508, 344, 402, 496, 497, 461, 901, 1381, 206, 401, 489, 900,
        977, 998, 407, 999, 691, 828, 22094, 22095, 11040, 11041, 11042, 11043, 11044, 11045,
        11046,
    ],
];

// ST 421 Tables 132–139. A leading sentinel preserves zero prefixes.
const FIELD_MV: [[u32; 126]; 8] = [
    [
        28, 60, 43, 32, 78, 170, 336, 1896, 6, 58, 36, 122, 93, 236, 495, 956, 1375, 31, 35, 92,
        77, 139, 318, 679, 1350, 2457, 22, 95, 68, 188, 135, 958, 651, 1068, 6067, 37, 475, 342,
        492, 338, 957, 632, 1231, 5491, 41, 163, 493, 152, 134, 324, 757, 633, 3794, 238, 555,
        1373, 535, 1919, 1348, 1230, 1064, 4267, 80, 949, 759, 678, 635, 552, 1517, 1513, 3837,
        132, 1269, 1065, 2698, 2699, 2703, 7673, 4917, 24197, 494, 2749, 1067, 3032, 3025, 2456,
        2537, 5405, 4276, 319, 5205, 2603, 2601, 5201, 5496, 6066, 5488, 8533, 306, 5072, 2132,
        3795, 5489, 5204, 4916, 15345, 4279, 553, 24196, 8556, 2459, 15344, 5497, 12099, 4277,
        10401, 554, 8557, 10400, 6048, 5073, 10981, 8532, 10980, 10809, 10808,
    ],
    [
        11, 25, 54, 80, 471, 1845, 3444, 3413, 4, 61, 41, 87, 172, 429, 1908, 3763, 3447, 31, 56,
        42, 110, 162, 892, 7803, 15241, 13784, 24, 116, 237, 163, 962, 1910, 2771, 15434, 29450,
        52, 234, 242, 236, 483, 923, 3903, 15600, 11073, 114, 486, 480, 463, 427, 924, 1707, 7723,
        13785, 239, 963, 431, 447, 428, 893, 3811, 7721, 14724, 212, 693, 890, 941, 921, 888, 1880,
        2770, 15435, 347, 1704, 1841, 1928, 1931, 1904, 3859, 7363, 15601, 953, 3567, 3896, 1778,
        1851, 1721, 3819, 3440, 7716, 1949, 5538, 5539, 7805, 3566, 3897, 3412, 6821, 6820, 1911,
        15605, 7118, 7801, 3680, 3700, 3818, 7804, 7525, 1782, 13786, 15240, 5537, 15604, 3558,
        7720, 3445, 7524, 1844, 29451, 13787, 11072, 7119, 7621, 7722, 3701, 3441, 3411,
    ],
    [
        20, 18, 48, 35, 87, 197, 318, 638, 7, 34, 104, 94, 85, 199, 130, 845, 608, 27, 102, 100,
        84, 178, 367, 707, 3377, 5861, 53, 191, 173, 129, 830, 733, 1270, 2821, 4913, 46, 131, 180,
        179, 154, 842, 709, 1268, 5860, 33, 316, 381, 397, 413, 305, 622, 1686, 1229, 101, 841,
        306, 393, 310, 392, 623, 515, 2845, 78, 1450, 1662, 609, 846, 847, 615, 1279, 1411, 182,
        2903, 1269, 710, 706, 1689, 793, 1585, 2896, 172, 1423, 3376, 1687, 1028, 1464, 704, 1658,
        2833, 412, 5665, 2457, 2844, 1271, 3043, 2902, 1417, 1029, 363, 6338, 4912, 3327, 3312,
        2897, 3314, 1522, 2931, 256, 11329, 6339, 6636, 3042, 2820, 3319, 3313, 1520, 840, 11328,
        6637, 6336, 6337, 3315, 3326, 1278, 1523, 1449,
    ],
    [
        8, 20, 111, 210, 144, 685, 3339, 2448, 7, 54, 39, 77, 443, 883, 1225, 3343, 14124, 11, 49,
        37, 195, 291, 587, 4910, 28251, 9346, 25, 106, 84, 170, 776, 3530, 9818, 24886, 24882, 43,
        147, 193, 440, 884, 768, 13530, 49230, 13367, 107, 389, 423, 416, 844, 1690, 4908, 24883,
        13354, 209, 1668, 684, 770, 581, 580, 6171, 9822, 19639, 152, 3340, 1554, 1764, 1539, 1172,
        2338, 6170, 9813, 307, 2746, 4678, 4674, 6766, 3084, 6152, 24884, 49231, 885, 3077, 4679,
        2346, 6676, 2747, 2449, 6223, 13368, 687, 7063, 9347, 13371, 4907, 4675, 13355, 18776,
        27071, 585, 6764, 13531, 9389, 13534, 6222, 13364, 4695, 28250, 1543, 13365, 13369, 19638,
        13370, 2452, 9812, 24885, 54140, 1372, 4672, 12306, 54141, 18777, 12440, 13366, 9823,
        24614, 24887,
    ],
    [
        21, 57, 54, 49, 126, 222, 495, 482, 4, 121, 107, 102, 104, 82, 450, 749, 1309, 29, 113,
        106, 101, 96, 220, 1005, 1613, 3952, 22, 250, 224, 207, 200, 185, 902, 1555, 7878, 47, 166,
        223, 245, 240, 167, 987, 1990, 3983, 127, 422, 496, 186, 210, 206, 483, 985, 1807, 80, 989,
        423, 503, 162, 402, 1988, 1775, 3938, 249, 655, 986, 391, 488, 442, 886, 750, 1968, 389,
        1305, 1806, 776, 978, 780, 3955, 3108, 3124, 369, 3549, 1473, 1959, 807, 653, 1563, 4018,
        1503, 2008, 5988, 7908, 2995, 3917, 1496, 3548, 6218, 3225, 1989, 15758, 5989, 3125, 3953,
        1474, 1304, 3004, 2945, 2951, 64307, 12439, 12438, 16077, 7833, 7964, 7965, 7909, 1308,
        64306, 32152, 15759, 7832, 8039, 3005, 2944, 3224, 2950,
    ],
    [
        29, 48, 110, 121, 77, 244, 493, 438, 5, 18, 32, 112, 105, 240, 499, 396, 870, 25, 115, 248,
        134, 452, 267, 867, 1228, 3518, 63, 111, 228, 152, 454, 266, 866, 1728, 7923, 39, 143, 483,
        458, 434, 911, 1966, 3935, 7249, 53, 199, 494, 482, 490, 265, 874, 1731, 3485, 125, 264,
        985, 306, 270, 878, 1836, 3675, 14699, 34, 271, 984, 397, 436, 996, 615, 1815, 3988, 98,
        1982, 1813, 564, 567, 1758, 1132, 7934, 9836, 104, 1995, 1964, 565, 875, 1981, 1729, 3628,
        15870, 142, 3486, 3519, 2266, 3625, 3460, 7863, 6922, 9837, 140, 3966, 3484, 3960, 3934,
        3930, 3629, 4919, 4916, 919, 15959, 15844, 14698, 15958, 7248, 6975, 15956, 6923, 910,
        4534, 15957, 7348, 6974, 7862, 15845, 15871, 4917, 4535,
    ],
    [
        9, 43, 89, 367, 554, 1141, 6123, 4451, 3, 46, 90, 190, 284, 557, 4452, 6124, 4453, 20, 70,
        182, 383, 686, 4440, 4444, 17773, 3134736, 16, 68, 379, 755, 571, 6125, 8883, 8908, 17774,
        88, 574, 279, 286, 687, 9207, 17775, 8909, 3134737, 84, 685, 682, 276, 680, 1363, 2280,
        4606, 11727, 376, 1464, 1362, 2302, 2737, 4445, 4448, 3134738, 3134739, 378, 2736, 1509,
        2281, 2300, 5862, 11720, 17796, 3134740, 683, 11742, 1369, 3060, 11721, 11722, 4602,
        3134741, 3134742, 764, 4607, 1508, 2223, 4442, 4455, 11723, 17797, 3134743, 3063, 48981,
        3134744, 11740, 17798, 48982, 3134745, 48983, 3134746, 1466, 17799, 17800, 11743, 8882,
        3134747, 11726, 9206, 3134748, 12244, 3134749, 3134750, 3134751, 1567360, 1567361, 17772,
        1567362, 1567363, 2934, 17801, 17802, 1567364, 1567365, 11741, 1567366, 1567367, 17803,
        97961,
    ],
    [
        7, 46, 79, 382, 610, 1222, 11481, 9790, 6, 18, 32, 88, 268, 617, 1081, 9991, 19582, 10, 45,
        155, 271, 1434, 5703, 39479, 1263300, 78957, 17, 94, 383, 266, 1249, 5729, 11492, 1263301,
        1263302, 157, 304, 269, 715, 1433, 2848, 4238, 91438, 1263303, 190, 313, 309, 307, 1439,
        2496, 11482, 1263304, 1263305, 267, 1232, 1438, 1058, 1080, 2446, 4894, 45716, 16956, 306,
        530, 531, 625, 1437, 1056, 11399, 11456, 1263306, 2872, 5715, 2466, 2858, 2850, 11495,
        4228, 8479, 1263307, 2853, 5705, 2859, 2167, 5704, 5698, 11398, 11404, 1263308, 1082,
        22967, 2115, 2855, 4236, 4237, 11405, 1263309, 1263310, 2871, 11493, 4229, 2854, 4935,
        11428, 19583, 19738, 1263311, 2856, 631648, 631649, 11480, 9868, 45717, 45718, 91439,
        91864, 2865, 9990, 16957, 2166, 11457, 4994, 11494, 91865, 91866, 91867,
    ],
];
fn field_delta(b: &mut Bits, book: usize, range: usize, extend: usize) -> Option<([i32; 2], bool)> {
    let symbol = inter_symbol(b, &FIELD_MV[book])?;
    if symbol == 125 {
        let x = b.get(WIDTHS[range][0])? as i32;
        let y = b.get(WIDTHS[range][1])? as i32;
        return Some(([x, (y + 1) >> 1], y & 1 != 0));
    }
    let row = (symbol + 1) / 9;
    let mut delta = [0; 2];
    for (axis, n) in [(0, (symbol + 1) % 9), (1, row >> 1)] {
        if n == 0 {
            continue;
        }
        let extra = (extend >> axis) & 1;
        let bits = b.get(n + extra)?;
        let magnitude = (1i32 << (n - 1 + extra)) - extra as i32 + (bits >> 1) as i32;
        delta[axis] = if bits & 1 == 0 { magnitude } else { -magnitude };
    }
    Some((delta, row & 1 != 0))
}

fn interlace_delta(b: &mut Bits, book: usize, range: usize, extend: usize) -> Option<[i32; 2]> {
    let mut prefix = 1;
    for _ in 0..24 {
        prefix = prefix * 2 + b.get(1)? as u32;
        if let Some(idx) = IMV[book].iter().position(|&code| code == prefix) {
            let mut delta = [0; 2];
            for (axis, v) in delta.iter_mut().enumerate() {
                if idx == 71 {
                    *v = b.get(WIDTHS[range][axis])? as i32;
                    continue;
                }
                let n = if axis == 0 {
                    (idx + 1) % 9
                } else {
                    (idx + 1) / 9
                };
                if n > 0 {
                    let extra = (extend >> axis) & 1;
                    let start = (1i32 << (n - 1 + extra)) - extra as i32;
                    let bits = b.get(n + extra)?;
                    let d = start + (bits >> 1) as i32;
                    *v = if bits & 1 == 0 { d } else { -d };
                }
            }
            return Some(delta);
        }
    }
    None
}

#[derive(Clone, Copy, Default)]
struct FrameMotion {
    mv: [[i32; 2]; 4],
    field: bool,
    intra: bool,
}
// ST 421 figures 134–147. Frame candidates average both fields of
// the adjacent column. Field candidates retain the selected parity.
fn motion_predictor(p: &[FrameMotion], k: usize, w: usize, slot: usize, field: bool) -> [i32; 2] {
    let mut a = [[0; 2]; 3];
    let mut n = 0;
    let mut add = |index: usize, position: usize| {
        let m = &p[index];
        if m.intra {
            return;
        }
        a[n] = if !m.field {
            m.mv[position]
        } else if field {
            m.mv[(slot & 2) + (position & 1)]
        } else {
            let x = position & 1;
            std::array::from_fn(|j| (m.mv[x][j] + m.mv[2 + x][j] + 1) >> 1)
        };
        n += 1;
    };
    if slot & 1 != 0 {
        add(k, slot - 1)
    } else if k % w != 0 {
        add(k - 1, slot + 1)
    }
    if !field && slot >= 2 {
        add(k, 0);
        add(k, 1);
    } else if k >= w {
        add(k - w, 2 + (slot & 1));
        if k % w + 1 < w {
            add(k - w + 1, 2)
        } else if w > 1 {
            add(k - w - 1, 3)
        }
    }
    if !field {
        if n < 2 {
            return a[0];
        }
        return std::array::from_fn(|j| a[0][j].clamp(a[1][j].min(a[2][j]), a[1][j].max(a[2][j])));
    }
    let same = |mv: &[i32; 2]| mv[1] & 4 == 0;
    let num = a[..n].iter().filter(|m| same(m)).count();
    if n == 3 && (num == 0 || num == 3) {
        return std::array::from_fn(|j| a[0][j].clamp(a[1][j].min(a[2][j]), a[1][j].max(a[2][j])));
    }
    a[..n]
        .iter()
        .find(|v| same(v) == (num * 2 >= n))
        .copied()
        .unwrap_or_default()
}
// ST 421 Figure 119 and Tables 113–114. Motion is expressed in
// the field's native precision. Scale the candidates before the median.
// ST 421 Table 115. Backward references in the first B field
// reverse the role of same- and opposite-parity scaling.
fn scale_backward(n: i32, axis: usize, same: bool, dist: usize, limit: i32) -> i32 {
    let [scale, near, far, x, y, dx, dy] = [
        [171, 384, 230, 43, 11, 26, 7],
        [205, 320, 239, 51, 13, 17, 4],
        [219, 299, 244, 55, 14, 12, 3],
        [228, 288, 246, 57, 14, 10, 3],
    ][dist.min(3)];
    if same {
        return n * scale >> 8;
    }
    let v = if n.abs() > [255, 63][axis] {
        n
    } else if n.abs() < [x, y][axis] {
        n * near >> 8
    } else {
        (n * far >> 8) + n.signum() * [dx, dy][axis]
    };
    v.clamp(-limit, limit - 1)
}
// ST 421 Figures 115–116. Each macroblock occupies four raster-order slots.
fn field_candidates(k: usize, w: usize, j: usize, four: bool) -> [Option<usize>; 3] {
    let i = k * 4;
    let up = k.checked_sub(w).map(|u| u * 4);
    let left = (k % w != 0).then(|| i - 4);
    let right = k % w == w - 1;
    match j {
        0 => [
            up.map(|u| u + 2),
            left.map(|l| l + 1),
            up.and_then(|u| {
                if four {
                    Some(if k % w == 0 { u + 3 } else { u - 1 })
                } else if w == 1 {
                    None
                } else {
                    Some(if right { u - 2 } else { u + 6 })
                }
            }),
        ],
        1 => [
            up.map(|u| u + 3),
            Some(i),
            up.map(|u| if right { u + 2 } else { u + 6 }),
        ],
        2 => [Some(i), left.map(|l| l + 3), Some(i + 1)],
        _ => [Some(i + 1), Some(i + 2), Some(i)],
    }
}
// Figures 123 and 125 select the majority reference field for chroma
// and direct prediction. A tie favors the current field's parity.
fn field_representative(
    v: &[[i32; 2]],
    p: &[Option<bool>],
    k: usize,
    half: bool,
) -> ([i32; 2], bool) {
    let i = 4 * k;
    let n = p[i..i + 4].iter().filter(|&&x| x == Some(true)).count();
    let same = n >= 2;
    let count = n.max(4 - n);
    (
        std::array::from_fn(|axis| {
            let mut values = std::array::from_fn::<_, 4, _>(|j| {
                if p[i + j] == Some(same) {
                    v[i + j][axis] << half as usize
                } else {
                    i32::MAX
                }
            });
            values.sort_unstable();
            (values[(count - 1) / 2] + values[count / 2]) / 2
        }),
        same,
    )
}
fn scale_field(n: i32, axis: usize, same: bool, second: bool, distance: usize, limit: i32) -> i32 {
    let [opp, near, far, x, y, dx, dy] = [
        [
            [128, 512, 219, 32, 8, 37, 10],
            [192, 341, 236, 48, 12, 20, 5],
            [213, 307, 242, 53, 13, 14, 4],
            [224, 293, 245, 56, 14, 11, 3],
        ],
        [
            [128, 512, 219, 32, 8, 37, 10],
            [64, 1024, 204, 16, 4, 52, 13],
            [43, 1536, 200, 11, 3, 56, 14],
            [32, 2048, 198, 8, 2, 58, 15],
        ],
    ][usize::from(second)][distance.min(3)];
    if !same {
        return n * opp >> 8;
    }
    let scaled = if n.abs() > [255, 63][axis] {
        n
    } else if n.abs() < [x, y][axis] {
        n * near >> 8
    } else {
        (n * far >> 8) + n.signum() * [dx, dy][axis]
    };
    scaled.clamp(-limit, limit - 1)
}

fn difference(b: &mut Bits, code: usize, range: usize, half: bool) -> Option<[i32; 2]> {
    if code == 36 {
        return None;
    } // intra macroblock
    let mut d = [0; 2];
    for i in 0..2 {
        let part = if i == 0 { code % 6 } else { code / 6 };
        let value = if code == 35 {
            b.get(WIDTHS[range][i] - half as usize)? as i32
        } else if part == 0 {
            0
        } else {
            let bits = [0, 2, 3, 4, 5, 8][part] - usize::from(half && part == 5);
            let extra = b.get(bits)? as i32;
            let mag = [0, 1, 3, 7, 15, 31][part] + (extra >> 1);
            if extra & 1 == 0 { mag } else { -mag }
        };
        d[i] = value << half as usize;
    }
    Some(d)
}
// ST 421 section 8.3.6.5.2. Two-axis prediction retains extra
// precision between vertical and horizontal four-tap filters.
fn interpolate(
    src: &[u8],
    stride: usize,
    bounds: [usize; 2],
    position: [usize; 2],
    v: [i32; 2],
    round: bool,
    cubic: bool,
) -> i32 {
    interpolate_with_parity(src, stride, bounds, position, v, round, cubic, false)
}
fn interpolate_with_parity(
    src: &[u8],
    stride: usize,
    [w, h]: [usize; 2],
    [x, y]: [usize; 2],
    v: [i32; 2],
    round: bool,
    cubic: bool,
    interlaced: bool,
) -> i32 {
    let [dx, dy] = v.map(|d| d & 3);
    let sample = |i: i32, j: i32| {
        let sx = (x as i32 + (v[0] >> 2) + i).clamp(0, w as i32 - 1);
        let sy = y as i32 + (v[1] >> 2) + j;
        // Extend each field separately so vertical taps outside the
        // coded image cannot sample a line from the opposite field.
        let sy = if interlaced && h >= 2 {
            let parity = sy & 1;
            let last = h as i32 - 1;
            sy.clamp(parity, last - ((last ^ parity) & 1))
        } else {
            sy.clamp(0, h as i32 - 1)
        };
        src[sy as usize * stride + sx as usize] as i32
    };
    if dx == 0 && dy == 0 {
        return sample(0, 0);
    }
    if cubic {
        const F: [[i32; 4]; 4] = [[0; 4], [-4, 53, 18, -3], [-1, 9, 9, -1], [-3, 18, 53, -4]];
        let apply = |phase: i32, p: [i32; 4]| {
            F[phase as usize]
                .iter()
                .zip(p)
                .map(|(a, b)| a * b)
                .sum::<i32>()
        };
        let bits = |phase| if phase == 2 { 4 } else { 6 };
        let r = i32::from(round);
        let shift = if dx == 0 {
            bits(dy)
        } else {
            bits(dx) + bits(dy) - 7
        };
        let column = |i| {
            if dy == 0 {
                return sample(i, 0);
            }
            let t = apply(dy, std::array::from_fn(|j| sample(i, j as i32 - 1)));
            (t + (1 << (shift - 1)) - 1 + r) >> shift
        };
        let value = if dx == 0 {
            column(0)
        } else {
            let n = if dy == 0 { bits(dx) } else { 7 };
            let t = apply(dx, std::array::from_fn(|i| column(i as i32 - 1)));
            (t + (1 << (n - 1)) - r) >> n
        };
        return value.clamp(0, 255);
    }
    let row = |j| sample(0, j) * (4 - dx) + sample(1, j) * dx;
    (row(0) * (4 - dy) + row(1) * dy + 8 - i32::from(round)) >> 4
}

// ST 421, section 8.6. Test the third pair first. A successful
// gradient test enables its neighbours even if the correction rounds to zero.
fn smooth(p: &mut [u8], i: usize, d: usize, q: i32) -> bool {
    let gradient = |k: usize| {
        let at = |n: usize| p[k + n * d] as i32;
        (2 * (at(0) - at(3)) - 5 * (at(1) - at(2)) + 4) >> 3
    };
    let center = gradient(i - 2 * d);
    let side = gradient(i - 4 * d).abs().min(gradient(i).abs());
    let a = p[i - d] as i32;
    let b = p[i] as i32;
    let limit = (a - b) / 2;
    if center.abs() >= q || side >= center.abs() || limit == 0 {
        return false;
    }
    let correction = (5 * (side * center.signum() - center) / 8).clamp(limit.min(0), limit.max(0));
    p[i - d] = (a - correction) as u8;
    p[i] = (b + correction) as u8;
    true
}
#[derive(Default, Clone, Copy)]
struct Prediction {
    vector: [i16; 2],
    coded: u8,
    split: usize,
}
// ST 421 figures 153 and 154. Horizontal edges span samples two
// lines apart. No internal horizontal edge exists for a field transform.
fn field_deblock(
    p: &mut [u8],
    w: usize,
    q: usize,
    fields: &[bool],
    splits: &[[u8; 6]],
    plane: usize,
) {
    let luma = plane == 0;
    let h = p.len() / w;
    let mut group = |base: usize, across: usize, along: usize| {
        if smooth(p, base + 2 * along, across, q as i32) {
            for i in [0, 1, 3] {
                smooth(p, base + i * along, across, q as i32);
            }
        }
    };
    // Figures 155–156. Work in field order. The four-tap gradient
    // on each side needs eight frame rows for horizontal edges.
    let mb = if luma { 16 } else { 8 };
    let meta = |x: usize, y: usize, parity: usize| {
        let k = (y / mb) * (w / mb) + x / mb;
        let field = luma && fields[k];
        let block = if luma {
            (x / 8) % 2 + 2 * if field { parity } else { (y / 8) % 2 }
        } else {
            plane
        };
        (field, splits.get(k).map_or(0, |v| v[block]))
    };
    for y in (8..=h.saturating_sub(8)).step_by(4) {
        for x in (0..w).step_by(4) {
            for parity in 0..2 {
                let (field, shape) = meta(x, y, parity);
                let step = if field { 16 } else { 8 };
                if y % step == 0 || (y % step == step / 2 && shape & 1 != 0) {
                    group((y + parity) * w + x, 2 * w, 1);
                }
            }
        }
    }
    for x in (4..w).step_by(4) {
        for y in (0..h).step_by(8) {
            for parity in 0..2 {
                if x % 8 == 0 || meta(x, y, parity).1 & 2 != 0 {
                    group((y + parity) * w + x, 1, 2 * w);
                }
            }
        }
    }
}
fn deblock(p: &mut [u8], stride: usize, q: usize, blocks: &[Prediction]) {
    filter_edges(p, stride, q, blocks, false);
}
// B fields filter all 8-pixel boundaries. Internal 4-pixel edges
// still depend on the transform shape and coded subblocks.
fn filter_edges(p: &mut [u8], stride: usize, q: usize, blocks: &[Prediction], all_outer: bool) {
    let cols = stride / 8;
    let rows = p.len() / stride / 8;
    // Section 8.6.2: process eight-pixel boundaries before internal
    // four-pixel edges within each direction.
    for vertical in [false, true] {
        let (dx, dy, across, along) = if vertical {
            (1, 0, 1, stride)
        } else {
            (0, 1, stride, 1)
        };
        for inner in [false, true] {
            if inner && blocks.is_empty() {
                continue;
            }
            for y in (if inner { 0 } else { dy })..rows {
                for x in (if inner { 0 } else { dx })..cols {
                    for part in 0..2 {
                        if !blocks.is_empty() {
                            let i = y * cols + x;
                            let a = blocks[i];
                            if inner && a.split & (if vertical { 2 } else { 1 }) == 0 {
                                continue;
                            }
                            let b = if inner { a } else { blocks[i - dy * cols - dx] };
                            let low = part * (1 + dx);
                            let high = low + 1 + dy;
                            let (u, v) = if inner { (high, low) } else { (low, high) };
                            if (inner || !all_outer)
                                && a.vector == b.vector
                                && a.coded & (1 << u) == 0
                                && b.coded & (1 << v) == 0
                            {
                                continue;
                            }
                        }
                        let base =
                            8 * (y * stride + x) + 4 * (part * along + usize::from(inner) * across);
                        if smooth(p, base + 2 * along, across, q as i32) {
                            for offset in [0, 1, 3] {
                                smooth(p, base + offset * along, across, q as i32);
                            }
                        }
                    }
                }
            }
        }
    }
}
// ST 421 section 8.5. Do not clamp corner pixels between passes.
fn overlap_edges(p: &mut [i16], w: usize, mb: usize, map: &[bool], interlaced: bool) {
    let enabled = |x: usize, y: usize| map.is_empty() || map[(y / mb) * (w / mb) + x / mb];
    for vertical in [true, false] {
        // Interlace frame smoothing acts on vertical edges only.
        if interlaced && !vertical {
            break;
        }
        let (dx, dy, d, step) = if vertical { (8, 0, 1, w) } else { (0, 8, w, 1) };
        for y in (dy..p.len() / w).step_by(8) {
            for x in (dx..w).step_by(8) {
                if !(enabled(x, y) && enabled(x - dx, y - dy)) {
                    continue;
                }
                for k in 0..8 {
                    let i = y * w + x + k * step;
                    let outer = p[i + d] - p[i - 2 * d];
                    let inner = outer + p[i] - p[i - d];
                    let r = 4 - (k % 2) as i16;
                    let a = (outer + r) >> 3;
                    let b = (inner + 7 - r) >> 3;
                    p[i - 2 * d] += a;
                    p[i - d] += b;
                    p[i] -= b;
                    p[i + d] -= a;
                }
            }
        }
    }
}

struct Plane {
    wide: Vec<i16>,
    bytes: Vec<u8>,
    w: usize,
    h: usize,
    stride: usize,
    blocks: Vec<Neighbor>,
}
impl Plane {
    fn new(w: usize, h: usize, empty: Neighbor) -> Self {
        let stride = 1 + w.next_multiple_of(16) / 8;
        Self {
            wide: Vec::new(),
            bytes: vec![0; w * h],
            w,
            h,
            stride,
            blocks: vec![empty; 3 * stride],
        }
    }
    fn write(&mut self, x: usize, y: usize, field: bool, a: [i32; 64]) {
        for r in 0..8.min(self.h.saturating_sub(y * 8)) {
            for c in 0..8.min(self.w.saturating_sub(x * 8)) {
                // Field transforms place the two luma block rows on opposite
                // line parities. Chroma remains in frame order (10.5.1).
                let row = if field {
                    16 * (y / 2) + 2 * r + y % 2
                } else {
                    8 * y + r
                };
                let index = row * self.w + 8 * x + c;
                if self.wide.is_empty() {
                    self.bytes[index] = a[8 * r + c].clamp(0, 255) as u8;
                } else {
                    self.wide[index] = a[8 * r + c] as i16;
                }
            }
        }
    }
}
// Progressive TTMB and TTBLK prefixes, ST 421 tables 54–56 and 62–64.
// A leading one preserves leading zeroes. Both sets use the same eight
// shape/pattern indices. TTMB indices 8..15 keep the shape for the MB.
fn transform_code(b: &mut Bits, q: usize, first: bool) -> Option<usize> {
    const MB: [[u16; 16]; 3] = [
        [
            7, 110, 223, 4, 54, 53, 5, 12, 52, 1777, 889, 891, 7104, 7105, 3553, 890,
        ],
        [
            14, 22, 19, 23, 31, 30, 8, 10, 6, 148, 145, 75, 73, 289, 149, 288,
        ],
        [
            14, 8, 30, 37, 10, 11, 19, 31, 6, 1153, 289, 73, 2305, 577, 145, 2304,
        ],
    ];
    const BLOCK: [[u16; 8]; 3] = [
        [7, 49, 48, 4, 50, 51, 5, 13],
        [7, 24, 25, 11, 8, 9, 13, 10],
        [5, 12, 27, 26, 14, 15, 8, 9],
    ];
    let rate = usize::from(q >= 5) + usize::from(q >= 13);
    let codes: &[u16] = if first { &MB[rate] } else { &BLOCK[rate] };
    let mut prefix = 1;
    for _ in 0..12 {
        prefix = prefix * 2 + b.get(1)? as u16;
        if let Some(code) = codes.iter().position(|&v| v == prefix) {
            return Some(code);
        }
    }
    None
}
const SHAPE: [(usize, usize); 8] = [
    (0, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 0),
];
// Progressive ST 421 tables 65–68, 236–241. The coefficient arrays
// use a packed subblock stride, not the destination plane stride.
fn submask(b: &mut Bits, q: usize, kind: usize) -> Option<usize> {
    if kind == 0 {
        return Some(1);
    }
    if kind != 3 {
        return Some(if !b.flag()? {
            3
        } else if !b.flag()? {
            1
        } else {
            2
        });
    }
    const PREFIX: [[u8; 15]; 3] = [
        [46, 44, 39, 43, 41, 90, 18, 42, 91, 40, 16, 38, 17, 47, 3],
        [30, 8, 24, 31, 26, 36, 55, 29, 37, 25, 57, 19, 56, 54, 5],
        [13, 14, 18, 10, 24, 32, 60, 11, 33, 19, 61, 17, 51, 50, 31],
    ];
    let codes = PREFIX[usize::from(q >= 5) + usize::from(q >= 13)];
    let mut prefix = 1;
    for _ in 0..6 {
        prefix = prefix * 2 + b.get(1)? as u8;
        if let Some(i) = codes.iter().position(|&v| v == prefix) {
            return Some(i + 1);
        }
    }
    None
}
fn scan(kind: usize, advanced: bool) -> &'static [usize] {
    match (kind, advanced) {
        (0, _) => &super::INTER,
        (1, false) => &[
            0, 1, 2, 8, 3, 9, 10, 16, 4, 11, 17, 24, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28,
            14, 22, 29, 7, 30, 15, 23, 31,
        ],
        (2, false) => &[
            0, 4, 1, 8, 5, 12, 9, 2, 16, 6, 13, 20, 10, 24, 17, 14, 28, 21, 18, 3, 25, 29, 7, 22,
            11, 26, 15, 30, 19, 23, 27, 31,
        ],
        (1, true) => &[
            0, 8, 1, 16, 2, 9, 10, 3, 24, 17, 4, 11, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28,
            14, 22, 29, 7, 30, 15, 23, 31,
        ],
        (2, true) => &[
            0, 1, 4, 2, 5, 8, 9, 12, 6, 16, 13, 10, 20, 3, 17, 14, 24, 7, 28, 21, 18, 25, 29, 22,
            11, 26, 15, 30, 19, 23, 27, 31,
        ],
        _ => &[0, 4, 8, 1, 5, 12, 9, 2, 6, 10, 13, 3, 7, 14, 11, 15],
    }
}
fn inverse(a: [i32; 64]) -> [i32; 64] {
    rect_inverse(a, 8, 8)
}
fn rect_inverse(a: [i32; 64], w: usize, h: usize) -> [i32; 64] {
    const SHORT: [[i32; 4]; 2] = [[17, 22, 17, 10], [17, 10, -17, -22]];
    const ROWS: [[i32; 8]; 4] = [
        [12, 16, 16, 15, 12, 9, 6, 4],
        [12, 15, 6, -4, -12, -16, -16, -9],
        [12, 9, -6, -16, -12, 4, 16, 15],
        [12, 4, -16, -9, 12, 15, -6, -16],
    ];
    let pass = |input: [i32; 64], len: usize, vertical: bool| {
        let mut out = [0; 64];
        let count = w * h / len;
        for x in 0..len {
            for y in 0..count {
                let mut sum = if vertical { 64 + i32::from(x >= 4) } else { 4 };
                let row = x.min(len - 1 - x);
                for k in 0..len {
                    let weight = if len == 8 {
                        ROWS[row][k]
                    } else {
                        SHORT[row][k]
                    };
                    sum += input[y * len + k]
                        * if x >= len / 2 && k % 2 == 1 {
                            -weight
                        } else {
                            weight
                        };
                }
                out[x * count + y] = sum >> if vertical { 7 } else { 3 };
            }
        }
        out
    };
    pass(pass(a, w, false), h, true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transform_prefixes_require_complete_input() {
        // Only the first three bits of the medium-rate 00100000
        // macroblock prefix are available.
        let mut b = Bits::new(&[0x20]);
        b.end = 3;
        assert!(transform_code(&mut b, 7, true).is_none());
        assert_eq!(transform_code(&mut Bits::new(&[0x20]), 7, true), Some(15));
        for q in [4, 5, 12, 13] {
            let mut b = Bits::new(&[]);
            assert!(transform_code(&mut b, q, false).is_none());
            assert!(submask(&mut b, q, 3).is_none());
        }
    }
    #[test]
    fn interlace_sequence_requires_progressive_frame_mode() {
        let header = [
            0, 0, 1, 15, 0xd2, 0xd4, 4, 0xf0, 0x3b, 0x48, 0x80, 0, 0, 1, 14, 0x44, 0x18, 0x80,
        ];
        let seq = Sequence::wvc1(&header, 160, 120).unwrap();
        let skipped = |bits| seq.repeats(&[0, 0, 1, 13, bits], 160, 120);
        assert!(skipped(0x7c).is_some());
        // Neither interlaced frame nor field mode may alias a reference.
        assert!(skipped(0xbe).is_none());
        assert!(skipped(0xfe).is_none());
    }
    #[test]
    fn vertical_ac_and_rejection() {
        let seq = Sequence::wmv3(&[0x46, 0xa1, 0x80, 0x0d]).unwrap();
        let data = [0, 12, 242, 168, 51, 112, 16, 224];
        let frame = seq.decode(&data, 16, 16).unwrap();
        assert_eq!(frame[0], 180);
        assert_eq!(frame[7 * 16], 108);
        assert!(seq.decode(&data[..6], 16, 16).is_none());
        assert!(seq.decode(&[0x20, 0, 0, 0], 16, 16).is_none());
        assert!(Sequence::wmv3(&[0x46, 0xa1]).is_none());
        assert!(Sequence::wmv3(&[0xc6, 0xa1, 0x80, 0x0d]).is_none());
    }
}

#[cfg(test)]
mod plane_tests {
    use super::*;
    #[test]
    fn all_tile_values_and_differential_prediction() {
        // Exercise each prefix, including truncated and unused encodings.
        let mut masks = [0usize; 64];
        for bits in 0..8192u16 {
            let bytes = (bits << 3).to_be_bytes();
            let mut b = Bits::new(&bytes);
            b.end = 13;
            if let Some(mask) = tile(&mut b) {
                if bits & ((1 << (13 - b.pos)) - 1) == 0 {
                    masks[mask as usize] += 1
                }
            }
        }
        assert_eq!(masks, [1; 64]);
        assert!(tile(&mut Bits::new(&[0x18])).is_none());
        for (bytes, expected) in [
            ([0b01100100, 0], [true, false, false, false, false, false]),
            ([0b00001001, 0], [true, true, true, true, true, true]),
        ] {
            assert_eq!(
                bitplane(&mut Bits::new(&bytes), 3, 2).unwrap().unwrap(),
                expected
            );
        }
    }
}

#[cfg(test)]
mod syntax_tests {
    use super::*;
    #[test]
    fn interlaced_block_patterns_and_modes_are_prefix_free() {
        for codes in INTER_CBP
            .iter()
            .map(|t| &t[1..])
            .chain(FIELD_MV.iter().map(|t| &t[..]))
            .chain(QUAD_MASK.iter().map(|t| &t[..]))
            .chain(INTER_FOUR.iter().map(|t| &t[..]))
            .chain(FIELD_MIXED.iter().map(|t| &t[..]))
            .chain(FIELD_ONE.iter().map(|t| &t[..]))
            .chain(INTER_ONE.iter().map(|t| &t[..]))
        {
            for (idx, &code) in codes.iter().enumerate() {
                let width = code.ilog2() as usize;
                let bytes = (code << (32 - width)).to_be_bytes();
                let mut b = Bits::new(&bytes);
                assert_eq!(inter_symbol(&mut b, codes), Some(idx));
                assert_eq!(b.pos, width);
                b.pos = 0;
                b.end = width - 1;
                assert!(inter_symbol(&mut b, codes).is_none());
            }
        }
    }
    #[test]
    fn motion_prefixes_and_truncated_differentials() {
        for (book, codes) in IMV.iter().enumerate() {
            for (i, &code) in codes.iter().enumerate() {
                let width = code.ilog2() as usize;
                let bytes = (u64::from(code) << (64 - width)).to_be_bytes();
                for extend in 0..4 {
                    let widths = [(i + 1) % 9, (i + 1) / 9];
                    let mut expected = [0; 2];
                    let mut length = width;
                    if i == 71 {
                        length += WIDTHS[0].iter().sum::<usize>();
                    } else {
                        for (axis, n) in widths.into_iter().enumerate() {
                            if n > 0 {
                                let extra = (extend >> axis) & 1;
                                length += n + extra;
                                expected[axis] = if extra == 1 {
                                    (1 << n) - 1
                                } else {
                                    1 << (n - 1)
                                };
                            }
                        }
                    }
                    let mut b = Bits::new(&bytes);
                    assert_eq!(interlace_delta(&mut b, book, 0, extend), Some(expected));
                    assert_eq!(b.pos, length);
                    b.pos = 0;
                    b.end = length - 1;
                    assert_eq!(interlace_delta(&mut b, book, 0, extend), None);
                }
            }
        }
    }

    #[test]
    fn reject_invalid_quantizer_signalling() {
        for (mode, q, byte) in [(3, 1, 0), (2, 31, 0), (2, 5, 0xe0), (1, 30, 0x84)] {
            assert!(QuantMap::read(&mut Bits::new(&[byte]), mode, q).is_none());
        }
        assert!(QuantMap::read(&mut Bits::new(&[]), 1, 8).is_none());
        for byte in [0xe0, 0xc0] {
            assert!(
                QuantMap::Explicit
                    .block(&mut Bits::new(&[byte]), 29, 0, 0, 1, 1)
                    .is_none()
            );
        }
    }
    #[test]
    fn boundaries_do_not_consume_macroblock_bits() {
        for (n, mask) in [1, 2, 4, 8].into_iter().enumerate() {
            let map = QuantMap::Boundary(mask, 17);
            for (i, (x, y)) in [(0, 1), (1, 0), (2, 1), (1, 2), (1, 1)]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    map.block(&mut Bits::new(&[]), 8, x, y, 3, 3),
                    Some(if n == i { 17 } else { 8 })
                );
            }
        }
    }
}
