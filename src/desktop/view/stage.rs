//! Draw video, captions and the decoder inspector in the film viewport.

use super::*;

pub(super) fn stage(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &Player,
    w: i32,
    h: i32,
    lift: i32,
    theme: Theme,
) -> Result<(), String> {
    let accent = theme.accent;
    let inside = c.viewport().size();
    let inside = (inside.0 as i32, inside.1 as i32);
    if let Some(m) = &p.media {
        if m.frames.is_empty() && m.video {
            // Keep the picture until the one at the new position is ready.
            if let Some((path, area, place, program)) = &surface.last
                && p.list.get(p.idx) == Some(path)
                && area.right() <= inside.0
                && area.bottom() <= inside.1
            {
                match (&surface.cached, &surface.program) {
                    (_, Some(card)) if *program => card.draw(c, *place, *area)?,
                    (Some((_, _, _, tex)), _) if !program => place.draw(c, tex, *area)?,
                    _ => (),
                }
            }
        } else if m.frames.is_empty() {
            fill(c, rect(0, 0, w, h), theme.window);
            if h < 210 {
                label(
                    c,
                    f,
                    &filename(&p.list[p.idx]),
                    24,
                    h / 2,
                    19.,
                    theme.ink,
                    w - 48,
                )
            } else {
                let mut left = 32;
                if let Some(art) = &m.art {
                    let creator = c.texture_creator();
                    let size = (h / 3).min(w / 3).min(220);
                    if let Ok(mut tex) = creator.create_texture_streaming(
                        PixelFormatEnum::RGB24,
                        art.w as u32,
                        art.h as u32,
                    ) {
                        let scale = size as f64 / art.w.max(art.h) as f64;
                        if upload(&mut tex, &art.data, art.w * 3).is_ok() {
                            let place = rect(
                                24,
                                h / 3 - size / 2,
                                (art.w as f64 * scale) as i32,
                                (art.h as f64 * scale) as i32,
                            );
                            let _ = c.copy(&tex, None, zoom::area(place));
                            left += size + 12;
                        }
                    }
                }
                label(
                    c,
                    f,
                    "NOW PLAYING",
                    left,
                    h / 3 - 34,
                    13.,
                    theme.muted,
                    w - left - 28,
                );
                label(
                    c,
                    f,
                    &p.list[p.idx]
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    left,
                    h / 3,
                    26.,
                    theme.ink,
                    w - left - 28,
                );
                label(
                    c,
                    f,
                    &p.loader
                        .details()
                        .map_or_else(|| format!("{} Hz", m.rate), |d| d.summary.join("  ·  ")),
                    left,
                    h / 3 + 33,
                    14.,
                    theme.muted,
                    w - left - 28,
                );
                if p.sound.spectrum {
                    let width = (w - 64) / 31;
                    for (i, &v) in p.sound.bars.iter().enumerate() {
                        let height = (v * h as f32 * 0.32) as i32;
                        fill(
                            c,
                            rect(32 + i as i32 * width, h * 4 / 5 - height, width - 3, height),
                            accent,
                        );
                    }
                } else {
                    for i in 0..(w - 64) / 5 {
                        let n = i as usize * 5 * m.samples.len() / (w - 64) as usize;
                        let v = m.samples[n..]
                            .iter()
                            .take(128)
                            .map(|x| x[0].abs())
                            .fold(0., f32::max)
                            .min(1.);
                        let a = (v * 55.) as i32;
                        fill(
                            c,
                            Rect::new(32 + 5 * i, h * 3 / 5 - a, 3, (2 * a + 2) as u32),
                            if (n + m.origin()) as f64 / m.rate as f64 <= p.pos {
                                accent
                            } else {
                                theme.faint
                            },
                        )
                    }
                }
            }
        } else {
            let (full, units) = (w, h);
            let reference = p.ui.compare.reference.as_ref();
            let half = if reference.is_some() { w / 2 } else { w };
            // The picture takes every pixel of the screen, whatever the size
            // of the interface.
            let (w, h) = if reference.is_some() {
                (zoom::at(half), inside.1)
            } else {
                inside
            };
            let (data, width, height, ratio) =
                p.ui.picture
                    .image(p.ui.adaptive.pixels(&m.frames[0]), m.w, m.h);
            let a = w.min((h as f64 * ratio).round() as i32).max(1);
            let b = h.min((w as f64 / ratio).round() as i32).max(1);
            let place = p.ui.picture.place(m.w, m.h);
            // Software renderers otherwise convert the entire source texture
            // before shrinking it to the viewport. Sample only visible pixels.
            let (source_w, source_h) = (width, height);
            let shrink =
                width > 2 * a as usize && height > 2 * b as usize && c.info().name == "software";
            let (width, height) = if shrink {
                (a as usize, b as usize)
            } else {
                (width, height)
            };
            let area = Rect::new((w - a) / 2, (h - b) / 2, a as u32, b as u32);
            let key = (p.ui.generation, m.shown.unwrap_or_default(), m.planes);
            let program = m.planes.filter(|p| p.basic().is_none());
            if let Some(planes) = program {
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
                    if surface.uploaded != Some(key) {
                        card.load(c, data, planes, (width, height))?;
                        surface.uploaded = Some(key)
                    }
                    card.draw(c, place, area)
                };
                if let Err(e) = show() {
                    eprintln!("{e}");
                    surface.failed = true;
                    surface.uploaded = None
                }
            } else {
                let basic = m.planes.and_then(|p| p.basic());
                let format = if basic.is_some() {
                    PixelFormatEnum::IYUV
                } else {
                    PixelFormatEnum::RGB24
                };
                if let Some(planes) = basic {
                    colours(planes)
                }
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
                let tex = &mut surface.cached.as_mut().unwrap().3;
                if surface.uploaded != Some(key) {
                    if basic.is_some() {
                        let half = width.div_ceil(2);
                        let (y, rest) = data.split_at(width * height);
                        let size = half * height.div_ceil(2);
                        let (u, v) = (&rest[..size], &rest[size..2 * size]);
                        tex.update_yuv(None, y, width, u, half, v, half)
                            .map_err(|e| e.to_string())?
                    } else if shrink {
                        tex.with_lock(None, |bytes, pitch| {
                            let columns: Vec<_> = (0..width)
                                .map(|x| 3 * ((2 * x + 1) * source_w / (2 * width)))
                                .collect();
                            for y in 0..height {
                                let base = 3 * source_w * ((2 * y + 1) * source_h / (2 * height));
                                let row = &data[base..base + 3 * source_w];
                                for (pixel, &offset) in bytes[y * pitch..][..width * 3]
                                    .chunks_exact_mut(3)
                                    .zip(&columns)
                                {
                                    pixel.copy_from_slice(&row[offset..offset + 3]);
                                }
                            }
                        })?;
                    } else {
                        upload(tex, data, width * 3)?;
                    }
                    surface.uploaded = Some(key);
                }
                place.draw(c, tex, area)?;
            }
            if surface
                .last
                .as_ref()
                .is_none_or(|l| l.1 != area || l.0 != p.list[p.idx])
            {
                surface.last = Some((p.list[p.idx].clone(), area, place, program.is_some()))
            }
            inspect(c, f, p, m, zoom::units(area));
            if let Some(r) = reference {
                fill(c, rect(half - 1, 0, 2, units), GRAY);
                if p.ui.compare.ready
                    && let Some(pixels) = r.frames.first()
                {
                    let scale = (w as f64 / r.w as f64).min(h as f64 / r.h as f64);
                    let rw = (r.w as f64 * scale).round().max(1.) as i32;
                    let rh = (r.h as f64 * scale).round().max(1.) as i32;
                    if surface.second.as_ref().is_none_or(|t| {
                        let q = t.query();
                        q.width != r.w as u32 || q.height != r.h as u32
                    }) {
                        surface.second = Some(
                            surface
                                .creator
                                .create_texture_streaming(
                                    PixelFormatEnum::RGB24,
                                    r.w as u32,
                                    r.h as u32,
                                )
                                .map_err(|e| e.to_string())?,
                        );
                    }
                    let tex = surface.second.as_mut().unwrap();
                    upload(tex, pixels, r.w * 3)?;
                    c.copy(
                        &*tex,
                        None,
                        rect(w + (inside.0 - w - rw) / 2, (h - rh) / 2, rw, rh),
                    )?;
                }
                for (x, title, i) in [
                    (0, filename(&p.list[p.idx]), m.shown),
                    (half, p.ui.compare.title.clone(), r.shown),
                ] {
                    fill(c, rect(x, 0, half, 25), PANEL);
                    label(
                        c,
                        f,
                        &format!("#{}  {}", i.unwrap_or(0), title),
                        x + 8,
                        4,
                        14.,
                        WHITE,
                        half - 16,
                    )
                }
            } else {
                surface.second = None
            }
        }
        if p.cc {
            // Controls over the picture push the captions up.
            captions::draw(p, c, f, w, h, lift);
        }
    } else {
        fill(c, rect(0, 0, w, h), theme.window);
        let mut center = |text: &str, y: i32, px: f32, color: Color| {
            let n = measure(f, text, px).min(w - 24);
            label(c, f, text, (w - n) / 2, y, px, color, n + 4)
        };
        let name = p.list.get(p.idx).map(|v| filename(v));
        match name {
            Some(name) if !p.msg.is_empty() => {
                center(&name, h / 2 - 8, 18., theme.ink);
                center(&p.msg, h / 2 + 18, 13., theme.warn)
            }
            Some(name) => center(&name, h / 2 - 8, 18., theme.ink),
            None => {
                center("Drop media here", h / 2 - 8, 22., theme.ink);
                let hint = "Files, folders, playlists or subtitles";
                center(hint, h / 2 + 18, 13., theme.muted)
            }
        }
    }
    Ok(())
}

fn inspect(c: &mut WindowCanvas, f: &Font, p: &Player, m: &Playback, area: Rect) {
    let mode = p.ui.inspector;
    if mode == 0 {
        return;
    }
    let frame = m.shown.unwrap_or_default();
    let mut desc = format!(
        "#{}   {:.3} s   {} × {}   {:.3} fps",
        frame,
        m.timeline.start(frame, m.fps),
        m.w,
        m.h,
        m.fps
    );
    let mut detail = "No AVC block data for this picture".to_string();
    let x = area.x();
    let y = area.y();
    let w = area.width() as i32;
    let h = area.height() as i32;
    if let Some(info) = &m.info {
        let ratio = (m.w * m.h * 3) as f64 / info.bytes.max(1) as f64;
        desc = format!(
            "#{}   {}   {} bit   {} bytes   {:.1}× RGB",
            frame, info.kind, info.depth, info.bytes, ratio
        );
        if !p.ui.picture.aligned() {
            detail = "Reset picture geometry to align the overlay".into()
        } else if !info.blocks.is_empty() {
            let qp =
                info.blocks.iter().map(|v| v.qp as f64).sum::<f64>() / info.blocks.len() as f64;
            detail = format!(
                "{} MBs   mean QP {:.1}   {}",
                info.blocks.len(),
                qp,
                ["", "Frame", "Motion L0 / L1", "QP grid"][mode]
            );
            let scale =
                |a: i32, size: i32, n: usize| ((a as f64 * size as f64 / n as f64).round()) as i32;
            for (i, block) in info.blocks.iter().enumerate() {
                let bx = (i % info.cols * 16) as i32 - info.crop[0] as i32;
                let by = (i / info.cols * 16) as i32 - info.crop[1] as i32;
                if bx >= m.w as i32 || by >= m.h as i32 || bx + 16 <= 0 || by + 16 <= 0 {
                    continue;
                }
                let l = x + scale(bx.max(0), w, m.w);
                let t = y + scale(by.max(0), h, m.h);
                let r = x + scale((bx + 16).min(m.w as i32), w, m.w);
                let b = y + scale((by + 16).min(m.h as i32), h, m.h);
                let cell = rect(l, t, r - l, b - t);
                if mode == 3 {
                    let q = (block.qp.clamp(0, 51) * 5) as u8;
                    look::frame(c, cell, Color::RGB(q, 255 - q, 90))
                }
                if mode == 2 {
                    for (list, v) in block.motion.iter().enumerate() {
                        if let Some([dx, dy]) = v {
                            let a = (l + r) / 2;
                            let z = (t + b) / 2;
                            let u = (a + scale(*dx, w, 4 * m.w)).clamp(x, x + w - 1);
                            let v = (z + scale(*dy, h, 4 * m.h)).clamp(y, y + h - 1);
                            let color = if list == 0 {
                                Color::RGB(58, 244, 239)
                            } else {
                                GOLD
                            };
                            look::line(c, (a, z), (u, v), color)
                        }
                    }
                }
                if cell.contains_point(p.ui.mouse) {
                    look::frame(c, cell, WHITE);
                    let mv = |m: Option<[i32; 2]>| {
                        m.map_or_else(
                            || "–".to_string(),
                            |[u, v]| format!("{:.2},{:.2}", u as f64 / 4., v as f64 / 4.),
                        )
                    };
                    detail = format!(
                        "MB {}   QP {}   {}   L0 {}   L1 {}",
                        i,
                        block.qp,
                        if block.large { "8×8" } else { "4×4" },
                        mv(block.motion[0]),
                        mv(block.motion[1])
                    );
                }
            }
        }
    }
    let baseline = y + (h - 46).max(0);
    fill(c, rect(x, baseline, w, 46), PANEL);
    label(c, f, &desc, x + 6, baseline + 3, 14., WHITE, w - 12);
    label(c, f, &detail, x + 6, baseline + 24, 13., GOLD, w - 12)
}
