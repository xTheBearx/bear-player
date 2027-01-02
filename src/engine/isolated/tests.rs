//! Verify decoder message limits, validation and round trips.

use super::{
    frames::{News, Told, part, read_news, send_part, write_times},
    photo::{self, Layout},
    pixels::read_picture,
    wire::{MAX_PICTURE, Pull, Start, read_json, write_bytes, write_json},
};
use crate::engine::{
    state::{Chunk, Image, Known},
    validation::planes,
};
use bear_player::{
    Card, FrameInfo, Timeline,
    surround::{Pcm, front},
};
use std::{sync::Arc, time::Duration};

const ONE: Option<Layout> = Some(Layout {
    size: (1, 1),
    depth: None,
});

#[test]
fn rejects_incomplete_or_oversized_worker_messages() {
    for n in [0, 2, 5, u32::MAX] {
        let data = n.to_le_bytes();
        assert!(part(&mut &data[..], ONE, Card::Nothing, &Default::default()).is_err());
    }
    let mut data = Vec::new();
    let chunk = Chunk {
        known: None,
        image: Some(Image {
            pixels: vec![1, 2],
            ..Image::default()
        }),
        recovered: 0,
        pcm: Pcm::default(),
        elapsed: Duration::ZERO,
        last: true,
    };
    send_part(&mut data, chunk, None).unwrap();
    assert!(
        part(
            &mut data.as_slice(),
            ONE,
            Card::Nothing,
            &Default::default()
        )
        .is_err()
    );
}
/// A picture of 2×2 pixels, 8 bits and 4:2:0 as BT.709.
const PLANES: [u8; 14] = [16, 90, 160, 235, 100, 140, 8, 1, 0, 1, 1, 1, 0, 0];
#[test]
fn reused_frames_are_overwritten_and_validated_like_fresh_allocations() {
    for data in [&[8; 12][..], &PLANES] {
        let mut message = vec![];
        write_bytes(&mut message, data, MAX_PICTURE).unwrap();
        let spare = vec![253; data.len()];
        let address = spare.as_ptr();
        let read =
            |buffer: &[u8], card, pixels| read_picture(&mut &buffer[..], (2, 2), card, pixels);
        let (pixels, _) = read(&message, Card::Any, spare).unwrap();
        assert_eq!(pixels.as_ptr(), address);
        assert_eq!(pixels, data);
        let short = &message[..message.len() - 1];
        assert!(read(short, Card::Any, pixels).is_err());
        if data == PLANES {
            assert!(read(&message, Card::Nothing, data.to_vec()).is_err());
            message[4 + 6] = 0;
            assert!(read(&message, Card::Any, data.to_vec()).is_err());
        }
    }
    let mut large = vec![];
    write_bytes(&mut large, &[0; 90], MAX_PICTURE).unwrap();
    assert!(read_picture(&mut large.as_slice(), (2, 2), Card::Any, vec![1; 90]).is_err());
}

#[test]
fn colours_come_only_as_the_card_takes_them() {
    let read = |picture: &[u8], card| {
        let mut data = Vec::new();
        write_bytes(&mut data, picture, MAX_PICTURE).unwrap();
        read_picture(&mut data.as_slice(), (2, 2), card, Vec::new())
    };
    let deep = |depth: u8| {
        let mut data = vec![3; 12];
        data.extend([depth, 1, 0, 9, 16, 9, 0, 0]);
        data
    };
    use Card::*;
    for card in [Nothing, Fixed, Any] {
        assert!(read(&[7; 12], card).unwrap().1.is_none());
        assert_eq!(read(&PLANES, card).is_ok(), card != Nothing);
        assert_eq!(read(&deep(10), card).is_ok(), card == Any);
        for depth in [0, 7, 17, 255] {
            assert!(read(&deep(depth), card).is_err())
        }
        for n in [0, 1, 11, 13, 15, 32, 88, 89] {
            assert!(read(&vec![9; n], card).is_err(), "{n}")
        }
    }
}
// The numbers for the card come from the worker, so none may be a problem.
#[test]
fn any_colours_of_a_worker_can_be_shown() {
    for at in 2..6 {
        for value in 0..=255 {
            for (layout, n) in [(0, 4), (1, 6), (2, 8), (6, 12), (7, 12)] {
                let mut data = vec![200; n * 2];
                data.extend([12, layout, 1, 1, 1, 1, 0, 0]);
                let tag = data.len() - 8;
                data[tag + at] = value;
                let planes = planes(&data, (2, 2)).unwrap().unwrap();
                assert!(planes.fits(Card::Any));
                let rows = planes.recipe().rows;
                assert!(rows.as_flattened().iter().all(|v| v.is_finite()));
                assert_eq!(planes.rgb(&data, 2, 2).unwrap().len(), 12);
            }
        }
    }
}
#[test]
fn rejects_impossible_news() {
    let good = (25., 0, 1., vec![0., 0.5]);
    let mut wrong = vec![good.clone(); 7];
    wrong[0].0 = 0.;
    wrong[1].0 = 1e9;
    wrong[2].1 = isize::MIN;
    wrong[3].1 = isize::MAX;
    wrong[4].2 = -1.;
    wrong[5].3 = vec![0.5, 0.];
    wrong[6].3 = vec![0., 2.];
    let read = |(fps, moved, end, starts): (f64, isize, f64, Vec<f64>)| {
        let mut data = Vec::new();
        write_times(&mut data, &starts).unwrap();
        let captions = false;
        let news = News {
            fps,
            end,
            moved,
            captions,
        };
        read_news(news, &mut data.as_slice())
    };
    assert!(read(good).is_ok());
    for news in wrong {
        assert!(read(news.clone()).is_err(), "{news:?}")
    }
}
#[test]
fn a_known_timeline_is_told_once() {
    let chunk = |n: usize, moved| Chunk {
        known: Some(Known {
            timeline: Timeline::from_display_times(vec![0.; n], 1.).unwrap(),
            fps: 25.,
            moved,
            captions: None,
        }),
        image: None,
        pcm: Pcm::default(),
        recovered: 0,
        elapsed: Duration::ZERO,
        last: false,
    };
    let mut told = Told::default();
    let sent = [(3, 0), (3, 0), (4, 0), (4, 2), (4, 0)].map(|(n, moved)| {
        let mut c = chunk(n, moved);
        told.check(&mut c);
        c.known.is_some()
    });
    assert_eq!(sent, [true, false, true, true, false]);
}
#[test]
fn playback_data_roundtrip() {
    let mut b = Vec::new();

    let info = frame_info();
    let c = playback_chunk(info);
    send_part(&mut b, c, None).unwrap();
    let c = part(&mut b.as_slice(), ONE, Card::Nothing, &Default::default())
        .unwrap()
        .unwrap();
    assert_eq!(c.pcm, [[0.25, -0.9], [0.5, 0.5]]);
    assert_eq!(c.pcm.full(0), Some(front([0.25, -0.9])));
    assert_eq!(c.pcm.full(1), Some([0.5, 0.5, 0.9, 0., 0., 0., 0.1, 0.2]));
    let k = c.known.unwrap();
    assert_eq!(k.timeline.display_times(), (&[0., 0.5][..], 1.));
    assert_eq!((k.fps, k.moved, k.captions), (2., -3, Some(vec![vec![]])));
    let info = c.image.unwrap().info.unwrap();
    assert_eq!(info.blocks[0].motion, [None, Some([21, -7])]);
    assert!(c.last);
}

fn frame_info() -> FrameInfo {
    FrameInfo {
        kind: "P",
        cols: 1,
        depth: 8,
        crop: [0, 0],
        bytes: 5,
        blocks: vec![bear_player::BlockInfo {
            qp: 20,
            motion: [None, Some([21, -7])],
            large: true,
        }],
    }
}

fn playback_chunk(info: FrameInfo) -> Chunk {
    Chunk {
        known: Some(Known {
            timeline: Timeline::from_display_times(vec![0., 0.5], 1.).unwrap(),
            fps: 2.,
            moved: -3,
            captions: Some(vec![vec![]]),
        }),
        image: Some(Image {
            index: 7,
            info: Some(Arc::new(info)),
            pixels: vec![8, 7, 6],
            ..Image::default()
        }),
        pcm: {
            let mut pcm = Pcm::from(vec![[0.25, -0.9]]);
            pcm.push_full([0.5, 0.5], [0.5, 0.5, 0.9, 0., 0., 0., 0.1, 0.2]);
            pcm
        },
        last: true,
        recovered: 2,
        elapsed: Duration::from_micros(43),
    }
}

#[test]
fn control_headers_keep_their_length_prefix_and_wire_names() {
    let mut wire = Vec::new();
    let pull = Pull {
        seek: Some((1.25, -37)),
        ask: false,
        card: Card::Fixed,
        inspect: false,
    };
    write_json(&mut wire, &pull, 1024).unwrap();
    let expected = br#"{"seek":[1.25,-37],"ask":false,"card":"Fixed"}"#;
    assert_eq!(&wire[..4], &(expected.len() as u32).to_le_bytes());
    assert_eq!(&wire[4..], expected);
    check_inspector_request(wire);
}

fn check_inspector_request(mut wire: Vec<u8>) {
    let normal: Pull = read_json(&mut wire.as_slice(), 1024).unwrap();
    assert!(!normal.inspect);
    wire.clear();
    let inspect = Pull {
        inspect: true,
        ..normal
    };
    write_json(&mut wire, &inspect, 1024).unwrap();
    let again: Pull = read_json(&mut wire.as_slice(), 1024).unwrap();
    assert!(again.inspect);
    assert_eq!(again.seek, Some((1.25, -37)));
}

#[test]
fn media_request_keeps_its_wire_names() {
    let body = br#"{"Media":{"name":"clip","slide":5.0,"choice":{"Page":7},"rest":true}}"#;
    let mut input = Vec::from((body.len() as u32).to_le_bytes());
    input.extend(body);
    let open: Start = read_json(&mut input.as_slice(), 4096).unwrap();
    let Start::Media {
        name,
        slide,
        choice,
        rest,
    } = open
    else {
        panic!("expected media");
    };
    assert_eq!(name, "clip");
    assert_eq!(slide, 5.);
    assert!(matches!(choice, photo::Choice::Page(7)));
    assert!(rest);
}

#[test]
fn end_of_stream_keeps_empty_audio_lengths_after_the_header() {
    let mut wire = Vec::new();
    let end = Chunk {
        recovered: 0,
        last: true,
        elapsed: Duration::from_micros(7),
        known: None,
        image: None,
        pcm: Pcm::default(),
    };
    send_part(&mut wire, end, None).unwrap();
    let expected = br#"{"Ok":{"recovered":0,"last":true,"micros":7,"news":null,"image":null}}"#;
    assert_eq!(&wire[..4], &(expected.len() as u32).to_le_bytes());
    assert_eq!(&wire[4..4 + expected.len()], expected);
    assert_eq!(&wire[4 + expected.len()..], &[0; 8]);
}

#[test]
fn borrowed_video_uses_the_same_wire_format() {
    let message = |pixels| Chunk {
        image: Some(Image {
            pixels,
            ..Image::default()
        }),
        known: None,
        pcm: Pcm::default(),
        recovered: 0,
        elapsed: Duration::ZERO,
        last: true,
    };
    let mut owned = Vec::new();
    let mut borrowed = Vec::new();
    let rgb = [14, 21, 63];
    send_part(&mut owned, message(rgb.to_vec()), None).unwrap();
    send_part(&mut borrowed, message(vec![]), Some(&rgb)).unwrap();
    assert_eq!(borrowed, owned);
    let frame = part(&mut &borrowed[..], ONE, Card::Nothing, &Default::default())
        .unwrap()
        .unwrap();
    assert_eq!(frame.image.unwrap().pixels, rgb);
}

#[test]
fn closing_inspection_drops_buffered_and_late_grids_without_seeking() {
    use crate::engine::state::{Description, Playback};
    let media = bear_player::Media::decode(b"YUV4MPEG2 W2 H1 Cmono F1:1\nFRAME\n\x10\xeb").unwrap();
    let source = Description::new(&media, false);
    let (mut p, _, _) = Playback::channel(source, Default::default(), vec![]);
    assert!(p.inspect_frames(true));
    p.accept(playback_chunk(frame_info()));
    assert!(p.queue[0].info.is_some());
    assert!(!p.inspect_frames(false));
    assert!(p.queue[0].info.is_none());
    p.accept(playback_chunk(frame_info()));
    assert!(p.queue[1].info.is_none());
    p.show_through(7);
    assert!(p.output.info.is_none());
    assert_eq!(p.output.frames[0], [8, 7, 6]);
}
