//! Sound decoder selection, audio packets and state after seeking.
use super::*;
pub(crate) enum Sound {
    /// Rate index and channel layout, absent when packets have headers.
    Aac(Box<aac::Decoder>, Option<(usize, usize)>),
    Latm(Box<aac::Decoder>, Option<aac::Latm>),
    Mpa(Box<mp2::Decoder>, Box<mp3::Decoder>),
    Dolby(Box<ac3::Decoder>),
    Dts(Box<dts::Decoder>),
    Opus(Box<opus::Stream>),
    Vorbis(Box<vorbis::Decoder>),
    Independent(Independent),
}

/// Codecs whose packets require no history or preroll.
pub(crate) enum Independent {
    Flac(flac::Info),
    Alac(alac::Info),
    Pcm(pcm::Format),
    /// Number of the pair of channels.
    Dv(usize),
}
impl Independent {
    fn packet(&self, data: &[u8], out: &mut crate::surround::Pcm) -> Option<()> {
        match self {
            Self::Flac(d) => d.frame(data, out).map(|_| ()),
            Self::Alac(d) => d.packet(data, out),
            Self::Pcm(f) => f.decode(data, out),
            Self::Dv(pair) => dv::sound(data, *pair, out),
        }
    }
}
impl Sound {
    fn latm(first: &[Vec<u8>]) -> Option<(Self, usize)> {
        let mut d = Box::<aac::Decoder>::default();
        let mut layout = None;
        let mut out = crate::surround::Pcm::default();
        first
            .iter()
            .find(|b| d.latm(b, &mut layout, &mut out).is_some());
        let rate = aac::RATES[layout?.idx] << d.enhanced as usize;
        d.restart();
        Some((Self::Latm(d, layout), rate))
    }
    fn aac(t: &Track, first: &[Vec<u8>]) -> Option<(Self, usize)> {
        let config = if t.private.len() < 2 {
            None
        } else {
            Some(aac::config(&t.private)?)
        };
        let mut d = Self::Aac(Box::default(), config);
        // Band replication shows in the packets only.
        let mut rate = None;
        for b in first {
            let core = match config {
                Some(c) => c.0,
                None => match aac::header(b) {
                    Some(h) => h.0,
                    None => continue,
                },
            };
            if d.packet(b, &mut crate::surround::Pcm::default()).is_some()
                && let Self::Aac(d, _) = &d
            {
                rate = Some(aac::RATES[core] << d.enhanced as usize);
                break;
            }
        }
        d.reset();
        let rate = rate.or(config.map(|c| aac::RATES[c.0]))?;
        Some((d, rate))
    }
    fn compressed(t: &Track, first: &[Vec<u8>]) -> Option<(Self, usize)> {
        Some(match t.codec {
            Codec::Mpa => {
                let rate = first.iter().find_map(|b| {
                    mp2::header(b)
                        .map(|h| h.0)
                        .or_else(|| mp3::header(b).map(|h| h.0))
                })?;
                (Self::Mpa(Box::default(), Box::default()), rate)
            }
            Codec::Dolby => {
                let rate = first.iter().find_map(|b| ac3::header(&ac3::ordered(b)))?.0;
                (Self::Dolby(Box::default()), rate)
            }
            Codec::Dts => {
                let d = dts::Decoder::start(first)?;
                let rate = d.rate()?;
                (Self::Dts(Box::new(d)), rate)
            }
            Codec::Opus => (Self::Opus(Box::new(opus::Stream::new(&t.private)?)), 48000),
            Codec::Vorbis => {
                let (d, rate) = vorbis::Decoder::private(&t.private)?;
                (Self::Vorbis(Box::new(d)), rate as usize)
            }
            _ => return None,
        })
    }
    /// The decoder and its output rate. `first` holds some packets.
    pub fn new(t: &Track, first: &[Vec<u8>]) -> Option<(Self, usize)> {
        let (decoder, rate) = match t.codec {
            Codec::Aac if t.private.len() < 2 && first.iter().any(|b| aac::loas(b).is_some()) => {
                return Self::latm(first);
            }
            Codec::Aac => return Self::aac(t, first),
            Codec::Flac => {
                let info = flac::Info::new(&t.private)?;
                let rate = info.rate;
                (Independent::Flac(info), rate)
            }
            Codec::Alac => {
                let info = alac::Info::new(&t.private)?;
                let rate = info.rate;
                (Independent::Alac(info), rate)
            }
            Codec::Pcm => {
                let f = t.pcm.clone()?;
                let rate = f.rate;
                (Independent::Pcm(f), rate)
            }
            Codec::DvSound => (Independent::Dv(*t.private.first()? as usize), t.rate),
            _ => return Self::compressed(t, first),
        };
        Some((Self::Independent(decoder), rate))
    }
    fn mpa(
        low: &mut mp2::Decoder,
        high: &mut mp3::Decoder,
        data: &[u8],
        out: &mut crate::surround::Pcm,
    ) -> Option<()> {
        // A packet of some files holds several frames.
        let mut b = data;
        while b.len() > 4 {
            let n = if let Some((_, n, _)) = mp2::header(b) {
                low.frame(b.get(..n)?, out)?;
                n
            } else {
                let (_, n) = mp3::header(b)?;
                high.frame(b.get(..n)?, out)?;
                n
            };
            b = &b[n..]
        }
        Some(())
    }
    pub fn packet(&mut self, data: &[u8], out: &mut crate::surround::Pcm) -> Option<()> {
        match self {
            Self::Aac(d, Some((i, n))) => d.packet(data, *i, *n, out),
            Self::Aac(d, None) => d.adts(data, out),
            Self::Latm(d, layout) => d.latm(data, layout, out),
            Self::Mpa(low, high) => Self::mpa(low, high, data, out),
            Self::Dolby(d) => d.frame(&ac3::ordered(data), out),
            Self::Dts(d) => d.frame(data, out),
            Self::Opus(d) => d.packet(data, out),
            Self::Vorbis(d) => d.packet(data, out),
            Self::Independent(d) => d.packet(data, out),
        }
    }
    /// Sample frames of a packet, as far as its first bytes tell.
    pub fn length(&self, b: &[u8]) -> Option<usize> {
        match self {
            Self::Mpa(..) => {
                if let Some((_, _, table)) = mp2::header(b) {
                    return Some(if table == 5 { 384 } else { 1152 });
                }
                let (rate, _) = mp3::header(b)?;
                Some(if rate >= 32000 { 1152 } else { 576 })
            }
            Self::Dolby(_) => ac3::unit(&ac3::ordered(b)),
            Self::Dts(d) => d.length(b),
            Self::Opus(_) => opus::duration(b),
            Self::Independent(Independent::Alac(d)) => Some(d.length()),
            _ => None,
        }
    }
    /// Whether the packets before the first one after a jump matter.
    pub fn preroll(&self, unit: usize) -> usize {
        match self {
            // Replicated bands build on the packets since their last header.
            Self::Aac(d, _) | Self::Latm(d, _) if d.adaptive() => 128,
            Self::Aac(..) | Self::Latm(..) | Self::Vorbis(_) => 2,
            Self::Mpa(..) => 48,
            Self::Dolby(_) => ac3::preroll(unit),
            // Lossless data may arrive some frames ahead of its use.
            Self::Dts(_) => 8,
            // Predicted band energies settle within 240 ms.
            Self::Opus(_) => 11520usize.div_ceil(unit.max(120)),
            Self::Independent(_) => 0,
        }
    }
    pub fn reset(&mut self) {
        match self {
            Self::Aac(d, _) | Self::Latm(d, _) => d.restart(),
            Self::Mpa(a, b) => {
                a.reset();
                **b = Default::default()
            }
            Self::Dolby(d) => **d = Default::default(),
            Self::Dts(d) => d.reset(),
            Self::Opus(d) => d.reset(),
            Self::Vorbis(d) => d.reset(),
            Self::Independent(_) => (),
        }
    }
    /// After a damaged packet. The bit reservoir of MP3 stays valid.
    pub fn stumble(&mut self) {
        match self {
            Self::Mpa(_, d) => d.reset_signal(),
            d => d.reset(),
        }
    }
}
