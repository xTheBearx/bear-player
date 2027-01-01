//! Motion partitions, reference indices and predictors for P and B slices.

use super::*;

// Lists and shape of the sub-macroblock types.
const SUBS: [(u8, usize); 13] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (1, 1),
    (1, 2),
    (2, 1),
    (2, 2),
    (3, 1),
    (3, 2),
    (1, 3),
    (2, 3),
    (3, 3),
];
type SubTypes = [(u8, usize); 4];
fn b_shapes(ty: usize) -> (&'static [[u8; 4]], [u8; 2], usize) {
    // Lists used by both partitions, one bit each.
    const USED: [[u8; 2]; 9] = [
        [1, 1],
        [2, 2],
        [1, 2],
        [2, 1],
        [1, 3],
        [2, 3],
        [3, 1],
        [3, 2],
        [3, 3],
    ];

    if ty < 4 {
        (&[[0, 0, 4, 4]], [ty as u8; 2], 0)
    } else if ty % 2 == 0 {
        (&[[0, 0, 4, 2], [0, 2, 4, 2]], USED[ty / 2 - 2], 1)
    } else {
        (&[[0, 0, 2, 4], [2, 0, 2, 4]], USED[ty / 2 - 2], 2)
    }
}
impl<'a, 'b, P: Sample> Slice<'a, 'b, P> {
    /// Decode motion data of a P macroblock. Returns whether blocks smaller
    /// than 8x8 are present.
    pub(super) fn inter_p(&mut self, ty: usize) -> Option<bool> {
        let count = self.i.header.active[0] << (self.mbaff && self.s.field) as usize;
        if ty < 3 {
            return self.p_partitions(ty, count);
        }
        self.kind |= SPLIT;
        let mut subs = [0; 4];
        for s in &mut subs {
            *s = self.sub_type() as usize;
            if *s > 3 {
                return None;
            }
        }
        let mut known = [0i8; 4];
        for k in 0..4 {
            if ty != 4 {
                known[k] = self.ref_index(0, k, count, &known)?
            }
            let s = [k as u8 % 2 * 2, k as u8 / 2 * 2, 2, 2];
            self.fill_ref(0, s, known[k])
        }
        Some(self.p_subvectors(subs))
    }
    fn p_partitions(&mut self, ty: usize, count: usize) -> Option<bool> {
        let shapes: &[[u8; 4]] = [
            &[[0, 0, 4, 4]][..],
            &[[0, 0, 4, 2], [0, 2, 4, 2]],
            &[[0, 0, 2, 4], [2, 0, 2, 4]],
        ][ty];
        let mut known = [0i8; 4];
        for s in shapes {
            let k = s[0] as usize / 2 + s[1] as usize;
            let r = self.ref_index(0, k, count, &known)?;
            known[k] = r;
            if ty != 2 {
                known[k + 1] = r
            }
            self.fill_ref(0, *s, r)
        }
        for &s in shapes {
            self.vector(0, s, ty)
        }
        self.set_parts(shapes);
        if ty > 0 {
            self.kind |= SPLIT
        }
        Some(false)
    }
    fn p_subvectors(&mut self, subs: [usize; 4]) -> bool {
        self.part_count = 0;
        for (k, &s) in subs.iter().enumerate() {
            self.sub_vectors(0, k, s);
            self.sub_parts(k, s)
        }
        let fine = subs.iter().any(|&s| s > 0);
        if fine {
            self.kind |= FINE
        }
        fine
    }
    /// Decode motion data of a B macroblock. Returns whether an 8x8
    /// transform is allowed.
    pub(super) fn inter_b(&mut self, ty: usize) -> Option<bool> {
        let shift = (self.mbaff && self.s.field) as usize;
        let counts = self.i.header.active.map(|n| n << shift);
        if ty == 0 {
            self.grid.direct[self.s.at] = 15;
            self.direct(15);
            self.clear_diffs([0, 0, 4, 4]);
            return Some(self.i.sps.direct8);
        }
        self.clear_diffs([0, 0, 4, 4]);

        if ty < 22 {
            self.b_partitions(ty, counts)
        } else {
            self.b_subpartitions(counts)
        }
    }
    fn b_partitions(&mut self, ty: usize, counts: [usize; 2]) -> Option<bool> {
        let (shapes, used, shape) = b_shapes(ty);
        self.b_references(counts, shapes, used, shape)?;
        for l in 0..2 {
            for (&s, used) in shapes.iter().zip(used) {
                if used >> l & 1 != 0 {
                    self.vector(l, s, shape)
                } else {
                    self.fill_vector(l, s, [0; 2])
                }
            }
        }
        self.set_parts(shapes);
        if shape > 0 {
            self.kind |= SPLIT
        }
        Some(true)
    }
    fn b_references(
        &mut self,
        counts: [usize; 2],
        shapes: &[[u8; 4]],
        used: [u8; 2],
        shape: usize,
    ) -> Fault {
        for (l, count) in counts.into_iter().enumerate() {
            let mut known = [0i8; 4];
            for (s, used) in shapes.iter().zip(used) {
                let k = s[0] as usize / 2 + s[1] as usize;
                let r = if used >> l & 1 != 0 {
                    self.ref_index(l, k, count, &known)?
                } else {
                    -1
                };
                known[k] = r;
                if shape != 2 {
                    known[k + 1] = r
                }
                self.fill_ref(l, *s, r)
            }
        }
        Some(())
    }
    fn b_subpartitions(&mut self, counts: [usize; 2]) -> Option<bool> {
        self.kind |= SPLIT;
        let mut subs = [(0, 0); 4];
        let mut direct = 0;
        for (k, s) in subs.iter_mut().enumerate() {
            let v = self.sub_type() as usize;
            *s = *SUBS.get(v)?;
            direct |= ((v == 0) as u8) << k
        }
        self.part_count = 0;
        self.grid.direct[self.s.at] = direct;
        if direct != 0 {
            self.direct(direct)
        }
        self.sub_references(counts, &subs, direct)?;
        self.b_subvectors(&subs);
        let mut fine = false;
        for (k, s) in subs.iter().enumerate() {
            if s.0 != 0 {
                self.sub_parts(k, s.1);
                fine |= s.1 > 0
            }
        }
        if fine {
            self.kind |= FINE
        }
        Some(!fine && (direct == 0 || self.i.sps.direct8))
    }
    fn sub_references(&mut self, counts: [usize; 2], subs: &SubTypes, direct: u8) -> Fault {
        for (l, count) in counts.into_iter().enumerate() {
            let mut known = [0i8; 4];
            for k in 0..4 {
                if direct >> k & 1 != 0 {
                    continue;
                }
                known[k] = if subs[k].0 >> l & 1 != 0 {
                    self.ref_index(l, k, count, &known)?
                } else {
                    -1
                };
                let s = [k as u8 % 2 * 2, k as u8 / 2 * 2, 2, 2];
                self.fill_ref(l, s, known[k])
            }
        }
        Some(())
    }
    fn b_subvectors(&mut self, subs: &SubTypes) {
        for l in 0..2 {
            for (k, s) in subs.iter().enumerate() {
                if s.0 == 0 {
                    continue;
                }
                if s.0 >> l & 1 != 0 {
                    self.sub_vectors(l, k, s.1)
                } else {
                    let s = [k as u8 % 2 * 2, k as u8 / 2 * 2, 2, 2];
                    self.fill_vector(l, s, [0; 2])
                }
            }
        }
    }
    fn set_parts(&mut self, shapes: &[[u8; 4]]) {
        self.parts[..shapes.len()].copy_from_slice(shapes);
        self.part_count = shapes.len()
    }
    fn sub_parts(&mut self, k: usize, shape: usize) {
        for s in sub_shapes(k, shape) {
            self.parts[self.part_count] = s;
            self.part_count += 1
        }
    }
    fn sub_vectors(&mut self, l: usize, k: usize, shape: usize) {
        for s in sub_shapes(k, shape) {
            self.vector(l, s, 3)
        }
    }
    fn fill_ref(&mut self, l: usize, [x, y, w, h]: [u8; 4], r: i8) {
        for y in y..y + h {
            let at = cell(x as usize, y as usize);
            self.c.refs[l][at..at + w as usize].fill(r)
        }
    }
    pub fn fill_vector(&mut self, l: usize, [x, y, w, h]: [u8; 4], v: Vector) {
        for y in y..y + h {
            let at = cell(x as usize, y as usize);
            self.c.vectors[l][at..at + w as usize].fill(v)
        }
    }
    fn fill_diff(&mut self, l: usize, [x, y, w, h]: [u8; 4], v: [u8; 2]) {
        for y in y..y + h {
            let at = cell(x as usize, y as usize);
            self.c.diffs[l][at..at + w as usize].fill(v)
        }
    }
    fn clear_diffs(&mut self, s: [u8; 4]) {
        if self.i.pps.cabac {
            self.fill_diff(0, s, [0; 2]);
            self.fill_diff(1, s, [0; 2])
        }
    }
    /// Predict and read the vector of one partition.
    fn vector(&mut self, l: usize, s: [u8; 4], shape: usize) {
        let at = cell(s[0] as usize, s[1] as usize);
        let guess = self.predict(l, s, shape, self.c.refs[l][at]);
        let diff = self.vector_diff(l, at);
        let v = [
            guess[0].wrapping_add(diff[0]),
            guess[1].wrapping_add(diff[1]),
        ];
        self.fill_vector(l, s, v);
        if self.i.pps.cabac {
            let diff = diff.map(|v| v.unsigned_abs().min(127) as u8);
            self.fill_diff(l, s, diff)
        }
    }
}

#[test]
fn b_partition_direction_preserves_reference_lists() {
    let (horizontal, h_lists, h) = b_shapes(8);
    let (vertical, v_lists, v) = b_shapes(9);
    assert_eq!((h_lists, h), ([1, 2], 1));
    assert_eq!((v_lists, v), ([1, 2], 2));
    assert_eq!(horizontal, &[[0, 0, 4, 2], [0, 2, 4, 2]]);
    assert_eq!(vertical, &[[0, 0, 2, 4], [2, 0, 2, 4]]);
    assert_eq!(b_shapes(21).1, [3, 3]);
    assert_eq!(b_shapes(2).0, &[[0, 0, 4, 4]]);
}
