//! Distinguish parameter sets, picture starts and additional layers by codec.
use super::*;
pub(super) enum Kind {
    Parameters,
    Header,
    Picture(bool, bool, i64, bool),
    Continuation,
    Layer,
    Other,
}

pub(super) fn avc(d: &mut avc::Decoder, head: &[u8]) -> Kind {
    match head[0] & 31 {
        7 | 8 | 13 | 15 => {
            d.scan(head);
            Kind::Parameters
        }
        6 => {
            /* May announce a recovery point. */
            d.scan(head);
            Kind::Header
        }
        9 | 14 => Kind::Header,
        1 | 5 | 2 => d
            .scan(head)
            .filter(|p| p.start)
            .map_or(Kind::Continuation, |p| {
                let key = p.key || p.refresh.is_some();
                Kind::Picture(key, p.fresh, p.poc as i64, p.hidden)
            }),
        10 | 11 => {
            d.scan(head);
            Kind::Other
        }
        _ => Kind::Other,
    }
}

pub(super) fn hevc(d: &mut hevc::Decoder, head: &[u8]) -> Kind {
    if head.len() < 2 || head[0] & 1 != 0 || head[1] >> 3 != 0 {
        return Kind::Layer;
    }
    match head[0] >> 1 & 63 {
        32..=34 => {
            d.scan(head);
            Kind::Parameters
        }
        35 | 39 | 41..=44 | 48..=55 => Kind::Header,
        36 | 37 => {
            d.scan(head);
            Kind::Other
        }
        0..=9 | 16..=21 => d
            .scan(head)
            .filter(|p| p.start)
            .map_or(Kind::Continuation, |p| {
                Kind::Picture(p.key, p.fresh, p.poc as i64, p.hidden)
            }),
        _ => Kind::Other,
    }
}
pub(super) fn vvc(d: &mut vvc::Decoder, head: &[u8]) -> Kind {
    if head.len() < 2 || head[0] != 0 {
        return Kind::Layer;
    }
    match head[1] >> 3 {
        14..=16 => {
            d.scan(head);
            Kind::Parameters
        }
        12 | 13 | 17 | 20 | 23 | 26 | 28 | 29 => Kind::Header,
        19 => {
            d.scan(head);
            Kind::Header
        }
        21 | 22 => {
            d.scan(head);
            Kind::Other
        }
        0..=10 => d
            .scan(head)
            .filter(|p| p.start)
            .map_or(Kind::Continuation, |p| {
                Kind::Picture(p.key, p.fresh, p.poc as i64, p.hidden)
            }),
        _ => Kind::Other,
    }
}
