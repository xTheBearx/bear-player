//! Read the VP8 frame tag and first partition before scheduling reconstruction.
use super::*;

struct Segments {
    enabled: bool,
    update: bool,
    probs: [u8; 3],
}

struct References {
    refresh: [bool; 3],
    copy: [usize; 3],
    saved: Option<(motion::Context, [u8; 1056])>,
    skip: Option<u8>,
}

struct BlockSettings {
    key: bool,
    segments: Segments,
    levels: [i32; 4],
    adjust: bool,
    skip: Option<u8>,
}

struct Header {
    version: u32,
    size: [usize; 2],
    shown: bool,
    settings: BlockSettings,
    references: References,
    parts: Vec<Range<usize>>,
    steps: [residual::Steps; 4],
    filter: Loop,
}
fn partitions(data: &[u8], start: usize, size: usize, r: &mut Reader) -> Option<Vec<Range<usize>>> {
    let count = 1 << r.take(2);
    let mut at = size + 3 * (count - 1);
    let mut left = data.len().checked_sub(at)?;
    let mut parts = Vec::with_capacity(count);
    for i in 0..count {
        let mut n = left;
        if i + 1 < count {
            let b = &data[size + 3 * i..][..3];
            n = u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize;
        }
        left = left.checked_sub(n)?;
        parts.push(start + at..start + at + n);
        at += n;
    }
    Some(parts)
}

impl References {
    fn settings(
        &self,
        key: bool,
        segments: Segments,
        levels: [i32; 4],
        adjust: bool,
    ) -> BlockSettings {
        BlockSettings {
            key,
            segments,
            levels,
            adjust,
            skip: self.skip,
        }
    }
    fn outcome(self, frame: Arc<Frame>, map: Vec<u8>, shown: bool) -> Outcome {
        Outcome {
            frame,
            map,
            shown,
            saved: self.saved,
            refresh: self.refresh,
            copy: self.copy,
        }
    }
}
impl Decoder {
    fn reset_key_frame(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        if b.get(3..6)? != [157, 1, 42] {
            return None;
        }
        // The upper bits ask for scaling, which players ignore.
        let read = |at: usize| Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]) & 16383);
        let size = [read(6)? as usize, read(8)? as usize];
        if size.contains(&0) || size.iter().any(|&v| v > 8192) {
            return None;
        }
        if size != self.size {
            self.map.clear();
        }
        self.refs = Default::default();
        self.size = size;
        self.context = Default::default();
        self.probs = COEFF;
        self.seg = Default::default();
        self.absolute = false;
        self.adjust = [0; 8];
        if m.w == 0 {
            m.dimensions(size[0], size[1], m.fps)?;
        }
        Some(())
    }

    fn update_segments(&mut self, r: &mut Reader) {
        self.absolute = r.flag();
        for (i, values) in self.seg.iter_mut().enumerate() {
            for v in values {
                *v = if r.flag() { r.signed(7 - i) } else { 0 };
            }
        }
    }
    fn segment_probs(r: &mut Reader, segprob: &mut [u8; 3]) {
        for p in segprob {
            if r.flag() {
                *p = r.take(8) as u8;
            }
        }
    }
    fn segments(&mut self, r: &mut Reader, blocks: usize) -> Segments {
        let segmented = r.flag();
        let mut update = false;
        let mut segprob = [255; 3];
        self.map.resize(blocks, 0);
        if segmented {
            update = r.flag();
            if r.flag() {
                self.update_segments(r);
            }
            if update {
                Self::segment_probs(r, &mut segprob);
            }
        }
        Segments {
            enabled: segmented,
            update,
            probs: segprob,
        }
    }
    fn loop_filter(&mut self, r: &mut Reader, key: bool) -> (Loop, i32, bool) {
        let filter = Loop {
            on: false,
            simple: r.flag(),
            key,
            sharp: 0,
        };
        let level = r.take(6) as i32;
        let filter = Loop {
            on: level != 0,
            sharp: r.take(3) as i16,
            ..filter
        };
        let adjust = r.flag();
        if adjust && r.flag() {
            for v in &mut self.adjust {
                if r.flag() {
                    *v = r.signed(6);
                }
            }
        }
        (filter, level, adjust)
    }

    fn update_probs(&mut self, r: &mut Reader, key: bool) -> Option<u8> {
        for (p, u) in self.probs.iter_mut().zip(UPDATE) {
            if r.bit(u) {
                *p = r.take(8) as u8;
            }
        }
        let skip = r.flag().then(|| r.take(8) as u8);
        if !key {
            self.context.header(r);
        }
        skip
    }
    fn references(&mut self, r: &mut Reader, key: bool) -> Option<References> {
        let mut refresh = [true; 3];
        let mut copy = [0; 3];
        if !key {
            refresh[1] = r.flag();
            refresh[2] = r.flag();
            for k in 1..3 {
                if !refresh[k] {
                    copy[k] = r.take(2);
                }
            }
            self.context.bias[2] = r.flag();
            self.context.bias[3] = r.flag();
        }
        let keep = r.flag();
        if !key {
            refresh[0] = r.flag();
        }
        let saved = (!keep).then(|| (self.context.clone(), self.probs));
        let skip = self.update_probs(r, key);
        if !r.intact() {
            return None;
        }
        Some(References {
            refresh,
            copy,
            saved,
            skip,
        })
    }
}
impl Decoder {
    fn mode(
        &mut self,
        r: &mut Reader,
        (mb, before): (&mut Mb, &[Mb]),
        (above, left): (&mut [u8], &mut [u8]),
        (size, settings): ([usize; 2], &BlockSettings),
    ) {
        let index = before.len();
        let segments = &settings.segments;
        if segments.update {
            self.map[index] = r.tree(&[2, 4, 0, -1, -2, -3], &segments.probs) as u8;
        }
        mb.segment = self.map[index] & 3;
        if let Some(p) = settings.skip {
            mb.skip = r.bit(p);
        }
        if !settings.key && r.bit(self.context.choice[0]) {
            self.context.modes(r, mb, before, size);
        } else {
            self.context.intra(r, mb, settings.key, (above, left));
        }

        mb.level = self.level(mb, settings.levels[mb.segment as usize], settings.adjust);
    }
    fn decode_modes(
        &mut self,
        r: &mut Reader,
        [cols, rows]: [usize; 2],
        settings: &BlockSettings,
    ) -> (Box<Modes>, usize) {
        let mut above = vec![0; cols * 4];
        let mut modes: Box<Modes> = self.shop.tools.take();
        let blocks = &mut modes.0;
        blocks.clear();
        blocks.resize(cols * rows, Mb::default());
        let mut complete = 0;
        while complete < rows && r.intact() {
            let y = complete;
            let mut left = [0; 4];
            for x in 0..cols {
                let index = y * cols + x;
                let (before, rest) = blocks.split_at_mut(index);
                let mb = &mut rest[0];
                self.mode(
                    r,
                    (mb, before),
                    (&mut above[x * 4..][..4], &mut left),
                    ([cols, rows], settings),
                );
            }
            complete += 1;
        }
        (modes, complete)
    }
    fn level(&self, mb: &Mb, mut level: i32, adjust: bool) -> u8 {
        if adjust {
            level += self.adjust[mb.reference as usize]
                + match mb.mode {
                    B_PRED => self.adjust[4],
                    5 => self.adjust[5],
                    6..=8 => self.adjust[6],
                    SPLIT => self.adjust[7],
                    _ => 0,
                };
        }
        level.clamp(0, 63) as u8
    }

    fn tag(&mut self, m: &mut Media, b: &[u8]) -> Option<u32> {
        let first = b.first_chunk::<3>()?;
        let tag = u32::from_le_bytes([first[0], first[1], first[2], 0]);
        let key = tag & 1 == 0;
        let version = tag >> 1 & 7;
        if version > 3 {
            return None;
        }
        if key {
            self.reset_key_frame(m, b)?;
        } else if self.refs.iter().any(Option::is_none) {
            return None;
        }
        Some(tag)
    }
    fn parameters(
        &self,
        r: &mut Reader,
        level: i32,
        segments: &Segments,
    ) -> ([residual::Steps; 4], [i32; 4]) {
        let quant = r.take(7) as i32;
        let mut delta = [0; 5];
        for v in &mut delta {
            if r.flag() {
                *v = r.signed(4);
            }
        }
        // Quantizers and filter levels of each segment.
        let param = |base: i32, j: usize, i: usize| match (segments.enabled, self.absolute) {
            (false, _) => base,
            (_, true) => self.seg[j][i],
            _ => self.seg[j][i] + base,
        };
        let steps: [_; 4] =
            std::array::from_fn(|i| residual::Steps::new(param(quant, 0, i).clamp(0, 127), delta));
        let levels: [_; 4] = std::array::from_fn(|i| param(level, 1, i).clamp(0, 63));
        (steps, levels)
    }
    fn parse<'a>(&mut self, b: &'a [u8], tag: u32) -> Option<(Header, Reader<'a>)> {
        let key = tag & 1 == 0;
        let [cols, rows] = self.size.map(|v| v.div_ceil(16));
        let size = (tag >> 5) as usize;
        let start = if key { 10 } else { 3 };
        let data = b.get(start..)?;
        let mut r = Reader::new(data.get(..size)?);
        if key {
            r.take(2);
        }
        let segments = self.segments(&mut r, cols * rows);
        let (filter, level, adjust) = self.loop_filter(&mut r, key);
        let parts = partitions(data, start, size, &mut r)?;

        let (steps, levels) = self.parameters(&mut r, level, &segments);
        let references = self.references(&mut r, key)?;

        let settings = references.settings(key, segments, levels, adjust);
        let header = Header {
            version: tag >> 1 & 7,
            size: [cols, rows],
            shown: tag & 16 != 0,
            settings,
            references,
            parts,
            steps,
            filter,
        };
        Some((header, r))
    }
    fn allocate(&self) -> ([Plane<Writer<u16>>; 3], Finish, Arc<Frame>) {
        let planes: [_; 3] = std::array::from_fn(|i| {
            let [w, h] = self.size.map(|v| if i == 0 { v } else { v.div_ceil(2) });
            Plane::new(w, h, &self.shop.samples[usize::from(i > 0)])
        });
        let lines = Finish(Default::default());
        let frame = Arc::new(Frame {
            planes: planes.each_ref().map(Plane::share),
            lines: lines.0.clone(),
        });

        (planes, lines, frame)
    }
    /// Read everything about a frame but its coefficients.
    pub(super) fn prepare(&mut self, m: &mut Media, b: &[u8]) -> Option<(Task, Outcome)> {
        let tag = self.tag(m, b)?;
        let (header, mut r) = self.parse(b, tag)?;
        let map = if header.settings.segments.update {
            self.map.clone()
        } else {
            vec![]
        };

        let (modes, complete) = self.decode_modes(&mut r, header.size, &header.settings);
        let (planes, lines, frame) = self.allocate();
        let task = Task {
            version: header.version,
            size: header.size,
            rows: complete,
            damaged: !r.intact(),
            blocks: modes,
            refs: self.refs.clone(),
            planes,
            parts: header.parts,
            probs: self.probs,
            steps: header.steps,
            filter: header.filter,
            lines,
        };
        let outcome = header.references.outcome(frame, map, header.shown);
        Some((task, outcome))
    }
}

#[test]
fn key_frame_bounds_and_partial_first_partitions() {
    let file = crate::codec_tests::fixture(include_str!("../../tests/fixtures/vp8.ivf.b64"));
    let n = u32::from_le_bytes(file[32..36].try_into().unwrap()) as usize;
    let frame = &file[44..44 + n];
    let mut m = Media::default();
    let mut d = Decoder::default();
    for len in [0, 2, 3, 5, 9, 10, 11] {
        assert!(d.prepare(&mut m, &frame[..len]).is_none());
    }
    let (task, outcome) = d.prepare(&mut m, frame).unwrap();
    assert_eq!(d.size, [50, 34]);
    assert_eq!(task.size, [4, 3]);
    assert_eq!(task.rows, 3);
    assert_eq!(task.parts.last().unwrap().end, n);
    assert!(!task.damaged);
    assert!(outcome.shown);
    assert_eq!(outcome.refresh, [true; 3]);
    let mut broken = frame.to_vec();
    broken[3] = 0;
    assert!(d.prepare(&mut m, &broken).is_none());
}
