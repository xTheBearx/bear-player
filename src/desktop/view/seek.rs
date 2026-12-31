//! Check the picture on screen between a timeline click and decoding.

use super::*;

/// A queue of tiny videos with a different left pixel every second.
pub fn clips(dir: &std::path::Path) -> Vec<u8> {
    let mut data = b"YUV4MPEG2 W2 H1 Cmono F1:1\n".to_vec();
    for i in 0..20 {
        data.extend(b"FRAME\n");
        data.extend([16 + i * 8, 235]);
    }
    for name in ["a.y4m", "b.y4m", "c.y4m"] {
        fs::write(dir.join(name), &data).unwrap()
    }
    fs::write(
        dir.join("a.en.srt"),
        "1\n00:00:00,000 --> 00:00:03,000\nExample",
    )
    .unwrap();
    fs::write(dir.join("a.chapters"), "0 Introduction\n00:04 Scene").unwrap();
    data
}

pub fn exercise(p: &mut Player, ctx: &sdl2::Sdl, font: &Font) {
    let video = ctx.video().unwrap();
    let window = video.window("Seek", 96, 48).hidden().build().unwrap();
    let mut c = window.into_canvas().build().unwrap();
    let creator = c.texture_creator();
    let mut surface = Surface::new(&creator);
    let shader = capable(&c) == Card::Any;
    let track = p.ui.track;
    p.ui.track = (0, 100, 0);
    check(p, shader, |p| {
        c.set_draw_color(BG);
        c.clear();
        let theme = Look::Dark.theme(None);
        stage(&mut surface, (&mut c, font, theme), p, ((96, 48), 0)).unwrap();
        assert!(!surface.failed);
        c.read_pixels(None, PixelFormatEnum::RGB24).unwrap()
    });
    p.ui.track = track;
}

fn check(p: &mut Player, gpu: bool, mut draw: impl FnMut(&Player) -> Vec<u8>) {
    let opening = draw(p);
    p.scrub(25);
    p.wait_ready();
    let picture = std::mem::take(&mut p.ui.picture);
    change_renderer(p, gpu);
    let last = draw(p);
    assert!(last != opening);
    for x in [75, 10] {
        p.scrub(x);
        assert!(p.media.as_ref().unwrap().output.shown.is_none());
        assert!(draw(p) == last);
    }
    p.idx = 1;
    assert!(draw(p) != last);
    p.idx = 0;
    p.ui.picture = picture;
    p.wait_ready();
    let target = draw(p);
    assert!(target != last && target != opening);
    assert_eq!(p.media.as_ref().unwrap().output.shown, Some(2));
    p.seek(0.);
    assert!(draw(p) == target);
    p.wait_ready();
    assert!(draw(p) == opening);
}

fn change_renderer(p: &mut Player, shader: bool) {
    // Same file and bounds. The decoder can switch from RGB to a shader
    // after the first frame. Exercise a changed placement on SDL too.
    p.ui.picture.card = true;
    p.ui.picture.adjust(picture::Adjustment::Mirror);
    if shader {
        let m = p.media.as_mut().unwrap();
        // Two 10-bit monochrome samples and their colour tag.
        let bytes = vec![0, 1, 0, 3, 10, 0, 0, 1, 1, 1, 0, 0];
        let planes = bear_player::Planes::read(&bytes, m.source.w, m.source.h).unwrap();
        m.output.planes = Some(planes);
        m.output.frames[0] = bytes;
    }
}
