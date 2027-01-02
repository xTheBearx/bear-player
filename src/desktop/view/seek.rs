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
    software_planes(ctx, font);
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

// Keep the renderer and texture real so a mistaken IYUV upload or a stale
// texture after a resize cannot pass on conversion arithmetic alone.
fn software_planes(ctx: &sdl2::Sdl, font: &Font) {
    let video = ctx.video().unwrap();
    let window = video.window("Planes", 32, 16).hidden().build().unwrap();
    let mut c = window.into_canvas().software().build().unwrap();
    let creator = c.texture_creator();
    let mut surface = Surface::new(&creator);
    let small = Rect::new(0, 0, 7, 4);
    let (mut p, data) = software_player(ctx, &c, small);
    let mut draw = |p: &Player, area: Rect| {
        c.set_draw_color(BG);
        c.clear();
        c.set_viewport(area);
        let theme = Look::Dark.theme(None);
        stage(&mut surface, (&mut c, font, theme), p, ((32, 16), 0)).unwrap();
        c.read_pixels(area, PixelFormatEnum::RGB24).unwrap()
    };
    let full = Rect::new(0, 0, 32, 16);
    let reference = draw(&p, small);
    assert_eq!(reference.len(), 7 * 4 * 3);
    let original = draw(&p, full);
    supply_planes(&mut p, &data);
    p.prepare_video().unwrap();
    assert!(p.media.as_ref().unwrap().output.planes.is_some());
    assert!(!p.ui.picture.card);
    assert_eq!(draw(&p, small), reference);
    assert_eq!(draw(&p, full), original);
    p.reset_display(&c);
    check_effects(&mut p, &data);
}

fn software_player(ctx: &sdl2::Sdl, c: &WindowCanvas, small: Rect) -> (Player, Vec<u8>) {
    let mut p = Player::idle(crate::output::Output::start(ctx));
    p.ui.detect_renderer(c);
    p.ui.film = Some(small);
    p.list.push("planes.y4m".into());
    let mut data: Vec<_> = (0..32 * 16 * 3 / 2).map(|i| (i * 7) as u8).collect();
    let mut file = b"YUV4MPEG2 W32 H16 C420 F1:1\nFRAME\n".to_vec();
    file.extend_from_slice(&data);
    p.media = Some(Playback::new(Media::decode(&file).unwrap()).unwrap());
    p.wait_ready();
    data.extend([8, 1, 0, 0, 0, 0, 0, 0]);
    (p, data)
}

fn supply_planes(p: &mut Player, data: &[u8]) {
    let output = &mut p.media.as_mut().unwrap().output;
    output.planes = bear_player::Planes::read(data, 32, 16);
    output.frames[0] = data.to_vec();
}

fn check_effects(p: &mut Player, data: &[u8]) {
    use picture::Adjustment::*;
    let rgb = bear_player::Planes::read(data, 32, 16)
        .unwrap()
        .rgb(data, 32, 16)
        .unwrap();
    for change in [Rotate(1), Mirror, Crop(1), Tone(0, 2), Reset] {
        p.ui.picture.adjust(Reset);
        p.ui.picture.adjust(change);
        supply_planes(p, data);
        if matches!(change, Reset) {
            p.media.as_mut().unwrap().output.first_field = Some(0);
        }
        p.prepare_video().unwrap();
        let output = &p.media.as_ref().unwrap().output;
        assert!(output.planes.is_none());
        assert_eq!(output.frames[0], rgb);
    }
}
