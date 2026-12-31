//! Apply display order, random access and visibility rules to indexed packets.
use super::*;
/// Give VC-1 pictures their place on the time line in containers that only
/// store them in decoding order.
pub fn reorder(input: &mut Input, t: &mut Track) -> Option<()> {
    if t.codec != Codec::Vc1
        || t.joined.is_some()
        || t.packets.windows(2).any(|p| p[1].time < p[0].time)
    {
        return Some(());
    }
    let Some(d) = crate::wmv::vc1::Decoder::new(&t.private, t.size[0], t.size[1]) else {
        return Some(());
    };
    let mut kinds = vec![];
    for (i, p) in t.packets.iter().enumerate() {
        if i % 1024 == 0 {
            index::active()?
        }
        let head = input.peek(p.pos, (p.size as usize).min(256));
        kinds.push(d.kind(head).unwrap_or(2))
    }
    for (p, &kind) in t.packets.iter_mut().zip(&kinds) {
        p.key = kind == 1
    }
    if !kinds.contains(&3) {
        return Some(());
    }
    // A reference appears when the next one is decoded.
    assign_times(t, kinds.iter().map(|&k| k != 3));
    Some(())
}
fn assign_times(t: &mut Track, references: impl Iterator<Item = bool>) {
    let times: Vec<f64> = t.packets.iter().map(|p| p.time).collect();

    let order = display_order(references);
    for (&i, time) in order.iter().zip(times) {
        t.packets[i].time = time
    }
}

fn display_order(references: impl Iterator<Item = bool>) -> Vec<usize> {
    let mut order = vec![];
    let mut waiting = None;
    for (i, reference) in references.enumerate() {
        if reference {
            order.extend(waiting.replace(i))
        } else {
            order.push(i)
        }
    }
    order.extend(waiting);
    order
}
/// Pictures in front of the first key picture may be complete or not. The
/// decoder's own rules tell which of them are shown.
pub fn lead(input: &mut Input, t: &mut Track) -> Option<()> {
    let n = t.packets.iter().take_while(|p| !p.key).count();
    if n == 0
        || t.joined.is_some()
        || !t.prefix.is_empty()
        || !matches!(t.codec, Codec::Avc | Codec::Hevc | Codec::Vvc)
    {
        return Some(());
    }
    let mut part = Track::new(t.codec.clone(), "");
    part.private = t.private.clone();
    part.nal = t.nal;
    part.packets = t.packets[..n].to_vec();
    let first = part.packets.clone();
    order(input, &mut part)?;
    for ((p, q), old) in t.packets.iter_mut().zip(&part.packets).zip(&first) {
        p.hidden = old.hidden || q.hidden
    }
    Some(())
}
/// Tell which kind of MPEG-4 cannot be decoded.
pub(super) fn refuse(t: &mut Track, reason: Option<&str>) {
    if let Some(name) = reason {
        t.codec = Codec::Other(name.into());
        // A size marks the track as one with pictures.
        t.size = t.size.map(|v| v.max(1))
    }
}
/// The same for MPEG-4 Part 2 and its relatives. A B picture may share the
/// packet of the reference before it, and then an empty picture follows.
fn order_mpeg4(input: &mut Input, t: &mut Track, flavour: Flavour) -> Option<()> {
    let mut scan = Scan::new(flavour, t.first(&t.private));

    let shots = mpeg4_shots(input, t, &mut scan)?;
    if let Some(s) = scan.stream.ready.then_some(&scan.stream) {
        t.interlaced |= s.interlaced
    }
    refuse(t, scan.refused());
    apply_order(t, &shots);
    Some(())
}

fn read_mpeg4(scan: &mut Scan, size: usize, mut read: impl FnMut(usize) -> Vec<u8>) -> Shot {
    let head = read(size.min(1024));
    let mut shot = scan.read(&head);
    if shot.is_none() && size > 1024 {
        shot = scan.read(&read(size.min(1 << 16)))
    }
    shot.unwrap_or(Shot {
        key: false,
        reference: size > 0,
        empty: size == 0,
    })
}
fn mpeg4_shots(input: &mut Input, t: &Track, scan: &mut Scan) -> Option<Vec<Shot>> {
    let read = |input: &mut Input, p: &Packet, n: usize| match &t.joined {
        Some(j) => j.read(input, p.pos, n).unwrap_or_default(),
        None => [&t.prefix, input.peek(p.pos, n)].concat(),
    };
    let total: u64 = t.packets.iter().map(|p| p.size as u64).sum();
    let mut shots: Vec<Shot> = vec![];
    // A picture was in the packet of another one.
    let mut owed = false;
    for (i, p) in t.packets.iter().enumerate() {
        if i % 256 == 0 {
            index::active()?
        }
        let size = p.size as usize;

        let mut shot = read_mpeg4(scan, size, |n| read(input, p, n));
        // Looking for a second picture takes long in a large file.
        if shot.reference && scan.stream.encoder.packed {
            owed = total > 64 << 20 || Scan::pair(&read(input, p, size))
        }
        if shot.empty && std::mem::take(&mut owed) {
            shot.empty = false
        }
        shots.push(shot)
    }

    Some(shots)
}
/// Display order and key pictures of packets that have decoding times only.
pub fn order(input: &mut Input, t: &mut Track) -> Option<()> {
    if let Codec::Mpeg4(f) = t.codec {
        return order_mpeg4(input, t, f);
    }
    let nal = nal_size(t);
    let Some(mut framer) = Framer::new(&t.codec) else {
        mark_keys(input, t);
        return Some(());
    };
    let sets = !matches!(framer.scanner, Scanner::Mpeg | Scanner::Part2(_));
    if sets && t.private.len() > 6 {
        framer.prime(raw::sets(&t.codec, &t.private))?;
    } else if sets && !t.start.is_empty() {
        framer.push(&t.start)?;
        framer.prime(vec![])?;
    }
    let mut units: Vec<Unit> = vec![];
    for (i, p) in t.packets.iter().enumerate() {
        if i % 256 == 0 {
            index::active()?
        }

        units.push(packet_unit(input, p, nal, &mut framer)?);
    }
    reorder_units(t, units, &framer);
    Some(())
}

fn packet_unit(input: &mut Input, p: &Packet, nal: usize, framer: &mut Framer) -> Option<Unit> {
    let before = framer.units.len();
    let b = match input.peek(p.pos, (p.size as usize).min(1 << 16)) {
        b if nal > 0 => join(b, nal),
        b => b.to_vec(),
    };
    framer.tail = !0;
    framer.push(&b)?;
    framer.close(framer.pos)?;
    framer.open = None;
    let mut unit = Unit {
        packet: *p,
        group: framer.group,
        order: framer.units.last().map_or(0, |u| u.order),
    };
    if let Some(u) = framer.units.get(before) {
        unit.packet.key = u.packet.key;
        unit.packet.hidden |= u.packet.hidden;
        unit.order = u.order
    }
    framer.units.truncate(before + 1);

    Some(unit)
}
fn apply_order(t: &mut Track, shots: &[Shot]) {
    let mut refs = 0;
    let last = shots.len().saturating_sub(1);
    t.ordered = true;
    for (i, (p, s)) in t.packets.iter_mut().zip(shots).enumerate() {
        p.key = s.key;
        if p.broken {
            refs = 0
        }
        p.hidden = s.empty && i < last || !s.empty && !s.reference && refs < 2;
        if s.reference {
            refs += 1;
        }
    }
    if shots.iter().any(|s| !s.reference && !s.empty) {
        assign_times(t, shots.iter().map(|s| s.reference))
    }
    if !t.packets.iter().any(|p| p.key)
        && let Some(p) = t.packets.first_mut()
    {
        p.key = true
    }
}
fn mark_keys(input: &mut Input, t: &mut Track) {
    for i in 0..t.packets.len() {
        let mut p = t.packets[i];
        let n = (p.size as usize).min(256);
        let b = match &t.joined {
            Some(j) => j.read(input, p.pos, n).unwrap_or_default(),
            None => input.peek(p.pos, n).to_vec(),
        };
        let key = match t.codec {
            Codec::Vp8 => b.first().map(|v| v & 1 == 0),
            Codec::Vp6(form) => form.key(&b),
            Codec::Vp9 => vp9::key(&b),
            Codec::Av1 => Some(av1_key(&b)),
            Codec::Theora => Some(theora::key(&b, t.private.starts_with(b"VP3"))),
            Codec::Ffv1 => Some(ffv1::key(&b)),
            _ => Some(true),
        };
        p.key = key.unwrap_or(false);
        t.packets[i] = p
    }
}
fn reorder_units(t: &mut Track, mut units: Vec<Unit>, framer: &Framer) {
    if matches!(framer.scanner, Scanner::Mpeg) && framer.units.len() == units.len() {
        for (a, b) in units.iter_mut().zip(&framer.units) {
            a.order = b.order
        }
    }
    if !units.iter().any(|u| u.packet.key)
        && let Some(u) = units.first_mut()
    {
        u.packet.key = true
    }
    // Decoding times are sorted and given out in display order.
    let mut times: Vec<f64> = units.iter().map(|u| u.packet.time).collect();
    times.sort_by(f64::total_cmp);
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by_key(|&i| (units[i].group, units[i].order, i));
    for (i, time) in order.into_iter().zip(times) {
        units[i].packet.time = time
    }
    t.packets = units.into_iter().map(|u| u.packet).collect();
}
/// Mark VP8 and VP9 packets which only prepare references, and MPEG-4 ones
/// without a picture.
pub fn unshown(input: &mut Input, t: &mut Track) -> Option<()> {
    if let (Codec::Mpeg4(f), None, false) = (&t.codec, &t.joined, t.ordered) {
        return mpeg4_visibility(input, t, *f);
    }
    let vp8 = t.codec == Codec::Vp8;
    if !vp8 && t.codec != Codec::Vp9 || t.joined.is_some() || !t.prefix.is_empty() {
        return Some(());
    }
    for (i, p) in t.packets.iter_mut().enumerate() {
        if i % 1024 == 0 {
            index::active()?
        }
        if p.first == 0 {
            p.first = input.peek(p.pos, 1).first().copied().unwrap_or(0)
        }
        if vp8 {
            p.hidden |= p.first & 16 == 0;
            continue;
        }

        mark_vp9(input, p)
    }
    Some(())
}
fn mark_vp9(input: &mut Input, p: &mut Packet) {
    let shown = |v: u8| vp9::flags(v) & 8 != 0 || vp9::flags(v) & 2 != 0;
    if p.first >> 6 != 2 || shown(p.first) {
        return;
    }
    // The last of several frames in a packet is usually shown.
    let n = p.size.min(34);
    let tail = input.peek(p.pos + (p.size - n) as u64, n as usize);
    let sizes = vp9::sizes(tail, p.size as usize).unwrap_or_default();
    let (mut at, mut any) = (p.pos, false);
    for n in sizes.into_iter().filter(|&n| n > 0) {
        let v = input.peek(at, 1).first().copied().unwrap_or(0);
        any |= shown(v);
        at += n as u64
    }
    p.hidden |= !any
}
fn mpeg4_visibility(input: &mut Input, t: &mut Track, f: Flavour) -> Option<()> {
    if t.packets.windows(2).all(|p| p[0].time <= p[1].time) {
        // Decoding times, or no B pictures.
        return order_mpeg4(input, t, f);
    }
    let mut scan = Scan::new(f, &t.private);
    let prefix = t.prefix.clone();
    let read = |input: &mut Input, p: &Packet, n: usize| {
        [&prefix, input.peek(p.pos, n.min(p.size as usize))].concat()
    };
    let first = t.packets[0];
    scan.read(&read(input, &first, 1 << 12));
    refuse(t, scan.refused());
    let last = t.packets.len() - 1;
    for p in &mut t.packets[..last] {
        if p.size < 20 && scan.empty(&read(input, p, 20)) {
            p.hidden = true
        }
    }

    Some(())
}
fn obu_size(b: &[u8], mut at: usize) -> Option<(usize, usize)> {
    let mut n = 0;
    for i in 0..5 {
        let v = *b.get(at)?;
        n |= (v as usize & 127) << (7 * i);
        at += 1;
        if v & 128 == 0 {
            break;
        }
    }
    Some((at, n))
}
/// A temporal unit with the sequence header and a key picture can be an
/// entry. Some streams repeat the header before every picture.
fn av1_key(mut b: &[u8]) -> bool {
    let mut header = None;
    while b.len() >= 2 {
        let kind = b[0] >> 3 & 15;

        let at = 1 + (b[0] >> 2 & 1) as usize;
        let (at, n) = if b[0] & 2 != 0 {
            let Some(info) = obu_size(b, at) else {
                return false;
            };
            info
        } else {
            (at, b.len())
        };
        let first = b.get(at).copied();
        match (kind, header) {
            (1, _) => header = Some(first.is_some_and(|v| v & 8 != 0)),
            // Without a header it may belong to a picture before.
            (3 | 6, None) => return false,
            // Reduced headers leave out the type, which is 0 for key pictures.
            (3 | 6, Some(reduced)) => return reduced || first.is_none_or(|v| v >> 5 == 0),
            _ => (),
        }
        b = b.get(at + n..).unwrap_or_default()
    }
    header.is_some()
}
#[test]
fn repeated_av1_headers_are_no_entries() {
    let unit = |frame: u8| [0x12, 0, 0x0a, 2, 0, 0, 0x32, 2, frame, 0];
    assert!(av1_key(&unit(0x10)));
    assert!(!av1_key(&unit(0x20)));
    assert!(!av1_key(&unit(0x10)[6..]));
    let still = [0x0a, 2, 0x18, 0, 0x32, 2, 0xff, 0];
    assert!(av1_key(&still));
}
fn join(mut b: &[u8], size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + 16);
    while b.len() > size {
        let n = number(&b[..size]) as usize;
        let end = (size + n).min(b.len());
        out.extend([0, 0, 1]);
        out.extend_from_slice(&b[size..end]);
        b = &b[end..]
    }
    out
}

#[test]
fn display_order_flushes_the_final_delayed_reference() {
    assert_eq!(
        display_order([true, true, false, false, true].into_iter()),
        [0, 2, 3, 1, 4]
    );
    assert_eq!(display_order([false, true].into_iter()), [0, 1]);
}

#[test]
fn obu_size_rejects_incomplete_continuation_and_reads_multibyte_sizes() {
    assert_eq!(obu_size(&[0x81], 0), None);
    assert_eq!(obu_size(&[0, 0x81, 0x02], 1), Some((3, 257)));
}
