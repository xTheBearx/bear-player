//! Reference interpolation and edge handling tests.
use super::*;

#[cfg(test)]
fn flat(w: usize, h: usize, v: u16) -> Target {
    let pic = Canvas {
        planes: vec![Plane {
            data: vec![v; w * h],
            stride: w,
            w,
            h,
        }],
        window: [0, 0, w as i32, h as i32],
        ..Default::default()
    };
    Target {
        pic: Arc::new(pic),
        poc: 0,
        long: false,
        other: false,
        scale: [1 << 14; 2],
        limits: [0, 0, w as i32, h as i32],
    }
}
#[test]
fn flat_references_stay_flat() {
    let mut t = flat(64, 32, 700);
    let r = Reader {
        depth: 10,
        sub: (1, 1),
        collocated: [true; 2],
        ..Default::default()
    };
    let mut room = Room::default();
    for scale in [None, Some(1 << 14), Some(1 << 15)] {
        t.other = scale.is_some();
        t.scale = [scale.unwrap_or(1 << 14); 2];
        for v in [(0, 0), (-4000, 7), (8, -8), (5, 9000)] {
            let v = Vector { x: v.0, y: v.1 };
            r.block(
                (&t, 0),
                [16, 8, 16, 8],
                (v, Default::default()),
                (&mut room, 0),
            );
            for row in room.mid[0][ONE..].chunks(ROW).take(8) {
                assert!(row[..16].iter().all(|&v| v as i32 + BIAS == 700 << 4))
            }
        }
    }
}

#[test]
fn wrapped_edges_are_clipped_before_sampling() {
    let p = Plane {
        data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        stride: 4,
        w: 4,
        h: 2,
    };
    let mut pad = [0; ROW * ROW];
    let window = Window {
        p: &p,
        limits: [0, 0, 4, 2],
        clip: Some([-1, 0, 5, 1]),
        wrap: 4,
    };
    let (src, stride) = window.read([-2, 0, 8, 2], &mut pad);
    assert_eq!(stride, ROW);
    assert_eq!(src[..8], [4, 4, 1, 2, 3, 4, 1, 1]);
    assert_eq!(src[stride..stride + 8], src[..8]);
}
