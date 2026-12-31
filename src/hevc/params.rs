// Sequence and picture parameter sets and slice segment headers, H.265 7.3.
// Layers above the base layer are skipped by the caller, so only the
// range extensions of the parameter sets matter here.
use super::*;
mod scaling;
mod sequence;
mod slice;
pub use scaling::*;
pub use sequence::*;
pub use slice::*;
#[derive(Default, Clone)]
pub struct Parameters {
    pub sequence: usize,
    pub tiles: Option<Tiles>,
    pub dependent: bool,
    pub scaling: Option<Box<Scaling>>,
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
    /// Largest transform skip block, as a power of two.
    pub skip_size: usize,
    pub cross: bool,
    pub chroma_depth: usize,
    pub chroma_list: Vec<[i32; 2]>,
    pub sao_shift: [usize; 2],
}
impl Parameters {
    /// Syntax up to the extensions does not depend on the sequence. Scaling
    /// lists need its chroma format only for 32x32 chroma, which is sent
    /// exactly like the other sizes.
    pub fn parse(r: &mut Bits, known: impl Fn(usize) -> (usize, bool)) -> Option<(usize, Self)> {
        let id = r.ue()?;
        let sequence = r.ue()?;
        if id > 63 || sequence > 15 {
            return None;
        }
        let (format, extends) = known(sequence);
        let mut p = Self {
            sequence,
            dependent: r.flag()?,
            output: r.flag()?,
            extra: r.get(3)?,
            hide: r.flag()?,
            init: r.flag()?,
            refs: [1 + r.ue()?, 1 + r.ue()?],
            qp: 26 + r.se()?,
            constrained: r.flag()?,
            skip: r.flag()?,
            skip_size: 2,
            ..Default::default()
        };
        p.configure(r)?;
        p.filter_settings(r, format)?;
        if r.flag()? {
            p.extensions(r, extends)?;
        }
        Some((id, p))
    }
    fn configure(&mut self, r: &mut Bits) -> Option<()> {
        if self.refs.iter().any(|&n| n > 16) {
            return None;
        }
        if r.flag()? {
            self.qdepth = Some(r.ue()?)
        }
        self.chroma = [r.se()?, r.se()?];
        self.offset = r.flag()?;
        self.weight = [r.flag()?, r.flag()?];
        self.loss = r.flag()?;
        let tiled = r.flag()?;
        self.sync = r.flag()?;
        if tiled {
            self.tiles = Some(Tiles::parse(r)?)
        }
        Some(())
    }
    fn filter_settings(&mut self, r: &mut Bits, format: usize) -> Option<()> {
        self.across = r.flag()?;
        if r.flag()? {
            self.override_filter = r.flag()?;
            self.disable = r.flag()?;
            if !self.disable {
                self.beta = 2 * r.se()?;
                self.tc = 2 * r.se()?
            }
        }
        if r.flag()? {
            self.scaling = Some(Box::new(Scaling::parse(r, format)?))
        }
        self.lists = r.flag()?;
        self.parallel = 2 + r.ue()?;
        self.extension = r.flag()?;
        Some(())
    }
    fn extensions(&mut self, r: &mut Bits, extends: bool) -> Option<()> {
        let range = r.flag()?;
        r.skip(2)?;
        let screen = r.flag()?;
        r.skip(4)?;
        if range && extends {
            self.range_extension(r)?;
        }
        if screen && extends {
            return None;
        }
        Some(())
    }
    fn range_extension(&mut self, r: &mut Bits) -> Option<()> {
        if self.skip {
            self.skip_size = 2 + r.ue()?
        }
        self.cross = r.flag()?;
        if r.flag()? {
            self.chroma_depth = r.ue()?;
            let n = r.ue()?;
            if n > 5 {
                return None;
            }
            for _ in 0..=n {
                self.chroma_list.push([r.se()?, r.se()?])
            }
        }
        self.sao_shift = [r.ue()?, r.ue()?];
        if self.sao_shift.iter().any(|&n| n > 8) {
            return None;
        }
        Some(())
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
        let (cols, rows) = (1 + r.ue()?, 1 + r.ue()?);
        if cols > 64 || rows > 64 {
            return None;
        }
        let mut t = Self {
            cols,
            rows,
            widths: vec![],
            heights: vec![],
            across: true,
        };
        if !r.flag()? {
            for _ in 1..cols {
                t.widths.push(1 + r.ue()?)
            }
            for _ in 1..rows {
                t.heights.push(1 + r.ue()?)
            }
        }
        t.across = r.flag()?;
        Some(t)
    }
    /// Whether the sizes follow from the numbers.
    pub fn uniform(&self) -> bool {
        self.widths.is_empty() && self.heights.is_empty()
    }
    /// Widths and heights in tree blocks.
    pub fn sizes(&self, w: usize, h: usize) -> Option<[Vec<usize>; 2]> {
        let steps = |v: Vec<usize>| v.windows(2).map(|v| v[1] - v[0]).collect();
        Some([
            steps(Self::bounds(w, self.cols, &self.widths)?),
            steps(Self::bounds(h, self.rows, &self.heights)?),
        ])
    }
    fn bounds(len: usize, n: usize, sizes: &[usize]) -> Option<Vec<usize>> {
        if n > len {
            return None;
        }
        let mut v = vec![0];
        if sizes.is_empty() {
            for i in 1..n {
                v.push(i * len / n)
            }
        } else {
            for &size in sizes {
                v.push(v.last()?.checked_add(size)?)
            }
        }
        if *v.last()? >= len {
            return None;
        }
        v.push(len);
        Some(v)
    }
    /// Left, right, top and bottom of every tile in decoding order.
    pub fn layout(&self, w: usize, h: usize) -> Option<Vec<[usize; 4]>> {
        let xs = Self::bounds(w, self.cols, &self.widths)?;
        let ys = Self::bounds(h, self.rows, &self.heights)?;
        Some(
            ys.windows(2)
                .flat_map(|y| {
                    xs.windows(2)
                        .map(move |x| [x[0], x[1], y[0], y[1]])
                        .collect::<Vec<_>>()
                })
                .collect(),
        )
    }
}
#[test]
fn nonuniform_tiles() {
    let t = Tiles {
        cols: 3,
        rows: 2,
        widths: vec![2, 1],
        heights: vec![3],
        across: true,
    };
    assert_eq!(
        t.layout(7, 5).unwrap(),
        [
            [0, 2, 0, 3],
            [2, 3, 0, 3],
            [3, 7, 0, 3],
            [0, 2, 3, 5],
            [2, 3, 3, 5],
            [3, 7, 3, 5]
        ]
    );
    assert!(t.layout(3, 5).is_none());
}
