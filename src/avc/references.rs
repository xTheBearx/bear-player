// Reference views for picture-adaptive frame/field coding. Samples are
// always unfiltered by the display deinterlacer. Only the organization
// of the DPB changes when a new slice selects a different picture type.
use super::{Decoder, Plane};

type Col = Option<(i32, bool, [i32; 2])>;
// A split discards odd motion rows and rounds vertical quarter-pel
// displacements. Retain the original map until the frame is evicted so
// another frame referencing it sees exactly the original predictors.
pub(super) struct FrameMap {
    pub number: usize,
    pub order: [i32; 2],
    flags: Vec<bool>,
    near: Vec<bool>,
    motion: Vec<Col>,
}

struct Reference {
    number: usize,
    side: Option<usize>,
    order: [i32; 2],
    flags: Vec<bool>,
    planes: [Plane; 3],
    near: Vec<bool>,
    motion: Vec<Col>,
}
impl Reference {
    fn plane(source: &Plane, height: usize) -> Plane {
        Plane {
            w: source.w,
            max: source.max,
            data: Vec::with_capacity(source.w * height),
            ..Plane::new(0, 0, 0)
        }
    }
    fn split(&self, side: usize, orders: &[(i32, [i32; 2])]) -> Option<Self> {
        let planes = std::array::from_fn(|j| {
            let p = &self.planes[j];
            let mut out = Self::plane(p, p.data.len() / p.w / 2);
            for row in p.data.chunks_exact(p.w).skip(side).step_by(2) {
                out.data.extend_from_slice(row);
            }
            out
        });
        let stride = self.planes[0].w / 4;
        let count = self.motion.len() / 2;
        let mut motion = Vec::with_capacity(count);
        let mut near = Vec::with_capacity(count);
        for i in 0..count {
            let (x, y) = (i % stride, i / stride);
            let field = *self.flags.get(y / 4 * (stride / 4) + x / 4)?;
            let row = if field {
                y / 4 * 8 + side * 4 + y % 4
            } else {
                2 * y
            };
            let source = row * stride + x;
            near.push(self.near[source]);
            motion.push(self.motion[source].map(|(poc, opposite, mut mv)| {
                let parity = side ^ usize::from(opposite);
                let target = orders
                    .iter()
                    .find(|r| r.0 == poc)
                    .map_or(poc, |r| r.1[parity]);
                if !field {
                    mv[1] /= 2
                }
                (target, false, mv)
            }));
        }
        Some(Self {
            number: self.number,
            side: Some(side),
            order: [self.order[side]; 2],
            flags: vec![false; count / 32],
            planes,
            near,
            motion,
        })
    }
    fn join(top: &Self, bottom: &Self, orders: &[(i32, [i32; 2])]) -> Option<Self> {
        if top.motion.len() != bottom.motion.len() {
            return None;
        }
        let planes = std::array::from_fn(|j| {
            let a = &top.planes[j];
            let b = &bottom.planes[j];
            let mut out = Self::plane(a, 2 * a.data.len() / a.w);
            for (u, v) in a.data.chunks_exact(a.w).zip(b.data.chunks_exact(b.w)) {
                out.data.extend_from_slice(u);
                out.data.extend_from_slice(v);
            }
            out
        });
        let stride = top.planes[0].w / 4;
        let count = top.motion.len() * 2;
        let mut motion = Vec::with_capacity(count);
        let mut near = Vec::with_capacity(count);
        // Retain paired-field block coordinates for direct prediction
        // (8 rows of 4x4 metadata per macroblock pair).
        for i in 0..count {
            let (x, y) = (i % stride, i / stride);
            let side = y / 4 % 2;
            let src = [top, bottom][side];
            let k = (y / 8 * 4 + y % 4) * stride + x;
            near.push(src.near[k]);
            motion.push(src.motion[k].map(|(poc, _, mv)| {
                if let Some(&(frame, fields)) = orders.iter().find(|r| r.1.contains(&poc)) {
                    (frame, fields[side] != poc, mv)
                } else {
                    (poc, false, mv)
                }
            }));
        }
        Some(Self {
            number: top.number,
            side: None,
            order: [top.order[0], bottom.order[0]],
            flags: vec![true; count / 32],
            planes,
            near,
            motion,
        })
    }
}
impl Decoder {
    fn append_view(&mut self, r: Reference) {
        self.numbers.push(r.number);
        self.ref_parities.push(r.side);
        self.orders.push(r.order[0].min(r.order[1]));
        self.layouts.push((r.flags, r.order));
        self.refs.push(r.planes);
        self.colocated.push(r.motion);
        self.near_zero.push(r.near);
    }
    pub(super) fn reference_view(&mut self) -> Option<()> {
        if self
            .ref_parities
            .first()
            .is_none_or(|s| s.is_some() == self.parity.is_some())
        {
            return Some(());
        }
        let mut old = Vec::new();
        while let Some(planes) = self.refs.pop() {
            let (flags, order) = self.layouts.pop()?;
            let number = self.numbers.pop()?;
            let side = self.ref_parities.pop()?;
            self.orders.pop()?;
            old.push(Reference {
                planes,
                number,
                side,
                flags,
                order,
                near: self.near_zero.pop()?,
                motion: self.colocated.pop()?,
            });
        }
        if self.parity.is_some() {
            let orders: Vec<_> = old
                .iter()
                .map(|r| (r.order[0].min(r.order[1]), r.order))
                .collect();
            while let Some(frame) = old.pop() {
                for side in 0..2 {
                    self.append_view(frame.split(side, &orders)?)
                }
                self.frame_maps.push(FrameMap {
                    number: frame.number,
                    order: frame.order,
                    flags: frame.flags,
                    near: frame.near,
                    motion: frame.motion,
                });
            }
        } else {
            let mut pairs = vec![];
            let mut orders = vec![];
            while let Some(a) = old.pop() {
                let Some(i) = old
                    .iter()
                    .rposition(|b| b.number == a.number && b.side != a.side)
                else {
                    continue;
                };
                let b = old.remove(i);
                let (top, bottom) = if a.side == Some(0) { (a, b) } else { (b, a) };
                let order = [top.order[0], bottom.order[0]];
                orders.push((order[0].min(order[1]), order));
                pairs.push((top, bottom));
            }
            for (top, bottom) in pairs {
                let mut frame = Reference::join(&top, &bottom, &orders)?;
                if let Some(index) = self
                    .frame_maps
                    .iter()
                    .position(|map| map.number == frame.number && map.order == frame.order)
                {
                    let map = self.frame_maps.swap_remove(index);
                    frame.flags = map.flags;
                    frame.near = map.near;
                    frame.motion = map.motion;
                }
                self.append_view(frame)
            }
            self.frame_maps.clear();
        }
        Some(())
    }
}

#[test]
fn frame_field_round_trip() {
    let mut d = Decoder::default();
    let mut planes = [
        Plane::new(16, 32, 0),
        Plane::new(8, 16, 0),
        Plane::new(8, 16, 0),
    ];
    for (i, v) in planes[0].data.iter_mut().enumerate() {
        *v = (i / 16) as u16
    }
    let motion: Vec<_> = (0..32).map(|i| Some((0, false, [i, 3]))).collect();
    d.append_view(Reference {
        number: 1,
        side: None,
        order: [2, 3],
        flags: vec![false],
        planes,
        near: vec![false; 32],
        motion: motion.clone(),
    });
    d.parity = Some(0);
    d.reference_view().unwrap();
    assert_eq!(d.refs[1][0].data[16], 3);
    assert_eq!(d.colocated[0][4], Some((0, false, [8, 1])));
    d.parity = None;
    d.reference_view().unwrap();
    assert_eq!(d.refs[0][0].data[16], 1);
    assert_eq!(d.colocated[0], motion);
    assert!(d.frame_maps.is_empty());
}
