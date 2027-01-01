//! Compare the graphics card and CPU on identical blocks, layouts and transforms.
use super::*;

const SUBSAMPLING: [(usize, usize); 8] = [
    (1, 1),
    (2, 2),
    (2, 1),
    (1, 2),
    (4, 1),
    (4, 4),
    (1, 1),
    (1, 1),
];

fn write_sample(out: &mut Vec<u8>, depth: u8, i: usize) {
    let v = i % 3 * (i % 160) / 2 + 40;
    if depth == 8 {
        out.push(v as u8)
    } else {
        let sample = (v << 8) | (i * 7 % 256);
        let v = (sample >> (16 - depth)) as u16;
        out.extend(v.to_le_bytes())
    }
}

/// A picture of flat blocks, stored as `tag` says: depth, layout, full range,
/// primaries, transfer and matrix.
fn blocks(tag: [u8; 6], w: usize, h: usize) -> (bear_player::Planes, Vec<u8>) {
    let (dx, dy) = SUBSAMPLING[tag[1] as usize];
    let mut out = vec![];
    for plane in 0..if tag[1] == 0 { 1 } else { 3 } {
        let (dx, dy) = if plane == 0 { (1, 1) } else { (dx, dy) };
        for y in 0..h.div_ceil(dy) {
            for x in 0..w.div_ceil(dx) {
                let i = x * dx / 16 * 37 + y * dy / 16 * 91 + plane * 50;
                write_sample(&mut out, tag[0], i);
            }
        }
    }
    out.extend(tag);
    out.extend([0; 2]);
    (bear_player::Planes::read(&out, w, h).unwrap(), out)
}

type Case = ([u8; 6], usize, usize, usize);

fn storage_cases(list: &mut Vec<Case>, layout: u8, depth: u8) {
    for (full, light, matrix) in [
        (0, 1, 1),
        (1, 1, 1),
        (0, 1, 4),
        (0, 1, 7),
        (1, 1, 8),
        (0, 14, 9),
        (0, 16, 9),
        (1, 16, 9),
        (0, 18, 9),
        (0, 18, 1),
    ] {
        let matrix = if layout == 7 { 0 } else { matrix };
        let first = if matrix == 1 { 1 } else { 9 };
        let tag = [depth, layout, full, first, light, matrix];
        list.push((tag, 95, 63, 0))
    }
}

fn picture_cases() -> Vec<Case> {
    // Turned, mirrored and cropped in every way.
    let mut list = Vec::new();
    for tag in [
        [8, 1, 0, 6, 6, 6],
        [8, 1, 0, 1, 1, 1],
        [8, 1, 1, 6, 6, 5],
        [10, 1, 0, 9, 16, 9],
    ] {
        list.extend((0..4 * 2 * 5 * 3).map(|case| (tag, 96, 64, case)))
    }
    // Stored in every way.
    for layout in 0..8 {
        for depth in [8, 10, 12, 16] {
            storage_cases(&mut list, layout, depth);
        }
    }

    list
}

#[test]
fn coverage_of_transforms_and_storage_formats() {
    let cases = picture_cases();
    assert_eq!(cases.len(), 4 * 120 + 8 * 4 * 10);
    assert_eq!(cases[479], ([10, 1, 0, 9, 16, 9], 96, 64, 119));
    assert_eq!(cases[480], ([8, 0, 0, 1, 1, 1], 95, 63, 0));
    assert_eq!(cases[799], ([16, 7, 0, 9, 18, 0], 95, 63, 0));
}

struct Comparison<'a> {
    want: &'a [u8],
    have: &'a [u8],
    size: (usize, usize),
    software: bool,
    tag: [u8; 6],
    case: usize,
}

impl Comparison<'_> {
    fn interior(&self, i: usize) -> bool {
        let (dw, dh) = self.size;
        let want = self.want;
        // Edges of blocks may be filtered or lie between two pixels. What
        // is outside of a cropped picture counts as well.
        let far = if matches!(self.tag[1], 4 | 5) { 4 } else { 2 };
        let [x, y] = [i % dw, i / dw];
        // The software renderer rounds places.
        if (self.software || self.case >= 8) && (x < 2 || y < 2 || x + 2 >= dw || y + 2 >= dh) {
            return false;
        }
        let around = |x: usize, y: usize| &want[3 * (y * dw + x)..][..3];
        let own = around(x, y);
        (x.saturating_sub(far)..(x + far + 1).min(dw))
            .all(|x| (y.saturating_sub(far)..(y + far + 1).min(dh)).all(|y| around(x, y) == own))
    }

    fn verify_pixels(&self) -> u8 {
        let (tag, case) = (self.tag, self.case);
        let (dw, dh) = self.size;
        let (want, have) = (self.want, self.have);
        let mut most = 0;
        let mut seen = 0;
        for i in (0..dw * dh).filter(|&i| self.interior(i)) {
            seen += 1;
            for k in 3 * i..3 * i + 3 {
                let off = want[k].abs_diff(have[k]);
                most = most.max(off);
                assert!(
                    off < 4,
                    "{tag:?} {case} {dw}x{dh} {i}: {:?} {:?}",
                    &want[3 * i..][..3],
                    &have[3 * i..][..3]
                )
            }
        }
        assert!(seen > dw * dh / 8, "{tag:?} {case} {seen}");

        most
    }
}

fn transformed(case: usize) -> Picture {
    Picture {
        card: true,
        turns: case % 4,
        mirror: case / 4 % 2 == 1,
        crop: case / 8 % 5,
        zoom: case / 40 * 2,
        pixel: 1.,
        ..Picture::default()
    }
}

const CORNER: (i32, i32) = (7, 11);

fn prepare_frame(c: &mut WindowCanvas, (dw, dh): (usize, usize)) -> Rect {
    c.set_draw_color(Color::RGB(1, 2, 3));
    c.clear();
    // As below the menus of the window.
    let corner = CORNER;
    c.set_viewport(Rect::new(corner.0, corner.1, 180, 180));
    Rect::new(20, 30, dw as u32, dh as u32)
}

fn read_back(c: &mut WindowCanvas, (dw, dh): (usize, usize)) -> Vec<u8> {
    let corner = CORNER;
    // SDL goes on as if nothing had happened.
    c.set_draw_color(Color::RGB(200, 100, 50));
    c.fill_rect(Rect::new(2, 3, 9, 9)).unwrap();
    c.set_viewport(None);
    let around = |x: i32, y: i32| {
        let at = Rect::new(corner.0 + x, corner.1 + y, 1, 1);
        c.read_pixels(at, PixelFormatEnum::RGB24).unwrap()
    };
    assert_eq!(around(4, 5), [200, 100, 50]);
    assert_eq!(around(18, 28), [1, 2, 3]);
    let place = Rect::new(27, 41, dw as u32, dh as u32);
    c.read_pixels(place, PixelFormatEnum::RGB24).unwrap()
}

struct Renderer<'a> {
    canvas: &'a mut WindowCanvas,
    program: Option<card::Card>,
    creator: sdl2::render::TextureCreator<sdl2::video::WindowContext>,
    software: bool,
}

impl Renderer<'_> {
    fn draw(
        &mut self,
        (tag, w, h, case): Case,
        (planes, data): (bear_player::Planes, &[u8]),
        (place, area): (Place, Rect),
    ) -> bool {
        let c = &mut *self.canvas;
        if let Some(basic) = planes.basic() {
            view::colours(basic);
            let mut tex = self
                .creator
                .create_texture_streaming(PixelFormatEnum::IYUV, w as u32, h as u32)
                .unwrap();
            let (y, rest) = data.split_at(w * h);
            let (u, v) = rest.split_at(w * h / 4);
            let v = &v[..w * h / 4];
            tex.update_yuv(None, y, w, u, w / 2, v, w / 2).unwrap();
            place.draw(c, &tex, area).unwrap()
        } else if planes.sample() == 1 && tag[1] == 1 && case > 0 {
            panic!("{tag:?} needs no program")
        } else if let Some(program) = &mut self.program {
            program.load(c, data, planes, (w, h)).unwrap();
            program.draw(c, place, area).unwrap()
        } else {
            return false;
        }

        true
    }

    fn verify(&mut self, spec: Case) -> u8 {
        let (tag, w, h, case) = spec;
        let (planes, data) = blocks(tag, w, h);
        let rgb = planes.rgb(&data, w, h).unwrap();

        let mut p = transformed(case);
        p.update(0, w, h, &rgb);
        let (want, dw, dh) = p.still(w, h, &rgb);
        let ratio = p.image(&rgb, w, h).3;
        assert!((ratio - dw as f64 / dh as f64).abs() < 1e-9);
        let area = prepare_frame(self.canvas, (dw, dh));
        if !self.draw(spec, (planes, &data), (p.place(w, h), area)) {
            return 0;
        }
        let size = (dw, dh);
        let have = read_back(self.canvas, size);
        Comparison {
            want: &want,
            have: &have,
            size,
            software: self.software,
            tag,
            case,
        }
        .verify_pixels()
    }
}

/// What the card draws equals what the processor makes, for colours that are
/// flat in blocks.
pub(in crate::desktop) fn card_draws_the_same(video: &sdl2::VideoSubsystem) {
    for software in [true, false] {
        let window = video.window("Card", 200, 200).build().unwrap();
        let builder = window.into_canvas();
        let builder = if software {
            builder.software()
        } else {
            builder
        };
        let mut c = builder.build().unwrap();
        let software = c.info().name == "software";
        let card = view::capable(&c);
        println!("{} {card:?}", c.info().name);
        let creator = c.texture_creator();
        let program = (card == bear_player::Card::Any).then(|| card::Card::new(&c).unwrap());

        let mut renderer = Renderer {
            canvas: &mut c,
            program,
            creator,
            software,
        };
        let mut most = 0;
        for spec in picture_cases() {
            most = most.max(renderer.verify(spec));
        }
        println!("largest difference {most}")
    }
}
