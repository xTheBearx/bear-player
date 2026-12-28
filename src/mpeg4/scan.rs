//! Kinds of pictures by their first bytes, for containers that do not tell.
use super::*;

/// What a packet holds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shot {
    pub key: bool,
    /// Later pictures may refer to it.
    pub reference: bool,
    /// Stands for a picture that repeats the last one.
    pub empty: bool,
}
pub(crate) struct Scan {
    flavour: Flavour,
    pub stream: Stream,
    modes: h263::Modes,
    head: Vop,
}
impl Scan {
    pub fn new(flavour: Flavour, private: &[u8]) -> Self {
        let mut d = Decoder::new(flavour);
        d.configure(private);
        Self {
            flavour,
            stream: d.stream,
            modes: d.modes,
            head: d.head,
        }
    }
    pub fn read(&mut self, data: &[u8]) -> Option<Shot> {
        let mut b = Bits::new(data);
        b.end += SLACK;
        if let Flavour::Mpeg4(_) = self.flavour {
            return Some(match self.stream.read(&mut b)? {
                Header::Picture(v) => Shot {
                    key: v.kind == Kind::I,
                    reference: v.kind != Kind::B,
                    empty: false,
                },
                _ => Shot {
                    key: false,
                    reference: false,
                    empty: true,
                },
            });
        }
        let full = self
            .stream
            .h263(self.flavour, &mut self.modes, &mut self.head, &mut b)?;
        let kind = self.head.kind;
        Some(Shot {
            key: full && kind == Kind::I,
            reference: full && kind != Kind::B && !self.modes.disposable,
            empty: !full,
        })
    }
    /// Pictures per second, or zero.
    pub fn fps(&self) -> f64 {
        let [n, d] = self.stream.rate;
        if n > 0 && d > 0 && n / d <= 240 {
            n as f64 / d as f64
        } else {
            0.
        }
    }
    /// Whether a short packet only stands for a picture.
    pub fn empty(&self, data: &[u8]) -> bool {
        let test = || {
            let at = data.windows(4).position(|w| w == [0, 0, 1, 0xb6])?;
            let mut b = Bits::new(data);
            b.pos = (at + 4) * 8 + 2;
            while b.flag()? {}
            b.skip(self.stream.clock())?;
            Some(!b.flag()?)
        };
        matches!(self.flavour, Flavour::Mpeg4(_)) && test().unwrap_or(false)
    }
    /// Whether a second picture shares the packet.
    pub fn pair(data: &[u8]) -> bool {
        data.windows(4)
            .filter(|w| *w == [0, 0, 1, 0xb6])
            .nth(1)
            .is_some()
    }
}
