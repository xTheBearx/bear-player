//! Compare actual D3D11 presentation and readback on a Windows GPU.
//! Use an even-sized local test clip with at least 40 frames of motion.

use super::{Card, Place, Rect, WindowCanvas};
use bear_player::{DirectFrame, Media};
use sdl2::pixels::{Color, PixelFormatEnum};
use std::path::PathBuf;

type Result<T> = std::result::Result<T, String>;

fn canvas(video: &sdl2::VideoSubsystem, m: &Media) -> Result<WindowCanvas> {
    let index = sdl2::render::drivers()
        .position(|d| d.name == "direct3d11")
        .ok_or("SDL has no Direct3D 11 renderer")?;
    let window = video
        .window("Shared video test", m.w as u32, m.h as u32)
        .hidden()
        .build()
        .map_err(|e| e.to_string())?;
    let canvas = window
        .into_canvas()
        .index(index as u32)
        .build()
        .map_err(|e| e.to_string())?;
    assert_eq!(canvas.info().name, "direct3d11");
    assert_eq!(canvas.output_size()?, (m.w as u32, m.h as u32));
    Ok(canvas)
}

// The first frame is software decoded. Reordering can leave other frames
// on the ordinary path as well. A software-only pass must fail this test.
fn next_shared(m: &mut Media, start: usize) -> Result<DirectFrame> {
    for i in start..start + 16 {
        if m.timeline.start(i, m.fps) >= m.duration() {
            break;
        }
        if let Some(frame) = m.prepare_direct(i)? {
            assert_eq!(frame.size(), (m.w, m.h));
            assert!(matches!(frame.depth(), 8 | 10));
            return Ok(frame);
        }
    }
    Err(format!("No D3D11 shared frame from index {start}"))
}

fn draw(c: &mut WindowCanvas, card: &Card, bg: u8) -> Result<Vec<u8>> {
    let (w, h) = c.output_size()?;
    c.set_draw_color(Color::RGB(bg, 0, 255 - bg));
    c.clear();
    card.draw(c, Place::default(), Rect::new(0, 0, w, h))?;
    c.read_pixels(None, PixelFormatEnum::RGB24)
}

fn compare(have: &[u8], frame: &DirectFrame) -> Result<()> {
    let want = frame.rgb().ok_or("Decoder readback failed")?;
    assert_eq!(have.len(), want.len());
    assert!(!have.is_empty());
    // Linear sampling of chroma changes individual pixels at sharp edges.
    // Compare each channel separately to catch missing and swapped planes.
    for channel in 0..3 {
        let differences = have[channel..].iter().zip(&want[channel..]);
        let sum: u64 = differences
            .step_by(3)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        let mean = sum as f64 / (have.len() / 3) as f64;
        assert!(mean < 6., "Channel {channel} mean error {mean}");
    }
    Ok(())
}

#[test]
#[ignore = "requires Windows D3D11 and a trusted local video in BEAR_FILM"]
fn windows_shared_video_matches_readback() -> Result<()> {
    let file = std::env::var_os("BEAR_FILM").ok_or("Set BEAR_FILM")?;
    let path = PathBuf::from(file);
    assert!(path.is_file());
    let mut media = Media::playback(&path)?;
    media.keep_planes(bear_player::Card::Any);
    media.decode_on_card(true);
    let sdl = sdl2::init()?;
    let mut c = canvas(&sdl.video()?, &media)?;
    let mut card = Card::new(&c)?;
    for start in [0, 8, 16, 24, 0] {
        let frame = next_shared(&mut media, start)?;
        card.import(&c, &frame, frame.size())?;
        let first = draw(&mut c, &card, 0)?;
        compare(&first, &frame)?;
        drop(frame);
        let repeated = draw(&mut c, &card, 255)?;
        assert!(first == repeated, "Redraw changed at {start}");
        assert!(card.release_shared());
        assert!(!card.release_shared());
    }
    Ok(())
}
