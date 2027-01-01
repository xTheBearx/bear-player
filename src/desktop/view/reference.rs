//! Render comparison images once per frame and clip each half independently.
use super::*;

pub(super) struct Side<'a> {
    texture: sdl2::render::Texture<'a>,
    revision: u64,
    frame: Option<usize>,
    generation: u64,
}

fn prepare(s: &mut Surface, p: &Player, r: &Playback) -> Result<(), String> {
    let revision = p.ui.compare.revision;
    let generation = p.ui.generation;
    let frame = r.output.shown;
    let size = (r.source.w as u32, r.source.h as u32);
    if s.second.as_ref().is_none_or(|v| v.revision != revision) {
        let format = PixelFormatEnum::RGB24;
        let texture = s
            .creator
            .create_texture_streaming(format, size.0, size.1)
            .map_err(|e| e.to_string())?;
        s.second = Some(Side {
            texture,
            revision,
            frame: None,
            generation,
        });
    }
    let v = s.second.as_mut().unwrap();
    if v.frame != frame || v.generation != generation || frame.is_none() {
        let pic = p.ui.picture.detail(r);
        let (data, w, _, _) = pic.image(&r.output.frames[0], r.source.w, r.source.h);
        upload(&mut v.texture, data, w * 3)?;
        v.frame = frame;
        v.generation = generation;
    }
    Ok(())
}

type Size = (i32, i32, i32);

pub(super) fn draw(
    s: &mut Surface,
    c: &mut WindowCanvas,
    p: &Player,
    (left, h, w): Size,
) -> Result<(), String> {
    let area = rect(left, 0, w, h);
    c.set_draw_color(BG);
    c.fill_rect(area)?;
    if let Some(r) = p.ui.compare.reference.as_ref()
        && p.ui.compare.ready
        && !r.output.frames.is_empty()
    {
        prepare(s, p, r)?;
        let mut dst = p.ui.picture.side_area((w, h), r);
        dst.offset(left, 0);
        let old = c.clip_rect();
        c.set_clip_rect(area);
        let result = c.copy(&s.second.as_ref().unwrap().texture, None, dst);
        c.set_clip_rect(old);
        result?;
    }
    Ok(())
}
