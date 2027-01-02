//! Draw video, captions and the decoder inspector in the film viewport.

use super::*;
mod audio;
mod inspector;
type Extent = (i32, i32);
type Context<'a> = (&'a mut WindowCanvas, &'a Font, Theme);

pub(super) fn stage(
    surface: &mut Surface,
    (c, f, theme): Context<'_>,
    p: &Player,
    ((w, h), lift): (Extent, i32),
) -> Result<(), String> {
    let inside = c.viewport().size();
    let inside = (inside.0 as i32, inside.1 as i32);
    if let Some(m) = &p.media {
        let view = Viewport {
            p,
            m,
            f,
            inside,
            logical: (w, h),
        };
        view.draw(surface, c, theme)?;
        if p.cc {
            // Controls over the picture push the captions up.
            captions::draw(p, c, f, (w, h, lift));
        }
    } else {
        empty(c, f, p, ((w, h), theme));
    }
    transitions::draw(surface, c, p)
}

fn previous(
    surface: &Surface,
    c: &mut WindowCanvas,
    p: &Player,
    inside: (i32, i32),
) -> Result<(), String> {
    // Keep the picture until the one at the new position is ready.
    if let Some((path, area, place, program)) = &surface.last
        && p.list.get(p.idx) == Some(path)
        && area.right() <= inside.0
        && area.bottom() <= inside.1
    {
        match (&surface.cached, &surface.program) {
            (_, Some(card)) if *program => card.draw(c, *place, *area)?,
            (Some((_, _, _, tex)), _) if !program => {
                place.draw(c, tex, *area)?;
            }
            _ => (),
        }
    }
    Ok(())
}

type Stage = ((i32, i32), Theme);

fn empty(c: &mut WindowCanvas, f: &Font, p: &Player, area: Stage) {
    let ((w, h), theme) = area;
    fill(c, rect(0, 0, w, h), theme.window);
    let mut center = |text: &str, y: i32, px: f32, color: Color| {
        let n = measure(f, text, px).min(w - 24);
        label(c, text, (((w - n) / 2, y), n + 4), (f, px, color))
    };
    let name = p.list.get(p.idx).map(|v| filename(v));
    match name {
        Some(name) if !p.msg.is_empty() => {
            center(&name, h / 2 - 8, 18., theme.ink);
            center(&p.msg, h / 2 + 18, 13., theme.warn)
        }
        Some(name) => center(&name, h / 2 - 8, 18., theme.ink),
        None if p.ui.full || p.ui.hidden => {
            center("Drop media here", h / 2 - 8, 22., theme.ink);
            let hint = "Files, folders, playlists or subtitles";
            center(hint, h / 2 + 18, 13., theme.muted)
        }
        None => (),
    }
}

struct Image<'a> {
    data: &'a [u8],
    source: (usize, usize),
    target: (usize, usize),
    area: Rect,
    place: picture::Place,
    key: (u64, usize, Option<bear_player::Planes>),
}

struct Viewport<'a> {
    p: &'a Player,
    m: &'a Playback,
    f: &'a Font,
    inside: Extent,
    logical: Extent,
}

impl Viewport<'_> {
    fn draw(
        &self,
        surface: &mut Surface,
        c: &mut WindowCanvas,
        theme: Theme,
    ) -> Result<(), String> {
        if !self.m.output.frames.is_empty() {
            return self.video(surface, c);
        }
        if self.m.source.video {
            return previous(surface, c, self.p, self.inside);
        }
        audio::draw(c, self.f, (self.p, self.m), (self.logical, theme));
        Ok(())
    }

    /// The picture fills the pixel viewport while overlays use logical coordinates.
    fn size(&self) -> Extent {
        if self.p.ui.compare.reference.is_some() {
            (zoom::at(self.logical.0 / 2), self.inside.1)
        } else {
            self.inside
        }
    }
    fn video_key(&self) -> (u64, usize, Option<bear_player::Planes>) {
        (
            self.p.ui.generation,
            self.m.output.shown.unwrap_or_default(),
            self.m.output.planes,
        )
    }
    fn video_image(&self) -> (&[u8], usize, usize, f64) {
        let (p, m) = (self.p, self.m);
        p.ui.picture.image(
            p.ui.adaptive.pixels(&m.output.frames[0]),
            m.source.w,
            m.source.h,
        )
    }
    fn video(&self, surface: &mut Surface, c: &mut WindowCanvas) -> Result<(), String> {
        let (p, m) = (self.p, self.m);
        let (w, h) = self.size();
        let (data, width, height, ratio) = self.video_image();
        let area = p.ui.picture.area((w, h), ratio);
        let place = p.ui.picture.place(m.source.w, m.source.h);
        #[cfg(any(windows, target_os = "linux"))]
        if direct::show_shared(surface, c, p, (area, place)) {
            self.inspect(c, zoom::units(area));
            return Ok(());
        }
        let source = (width, height);
        let image = Image {
            data,
            source,
            target: texture_size(p.ui.software, area, source),
            area,
            place,
            key: self.video_key(),
        };
        if image.present(surface, c, p)? {
            navigator::draw(surface, c, p, (area, (w, h)))?;
            self.inspect(c, zoom::units(area));
            self.comparison(surface, c)?;
        }
        Ok(())
    }

    fn comparison(&self, surface: &mut Surface, c: &mut WindowCanvas) -> Result<(), String> {
        let (p, m, f) = (self.p, self.m, self.f);
        let (inside, units) = (self.inside, self.logical.1);
        let Some(r) = p.ui.compare.reference.as_ref() else {
            surface.second = None;
            return Ok(());
        };
        let half = self.logical.0 / 2;
        let (w, h) = (zoom::at(half), inside.1);
        reference::draw(surface, c, p, (w, h, inside.0 - w))?;
        fill(c, rect(half - 1, 0, 2, units), GRAY);
        for (x, title, i) in [
            (0, filename(&p.list[p.idx]), m.output.shown),
            (half, p.ui.compare.title.clone(), r.output.shown),
        ] {
            fill(c, rect(x, 0, half, 25), PANEL);
            label(
                c,
                &format!("#{}  {}", i.unwrap_or(0), title),
                ((x + 8, 4), half - 16),
                (f, 14., WHITE),
            )
        }
        Ok(())
    }
}
// Software rendering otherwise converts the entire source texture first.
type Size = (usize, usize);
impl Desktop {
    /// Ask for planes only while ordinary video is reduced in software.
    /// A resize may happen before delivery, so the upload checks again.
    pub(crate) fn reduces_video(&self, m: &Playback) -> bool {
        if !self.software || !self.picture.aligned() || !m.source.video {
            return false;
        }
        if m.source.still || m.output.photo.is_some() {
            return false;
        }
        let Some(film) = self.film else { return false };
        let (w, h) = zoom::area(film).size();
        let source = (m.source.w, m.source.h);
        let ratio = self.picture.image(&[], source.0, source.1).3;
        let area = self.picture.area((w as i32, h as i32), ratio);
        texture_size(self.software, area, source) != source
    }
}

fn texture_size(software: bool, area: Rect, size: Size) -> Size {
    let (w, h) = (area.width() as usize, area.height() as usize);
    if software && size.0 > 2 * w && size.1 > 2 * h {
        (w, h)
    } else {
        size
    }
}

impl Image<'_> {
    /// Return false if the caller should retry the frame through SDL.
    fn present(
        &self,
        surface: &mut Surface,
        c: &mut WindowCanvas,
        p: &Player,
    ) -> Result<bool, String> {
        let (area, place) = (self.area, self.place);
        let program = self.key.2.filter(|p| p.basic().is_none());
        let native = deep::show(surface, c, p, area);
        if let Some(planes) = program {
            self.program(surface, c, planes);
            if surface.failed {
                // draw_film will retry this frame through SDL.
                return Ok(false);
            }
        } else if !native {
            self.sdl(surface, c, p)?;
        }
        surface.remember(&p.list[p.idx], area, place, native || program.is_some());

        Ok(true)
    }
    fn program(&self, surface: &mut Surface, c: &mut WindowCanvas, planes: bear_player::Planes) {
        // The processor takes over if the card does not do it.
        let mut show = || {
            if surface.program.as_ref().is_some_and(|p| p.lost(c)) {
                surface.program = None;
                surface.uploaded = None
            }
            if surface.program.is_none() {
                surface.program = Some(card::Card::new(c)?)
            }
            let card = surface.program.as_mut().unwrap();
            if surface.uploaded != Some(self.key) {
                card.load(c, self.data, planes, self.target)?;
                surface.uploaded = Some(self.key)
            }
            card.draw(c, self.place, self.area)
        };
        if let Err(e) = show() {
            eprintln!("{e}");
            surface.failed = true;
            surface.uploaded = None
        }
    }

    fn format(basic: Option<bear_player::Basic>) -> PixelFormatEnum {
        if let Some(planes) = basic {
            colours(planes);
            PixelFormatEnum::IYUV
        } else {
            PixelFormatEnum::RGB24
        }
    }

    fn texture(
        &self,
        surface: &mut Surface,
        p: &Player,
        basic: Option<bear_player::Basic>,
    ) -> Result<(), String> {
        let (width, height) = self.target;
        let format = Self::format(basic);
        if surface
            .cached
            .as_ref()
            .is_none_or(|(w, h, f, _)| (*w, *h, *f) != (width, height, basic))
        {
            let mut tex = surface
                .creator
                .create_texture_streaming(format, width as u32, height as u32)
                .map_err(|e| e.to_string())?;
            if p.ui.card != bear_player::Card::Nothing {
                tex.set_scale_mode(sdl2::render::ScaleMode::Linear)
            }
            surface.cached = Some((width, height, basic, tex));
            surface.uploaded = None;
        }

        Ok(())
    }
    fn sdl(&self, surface: &mut Surface, c: &mut WindowCanvas, p: &Player) -> Result<(), String> {
        let key = self.key;
        let basic = key
            .2
            .and_then(|p| p.basic())
            .filter(|_| self.source == self.target && !p.ui.software);
        self.texture(surface, p, basic)?;
        let tex = &mut surface.cached.as_mut().unwrap().3;
        if surface.uploaded != Some(key) {
            self.write(tex, basic.is_some(), &mut surface.scale)?;
            surface.uploaded = Some(key);
        }
        self.place.draw(c, tex, self.area)
    }

    fn write(
        &self,
        tex: &mut sdl2::render::Texture,
        yuv: bool,
        scale: &mut Scale,
    ) -> Result<(), String> {
        let (width, height) = self.target;
        if yuv {
            let half = width.div_ceil(2);
            let (y, rest) = self.data.split_at(width * height);
            let size = half * height.div_ceil(2);
            let (u, v) = (&rest[..size], &rest[size..2 * size]);
            tex.update_yuv(None, y, width, u, half, v, half)
                .map_err(|e| e.to_string())?
        } else if self.source != self.target {
            let source = (self.data, self.source);
            tex.with_lock(None, |b, pitch| {
                scale.write(self.key.2, source, self.target, (b, pitch))
            })??;
        } else if let Some(planes) = self.key.2 {
            // A pending planar frame can arrive just after a window resize.
            let rgb = planes
                .rgb(self.data, width, height)
                .ok_or("Invalid video planes")?;
            upload(tex, &rgb, width * 3)?;
        } else {
            upload(tex, self.data, width * 3)?;
        }
        Ok(())
    }
}

/// Only cache coordinates. Every new picture still provides its own pixels.
#[derive(Default)]
pub(super) struct Scale {
    source: Size,
    target: Size,
    columns: Vec<usize>,
    lines: Vec<usize>,
}

impl Scale {
    fn prepare(&mut self, source: Size, target: Size) {
        if (source, target) == (self.source, self.target) {
            return;
        }
        self.source = source;
        self.target = target;
        let centers = |src, dst| (0..dst).map(move |i| (2 * i + 1) * src / (2 * dst));
        self.columns.clear();
        self.lines.clear();
        self.columns.extend(centers(source.0, target.0));
        self.lines.extend(centers(source.1, target.1));
    }

    fn write(
        &mut self,
        planes: Option<bear_player::Planes>,
        (data, source): (&[u8], Size),
        target: Size,
        (bytes, pitch): (&mut [u8], usize),
    ) -> Result<(), String> {
        self.prepare(source, target);
        if let Some(planes) = planes {
            let coordinates = (self.columns.as_slice(), self.lines.as_slice());
            return planes
                .sampled_rgb(data, source, coordinates, (bytes, pitch))
                .ok_or_else(|| "Invalid video planes".into());
        }
        let rgb = data.as_chunks::<3>().0;
        for (y, &line) in self.lines.iter().enumerate() {
            let row = &rgb[line * source.0..][..source.0];
            let dst = &mut bytes[y * pitch..][..target.0 * 3];
            let (pixels, _) = dst.as_chunks_mut::<3>();
            for (pixel, &x) in pixels.iter_mut().zip(&self.columns) {
                *pixel = row[x];
            }
        }
        Ok(())
    }
}

#[test]
fn scaled_rows_skip_the_padding_after_each_scanline() {
    let mut output = [255; 8];
    let input = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    Scale::default()
        .write(None, (&input, (2, 2)), (1, 2), (&mut output, 4))
        .unwrap();
    assert_eq!(output, [4, 5, 6, 255, 10, 11, 12, 255]);
}

#[test]
fn scale_cache_follows_both_sizes_and_never_reuses_old_pixels() {
    let mut scale = Scale::default();
    for (seed, w, h, tw, th) in [
        (0, 11, 7, 4, 2),
        (1, 11, 7, 4, 2),
        (2, 12, 9, 4, 2),
        (3, 12, 9, 3, 4),
    ] {
        let data: Vec<_> = (0..3 * w * h).map(|x| (x + seed) as u8).collect();
        let stride = tw * 3 + 3;
        let mut out = vec![99; stride * th];
        scale
            .write(None, (&data, (w, h)), (tw, th), (&mut out, stride))
            .unwrap();
        for y in 0..th {
            let row = &out[y * stride..][..stride];
            for x in 0..tw {
                let sx = ((x as f64 + 0.5) * w as f64 / tw as f64) as usize;
                let sy = ((y as f64 + 0.5) * h as f64 / th as f64) as usize;
                assert_eq!(&row[3 * x..][..3], &data[3 * (sy * w + sx)..][..3]);
            }
            assert_eq!(&row[3 * tw..], &[99; 3]);
        }
    }
}

#[test]
fn software_planes_obey_the_existing_scale_threshold() {
    let area = Rect::new(0, 0, 7, 3);
    let size = (16, 8);
    assert_eq!(texture_size(true, area, size), (7, 3));
    assert_eq!(texture_size(false, area, size), size);
    for size in [(14, 8), (16, 6), (14, 6), (2, 2)] {
        assert_eq!(texture_size(true, area, size), size);
    }
}

#[test]
fn software_planes_match_rgb_across_scale_cache_changes() {
    let mut scale = Scale::default();
    for (seed, w, h, target) in [(0, 20, 12, (7, 5)), (1, 20, 12, (7, 5)), (2, 32, 8, (9, 3))] {
        let mut data: Vec<_> = (0..w * h * 3 / 2).map(|x| (x * 7 + seed) as u8).collect();
        data.extend([8, 1, 0, 1, 1, 6, 0, 0]);
        let planes = bear_player::Planes::read(&data, w, h).unwrap();
        let rgb = planes.rgb(&data, w, h).unwrap();
        let pitch = target.0 * 3 + 4;
        let mut expected = vec![99; target.1 * pitch];
        let mut out = expected.clone();
        scale
            .write(None, (&rgb, (w, h)), target, (&mut expected, pitch))
            .unwrap();
        scale
            .write(Some(planes), (&data, (w, h)), target, (&mut out, pitch))
            .unwrap();
        assert_eq!(out, expected);
    }
}
