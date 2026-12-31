// Description of pictures for decoding by a graphics card.
use super::*;
use crate::color::Chroma;
use crate::hardware::{Api, Buffer, Bytes, Format, Session, Shape, Slices, Surface, deliver, pack};

/// How the picture itself uses one that is kept.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Before,
    After,
    Long,
    /// Only later pictures need it.
    Later,
}
struct Kept {
    pic: Arc<Image>,
    long: bool,
    role: Role,
}
impl Image {
    fn name(&self) -> u32 {
        self.surface.get().map_or(u32::MAX, Surface::name)
    }
}
fn decoder_shape(s: &Sequence, p: &Parameters) -> Option<Shape> {
    let depth = s.depth[0];
    let basic = s.range == Range::default() && !p.cross;
    let plain = basic && p.chroma_list.is_empty();
    let plain = plain && p.skip_size == 2 && p.sao_shift == [0; 2];
    if s.format != 1 || !matches!(s.depth, [8, 8] | [10, 10]) || !plain {
        return None;
    }
    Some(Shape {
        format: Format::Hevc,
        w: s.w,
        h: s.h,
        depth,
        kept: s.buffers.clamp(1, 16) + 1,
    })
}
impl Current {
    /// Have a card decode the collected slices.
    pub fn send(
        mut self,
        card: &Session,
        m: Media,
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        let shape = decoder_shape(&self.s, &self.p)?;
        let depth = shape.depth;
        let target = card.surface(shape)?;
        self.pic.image.surface.set(target.clone()).ok()?;
        let kept = self.kept(card)?;
        let buffers = match card.api() {
            Api::Va => self.va(&kept)?,
            Api::Dxva => self.dxva(&kept)?,
        };
        target.submit(&buffers)?;
        self.deliver((target, depth), m, crew, wanted)
    }
    fn deliver(
        &self,
        (target, depth): (Surface, usize),
        mut m: Media,
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        let mut shot = Shot::default();
        if !self.shown {
            return Some(Ticket::known(shot));
        }
        if m.capture_info {
            shot.info = Some(self.info())
        }
        let s = &self.s;
        let [x, y, w, h] = s.window;
        let signal = s.signal.unwrap_or(m.signal);
        let offer = m.offer((w, h), signal, (x, y) == (0, 0));
        deliver(target, crew, (wanted, shot, offer), move |sheet| {
            let planar = sheet.planar([x, y, w, h]);
            m.picture_sized(planar.into(), (depth, Chroma::C420), signal, (w, h))?;
            Some(m)
        })
    }
    fn kept(&mut self, card: &Session) -> Option<Vec<Kept>> {
        let mut kept = vec![];
        for r in std::mem::take(&mut self.before) {
            if !card.owns(r.pic.surface.get()?) {
                return None;
            }
            let named = |n: &&Named| n.mask.map_or(r.pic.poc, |k| r.pic.poc & k) == n.poc;
            let role = match self.h.named.iter().filter(|n| n.used).find(named) {
                Some(n) if n.long => Role::Long,
                Some(n) if n.poc < self.h.poc => Role::Before,
                Some(_) => Role::After,
                None => Role::Later,
            };
            kept.push(Kept {
                pic: r.pic,
                long: r.long,
                role,
            })
        }
        if kept.len() > 15 {
            return None;
        }
        Some(kept)
    }
    fn intra(&self) -> bool {
        (16..=23).contains(&self.ty)
    }
    fn idr(&self) -> bool {
        matches!(self.ty, 19 | 20)
    }
    /// Tile columns and rows, less one.
    fn tiles(&self) -> Option<[Vec<usize>; 2]> {
        let Some(t) = &self.p.tiles else {
            return Some([vec![], vec![]]);
        };
        let unit = 1 << self.s.ctb;
        let [w, h] = [self.s.w, self.s.h].map(|v| v.div_ceil(unit));
        let sizes = t.sizes(w, h)?;
        (sizes[0].len() <= 20 && sizes[1].len() <= 22)
            .then(|| sizes.map(|v| v.into_iter().map(|v| v - 1).collect()))
    }
    /// Scaling lists by rows, or in the order of the scan.
    fn matrices(&self, scan: bool) -> Option<Vec<u8>> {
        let own = self.s.scaling.as_ref()?;
        Some(self.p.scaling.as_ref().unwrap_or(own).lists(scan))
    }
}
mod dxva;
mod va;
fn pcm(s: &Sequence) -> Pcm {
    s.pcm.unwrap_or(Pcm {
        depth: [1; 2],
        min: 3,
        max: 3,
        unfiltered: false,
    })
}
impl Scaling {
    /// The lists as values by rows or as they were sent: 4x4, 8x8, 16x16 and 32x32, and the first
    /// values of the larger ones.
    fn lists(&self, scan: bool) -> Vec<u8> {
        let mut out = vec![];
        let matrices = |size: usize| (0..6).step_by(if size == 3 { 3 } else { 1 });
        for (size, all) in self.0.iter().enumerate() {
            let (n, side) = (4 << size, if size == 0 { 4 } else { 8 });
            let step = n / side;
            for i in matrices(size) {
                // Each value fills a square, whose first one may differ.
                let at = |v: usize| v * step + step - 1;
                let rows = || (0..side * side).map(|i| (i % side, i / side));
                let order = if scan {
                    diagonal(side)
                } else {
                    rows().collect()
                };
                out.extend(order.into_iter().map(|(x, y)| all[i][at(y) * n + at(x)]))
            }
        }
        for (size, all) in self.0.iter().enumerate().skip(2) {
            out.extend(matrices(size).map(|i| all[i][0]))
        }
        out
    }
}

#[test]
fn hardware_shape_requires_paired_main_depths_and_plain_tools() {
    let mut s = Sequence {
        w: 128,
        h: 64,
        format: 1,
        depth: [10, 10],
        buffers: 255,
        ..Default::default()
    };
    let mut p = Parameters {
        skip_size: 2,
        ..Default::default()
    };
    assert_eq!(decoder_shape(&s, &p).unwrap().kept, 17);
    s.depth = [8, 10];
    assert!(decoder_shape(&s, &p).is_none());
    s.depth = [8, 8];
    p.cross = true;
    assert!(decoder_shape(&s, &p).is_none());
}
fn write_tiles(b: &mut Bytes, tiles: &[Vec<usize>; 2], uniform: bool) {
    tiles.iter().for_each(|t| {
        b.b(t.len().saturating_sub(1));
    });
    for (t, n) in tiles.iter().zip([19, 21]) {
        let get = |i: usize| t.get(i).filter(|_| !uniform);
        (0..n).for_each(|i| {
            b.w(get(i).map_or(0, |&v| v as i32));
        })
    }
}
#[test]
fn tile_fields_preserve_counts_but_omit_uniform_dxva_sizes() {
    let mut b = Bytes::default();
    let tiles = [vec![7, 8], vec![4, 5, 6]];
    write_tiles(&mut b, &tiles, false);
    let explicit = b.done(82);
    assert_eq!(explicit[..2], [1, 2]);
    assert_ne!(&explicit[2..6], &[0; 4]);
    assert_ne!(&explicit[40..46], &[0; 6]);
    write_tiles(&mut b, &tiles, true);
    let uniform = b.done(82);
    assert_eq!(uniform[..2], [1, 2]);
    assert_eq!(uniform[2..], [0; 80]);
}
