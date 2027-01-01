//! Match streams by packet layout and identify paired audio.

use super::{
    formats::{Form, PICTURE, split},
    headers::shows,
    input::Stretch,
    target::Target,
};
use crate::{
    demux::{Codec, Packet},
    mpeg4::Flavour,
};

pub(super) fn data(s: &mut Stretch, i: usize, p: &Packet, form: &Form) -> Option<Vec<u8>> {
    if let Form::Raw = form {
        return Some(s.input.get(p.pos, p.size as usize)?.to_vec());
    }
    let b = s.layout.tracks[i].data(&mut s.input, p)?;
    Some(match form {
        Form::Lengths => {
            let list = split(&b, 0).into_iter();
            let sized = |u: Vec<u8>| [&(u.len() as u32).to_be_bytes(), &u[..]].concat();
            list.flat_map(sized).collect()
        }
        Form::Bare => b.get(if b.get(1)? & 1 == 0 { 9 } else { 7 }..)?.to_vec(),
        _ => b,
    })
}
/// Encoders of the MPEG-4 family pack a B picture behind the reference that
/// follows it, and an empty picture comes later. At the start of a clip the B
/// picture needs one that is missing, and at the end the empty one can be
/// missing. Decoders then show the B picture in place of the next packet.
/// Returns the packets that should keep only their first picture.
pub(super) fn pairs(s: &mut Stretch, i: usize, list: &mut Vec<Packet>) -> Vec<u64> {
    if !matches!(s.layout.tracks[i].codec, Codec::Mpeg4(Flavour::Mpeg4(_))) {
        return vec![];
    }
    // Hidden ones that are no empty pictures lack a reference as well.
    list.retain(|p| !p.hidden || p.size < 20);
    let mut cuts: Vec<u64> = list.first().map(|p| p.pos).into_iter().collect();
    for k in (list.len().saturating_sub(8)..list.len()).rev() {
        if list[k].size < 20 {
            break;
        }
        let b = data(s, i, &list[k], &Form::Plain).unwrap_or_default();
        if second(&b).is_some() {
            cuts.push(list[k].pos);
            list.truncate(k + 1);
            break;
        }
    }
    cuts
}
/// Where a second picture begins.
pub(super) fn second(b: &[u8]) -> Option<usize> {
    let mut starts = b.windows(4).enumerate().filter(|w| w.1 == PICTURE);
    starts.nth(1).map(|w| w.0)
}
/// The tracks of a stretch that belong to those of another one.
pub(super) fn partners(s: &Stretch, list: &[Target]) -> Vec<Option<usize>> {
    let mut used = vec![];
    let mut next = |t: &Target| {
        let mut all = s.layout.tracks.iter().enumerate();
        let i = all
            .position(|(i, o)| o.codec == t.codec && !o.packets.is_empty() && !used.contains(&i))?;
        used.push(i);
        Some(i)
    };
    list.iter().map(&mut next).collect()
}
/// Name of the codec of the pictures.
pub(super) fn name(s: &Stretch) -> &str {
    let mut list = s.layout.tracks.iter();
    let track = list.find(|t| shows(t) && !t.packets.is_empty());
    track.map_or("", |t| t.codec.name())
}
