//! Video display order, dimensions and initial decoder state.
use super::*;
/// Width and height from the frame header of a JPEG picture.
fn jpeg_size(b: &[u8]) -> Option<(usize, usize)> {
    let mut i = 2;
    while b.get(i)? == &0xff {
        let kind = *b.get(i + 1)?;
        let word = |p: usize| Some((*b.get(p)? as usize) << 8 | *b.get(p + 1)? as usize);
        if matches!(kind, 0xc0..=0xcf) && !matches!(kind, 0xc4 | 0xc8 | 0xcc) {
            return Some((word(i + 7)?, word(i + 5)?));
        }
        i += if kind == 0xff { 1 } else { 2 + word(i + 2)? }
    }
    None
}

struct Order {
    places: Vec<u32>,
    ranks: Vec<u32>,
    keys: Vec<u32>,
    lost: Vec<bool>,
}

fn packet_ranks(order: &[u32], times: &[f64]) -> (Vec<u32>, Vec<f64>) {
    let mut ranks = vec![NONE; times.len()];
    let mut starts: Vec<f64> = Vec::with_capacity(order.len());
    for (rank, &i) in order.iter().enumerate() {
        ranks[i as usize] = rank as u32;
        let time = times[i as usize];
        // Equal times keep the order of the file.
        starts.push(starts.last().map_or(time, |&p| time.max(p + 1e-5)))
    }
    (ranks, starts)
}

fn display_order(t: &Track, holes: &Holes) -> Option<(Order, Vec<f64>)> {
    let times = times(t, if t.fps > 0. { t.fps } else { 25. });
    let lost = lost(t, &times, holes);
    let mut order: Vec<u32> = (0..t.packets.len() as u32)
        .filter(|&i| !lost[i as usize] && !t.packets[i as usize].hidden)
        .collect();
    order.sort_by(|&a, &b| times[a as usize].total_cmp(&times[b as usize]));
    let (ranks, starts) = packet_ranks(&order, &times);
    if order.is_empty() {
        return None;
    }
    let keys = (0..times.len() as u32)
        .filter(|&i| t.packets[i as usize].key && !lost[i as usize])
        .collect();

    Some((
        Order {
            places: order,
            ranks,
            keys,
            lost,
        },
        starts,
    ))
}

fn dimensions(m: &mut Media, t: &Track, input: &mut Input, order: &[u32]) -> Option<()> {
    (m.w, m.h) = (t.size[0], t.size[1]);
    if let Some(s) = t.signal {
        m.signal = s
    }
    match t.codec {
        // These describe the size in their own headers.
        Codec::Vp8 | Codec::Vp9 | Codec::Av1 | Codec::Prores | Codec::Dnx | Codec::Dv => {
            (m.w, m.h) = (0, 0)
        }
        Codec::Jpeg => {
            let first = order
                .iter()
                .find_map(|&i| t.data(input, &t.packets[i as usize]));
            if let Some((w, h)) = first.and_then(|b| jpeg_size(&b))
                && (m.w == 0 || m.w != w || m.h != 2 * h)
            {
                (m.w, m.h) = (w, h)
            }
        }
        _ => (),
    }
    // One side may be missing while the other is absurd.
    if m.w.max(m.h) > 16888 || m.w * m.h > 1 << 26 {
        return None;
    }

    Some(())
}

impl View {
    /// Decoder and display order. Returns the times of the pictures as well.
    pub(in crate::movie) fn new(
        m: &mut Media,
        input: &mut Input,
        layout: &Layout,
        track: usize,
    ) -> Option<(Self, Vec<f64>)> {
        let t = &layout.tracks[track];
        let (order, starts) = display_order(t, &layout.holes)?;
        m.fps = if t.fps > 0. {
            t.fps
        } else {
            pace(&starts).unwrap_or(25.)
        };
        dimensions(m, t, input, &order.places)?;
        let fps = m.fps;
        let decoder = Picture::new(m, t)?;
        m.fps = fps;

        Some((Self::fresh(track, decoder, order), starts))
    }

    fn fresh(track: usize, decoder: Picture, order: Order) -> Self {
        Self {
            track,
            decoder,
            places: order.places,
            ranks: order.ranks,
            keys: order.keys,
            lost: order.lost,
            cursor: 0,
            flights: Default::default(),
            crew: Crew::new(pool::threads()),
            entry: 0,
            next: 0,
            careful: 0,
            recovery: false,
            applied: 0,
            started: false,
            shown: None,
            pending: Default::default(),
            card: None,
            refusals: 0,
            fallen: false,
            resting: false,
            failed: Default::default(),
        }
    }
}

#[test]
fn equal_timestamps_keep_packet_order_but_hidden_keys_have_no_rank() {
    let mut track = Track::new(Codec::Avc, "");
    for (i, t) in [0., 2., 1., 1.].into_iter().enumerate() {
        let mut packet = demux::Packet::new(i as u64, 1, t);
        packet.key = i == 0;
        packet.hidden = i == 0;
        track.packets.push(packet);
    }
    let (order, starts) = display_order(&track, &Holes::default()).unwrap();
    assert_eq!(order.keys, [0]);
    assert_eq!(order.places, [2, 3, 1]);
    assert_eq!(order.ranks, [NONE, 2, 0, 1]);
    assert_eq!(starts, [1., 1. + 1e-5, 2.]);
}
