//! Sample filtering along one four-line edge.
use super::Edge;
impl Edge<'_> {
    #[inline(always)]
    fn p(&self, i: usize, k: usize) -> i32 {
        self.d[self.at + k * self.s - (i + 1) * self.a] as i32
    }
    #[inline(always)]
    fn q(&self, i: usize, k: usize) -> i32 {
        self.d[self.at + k * self.s + i * self.a] as i32
    }
    #[inline(always)]
    fn set_p(&mut self, i: usize, k: usize, v: i32) {
        if !self.keep[0] {
            self.d[self.at + k * self.s - (i + 1) * self.a] = v as u16
        }
    }
    #[inline(always)]
    fn set_q(&mut self, i: usize, k: usize, v: i32) {
        if !self.keep[1] {
            self.d[self.at + k * self.s + i * self.a] = v as u16
        }
    }
    /// Filter luma with lengths up to `np` and `nq`.
    pub(super) fn luma(&mut self, beta: i32, mut np: usize, nq: usize, border: bool) {
        let (dp, dq) = self.curvature();
        let large = [np > 3 && !border, nq > 3];
        let strong = np >= 3 && nq >= 3;
        if large[0] || large[1] {
            if !large[0] {
                np = 3
            }
            if self.use_long((np, nq), large, (dp, dq), beta) {
                return self.long(np, nq);
            }
        }
        self.short_filter(beta, (np, nq), strong, (dp, dq))
    }
    fn short_filter(
        &mut self,
        beta: i32,
        (np, nq): (usize, usize),
        strong: bool,
        (dp, dq): ([i32; 2], [i32; 2]),
    ) {
        if dp[0] + dp[1] + dq[0] + dq[1] >= beta {
            return;
        }
        if strong && self.use_strong(beta, dp, dq) {
            return self.strong();
        }
        let side = (beta + (beta >> 1)) >> 3;
        let both = np > 1 && nq > 1;
        self.weak([both && dp[0] + dp[1] < side, both && dq[0] + dq[1] < side])
    }
    fn use_strong(&self, beta: i32, dp: [i32; 2], dq: [i32; 2]) -> bool {
        let tc = self.tc;
        [0, 3].into_iter().enumerate().all(|(i, k)| {
            let [sp, sq, across] = self.slope(k);
            2 * (dp[i] + dq[i]) < beta >> 2 && sp + sq < beta >> 3 && across < (5 * tc + 1) >> 1
        })
    }
    fn curvature(&self) -> ([i32; 2], [i32; 2]) {
        let mut dp = [0; 2];
        let mut dq = [0; 2];
        for (i, k) in [0, 3].into_iter().enumerate() {
            dp[i] = bend(self.p(2, k), self.p(1, k), self.p(0, k));
            dq[i] = bend(self.q(2, k), self.q(1, k), self.q(0, k))
        }
        (dp, dq)
    }
    fn slope(&self, k: usize) -> [i32; 3] {
        [
            (self.p(3, k) - self.p(0, k)).abs(),
            (self.q(3, k) - self.q(0, k)).abs(),
            (self.p(0, k) - self.q(0, k)).abs(),
        ]
    }
    fn use_long(
        &self,
        (np, nq): (usize, usize),
        large: [bool; 2],
        (dp, dq): ([i32; 2], [i32; 2]),
        beta: i32,
    ) -> bool {
        let mut ds = [0; 2];
        for (i, k) in [0, 3].into_iter().enumerate() {
            let mut l = [dp[i], dq[i]];
            if large[0] {
                l[0] = (l[0] + bend(self.p(5, k), self.p(4, k), self.p(3, k)) + 1) >> 1
            }
            if large[1] {
                l[1] = (l[1] + bend(self.q(5, k), self.q(4, k), self.q(3, k)) + 1) >> 1
            }
            ds[i] = l[0] + l[1]
        }
        ds[0] + ds[1] < beta
            && [0, 3]
                .into_iter()
                .enumerate()
                .all(|(i, k)| self.smooth((np, nq), large, (ds[i], k), beta))
    }
    fn smooth(
        &self,
        (np, nq): (usize, usize),
        large: [bool; 2],
        (d, k): (i32, usize),
        beta: i32,
    ) -> bool {
        let tc = self.tc;
        let [mut sp, mut sq, across] = self.slope(k);
        if np == 7 {
            sp += (self.p(7, k) - self.p(6, k) - self.p(5, k) + self.p(4, k)).abs()
        }
        if nq == 7 {
            sq += (self.q(4, k) - self.q(5, k) - self.q(6, k) + self.q(7, k)).abs()
        }
        if large[0] {
            sp = (sp + (self.p(3, k) - self.p(np, k)).abs() + 1) >> 1
        }
        if large[1] {
            sq = (sq + (self.q(3, k) - self.q(nq, k)).abs() + 1) >> 1
        }
        2 * d < beta >> 4 && sp + sq < (3 * beta) >> 5 && across < (5 * tc + 1) >> 1
    }
    fn strong(&mut self) {
        let tc = self.tc;
        let near = |v: i32, old: i32, n: i32| v.clamp(old - n * tc, old + n * tc);
        for k in 0..4 {
            let [p0, p1, p2, p3] = std::array::from_fn(|i| self.p(i, k));
            let [q0, q1, q2, q3] = std::array::from_fn(|i| self.q(i, k));
            self.set_p(0, k, near((p2 + 2 * (p1 + p0 + q0) + q1 + 4) >> 3, p0, 3));
            self.set_p(1, k, near((p2 + p1 + p0 + q0 + 2) >> 2, p1, 2));
            self.set_p(2, k, near((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3, p2, 1));
            self.set_q(0, k, near((p1 + 2 * (p0 + q0 + q1) + q2 + 4) >> 3, q0, 3));
            self.set_q(1, k, near((p0 + q0 + q1 + q2 + 2) >> 2, q1, 2));
            self.set_q(2, k, near((p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3, q2, 1))
        }
    }
    fn weak(&mut self, more: [bool; 2]) {
        let (tc, top) = (self.tc, self.top);
        for k in 0..4 {
            let [p0, p1, p2] = std::array::from_fn(|i| self.p(i, k));
            let [q0, q1, q2] = std::array::from_fn(|i| self.q(i, k));
            let d = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
            if d.abs() >= tc * 10 {
                continue;
            }
            let d = d.clamp(-tc, tc);
            let half = tc >> 1;
            self.set_p(0, k, (p0 + d).clamp(0, top));
            self.set_q(0, k, (q0 - d).clamp(0, top));
            if more[0] {
                let v = ((((p2 + p0 + 1) >> 1) - p1 + d) >> 1).clamp(-half, half);
                self.set_p(1, k, (p1 + v).clamp(0, top))
            }
            if more[1] {
                let v = ((((q2 + q0 + 1) >> 1) - q1 - d) >> 1).clamp(-half, half);
                self.set_q(1, k, (q1 + v).clamp(0, top))
            }
        }
    }
    /// Interpolate from the middle to far samples on both sides.
    fn long(&mut self, np: usize, nq: usize) {
        for k in 0..4 {
            let p: [i32; 8] = std::array::from_fn(|i| if i <= np { self.p(i, k) } else { 0 });
            let q: [i32; 8] = std::array::from_fn(|i| if i <= nq { self.q(i, k) } else { 0 });
            let middle = midpoint(&p, &q, np, nq);
            let mix = |v: &[i32; 8], n: usize| {
                let far = (v[n] + v[n - 1] + 1) >> 1;
                let (f, t) = weights(n);
                let mut out = [0; 7];
                for i in 0..n {
                    let limit = (self.tc * t[i]) >> 1;
                    out[i] = ((middle * f[i] + far * (64 - f[i]) + 32) >> 6)
                        .clamp(v[i] - limit, v[i] + limit)
                }
                out
            };
            let (a, b) = (mix(&p, np), mix(&q, nq));
            for (i, v) in a.into_iter().take(np).enumerate() {
                self.set_p(i, k, v)
            }
            for (i, v) in b.into_iter().take(nq).enumerate() {
                self.set_q(i, k, v)
            }
        }
    }
    /// Filter `n` lines of chroma. Long filters cover three samples, but only
    /// one above a row of tree blocks.
    pub(super) fn chroma(&mut self, beta: i32, long: bool, border: bool, n: usize) {
        let tc = self.tc;
        let far = if border { 1 } else { 3 };
        let long = long && self.chroma_smooth(beta, far, n);
        for k in 0..n {
            let (p0, p1) = (self.p(0, k), self.p(1, k));
            let (q0, q1) = (self.q(0, k), self.q(1, k));
            if !long {
                let d = ((((q0 - p0) << 2) + p1 - q1 + 4) >> 3).clamp(-tc, tc);
                self.set_p(0, k, (p0 + d).clamp(0, self.top));
                self.set_q(0, k, (q0 - d).clamp(0, self.top));
                continue;
            }
            let near = |v: i32, old: i32| ((v + 4) >> 3).clamp(old - tc, old + tc);
            let (q2, q3) = (self.q(2, k), self.q(3, k));
            if border {
                self.set_p(0, k, near(3 * p1 + 2 * p0 + q0 + q1 + q2, p0));
                self.set_q(0, k, near(2 * p1 + p0 + 2 * q0 + q1 + q2 + q3, q0))
            } else {
                let (p2, p3) = (self.p(2, k), self.p(3, k));
                self.set_p(0, k, near(p3 + p2 + p1 + 2 * p0 + q0 + q1 + q2, p0));
                self.set_p(1, k, near(2 * p3 + p2 + 2 * p1 + p0 + q0 + q1, p1));
                self.set_p(2, k, near(3 * p3 + 2 * p2 + p1 + p0 + q0, p2));
                self.set_q(0, k, near(p2 + p1 + p0 + 2 * q0 + q1 + q2 + q3, q0))
            }
            self.set_q(1, k, near(p1 + p0 + q0 + 2 * q1 + q2 + 2 * q3, q1));
            self.set_q(2, k, near(p0 + q0 + q1 + 2 * q2 + 3 * q3, q2))
        }
    }
    fn chroma_smooth(&self, beta: i32, far: usize, n: usize) -> bool {
        let tc = self.tc;
        let mut d = [0; 2];
        for (i, k) in [0, n - 1].into_iter().enumerate() {
            let p2 = self.p(2.min(far), k);
            d[i] = (p2 - 2 * self.p(1, k) + self.p(0, k)).abs()
                + (self.q(2, k) - 2 * self.q(1, k) + self.q(0, k)).abs()
        }
        d[0] + d[1] < beta
            && [0, n - 1].into_iter().enumerate().all(|(i, k)| {
                2 * d[i] < beta >> 2
                    && (self.p(far, k) - self.p(0, k)).abs() + (self.q(0, k) - self.q(3, k)).abs()
                        < beta >> 3
                    && (self.p(0, k) - self.q(0, k)).abs() < (5 * tc + 1) >> 1
            })
    }
}
fn bend(a: i32, b: i32, c: i32) -> i32 {
    (a - 2 * b + c).abs()
}
fn midpoint(p: &[i32; 8], q: &[i32; 8], np: usize, nq: usize) -> i32 {
    let sum = |v: &[i32; 8], n: usize| v[..n].iter().sum::<i32>();
    match (np, nq) {
        (5, 5) => (sum(p, 5) + sum(p, 3) + sum(q, 5) + sum(q, 3) + 8) >> 4,
        (7, 7) => (sum(p, 7) + p[0] + sum(q, 7) + q[0] + 8) >> 4,
        (5, 7) | (7, 5) => (sum(p, 6) + sum(p, 2) + sum(q, 6) + sum(q, 2) + 8) >> 4,
        (3, 7) => (2 * (sum(p, 3) + q[0]) + p[0] + p[1] + sum(q, 7) - q[0] + 8) >> 4,
        (7, 3) => (2 * (sum(q, 3) + p[0]) + q[0] + q[1] + sum(p, 7) - p[0] + 8) >> 4,
        _ => (sum(p, 4) + sum(q, 4) + 4) >> 3,
    }
}

fn weights(n: usize) -> (&'static [i32], &'static [i32]) {
    match n {
        7 => (&[59, 50, 41, 32, 23, 14, 5], &[6, 5, 4, 3, 2, 1, 1]),
        5 => (&[58, 45, 32, 19, 6], &[6, 5, 4, 3, 2]),
        _ => (&[53, 32, 11], &[6, 4, 2]),
    }
}
#[test]
fn palette_side_is_unchanged_when_deblocking() {
    let mut d = [80; 32];
    for row in d.as_chunks_mut::<8>().0 {
        row[4..].fill(98);
    }
    let mut edge = Edge {
        d: &mut d,
        at: 4,
        a: 1,
        s: 8,
        tc: 8,
        top: 255,
        keep: [true, false],
    };
    edge.weak([true, true]);
    for row in d.as_chunks::<8>().0 {
        assert_eq!(row[..4], [80; 4]);
        assert!(row[4] < 98);
    }
}
