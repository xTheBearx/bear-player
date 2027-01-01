//! Render the documentation screenshot through SDL using a chosen sample.

use crate::{
    Player,
    desktop::{look::Look, view, zoom},
};
use sdl2::{pixels::PixelFormatEnum, render::WindowCanvas};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn sample(p: &mut Player, path: PathBuf) {
    p.ui.history.look = Look::Dark;
    p.ingest(vec![path], true);
    p.wait_ready();
    p.playing = false;
    p.seek(42.);
    p.wait_ready();
    let examples = [
        "Morning mist.mp4",
        "The north trail.mkv",
        "Glacier lake.mov",
        "Along the ridge.mp4",
        "Sunset at camp.mkv",
        "First light.mp4",
    ];
    p.list.extend(examples.map(PathBuf::from));
    p.msg.clear();
    p.ui.mouse = (-1, -1);
}

fn capture(c: &WindowCanvas, path: &Path) {
    let data = c.read_pixels(None, PixelFormatEnum::RGB24).unwrap();
    let file = fs::File::create(path).unwrap();
    let (w, h) = c.output_size().unwrap();
    let mut encoder = png_codec::Encoder::new(file, w, h);
    encoder.set_color(png_codec::ColorType::Rgb);
    encoder.set_depth(png_codec::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&data)
        .unwrap();
}

#[test]
#[ignore = "BEAR_SCREENSHOT_MEDIA supplies a local demonstration clip"]
fn documentation_window() {
    let input = std::env::var_os("BEAR_SCREENSHOT_MEDIA").unwrap();
    let ctx = sdl2::init().unwrap();
    let mut p = crate::tests::player(&ctx);
    sample(&mut p, PathBuf::from(input).canonicalize().unwrap());
    let font = crate::ui_type::regular().unwrap();
    let video = ctx.video().unwrap();
    let window = video
        .window("Bear Player", 1170, 658)
        .hidden()
        .build()
        .unwrap();
    let mut c = window.into_canvas().software().build().unwrap();
    c.set_blend_mode(sdl2::render::BlendMode::BLEND);
    zoom::with(1., || {
        view::draw(&mut c, &font, &mut p).unwrap();
        assert!(p.ui.film.is_some());
        let path = Path::new("target/player-dark.png");
        capture(&c, path);
    });
}
