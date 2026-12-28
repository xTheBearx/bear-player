// Single-reference zero-motion blocks. Only reuse a reference after all
// block syntax and the terminating bit have been verified.
use super::{
    Symbols,
    partition::{Context, Tree},
};
#[derive(Clone)]
pub(super) struct Model {
    tree: Tree,
    skip: [[usize; 3]; 3],
    inter: [usize; 3],
    reference: [[[usize; 3]; 6]; 3],
    motion: [[usize; 4]; 22],
    obmc: [[usize; 3]; 22],
    new_mv: [[usize; 3]; 3],
    zero_mv: [[usize; 3]; 2],
    ref_mv: [[usize; 3]; 3],
}
fn binary(x: usize) -> [usize; 3] {
    [x, 32768, 0]
}
impl Default for Model {
    fn default() -> Self {
        Self {
            tree: Default::default(),
            skip: [31671, 16515, 4576].map(binary),
            inter: binary(806),
            reference: [
                [4897, 1555, 4236, 8650, 904, 1444],
                [16973, 16751, 19647, 24773, 11014, 15087],
                [29744, 30279, 31194, 31895, 26875, 30304],
            ]
            .map(|x| x.map(binary)),
            motion: [
                [10923, 21845, 32768, 0],
                [10923, 21845, 32768, 0],
                [10923, 21845, 32768, 0],
                [7651, 24760, 32768, 0],
                [4738, 24765, 32768, 0],
                [5391, 25528, 32768, 0],
                [19419, 26810, 32768, 0],
                [5123, 23606, 32768, 0],
                [11606, 24308, 32768, 0],
                [26260, 29116, 32768, 0],
                [20360, 28062, 32768, 0],
                [21679, 26830, 32768, 0],
                [29516, 30701, 32768, 0],
                [28898, 30397, 32768, 0],
                [30878, 31335, 32768, 0],
                [32507, 32558, 32768, 0],
                [10923, 21845, 32768, 0],
                [10923, 21845, 32768, 0],
                [28799, 31390, 32768, 0],
                [26431, 30774, 32768, 0],
                [28973, 31594, 32768, 0],
                [29742, 31203, 32768, 0],
            ],
            obmc: [
                [16384, 32768, 0],
                [16384, 32768, 0],
                [16384, 32768, 0],
                [10437, 32768, 0],
                [9371, 32768, 0],
                [9301, 32768, 0],
                [17432, 32768, 0],
                [14423, 32768, 0],
                [15142, 32768, 0],
                [25817, 32768, 0],
                [22823, 32768, 0],
                [22083, 32768, 0],
                [30128, 32768, 0],
                [31014, 32768, 0],
                [31560, 32768, 0],
                [32638, 32768, 0],
                [16384, 32768, 0],
                [16384, 32768, 0],
                [23664, 32768, 0],
                [20901, 32768, 0],
                [24008, 32768, 0],
                [26879, 32768, 0],
            ],
            new_mv: [24035, 8386, 4676].map(binary),
            zero_mv: [2175, 1054].map(binary),
            ref_mv: [23974, 28622, 19923].map(binary),
        }
    }
}
impl Model {
    pub(super) fn inherit_key(&mut self, mut tree: Tree, mut skip: [[usize; 3]; 3]) {
        tree.reset_counts();
        for c in &mut skip {
            c[2] = 0
        }
        self.tree = tree;
        self.skip = skip;
    }
    pub fn validate(
        &mut self,
        data: &[u8],
        update: bool,
        width: usize,
        height: usize,
        sb: usize,
        temporal: bool,
        switchable: bool,
        warped: bool,
    ) -> Option<usize> {
        let mut reference: Option<usize> = None;
        let mut s = Symbols::new(data, update)?;
        let mut above = vec![Context::default(); width / 4 + 32];
        for y in (0..height).step_by(sb) {
            let mut left = vec![Context::default(); sb / 4];
            for x in (0..width).step_by(sb) {
                self.tree.root(x, y, sb);
                while let Some(b) = self.tree.next(&mut s, &above, &left, width, height)? {
                    let adjacent = usize::from(b.x > 0) + usize::from(b.y > 0);
                    if s.read(&mut self.skip[adjacent])? != 1 || s.read(&mut self.inter)? != 1 {
                        return None;
                    }
                    let mut pick = |index: usize, first: usize, other: usize| -> Option<usize> {
                        let ctx = if let Some(r) = reference {
                            if first & (1 << r) != 0 {
                                2
                            } else if other & (1 << r) != 0 {
                                0
                            } else {
                                1
                            }
                        } else {
                            1
                        };
                        s.read(&mut self.reference[ctx][index])
                    };
                    let r = if pick(0, 15, 112)? != 0 {
                        if pick(1, 48, 64)? != 0 {
                            6
                        } else {
                            4 + pick(5, 16, 32)?
                        }
                    } else if pick(2, 3, 12)? != 0 {
                        2 + pick(4, 4, 8)?
                    } else {
                        pick(3, 1, 2)?
                    };
                    if reference.is_some_and(|p| p != r) {
                        return None;
                    }
                    reference = Some(r);
                    if s.read(&mut self.new_mv[adjacent])? == 0 {
                        return None;
                    }
                    if s.read(&mut self.zero_mv[temporal as usize])? != 0 {
                        s.read(&mut self.ref_mv[adjacent])?;
                    }
                    if switchable && adjacent > 0 && b.w.min(b.h) >= 8 {
                        let size = match (b.w, b.h) {
                            (8, 8) => 3,
                            (8, 16) => 4,
                            (16, 8) => 5,
                            (16, 16) => 6,
                            (16, 32) => 7,
                            (32, 16) => 8,
                            (32, 32) => 9,
                            (32, 64) => 10,
                            (64, 32) => 11,
                            (64, 64) => 12,
                            (64, 128) => 13,
                            (128, 64) => 14,
                            (128, 128) => 15,
                            (8, 32) => 18,
                            (32, 8) => 19,
                            (16, 64) => 20,
                            (64, 16) => 21,
                            _ => return None,
                        };
                        if s.read(if warped {
                            &mut self.motion[size][..]
                        } else {
                            &mut self.obmc[size][..]
                        })? != 0
                        {
                            return None;
                        }
                    }
                    let ctx = Context {
                        width: b.w,
                        height: b.h,
                        ..Default::default()
                    };
                    above[b.x / 4..(b.x + b.w) / 4].fill(ctx.clone());
                    left[b.y % sb / 4..(b.y % sb + b.h) / 4].fill(ctx);
                }
            }
        }
        s.finish()?;
        self.tree.reset_counts();
        self.inter[2] = 0;
        for c in &mut self.motion {
            c[3] = 0
        }
        for c in self
            .skip
            .iter_mut()
            .chain(self.reference.iter_mut().flatten())
            .chain(self.obmc.iter_mut())
            .chain(self.new_mv.iter_mut())
            .chain(self.zero_mv.iter_mut())
            .chain(self.ref_mv.iter_mut())
        {
            c[2] = 0
        }
        reference
    }
}
