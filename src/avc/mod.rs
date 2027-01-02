// ITU-T H.264 video. Slices are parsed and reconstructed macroblock by
// macroblock, the loop filter runs once a picture is complete, or some rows
// behind when a job decodes all of it. Frames stay in planar form until they
// are shown.
mod arith;
#[allow(
    unsafe_code,
    reason = "calls the AVX2 version once the processor is known to have it"
)]
mod deblock;
mod frame;
mod hardware;
mod header;
#[allow(
    unsafe_code,
    reason = "calls vector instructions once the processor is known to have them"
)]
mod inter;
mod intra;
mod motion;
mod output;
mod params;
mod picture;
mod pipeline;
pub(crate) mod probe;
mod read;
mod recon;
mod sample;
mod scan;
mod sets;
mod slice;
mod switching;
mod tables;
#[cfg(test)]
mod tests;
mod transform;
mod vlc;
use super::{Media, bits::Bits, color::Chroma};
use crate::{
    codec::Shot,
    hardware::Session,
    pool::{Crew, Ticket, Writer},
};
use deblock::Trail;
use frame::{Canvas, Frame, INTRA, Order, Shop, Store};
use header::{Header, Kind};
use params::{Pps, Sps};
use read::{Reader, unescape};
use sample::{Sample, Samples, View};
use slice::{Follow, Grid, Input, Ref, Rule, Scratch, Slice};
use std::sync::{Arc, atomic::AtomicBool};
/// Shape of the pixels in a sequence parameter set.
pub(crate) fn shape(nal: &[u8]) -> Option<f64> {
    if nal.first()? & 31 != 7 {
        return None;
    }
    let mut data = vec![];
    unescape(&nal[1..], &mut data);
    Sps::parse(&mut Reader::new(&data))?.1.shape
}

impl Bits<'_> {
    pub(crate) fn ue(&mut self) -> Option<usize> {
        let mut n = 0;
        while !self.flag()? {
            n += 1;
            if n > 24 {
                return None;
            }
        }
        Some((1 << n) - 1 + self.get(n)?)
    }
    pub(crate) fn se(&mut self) -> Option<i32> {
        let n = self.ue()? as i32;
        Some(if n % 2 == 0 { -n / 2 } else { (n + 1) / 2 })
    }
}

/// A slice that is ready to be decoded.
struct Work {
    pps: Arc<Pps>,
    h: Header,
    refs: [Vec<Ref>; 2],
    poc: [i32; 2],
    /// Which motion and grid it uses.
    plane: usize,
    /// One plus its index among the slices of the frame.
    own: u32,
    legacy: bool,
}
/// A slice for later, with its data and the position after the header.
struct Task {
    work: Work,
    data: Vec<u8>,
    pos: usize,
    /// The unit as it was stored, for a card.
    raw: Vec<u8>,
}
/// How packets are treated.
#[derive(Default)]
enum Mode {
    /// Decode every slice at once.
    #[default]
    Direct,
    /// Only collect the slices of one picture, for a job.
    Collect(Option<Box<Current>>),
    /// The packet is not for a job.
    Refuse,
}
/// Working memory of a job.
#[derive(Default)]
struct Bench {
    scratch: Scratch,
    trail: Trail,
}
/// The frame or field being decoded.
struct Current {
    frame: Frame,
    canvas: Canvas,
    sps: Arc<Sps>,
    /// Collected slices of each field, or of the frame.
    passes: Vec<Vec<Task>>,
    /// The references each of them began with, for a card.
    before: Vec<hardware::Before>,
    /// Header of the first slice.
    h: Header,
    /// Decoded and expected macroblocks.
    done: usize,
    total: usize,
    /// Second field of a frame.
    second: bool,
    /// Slice types present: P and B.
    kinds: [bool; 2],
    /// The data was valid.
    good: bool,
    /// Already delivered as a single field.
    shown: bool,
    hidden: bool,
}
/// Slice data split into three units, section 7.3.2.9.
#[derive(Default)]
struct Parts {
    head: u8,
    data: [Option<Vec<u8>>; 3],
}
#[derive(Default)]
pub struct Decoder {
    /// Display order of the latest picture since the counts restarted.
    pub poc: i32,
    /// The latest picture is not meant for output.
    pub hidden: bool,
    /// The latest picture used missing references or misses data.
    pub damaged: bool,
    sets: Arc<sets::Sets>,
    scan: scan::Scan,
    active: Option<Arc<Sps>>,
    size: (usize, usize),
    shown: bool,
    store: Store,
    order: Order,
    current: Option<Current>,
    /// First field of a frame waiting for the other one.
    first: Option<Current>,
    shop: Arc<Shop>,
    mode: Mode,
    parts: Parts,
    ids: u32,
    /// Frame number of the previous reference picture.
    number: Option<i32>,
    /// A recovery point was announced with this distance.
    recovery: Option<i32>,
    /// Frame number from which pictures are correct again.
    ready: Option<i32>,
    gate: scan::Gate,
    /// Decoding continued elsewhere at least once.
    moved: bool,
    legacy: bool,
    buffer: Vec<u8>,
    /// Decodes in place of the processor.
    pub card: Option<Session>,
    /// The unit being read, for the card.
    raw: Vec<u8>,
    /// Slices decoded at once, and those of them that ended exactly with their
    /// data. Wrong parameters or damage hardly ever do.
    pub slices: [usize; 2],
}
impl Decoder {
    /// Picture size and rate, once a sequence is known.
    pub fn shape(&self) -> Option<([usize; 2], Option<f64>)> {
        self.sets.shape()
    }
    /// The state between two packets, to go back to. None in the middle of a
    /// frame.
    pub fn save(&self) -> Option<Self> {
        let within = self.current.is_some() || self.first.is_some();
        if within || self.parts.data.iter().any(|p| p.is_some()) {
            return None;
        }
        Some(Self {
            sets: self.sets.clone(),
            scan: Default::default(),
            active: self.active.clone(),
            store: self.store.clone(),
            order: self.order.clone(),
            current: None,
            first: None,
            shop: self.shop.clone(),
            mode: Mode::Direct,
            parts: Default::default(),
            gate: self.gate.clone(),
            buffer: vec![],
            card: self.card.clone(),
            raw: vec![],
            ..*self
        })
    }
    /// Start a job that decodes an access unit. None if the unit needs
    /// `packet`, which the caller must then apply to the state before.
    pub fn start(
        &mut self,
        m: &mut Media,
        (b, size): (&[u8], usize),
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        self.mode = Mode::Collect(None);
        let done = self.packet(m, b, size);
        let Mode::Collect(Some(mut c)) = std::mem::take(&mut self.mode) else {
            return None;
        };
        done?;
        c.canvas.name();
        let (shop, m, size) = (self.shop.clone(), m.apart(), self.size);
        if let Some(card) = &self.card {
            return c.send(card, m, size, (crew, wanted));
        }
        Some(crew.run(move |stop| c.run(m, size, &shop, (stop, wanted))))
    }
    fn direct(&self) -> bool {
        matches!(self.mode, Mode::Direct)
    }
    /// Note something that a job cannot deal with.
    fn refuse(&mut self) {
        if !self.direct() {
            self.mode = Mode::Refuse
        }
    }
    /// Forget all pictures but keep parameter sets, before a jump.
    pub fn reset(&mut self) {
        self.current = None;
        self.first = None;
        self.parts = Default::default();
        self.store.frames.clear();
        self.order = Default::default();
        self.number = None;
        self.recovery = None;
        self.ready = None;
        self.gate = Default::default();
        self.moved = true
    }
    /// Take one unit without its start code. Pictures end with `finish`, or
    /// once all their macroblocks are present.
    pub fn nal(&mut self, m: &mut Media, nal: &[u8]) -> Option<()> {
        let Some(&head) = nal.first() else {
            return Some(());
        };
        if head & 128 != 0 {
            self.refuse();
            return m.recovery.then_some(());
        }
        let kind = head & 31;
        let fine = if matches!(kind, 3 | 4) {
            Some(())
        } else {
            self.partitions(m)
        };

        fine.and(self.dispatch_nal(m, head, kind, nal))
    }
    fn dispatch_nal(&mut self, m: &mut Media, head: u8, kind: u8, nal: &[u8]) -> Option<()> {
        match kind {
            1 | 5 => self.picture_nal(m, head, nal),
            2..=4 => {
                self.refuse();
                let mut data = vec![];
                unescape(&nal[1..], &mut data);
                if kind == 2 {
                    self.parts.head = head
                }
                self.parts.data[kind as usize - 2] = Some(data);
                Some(())
            }
            6 => {
                self.message(&nal[1..]);
                Some(())
            }
            7 | 8 if self.sets.changes(nal) => {
                let done = self.end(m);
                Arc::make_mut(&mut self.sets).add(nal).and(done)
            }
            9..=11 => self.end(m),
            // Auxiliary pictures, scalable and multiview extensions.
            _ => Some(()),
        }
    }
    fn picture_nal(&mut self, m: &mut Media, head: u8, nal: &[u8]) -> Option<()> {
        let mut data = std::mem::take(&mut self.buffer);
        unescape(&nal[1..], &mut data);
        if self.card.is_some() {
            self.raw = crate::hardware::trimmed(nal)
        }
        let done = self.slice(m, (head, Reader::new(&data)), [None; 2]);
        self.buffer = data;
        done
    }
    /// Supplemental enhancement information, annex D.
    fn message(&mut self, b: &[u8]) {
        let mut data = vec![];
        unescape(b, &mut data);
        for (kind, body) in messages(&data) {
            match kind {
                5 => {
                    let text = body.get(16..).unwrap_or_default();
                    if let Some(rest) = text.strip_prefix(b"x264 - core ") {
                        let n = rest
                            .iter()
                            .take_while(|v| v.is_ascii_digit())
                            .fold(0u32, |a, &v| {
                                a.saturating_mul(10).saturating_add(v as u32 - 48)
                            });
                        self.legacy = (1..151).contains(&n)
                    }
                }
                6 => self.recovery = recovery(body),
                _ => (),
            }
        }
    }
    /// Decode a slice whose data arrived in separate partitions.
    fn partitions(&mut self, m: &mut Media) -> Option<()> {
        let parts = std::mem::take(&mut self.parts);
        let [Some(a), b, c] = &parts.data else {
            return Some(());
        };
        let rest = [b, c].map(|p| p.as_ref().map(|p| Reader::new(p)));
        self.slice(m, (parts.head, Reader::new(a)), rest)
    }
    /// Read the configuration record of MP4 and Matroska files. Returns the
    /// size of the length fields.
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if *b.first()? != 1 {
            return None;
        }
        let size = (*b.get(4)? as usize & 3) + 1;
        let mut count = (*b.get(5)? & 31) as usize;
        let mut p = 6;
        for group in 0..2 {
            if group == 1 {
                count = *b.get(p)? as usize;
                p += 1
            }
            for _ in 0..count {
                let n = u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize;
                p += 2;
                self.nal(m, b.get(p..p + n)?)?;
                p += n
            }
        }
        Some(size)
    }

    fn access_unit(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> (Option<()>, bool) {
        let mut fine = Some(());
        let mut cut = false;
        if size == 0 {
            split(b, |nal| {
                // A lost unit does not spoil the others.
                let done = self.nal(m, nal);
                fine = fine.and(done)
            })
        } else {
            while !b.is_empty() {
                let Some(prefix) = b.get(..size) else {
                    cut = true;
                    break;
                };
                let n = prefix.iter().fold(0usize, |a, &x| a << 8 | x as usize);
                let rest = &b[size..];
                // Decode what there is of a truncated unit.
                cut |= n > rest.len();
                let n = n.min(rest.len());
                if cut && !m.recovery {
                    break;
                }
                let done = self.nal(m, &rest[..n]);
                fine = fine.and(done);
                b = &rest[n..]
            }
        }
        (fine, cut)
    }
    /// Decode one access unit: a frame or both its fields. `size` is the
    /// width of length prefixes, or zero for start codes. The picture is
    /// added to the frames in decoding order.
    pub fn packet(&mut self, m: &mut Media, b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        self.hidden = false;
        let (fine, cut) = self.access_unit(m, b, size);
        let fine = self.finish(m).and(fine);
        self.damaged |= cut;
        // Keep one picture if fields and frames were mixed in one packet.
        let n = m.frames.len();
        if n > before + 1 {
            m.frames.drain(before..n - 1);
        }
        let fine = fine.filter(|_| !cut).or(m.recovery.then_some(()));
        if cut {
            self.refuse()
        }
        fine.filter(|_| {
            let collected = matches!(self.mode, Mode::Collect(Some(_)));
            m.frames.len() == before + 1 || self.hidden || collected
        })
    }
}
/// Call `f` for every unit of a byte stream.
fn split(b: &[u8], mut f: impl FnMut(&[u8])) {
    let mut start = None;
    let mut i = 2;
    while i < b.len() {
        if b[i] > 1 {
            i += 3
        } else if b[i] == 1 && b[i - 1] == 0 && b[i - 2] == 0 {
            if let Some(from) = start {
                f(&b[from..i - 2])
            }
            start = Some(i + 1);
            i += 3
        } else {
            i += 1
        }
    }
    if let Some(from) = start {
        f(&b[from..])
    }
}
/// Payload type and data of supplemental messages.
fn messages(data: &[u8]) -> Vec<(usize, &[u8])> {
    let mut out = vec![];
    let mut p = 0;
    let end = data.len() - read::PAD;
    while p + 2 < end {
        let mut values = [0; 2];
        for v in &mut values {
            while data[p] == 255 && p + 1 < end {
                *v += 255;
                p += 1
            }
            *v += data[p] as usize;
            p += 1
        }
        let [kind, n] = values;
        let Some(body) = data.get(p..p + n) else {
            break;
        };
        out.push((kind, body));
        p += n
    }
    out
}
/// Frames until pictures are correct after a recovery point.
fn recovery(body: &[u8]) -> Option<i32> {
    let mut data = body.to_vec();
    data.resize(body.len() + read::PAD, 0);
    let n = Reader::new(&data).ue();
    (n < 1 << 16).then_some(n as i32)
}
/// Middle gray for every plane.
fn levels(sps: &Sps) -> [usize; 3] {
    let [a, b] = sps.depth.map(|d| 1 << (d - 1));
    [a, b, b]
}
