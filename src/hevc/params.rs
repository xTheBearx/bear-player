use super::*;
#[derive(Default, Clone)]
pub struct Sequence {
    pub scaling: Option<residual::Scaling>,
    pub w: usize,
    pub h: usize,
    pub width: usize,
    pub height: usize,
    pub ctb: usize,
    pub min: usize,
    pub depth: usize,
    pub bits: usize,
    pub min_t: usize,
    pub max_t: usize,
    pub max_split: [usize; 2],
    pub sao: bool,
    pub amp: bool,
    pub temporal: bool,
    pub smoothing: bool,
    pub sets: Vec<Vec<(i32, bool)>>,
    pub fps: f64,
}
fn short(r: &mut Bits, sets: &[Vec<(i32, bool)>], slice: bool) -> Option<Vec<(i32, bool)>> {
    let mut v = Vec::new();
    if !sets.is_empty() && r.flag()? {
        let offset = if slice { r.ue()? } else { 0 };
        let prev = sets.get(sets.len().checked_sub(offset + 1)?)?;
        let delta = if r.flag()? { -1 } else { 1 } * (1 + r.ue()? as i32);
        for &(n, _) in prev.iter().chain(&[(0, false)]) {
            let used = r.flag()?;
            if (used || r.flag()?) && n + delta != 0 {
                v.push((n + delta, used))
            }
        }
        v.sort_by_key(|p| (p.0 > 0, p.0.abs()))
    } else {
        let neg = r.ue()?;
        let pos = r.ue()?;
        if neg + pos > 16 {
            return None;
        }
        for (count, d) in [(neg, -1), (pos, 1)] {
            let mut n = 0;
            for _ in 0..count {
                n += d * (1 + r.ue()? as i32);
                v.push((n, r.flag()?))
            }
        }
    }
    (v.len() <= 16).then_some(v)
}
impl Sequence {
    pub fn parse(r: &mut Bits) -> Option<Self> {
        r.skip(4)?;
        let sub = r.get(3)?;
        r.skip(97)?;
        let mut flags = vec![];
        for _ in 0..sub {
            flags.push(r.get(2)?)
        }
        if sub != 0 {
            r.skip(2 * (8 - sub))?
        }
        for f in flags {
            if f & 2 != 0 {
                r.skip(88)?
            }
            if f & 1 != 0 {
                r.skip(8)?
            }
        }
        r.ue()?;
        if r.ue()? != 1 {
            return None;
        }
        let w = r.ue()?;
        let h = r.ue()?;
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            return None;
        }
        let (mut width, mut height) = (w, h);
        if r.flag()? {
            if r.ue()? != 0 {
                return None;
            }
            width = w.checked_sub(2 * r.ue()?)?;
            if r.ue()? != 0 {
                return None;
            }
            height = h.checked_sub(2 * r.ue()?)?;
        }
        let depth = 8 + r.ue()?;
        if depth > 10 || depth != 8 + r.ue()? {
            return None;
        }
        let bits = 4 + r.ue()?;
        if bits > 16 {
            return None;
        }
        for _ in if r.flag()? { 0 } else { sub }..=sub {
            r.ue()?;
            r.ue()?;
            r.ue()?;
        }
        let min = 3 + r.ue()?;
        let ctb = min + r.ue()?;
        let min_t = 2 + r.ue()?;
        let max_t = min_t + r.ue()?;
        if ctb > 6
            || min_t >= min
            || max_t > 5
            || max_t > ctb
            || w % (1 << min) != 0
            || h % (1 << min) != 0
        {
            return None;
        }
        let max_split = [r.ue()?, r.ue()?];
        let scaling = if r.flag()? {
            let explicit = r.flag()?;
            Some(residual::Scaling::parse(r, explicit)?)
        } else {
            None
        };
        let amp = r.flag()?;
        let sao = r.flag()?;
        if r.flag()? {
            return None;
        }
        let count = r.ue()?;
        if count > 64 {
            return None;
        }
        let mut sets = vec![];
        for _ in 0..count {
            sets.push(short(r, &sets, false)?)
        }
        if r.flag()? {
            return None;
        }
        let temporal = r.flag()?;
        let smoothing = r.flag()?;
        let mut fps = 25.;
        if r.flag()? {
            if r.flag()? && r.get(8)? == 255 {
                r.skip(32)?
            }
            if r.flag()? {
                r.skip(1)?
            }
            if r.flag()? {
                r.skip(4)?;
                if r.flag()? {
                    r.skip(24)?
                }
            }
            if r.flag()? {
                r.ue()?;
                r.ue()?;
            }
            r.skip(3)?;
            if r.flag()? {
                for _ in 0..4 {
                    r.ue()?;
                }
            }
            if r.flag()? {
                let units = r.get(32)?;
                fps = r.get(32)? as f64 / units as f64;
            }
        }
        Some(Self {
            w,
            h,
            width,
            height,
            depth,
            bits,
            min,
            ctb,
            min_t,
            max_t,
            max_split,
            scaling,
            sao,
            amp,
            temporal,
            smoothing,
            sets,
            fps,
        })
    }
}
#[derive(Default, Clone)]
pub struct Parameters {
    pub tiles: Option<Tiles>,
    pub dependent: bool,
    pub scaling: Option<residual::Scaling>,
    pub output: bool,
    pub extra: usize,
    pub hide: bool,
    pub init: bool,
    pub refs: [usize; 2],
    pub qp: i32,
    pub constrained: bool,
    pub skip: bool,
    pub qdepth: Option<usize>,
    pub chroma: [i32; 2],
    pub offset: bool,
    pub weight: [bool; 2],
    pub loss: bool,
    pub sync: bool,
    pub across: bool,
    pub override_filter: bool,
    pub disable: bool,
    pub beta: i32,
    pub tc: i32,
    pub lists: bool,
    pub parallel: usize,
    pub extension: bool,
}
impl Parameters {
    pub fn parse(r: &mut Bits) -> Option<Self> {
        r.ue()?;
        r.ue()?;
        let mut p = Self {
            dependent: r.flag()?,
            output: r.flag()?,
            extra: r.get(3)?,
            hide: r.flag()?,
            init: r.flag()?,
            refs: [1 + r.ue()?, 1 + r.ue()?],
            qp: 26 + r.se()?,
            constrained: r.flag()?,
            skip: r.flag()?,
            ..Default::default()
        };
        if r.flag()? {
            p.qdepth = Some(r.ue()?)
        }
        p.chroma = [r.se()?, r.se()?];
        p.offset = r.flag()?;
        p.weight = [r.flag()?, r.flag()?];
        p.loss = r.flag()?;
        let tiled = r.flag()?;
        p.sync = r.flag()?;
        if tiled {
            p.tiles = Some(Tiles::parse(r)?)
        }
        p.across = r.flag()?;
        if r.flag()? {
            p.override_filter = r.flag()?;
            p.disable = r.flag()?;
            if !p.disable {
                p.beta = 2 * r.se()?;
                p.tc = 2 * r.se()?
            }
        }
        if r.flag()? {
            p.scaling = Some(residual::Scaling::parse(r, true)?)
        }
        p.lists = r.flag()?;
        p.parallel = 2 + r.ue()?;
        p.extension = r.flag()?;
        Some(p)
    }
}
#[derive(Default)]
pub struct Slice {
    pub first: usize,
    pub across: bool,
    pub kind: usize,
    pub poc: i32,
    pub qp: i32,
    pub chroma: [i32; 2],
    pub sao: [bool; 2],
    pub init: usize,
    pub disabled: bool,
    pub beta: i32,
    pub tc: i32,
    pub offsets: Vec<usize>,
    pub refs: [Vec<i32>; 2],
    pub temporal: bool,
    pub merge: usize,
    pub mvd_zero: bool,
    pub denom: [usize; 3],
    pub weights: [Vec<[(i32, i32); 3]>; 2],
    pub col: Option<(usize, i32)>,
    pub keep: Vec<i32>,
}
impl Slice {
    pub fn parse(r: &mut Bits, ty: usize, s: &Sequence, p: &Parameters, prev: i32) -> Option<Self> {
        let leading = r.flag()?;
        if (16..=23).contains(&ty) {
            r.skip(1)?
        }
        r.ue()?;
        let count = s.w.div_ceil(1 << s.ctb) * s.h.div_ceil(1 << s.ctb);
        let first = if leading {
            0
        } else {
            if p.dependent && r.flag()? {
                return None;
            }
            let n = r.get(count.next_power_of_two().ilog2() as usize)?;
            if n == 0 || n >= count {
                return None;
            }
            n
        };
        r.skip(p.extra)?;
        let mut h = Self {
            first,
            kind: r.ue()?,
            qp: p.qp,
            chroma: p.chroma,
            disabled: p.disable,
            beta: p.beta,
            tc: p.tc,
            ..Default::default()
        };
        if h.kind > 2 || p.output && !r.flag()? {
            return None;
        }
        let mut set = vec![];
        if !matches!(ty, 19 | 20) {
            let lsb = r.get(s.bits)? as i32;
            let size = 1 << s.bits;
            let mut diff = lsb - (prev & (size - 1));
            if diff < 0 && diff <= -size / 2 {
                diff += size
            } else if diff > size / 2 {
                diff -= size
            }
            h.poc = prev.checked_add(diff)?;
            set = if !r.flag()? {
                short(r, &s.sets, true)?
            } else {
                let i = if s.sets.len() < 2 {
                    0
                } else {
                    r.get(s.sets.len().next_power_of_two().ilog2() as usize)?
                };
                s.sets.get(i)?.clone()
            };
            h.temporal = s.temporal && r.flag()?;
        }
        for &(v, _) in &set {
            h.keep.push(h.poc.checked_add(v)?)
        }
        if s.sao {
            h.sao = [r.flag()?, r.flag()?]
        }
        let mut swap = false;
        if h.kind < 2 {
            let mut count = p.refs;
            if r.flag()? {
                count[0] = 1 + r.ue()?;
                if h.kind == 0 {
                    count[1] = 1 + r.ue()?
                }
            }
            let used = set.iter().filter(|e| e.1).map(|e| e.0).collect::<Vec<_>>();
            if used.is_empty() {
                return None;
            }
            for i in 0..2 - h.kind {
                if count[i] > 16 || p.lists && used.len() > 1 && r.flag()? {
                    return None;
                }
                let k = if i == 1 {
                    used.partition_point(|&v| v < 0)
                } else {
                    0
                };
                for j in 0..count[i] {
                    h.refs[i].push(h.poc.checked_add(used[(j + k) % used.len()])?)
                }
            }
            h.mvd_zero = h.kind == 0 && r.flag()?;
            swap = p.init && r.flag()?;
            if h.temporal {
                let i = if h.kind == 0 && !r.flag()? { 1 } else { 0 };
                let idx = if count[i] > 1 { r.ue()? } else { 0 };
                h.col = Some((i, *h.refs[i].get(idx)?));
            }
            if p.weight[1 - h.kind] {
                let y = r.ue()?;
                if y > 7 {
                    return None;
                }
                let uv = usize::try_from((y as i32).checked_add(r.se()?)?).ok()?;
                if uv > 7 {
                    return None;
                }
                h.denom = [y, uv, uv];
                for (i, &n) in count[..2 - h.kind].iter().enumerate() {
                    let flags = [r.get(n)?, r.get(n)?];
                    for j in 0..n {
                        let mut weights = [(0, 0); 3];
                        for c in 0..3 {
                            let shift = h.denom[c];
                            let mut w = 1 << shift;
                            let mut off = 0;
                            if flags[c.min(1)] & (1 << (n - 1 - j)) != 0 {
                                let delta = r.se()?;
                                off = r.se()?;
                                if !(-128..128).contains(&delta) || !(-512..512).contains(&off) {
                                    return None;
                                }
                                w += delta;
                                if c > 0 {
                                    off = (off + 128 - ((128 * w) >> shift)).clamp(-128, 127)
                                }
                            }
                            weights[c] = (w, off << (s.depth - 8));
                        }
                        h.weights[i].push(weights)
                    }
                }
            }
            h.merge = 5usize.checked_sub(r.ue()?)?;
            if h.merge == 0 {
                return None;
            }
        }
        h.init = if h.kind == 2 {
            0
        } else if swap {
            1 + h.kind
        } else {
            2 - h.kind
        };
        h.qp += r.se()?;
        if !(-12..=51).contains(&h.qp) {
            return None;
        }
        if p.offset {
            for v in &mut h.chroma {
                *v += r.se()?
            }
        }
        if p.override_filter && r.flag()? {
            h.disabled = r.flag()?;
            if !h.disabled {
                h.beta = 2 * r.se()?;
                h.tc = 2 * r.se()?
            }
        }
        h.across = p.across && (!h.disabled || h.sao.contains(&true)) && r.flag()?;
        if p.sync || p.tiles.is_some() {
            let n = r.ue()?;
            if n > 0 {
                if n >= count {
                    return None;
                }
                let bits = r.ue()? + 1;
                for _ in 0..n {
                    h.offsets.push(1 + r.get(bits)?)
                }
            }
        }
        if p.extension {
            let n = r.ue()?;
            r.skip(n * 8)?
        }
        if !r.flag()? {
            return None;
        }
        while r.pos % 8 != 0 {
            if r.flag()? {
                return None;
            }
        }
        Some(h)
    }
}

#[derive(Clone)]
pub struct Tiles {
    cols: usize,
    rows: usize,
    widths: Vec<usize>,
    heights: Vec<usize>,
    pub across: bool,
}
impl Tiles {
    fn parse(r: &mut Bits) -> Option<Self> {
        let cols = r.ue()? + 1;
        let rows = r.ue()? + 1;
        if cols > 20 || rows > 22 {
            return None;
        }
        let uniform = r.flag()?;
        let mut lengths = |n| -> Option<Vec<usize>> {
            if uniform {
                return Some(vec![]);
            }
            (1..n).map(|_| Some(1 + r.ue()?)).collect()
        };
        Some(Self {
            cols,
            rows,
            widths: lengths(cols)?,
            heights: lengths(rows)?,
            across: r.flag()?,
        })
    }
    fn bounds(len: usize, n: usize, sizes: &[usize]) -> Option<Vec<usize>> {
        if n > len {
            return None;
        }
        if sizes.is_empty() {
            return Some((0..=n).map(|k| k * len / n).collect());
        }
        let mut out = vec![0];
        for &s in sizes {
            let end = out.last()? + s;
            if end >= len {
                return None;
            }
            out.push(end)
        }
        out.push(len);
        Some(out)
    }
    pub fn layout(&self, w: usize, h: usize) -> Option<Vec<[usize; 4]>> {
        let cols = Self::bounds(w, self.cols, &self.widths)?;
        let rows = Self::bounds(h, self.rows, &self.heights)?;
        let mut out = vec![];
        for y in rows.windows(2) {
            for x in cols.windows(2) {
                out.push([x[0], x[1], y[0], y[1]])
            }
        }
        Some(out)
    }
}

#[test]
fn nonuniform_tiles() {
    let t = Tiles {
        cols: 3,
        rows: 2,
        widths: vec![1, 3],
        heights: vec![2],
        across: false,
    };
    assert_eq!(
        t.layout(7, 5).unwrap(),
        [
            [0, 1, 0, 2],
            [1, 4, 0, 2],
            [4, 7, 0, 2],
            [0, 1, 2, 5],
            [1, 4, 2, 5],
            [4, 7, 2, 5]
        ]
    );
    assert!(t.layout(4, 5).is_none());
    assert!(t.layout(7, 2).is_none());
}
