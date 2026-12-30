// Emit Main, Main 10 and range-extension profiles for recovered settings.
use super::*;

impl Plan {
    pub(super) fn profile(&self, w: &mut Writer) {
        let profile = match self.depth {
            8 => 1,
            10 => 2,
            _ => 4,
        };
        w.put(3, 0).put(5, profile);
        let compatible = 1 << (31 - profile);
        if profile == 4 {
            // Progressive, frame-only, maximum 12 bits, 4:2:0.
            w.put(32, compatible).put(4, 9);
            w.put(9, 0b100110000).put(32, 0).put(3, 0);
        } else {
            w.put(32, compatible | 1 << 29);
            w.put(4, 9).put(32, 0).put(12, 0);
        }
        let level = match self.size[0] * self.size[1] {
            ..=552_960 => 90,
            552_961..=983_040 => 93,
            983_041..=2_228_224 => 123,
            2_228_225..=8_912_896 => 153,
            _ => 183,
        };
        w.put(8, level);
    }
}
