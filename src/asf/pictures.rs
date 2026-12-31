//! Build ASF picture order and timelines, then decode in dependency order.
use super::*;

impl Pictures {
    /// `black` is the time from which there is none before the first picture.
    /// Everything counts from `origin`.
    pub(super) fn new(p: &mut Parser, black: Option<usize>, origin: usize) -> Option<Self> {
        let mut frames = p.pictures.take()?;
        let (timeline, times, fps) = Self::timing(&mut frames, black, origin)?;
        let (offsets, display) = Self::order(frames)?;
        Some(Self {
            offsets,
            display,
            times,
            timeline,
            fps,
            w: le(&p.fmt, 0)?,
            h: le(&p.fmt, 4)?,
            codec: match p.fmt.get(27..31)? {
                b"WMV3" | b"WVC1" => Codec::Vc1(Box::new(vc1(&p.fmt)?)),
                tag => {
                    let version = if tag == b"WMV2" { 5 } else { 4 };
                    let d = mpeg4::Decoder::new(mpeg4::Flavour::Microsoft(version));
                    let mut d = d.sized([le(&p.fmt, 0)?, le(&p.fmt, 4)?]);
                    d.configure(p.fmt.get(51..).unwrap_or_default());
                    Codec::Wmv(Box::new(d))
                }
            },
        })
    }
    fn timing(
        frames: &mut Vec<PictureSpan>,
        black: Option<usize>,
        origin: usize,
    ) -> Option<(Timeline, Vec<usize>, f64)> {
        if frames.is_empty() || frames.windows(2).any(|v| v[0].1 >= v[1].1) {
            return None;
        }
        let fps = if frames.len() > 1 {
            1000. * (frames.len() - 1) as f64 / (frames.last()?.1 - frames.first()?.1) as f64
        } else {
            25.
        };
        // An empty byte range represents black before the first picture.
        if let Some(t) = black.filter(|&t| t < frames[0].1) {
            frames.insert(0, (0, t, 0, true, false));
        }
        let times: Vec<usize> = frames.iter().map(|f| f.1).collect();
        let starts: Option<Vec<f64>> = (times.iter())
            .map(|t| Some(t.checked_sub(origin)? as f64 / 1000.))
            .collect();
        let starts = starts?;
        let end = starts.last()? + 1. / fps;
        let timeline = Timeline::new(starts, end);
        Some((timeline, times, fps))
    }
    // Decode the future anchor before its dependent B pictures. Keep
    // each B run ahead of that anchor on the presentation timeline.
    fn order(frames: Vec<PictureSpan>) -> Option<(Vec<Picture>, Vec<usize>)> {
        let mut offsets = Vec::<Picture>::with_capacity(frames.len());
        let mut display = Vec::with_capacity(frames.len());
        let (mut anchor, mut prior) = (0, 0);
        let mut held = None;
        for (i, (start, _, end, key, bidir)) in frames.into_iter().enumerate() {
            if bidir {
                held?;
                display.push(i);
            } else {
                Self::anchor(&mut display, &mut held, i, start == end);
                prior = anchor;
                anchor = if key { i } else { anchor };
            }
            let source = offsets
                .last()
                .filter(|p| p.start == start && p.end == end)
                .map_or(i, |p| p.source);
            offsets.push(Picture {
                start,
                end,
                anchor: if bidir { prior } else { anchor },
                source,
                future: held.filter(|_| bidir),
            });
        }
        display.extend(held);
        Some((offsets, display))
    }
    fn anchor(display: &mut Vec<usize>, held: &mut Option<usize>, i: usize, empty: bool) {
        if let Some(old) = held.take() {
            display.push(old);
        }
        if empty {
            display.push(i)
        } else {
            *held = Some(i);
        }
    }
    pub(super) fn decode(self, m: &mut Media, data: &[u8]) -> Option<()> {
        let base = m.frames.len();
        let mut codec = self.codec.clone();
        for (i, pic) in self.offsets.iter().enumerate() {
            index::active()?;
            if pic.source != i {
                m.room()?;
                m.frames.push(m.frames.last()?.clone());
            } else {
                self.show(
                    m,
                    data.get(pic.start as usize..pic.end as usize)?,
                    &mut codec,
                )?;
            }
        }
        if self.display.iter().enumerate().any(|(n, &i)| n != i) {
            let mut decoded = m.frames.split_off(base);
            for index in self.display {
                m.frames.push(std::mem::take(decoded.get_mut(index)?));
            }
        }
        Some(())
    }
    pub(super) fn show(&self, m: &mut Media, data: &[u8], codec: &mut Codec) -> Option<()> {
        m.dimensions(self.w, self.h, self.fps)?;
        m.room()?;
        m.timeline = self.timeline.clone();
        if data.is_empty() {
            m.frames.push(vec![0; self.w * self.h * 3]);
            return Some(());
        }
        match codec {
            Codec::Vc1(d) => d.packet(m, data),
            Codec::Wmv(d) => {
                // A damaged picture gives way to the last one.
                if d.packet(m, data) != Some(true) {
                    d.show_last(m)?
                }
                Some(())
            }
        }
    }
}

#[test]
fn bidirectional_frames_keep_the_previous_anchor_until_presentation() {
    let key = (0, 0, 8, true, false);
    let next = (8, 40, 16, true, false);
    let b = (16, 80, 24, false, true);
    assert!(Pictures::order(vec![b]).is_none());
    let (frames, display) = Pictures::order(vec![key, next, b, b]).unwrap();
    assert_eq!(display, [0, 2, 3, 1]);
    assert_eq!((frames[1].anchor, frames[2].anchor), (1, 0));
    assert_eq!((frames[2].future, frames[3].future), (Some(1), Some(1)));
    assert_eq!(frames[3].source, 2);
}
