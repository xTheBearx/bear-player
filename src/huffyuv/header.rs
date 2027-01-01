//! Select prediction modes, field order and sample layout.
use super::*;

impl Decoder {
    /// `bits` is the size of a pixel in the bitmap header, `height` its rows.
    pub fn new(private: &[u8], bits: usize, height: usize) -> Option<Self> {
        let mut d = Self {
            guess: Guess::Left,
            decorrelate: false,
            order: Order::Planes,
            fields: height > 288,
            fresh: false,
            depth: 8,
            shift: [0; 2],
            chroma: true,
            rgb: false,
            alpha: false,
            codes: vec![],
            planes: vec![],
        };
        let old = private.len() < 4 || bits & 7 != 0 && bits != 12;

        if old {
            d.legacy(bits)?;
        } else {
            d.header(private, bits)?;
            d.tables(&private[4..])?;
        }
        Some(d)
    }
    fn legacy(&mut self, bits: usize) -> Option<()> {
        (self.guess, self.decorrelate) = match bits & 7 {
            2 => (Guess::Left, true),
            3 => (Guess::Plane, bits >= 24),
            4 => (Guess::Median, false),
            _ => (Guess::Left, false),
        };
        self.packed_order(bits, bits & !7)?;
        self.codes = Codes::legacy(self.rgb);
        Some(())
    }
    fn header(&mut self, private: &[u8], bits: usize) -> Option<()> {
        self.decorrelate = private[0] & 64 != 0;
        self.guess = match private[0] & 63 {
            0 => Guess::Left,
            1 => Guess::Plane,
            2 => Guess::Median,
            _ => return None,
        };
        match private[2] >> 4 & 3 {
            1 => self.fields = true,
            2 => self.fields = false,
            _ => (),
        }
        self.fresh = private[2] & 64 != 0;

        if private[3] != 0 {
            self.planar_header(private)?;
        } else {
            let pixel = match private[1] {
                0 => bits & !7,
                value => value as usize,
            };
            self.packed_order(bits, pixel)?;
        }
        Some(())
    }
    fn planar_header(&mut self, private: &[u8]) -> Option<()> {
        self.depth = (private[1] >> 4) as usize + 1;
        self.shift = [private[1] as usize & 3, private[1] as usize >> 2 & 3];
        self.rgb = private[2] & 1 == 0;
        self.chroma = private[2] & 3 != 0;
        self.alpha = private[2] & 4 != 0;
        if self.depth < 8 || self.shift.iter().any(|&s| s > 2) {
            return None;
        }
        Some(())
    }

    fn packed_order(&mut self, bits: usize, pixel: usize) -> Option<()> {
        self.order = match pixel {
            12 | 8 if bits == 12 || pixel == 12 => Order::Mixed(true),
            16 => Order::Mixed(false),
            24 => Order::Pixels(false),
            32 => Order::Pixels(true),
            _ => return None,
        };
        self.rgb = matches!(self.order, Order::Pixels(_));
        self.shift = match self.order {
            Order::Mixed(small) => [1, small as usize],
            _ => [0; 2],
        };
        Some(())
    }
}
