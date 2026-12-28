use super::*;
fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(x, y, w.max(1) as u32, h.max(1) as u32)
}
pub(super) struct Surface<'a> {
    creator: &'a sdl2::render::TextureCreator<sdl2::video::WindowContext>,
    cached: Option<(usize, usize, sdl2::render::Texture<'a>)>,
    uploaded: Option<(u64, usize)>,
    disc: Option<(u64, Option<usize>, sdl2::render::Texture<'a>)>,
    chrome: Option<skins::Chrome<'a>>,
    second: Option<sdl2::render::Texture<'a>>,
}
impl<'a> Surface<'a> {
    pub(super) fn new(
        creator: &'a sdl2::render::TextureCreator<sdl2::video::WindowContext>,
    ) -> Self {
        Self {
            creator,
            cached: None,
            uploaded: None,
            disc: None,
            second: None,
            chrome: None,
        }
    }
}
fn stage(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &Player,
    w: i32,
    h: i32,
    accent: Color,
) -> Result<(), String> {
    if let Some(m) = &p.media {
        if m.frames.is_empty() {
            if h < 210 {
                label(
                    c,
                    f,
                    &filename(&p.list[p.idx]),
                    24,
                    h / 2,
                    19.,
                    WHITE,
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
                        if tex.update(None, &art.data, art.w * 3).is_ok() {
                            let _ = c.copy(
                                &tex,
                                None,
                                rect(
                                    24,
                                    h / 3 - size / 2,
                                    (art.w as f64 * scale) as i32,
                                    (art.h as f64 * scale) as i32,
                                ),
                            );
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
                    accent,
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
                    WHITE,
                    w - left - 28,
                );
                label(
                    c,
                    f,
                    &format!("{} Hz", m.rate),
                    left,
                    h / 3 + 33,
                    15.,
                    GRAY,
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
                                GRAY
                            },
                        )
                    }
                }
            }
        } else {
            let full = w;
            let reference = p.ui.compare.reference.as_ref();
            let w = if reference.is_some() { w / 2 } else { w };
            let (data, width, height, ratio) =
                p.ui.picture
                    .image(p.ui.adaptive.pixels(&m.frames[0]), m.w, m.h);
            let a = w.min((h as f64 * ratio).round() as i32).max(1);
            let b = h.min((w as f64 / ratio).round() as i32).max(1);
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
            if surface
                .cached
                .as_ref()
                .is_none_or(|(w, h, _)| (*w, *h) != (width, height))
            {
                let tex = surface
                    .creator
                    .create_texture_streaming(PixelFormatEnum::RGB24, width as u32, height as u32)
                    .map_err(|e| e.to_string())?;
                surface.cached = Some((width, height, tex));
                surface.uploaded = None;
            }
            let tex = &mut surface.cached.as_mut().unwrap().2;
            let key = (p.ui.generation, m.shown.unwrap_or_default());
            if surface.uploaded != Some(key) {
                if shrink {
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
                    tex.update(None, data, width * 3)
                        .map_err(|e| e.to_string())?;
                }
                surface.uploaded = Some(key);
            }
            c.copy(
                &*tex,
                None,
                Rect::new((w - a) / 2, (h - b) / 2, a as u32, b as u32),
            )?;
            inspect(c, f, p, m, rect((w - a) / 2, (h - b) / 2, a, b));
            if let Some(r) = reference {
                fill(c, rect(w - 1, 0, 2, h), GRAY);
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
                    tex.update(None, pixels, r.w * 3)
                        .map_err(|e| e.to_string())?;
                    c.copy(
                        &*tex,
                        None,
                        rect(w + (full - w - rw) / 2, (h - rh) / 2, rw, rh),
                    )?;
                }
                for (x, title, i) in [
                    (0, filename(&p.list[p.idx]), m.shown),
                    (w, p.ui.compare.title.clone(), r.shown),
                ] {
                    fill(c, rect(x, 0, w, 25), PANEL);
                    label(
                        c,
                        f,
                        &format!("#{}  {}", i.unwrap_or(0), title),
                        x + 8,
                        4,
                        14.,
                        WHITE,
                        w - 16,
                    )
                }
            } else {
                surface.second = None
            }
        }
        if p.cc {
            captions::draw(p, c, f, w, h);
        }
    } else {
        label(c, f, "Drop media here", 36, h / 2 - 12, 32., WHITE, w - 60);
        label(
            c,
            f,
            "Add files, a playlist or subtitles",
            36,
            h / 2 + 24,
            18.,
            GRAY,
            w - 60,
        );
        if p.ui.hidden {
            label(c, f, &p.msg, 36, h / 2 + 64, 15., accent, w - 60)
        }
    }
    Ok(())
}
struct Bar<'a> {
    c: &'a mut WindowCanvas,
    f: &'a Font,
    buttons: Vec<(Rect, Action)>,
    mouse: (i32, i32),
    theme: skins::Theme,
}
impl Bar<'_> {
    fn defaults(&mut self, w: i32, h: i32, picker: &associations::Picker) {
        let x = (w - 800) / 2;
        let y = (h - 444) / 2;
        self.buttons.push((rect(0, 0, w, h), Action::Hide));
        fill(self.c, rect(0, 0, w, h), Color::RGBA(0, 0, 0, 160));
        fill(self.c, rect(x, y, 800, 444), self.theme.panel);
        label(
            self.c,
            self.f,
            "Open with Bear Player",
            x + 22,
            y + 34,
            21.,
            self.theme.ink,
            748,
        );
        let hint = if cfg!(windows) {
            "Select extensions, then confirm each default in Windows Settings."
        } else {
            "Select file types to change. Extensions sharing a MIME type change together."
        };
        label(
            self.c,
            self.f,
            hint,
            x + 22,
            y + 60,
            15.,
            self.theme.muted,
            750,
        );
        for (i, name) in associations::GROUPS.iter().enumerate() {
            self.button(
                rect(x + 22 + i as i32 * 190, y + 77, 184, 32),
                name,
                Action::Group(i),
                picker.group == i,
            )
        }
        for (j, (i, item)) in associations::TYPES
            .iter()
            .enumerate()
            .filter(|(_, t)| t.group == picker.group)
            .enumerate()
        {
            let selected = picker.selected.contains(&i);
            let text = format!(
                "{}  {}",
                if selected { "[x]" } else { "[ ]" },
                item.extensions
            );
            self.button(
                rect(
                    x + 22 + (j % 4) as i32 * 190,
                    y + 122 + (j / 4) as i32 * 37,
                    184,
                    33,
                ),
                &text,
                Action::FileType(i),
                selected,
            );
        }
        label(
            self.c,
            self.f,
            "Only selected types are applied. Other defaults stay unchanged.",
            x + 22,
            y + 365,
            14.,
            self.theme.muted,
            750,
        );
        self.button(
            rect(x + 22, y + 386, 128, 36),
            "Cancel",
            Action::Hide,
            false,
        );
        self.button(
            rect(x + 160, y + 386, 144, 36),
            "Clear selection",
            Action::ResetSelection,
            false,
        );
        let enabled = !picker.selected.is_empty() && !picker.busy();
        let verb = if picker.busy() {
            "Working…"
        } else if cfg!(windows) {
            "Open Windows Settings"
        } else {
            "Apply selected"
        };
        self.button(
            rect(x + 516, y + 386, 260, 36),
            &format!("{verb}  ({})", picker.selected.len()),
            if enabled {
                Action::ApplyDefaults
            } else {
                Action::ResetSelection
            },
            enabled,
        )
    }
    fn button(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let hover = r.contains_point(self.mouse);
        let theme = self.theme;
        theme.keycap(self.c, r, active, hover);
        let fg = if active { theme.on_accent } else { theme.ink };
        let width = r.width() as i32;
        let px = if width < 85 { 13. } else { 14. };
        let text_width: i32 = s
            .chars()
            .take(100)
            .map(|ch| self.f.metrics(ch, px).advance_width.round() as i32)
            .sum();
        let inset = if width > 160 {
            12
        } else {
            ((width - text_width) / 2).max(5)
        };
        label(
            self.c,
            self.f,
            s,
            r.x() + inset,
            r.center().y + 5,
            px,
            fg,
            width - inset - 4,
        );
        if let Action::SelectSkin(skin) = a {
            let sample = skin.theme(None);
            fill(
                self.c,
                rect(r.right() - 55, r.y() + 7, 42, 19),
                sample.panel,
            );
            fill(
                self.c,
                rect(r.right() - 34, r.y() + 7, 21, 19),
                sample.accent,
            );
        }
        self.buttons.push((r, a))
    }
}
#[cfg(test)]
pub(super) fn draw(c: &mut WindowCanvas, f: &Font, p: &mut Player) -> Result<(), String> {
    let creator = c.texture_creator();
    present(&mut Surface::new(&creator), c, f, p)
}
pub(super) fn present(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &mut Player,
) -> Result<(), String> {
    let (w, h) = c.output_size()?;
    let (w, h) = (w as i32, h as i32);
    if w < 100 || h < 100 {
        return Ok(());
    }
    c.set_draw_color(BG);
    c.clear();
    let menu_changed = p.ui.menu == Some(super::Menu::Disc)
        && p.ui.disc_picture.as_mut().is_some_and(|pic| pic.tick());
    let ui = &p.ui;
    let theme = ui.history.skin.theme(ui.history.accent);
    let accent = theme.accent;
    let hidden = ui.hidden;
    let top = if hidden { 0 } else { 56 };
    let bottom = if hidden { h } else { h - 112 };
    let show = !hidden && !ui.collapsed;
    let compact = ui.layout == Layout::Compact && show;
    let side = if show && ui.layout == Layout::Split {
        300
    } else {
        0
    };
    let vh = if compact {
        ((bottom - top) / 3).max(110)
    } else {
        bottom - top
    };
    c.set_viewport(rect(0, top, w - side, vh));
    if p.media.is_none() && !hidden {
        theme.idle(c, w - side, vh);
    }
    stage(surface, c, f, p, w - side, vh, theme.stage_accent())?;
    c.set_viewport(None);
    if hidden {
        p.ui.buttons.clear();
        c.present();
        return Ok(());
    }
    let mut b = Bar {
        c,
        f,
        buttons: vec![],
        mouse: ui.mouse,
        theme,
    };
    theme.strips(b.c, surface.creator, &mut surface.chrome, w as u32, bottom);
    theme.bear(b.c, 24, 28);
    label(b.c, f, "BEAR", 44, 33, 15., theme.ink, 48);
    for (x, width, name, a, active) in [
        (
            94,
            63,
            "File",
            Action::Menu(Menu::Files),
            ui.menu == Some(Menu::Files),
        ),
        (
            163,
            72,
            "Recent",
            Action::Menu(Menu::Recent),
            ui.menu == Some(Menu::Recent),
        ),
        (
            243,
            55,
            "Split",
            Action::View(Layout::Split),
            ui.layout == Layout::Split,
        ),
        (
            303,
            72,
            "Cinema",
            Action::View(Layout::Cinema),
            ui.layout == Layout::Cinema,
        ),
        (
            380,
            85,
            "Compact",
            Action::View(Layout::Compact),
            ui.layout == Layout::Compact,
        ),
        (472, 74, "Queue", Action::ToggleQueue, show),
        (
            w - 238,
            73,
            "Audio",
            Action::Menu(Menu::Audio),
            ui.menu == Some(Menu::Audio),
        ),
        (
            w - 160,
            79,
            "Captions",
            Action::Menu(Menu::Subtitles),
            ui.menu == Some(Menu::Subtitles),
        ),
        (
            w - 76,
            65,
            "Video",
            Action::Menu(Menu::Video),
            ui.menu == Some(Menu::Video),
        ),
    ] {
        b.button(rect(x, 11, width, 34), name, a, active)
    }
    if w >= 860 {
        b.button(
            rect(551, 11, 65, 34),
            "Skins",
            Action::Menu(Menu::Skins),
            ui.menu == Some(Menu::Skins),
        );
    }
    if show {
        let (x, y, width) = if compact {
            (0, top + vh, w)
        } else {
            (w - 300, top, 300)
        };
        fill(b.c, rect(x, y, width, bottom - y), theme.panel);
        b.button(
            rect(x + 9, y + 9, width - 183, 32),
            &format!("{}  {}  ▾", ui.lib.title(), p.list.len()),
            Action::Menu(Menu::Library),
            ui.menu == Some(Menu::Library),
        );
        let mut at = x + 10;
        for (i, name) in ui
            .lib
            .tabs()
            .enumerate()
            .take(((width - 100) / 95).max(0) as usize)
        {
            b.button(rect(at, y + 46, 92, 27), name, Action::Tab(Some(i)), false);
            at += 95;
        }
        b.button(rect(at, y + 46, 34, 27), "+", Action::Tab(None), false);
        b.button(
            rect(at + 37, y + 46, 40, 27),
            "…",
            Action::Menu(Menu::Tabs),
            false,
        );
        b.button(
            rect(x + width - 165, y + 9, 64, 32),
            "+ Add",
            Action::Dialog(Dialog::Add),
            false,
        );
        b.button(
            rect(x + width - 96, y + 9, 84, 32),
            "Remove",
            Action::Remove,
            false,
        );
        let rows = ((bottom - y - 81) / 34).max(0) as usize;
        for (row, (i, path)) in p
            .list
            .iter()
            .enumerate()
            .filter(|(_, p)| ui.lib.accepts(p))
            .skip(ui.offset)
            .take(rows)
            .enumerate()
        {
            let r = rect(x + 10, y + 80 + 34 * row as i32, width - 20, 32);
            let active = i == p.idx;
            let solid = active && theme.skin == Skin::Swiss;
            if solid {
                fill(b.c, r, accent)
            } else if active || r.contains_point(ui.mouse) {
                fill(b.c, r, if active { theme.hover } else { theme.key })
            }
            if ui.hover == Some(i) {
                fill(b.c, rect(r.x(), r.y(), width - 20, 2), accent)
            }
            if active {
                fill(b.c, rect(r.x(), r.y(), 3, 32), accent)
            }
            label(
                b.c,
                f,
                &format!("{:02}", i + 1),
                x + 21,
                r.y() + 21,
                13.,
                if solid { theme.on_accent } else { theme.muted },
                38,
            );
            label(
                b.c,
                f,
                &if let Some((s, e)) = library::episode(path) {
                    format!("S{s:02}E{e:02}  {}", filename(path))
                } else {
                    filename(path)
                },
                x + 59,
                r.y() + 21,
                15.,
                if solid {
                    theme.on_accent
                } else if active {
                    accent
                } else {
                    theme.ink
                },
                width - 78,
            );
            b.buttons.push((r, Action::Track(i)))
        }
    }

    let duration = p.media.as_ref().map_or(0., Playback::duration);
    let progress = if duration > 0. {
        (p.pos / duration).clamp(0., 1.)
    } else {
        0.
    };
    let x = ((w - 40) as f64 * progress) as i32;
    fill(b.c, rect(20, bottom + 13, w - 40, 4), theme.muted);
    fill(b.c, rect(20, bottom + 13, x, 4), accent);
    theme.thumb(b.c, 20 + x, bottom + 15);
    if duration > 0. {
        if let Some(m) = &p.media {
            for (t, _) in &m.chapters {
                fill(
                    b.c,
                    rect(
                        19 + ((w - 40) as f64 * t / duration) as i32,
                        bottom + 10,
                        2,
                        10,
                    ),
                    accent,
                );
            }
        }
        for t in p.marks.into_iter().flatten() {
            fill(
                b.c,
                rect(
                    19 + ((w - 40) as f64 * t / duration) as i32,
                    bottom + 6,
                    3,
                    18,
                ),
                theme.ink,
            );
        }
    }
    b.buttons.push((rect(12, bottom, w - 24, 28), Action::Seek));
    let mut x = 18;
    for (name, key, width, active) in [
        ("Prev", K::P, 58, false),
        (if p.playing { "Pause" } else { "Play" }, K::Space, 68, true),
        ("Next", K::N, 58, false),
        ("Stop", K::S, 60, false),
        ("Shuffle", K::X, 75, ui.shuffle),
        (
            if p.repeat {
                "Repeat 1"
            } else if ui.repeat_all {
                "Repeat all"
            } else {
                "Repeat"
            },
            K::R,
            93,
            p.repeat || ui.repeat_all,
        ),
        ("CC", K::C, 47, p.cc && !p.cues.is_empty()),
        ("Mute", K::M, 61, p.volume == 0.),
        ("Full", K::F, 53, false),
    ] {
        let r = rect(x, bottom + 32, width, 34);
        if matches!(key, K::P | K::N | K::S | K::Space) {
            theme.transport(b.c, r, key, p.playing, r.contains_point(b.mouse));
            let hit = if key == K::Space {
                rect(r.x(), bottom + 27, width, 44)
            } else {
                r
            };
            b.buttons.push((hit, Action::Key(key)));
        } else {
            b.button(r, name, Action::Key(key), active);
        }
        x += width + 5
    }
    label(
        b.c,
        f,
        &format!(
            "{} / {}    {:.0}%   {:.2}×",
            clock(p.pos),
            if p.media.as_ref().is_some_and(|m| m.live) {
                "LIVE".to_string()
            } else {
                clock(duration)
            },
            p.volume * 100.,
            p.speed
        ),
        x + 6,
        bottom + 54,
        if w < 940 { 12. } else { 15. },
        theme.ink,
        w - x - 12,
    );
    if theme.skin == Skin::HiFi && w >= 1100 {
        theme.stereo(b.c, w - 175, bottom + 49, p);
        b.buttons
            .push((rect(w - 63, bottom + 26, 48, 47), Action::VolumeDial));
    }
    let status = if p.loader.busy() {
        "Opening media…".into()
    } else if p.diagnostics
        && let Some(m) = &p.media
    {
        format!(
            "{:.1} ms decode   {} frames   {:.1} MiB ready   {} stalls   {} skipped   {} recovered   {:.0} ms queued   {}",
            m.decode_ms,
            m.buffered(),
            m.bytes() as f64 / 1048576.,
            m.stalls,
            m.dropped,
            m.recovered,
            p.queued() as f64 * 1000. / p.audio.spec().freq as f64,
            if let Some(i) = m.shown
                && m.audio
            {
                format!(
                    "A−V {:+.1} ms",
                    1000.
                        * (p.head
                            - p.speed * p.queued() as f64 / p.audio.spec().freq as f64
                            - m.timeline.start(i, m.fps))
                )
            } else {
                String::new()
            }
        )
    } else if p.media.as_ref().is_some_and(|m| m.waiting) {
        "Buffering…".into()
    } else if !p.msg.is_empty() {
        p.msg.clone()
    } else if p.media.is_none() {
        "Ctrl+O   Open files       Ctrl+D   Folder       Ctrl+A   Add       Ctrl+S   Save playlist"
            .into()
    } else {
        format!(
            "{}     ·     Audio {}     ·     CC {:+.1}s     ·     Space   Play / pause      ← →   Seek      ↑ ↓   Volume",
            p.list.get(p.idx).map(|p| filename(p)).unwrap_or_default(),
            ui.audio_index + 1,
            p.delay
        )
    };
    label(
        b.c,
        f,
        &status,
        20,
        bottom + 94,
        14.,
        if p.msg.is_empty() {
            theme.muted
        } else {
            accent
        },
        w - 40,
    );
    if let Some(tile) = &ui.capture.tile
        && w >= 260
        && h >= 300
    {
        let x = (ui.mouse.0 - 112).clamp(8, w - 232);
        let creator = b.c.texture_creator();
        let mut tex = creator
            .create_texture_streaming(PixelFormatEnum::RGB24, 224, 126)
            .map_err(|e| e.to_string())?;
        tex.update(None, &tile.data, 224 * 3)
            .map_err(|e| e.to_string())?;
        fill(b.c, rect(x - 3, bottom - 160, 230, 156), theme.panel);
        b.c.copy(&tex, None, rect(x, bottom - 157, 224, 126))?;
        label(
            b.c,
            f,
            &clock(tile.time),
            x + 75,
            bottom - 11,
            15.,
            theme.ink,
            144,
        );
    }
    if let Some(menu) = ui.menu {
        use Action::*;
        use files::Dialog as D;
        let mut items = Vec::<(String, Action, bool)>::new();
        let mut item = |s: &str, a| items.push((s.into(), a, false));
        let x = match menu {
            super::Menu::Tabs => {
                item("New tab    Ctrl+T", Tab(None));
                item("Close current tab", CloseTab);
                for (i, name) in ui.lib.tabs().enumerate() {
                    item(name, Tab(Some(i)))
                }
                w - 332
            }
            super::Menu::Library => {
                item("Playlist tabs…", Menu(super::Menu::Tabs));
                item(
                    &format!("Search    {}    Ctrl+F", ui.lib.query),
                    Menu(super::Menu::Search),
                );
                item(
                    &format!("Filter    {}", library::FILTERS[ui.lib.filter]),
                    Filter,
                );
                item(
                    if ui.watch.root.is_some() {
                        "Stop watching folder"
                    } else {
                        "Watch current folder"
                    },
                    Watch,
                );
                item("Sort by name", Sort(0));
                item("Sort in episode order", Sort(1));
                item("Group by file type", Sort(2));
                item("Reverse queue", Sort(3));
                item("Save visible entries…", Name(false));
                item("Save smart folder rule…", Name(true));
                item("Saved playlists…", Menu(super::Menu::Saved));
                item("Bookmark position    Ctrl+B", Menu(super::Menu::Bookmark));
                item("Bookmarks…", Menu(super::Menu::Marks));
                w - 332
            }
            super::Menu::Saved => {
                if ui.lib.saved.is_empty() {
                    item("No saved playlists", Hide)
                }
                for (i, p) in ui.lib.saved.iter().enumerate() {
                    item(&filename(p), Saved(i))
                }
                w - 332
            }
            super::Menu::Marks => {
                if ui.lib.marks.is_empty() {
                    item("No bookmarks", Hide)
                }
                for (i, (name, _, t)) in ui.lib.marks.iter().enumerate() {
                    item(&format!("{}  {}", clock(*t), name), Mark(i))
                }
                w - 332
            }
            super::Menu::Search => {
                item(&format!("Filter   {}_", ui.lib.query), Hide);
                item("Enter to apply · Escape to clear", Hide);
                12
            }
            super::Menu::Name | super::Menu::Bookmark => {
                item(
                    &format!("Name    {}_", ui.lib.input),
                    Store(menu == super::Menu::Bookmark),
                );
                item("Save    Enter", Store(menu == super::Menu::Bookmark));
                w - 332
            }
            super::Menu::Network => {
                let tail = ui
                    .url
                    .chars()
                    .rev()
                    .take(34)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<String>();
                item(
                    if tail.is_empty() {
                        "Type or paste URL    Ctrl+V"
                    } else {
                        "Network address"
                    },
                    Menu(super::Menu::Network),
                );
                item(&format!("{tail}_"), Connect(false));
                item("Open media     Enter", Connect(false));
                item("Live radio     Ctrl+Enter", Connect(true));
                item(
                    &format!("Receive buffer    {} KiB", [256, 1024, 4096, 64][ui.buffer]),
                    Buffer,
                );
                item("Cancel    Esc", Hide);
                94
            }
            super::Menu::Servers => {
                item("Refresh media servers", Browse(None));
                if ui.servers.back() {
                    item("‹ Back", Back)
                }
                if !ui.servers.status().is_empty() {
                    item(ui.servers.status(), Hide)
                }
                for (i, title) in ui.servers.titles().enumerate() {
                    item(title, Browse(Some(i)))
                }
                94
            }
            super::Menu::Defaults => {
                b.defaults(w, h, &ui.defaults);
                p.ui.buttons = b.buttons;
                b.c.present();
                return Ok(());
            }
            super::Menu::Updates => {
                item(concat!("Installed   ", env!("CARGO_PKG_VERSION")), Hide);
                item(&ui.updates.message, Hide);
                if ui.updates.tag().is_some() {
                    item("Open installer and quit", InstallUpdate);
                }
                if !ui.updates.busy() {
                    item("Check again", CheckUpdate);
                }
                item("Close    Esc", Hide);
                94
            }
            super::Menu::Files => {
                item("Check for updates…", CheckUpdate);
                item("Default apps…", Menu(super::Menu::Defaults));
                item("Local media servers…", Browse(None));
                item("Open network…    Ctrl+N", Menu(super::Menu::Network));
                item(
                    "Playlists and bookmarks    Ctrl+L",
                    Menu(super::Menu::Library),
                );
                for (s, d) in [
                    ("Open files       Ctrl+O", D::Open),
                    ("Open folder    Ctrl+D", D::Folder),
                    ("Add files         Ctrl+A", D::Add),
                    ("Open playlist", D::Playlist),
                    ("Save playlist   Ctrl+S", D::Save),
                    ("Load subtitles", D::Subtitle),
                ] {
                    item(s, Dialog(d))
                }
                item("Clear queue", Clear);
                94
            }
            super::Menu::Continue => {
                for (i, (path, time)) in ui.history.recent.iter().enumerate().filter(|v| v.1.1 > 0.)
                {
                    item(&format!("{}  {}", clock(*time), filename(path)), Recent(i));
                }
                if !ui.history.recent.iter().any(|v| v.1 > 0.) {
                    item("No unfinished tracks", Hide)
                }
                163
            }
            super::Menu::Recent => {
                item("Continue watching…", Menu(super::Menu::Continue));
                item("Clear history", Forget);
                for (path, (name, time)) in ui.history.recent.iter().enumerate() {
                    item(
                        &format!("{}   {}", clock(*time), filename(name)),
                        Recent(path),
                    )
                }
                163
            }
            super::Menu::Sound => {
                for (name, control, active) in p.sound.choices() {
                    items.push((name, Sound(control), active));
                }
                w - 332
            }
            super::Menu::Devices => {
                for (n, label) in [
                    (1, "Mono"),
                    (2, "Stereo"),
                    (6, "5.1 matrix"),
                    (8, "7.1 matrix"),
                ] {
                    items.push((label.into(), Channels(n), p.audio.spec().channels == n));
                }
                items.push(("Default output".into(), Device(None), p.device.is_none()));
                let audio = p.audio.subsystem();
                for i in 0..audio.num_audio_playback_devices().unwrap_or(0) {
                    if let Ok(name) = audio.audio_playback_device_name(i) {
                        let active = p.device.as_ref() == Some(&name);
                        items.push((name, Device(Some(i)), active));
                    }
                }
                w - 332
            }
            super::Menu::Audio => {
                item(&format!("Crossfade    {} s    Z", p.fade), Key(K::Z));
                item("Equalizer and effects…", Menu(super::Menu::Sound));
                item("Output and channels…", Menu(super::Menu::Devices));
                let count = p.media.as_ref().map_or(0, Playback::audio_tracks);
                if count == 0 {
                    item("No audio tracks", Hide)
                }
                for i in 0..count {
                    items.push((
                        format!("Audio track {}", i + 1),
                        Audio(i),
                        i == ui.audio_index,
                    ))
                }
                w - 332
            }
            super::Menu::Style => {
                for (name, setting) in ui.sub.settings() {
                    item(&name, Style(setting))
                }
                w - 332
            }
            super::Menu::Secondary => {
                item("Off", Second(None));
                for (i, (name, _)) in ui.captions.iter().enumerate() {
                    if i != ui.caption {
                        items.push((name.clone(), Second(Some(i)), ui.sub.second == Some(i)))
                    }
                }
                w - 332
            }
            super::Menu::Find | super::Menu::Align => {
                let sync = menu == super::Menu::Align;
                let query = ui.sub.query.to_lowercase();
                item(
                    &format!(
                        "{}   {}_",
                        if sync { "Sync cue" } else { "Find" },
                        ui.sub.query
                    ),
                    Hide,
                );
                for (i, (t, _, s)) in p
                    .cues
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.2.to_lowercase().contains(&query))
                    .take(4096)
                {
                    item(
                        &format!("{}   {}", clock(*t), captions::plain(s).replace('\n', " ")),
                        if sync { Sync(i) } else { Jump(i) },
                    );
                }
                w - 332
            }
            super::Menu::Subtitles => {
                item("Appearance…", Menu(super::Menu::Style));
                item("Second track…", Menu(super::Menu::Secondary));
                item("Find text…    F4", Menu(super::Menu::Find));
                item("Sync cue to current time…", Menu(super::Menu::Align));
                item("Load subtitles…", Dialog(D::Subtitle));
                item(if p.cc { "Turn off" } else { "Turn on" }, Key(K::C));
                for (i, (name, _)) in ui.captions.iter().enumerate() {
                    items.push((name.clone(), Subtitle(i), p.cc && ui.caption == i))
                }
                w - 332
            }
            super::Menu::Chapters => {
                if let Some(m) = p.media.as_ref().filter(|m| !m.chapters.is_empty()) {
                    let n = m.chapters.partition_point(|(t, _)| *t <= p.pos);
                    for (i, (t, title)) in m.chapters.iter().enumerate() {
                        items.push((format!("{}   {}", clock(*t), title), Chapter(i), i + 1 == n))
                    }
                } else {
                    item("No chapters", Hide)
                }
                w - 332
            }
            super::Menu::Disc => {
                item("Current chapters", Menu(super::Menu::Chapters));
                for (i, (name, _, _)) in ui.disc.iter().enumerate() {
                    item(name, DiscButton(i))
                }
                for (i, path) in p
                    .list
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.extension().is_some_and(|e| e == "dvd"))
                {
                    item(&filename(path), Track(i))
                }
                w - 332
            }
            super::Menu::Video => {
                if p.list
                    .get(p.idx)
                    .is_some_and(|p| p.extension().is_some_and(|e| e == "dvd"))
                {
                    item("DVD menu…", Menu(super::Menu::Disc))
                }
                item("Chapters    J", Menu(super::Menu::Chapters));
                item("Skins…    Ctrl+K", Menu(super::Menu::Skins));
                item("Interface color…", Menu(super::Menu::Color));
                item(
                    &format!("Slideshow    {} s    I", p.loader.seconds()),
                    Key(K::I),
                );
                item(
                    if ui.compare.active() {
                        "Close comparison    F7"
                    } else {
                        "Compare video…    F7"
                    },
                    Key(K::F7),
                );
                item("Frame inspector    F10", Key(K::F10));
                item("Save frame PNG    F8", Key(K::F8));
                item("Save contact sheet    F9", Key(K::F9));
                item("Picture in picture    Y", Key(K::Y));
                item(
                    if b.c.window().is_always_on_top() {
                        "Unpin window    U"
                    } else {
                        "Always on top    U"
                    },
                    Key(K::U),
                );
                item(
                    &format!("Deinterlace    {}    D", ui.adaptive.name()),
                    Key(K::D),
                );
                ui.picture.menu(&mut items);
                w - 332
            }
            super::Menu::Skins => {
                for &skin in Skin::ALL {
                    items.push((
                        skin.name().into(),
                        SelectSkin(skin),
                        skin == ui.history.skin,
                    ));
                }
                items.push(("Interface color…".into(), Menu(super::Menu::Color), false));
                w - 332
            }
            super::Menu::Color => {
                items.push((
                    "Skin default".into(),
                    Accent(None),
                    ui.history.accent.is_none(),
                ));
                for (i, s) in ["Amber", "Mint", "Sky", "Violet", "Rose", "Lime"]
                    .iter()
                    .enumerate()
                {
                    items.push((s.to_string(), Accent(Some(i)), Some(i) == ui.history.accent))
                }
                w - 332
            }
        };
        let rows = ((h - 72) / 36) as usize;
        let page = ui.page.min(items.len().saturating_sub(rows));
        b.buttons.push((rect(0, 0, w, h), Hide));
        if menu == super::Menu::Disc
            && x >= 200
            && h >= 240
            && let Some(pic) = &ui.disc_picture
        {
            let scale =
                ((x - 24) as f64 / pic.width as f64).min((h - 84) as f64 / pic.height as f64);
            let dx = (pic.width as f64 * scale) as i32;
            let dy = (pic.height as f64 * scale) as i32;
            let left = (x - dx) / 2;
            let top = 54 + (h - 54 - dy) / 2;
            fill(b.c, rect(0, 54, x, h - 54), BG);
            let area_for = |[x0, y0, x1, y1]: [usize; 4]| {
                rect(
                    left + (x0 as f64 * scale) as i32,
                    top + (y0 as f64 * scale) as i32,
                    ((x1 - x0) as f64 * scale) as i32,
                    ((y1 - y0) as f64 * scale) as i32,
                )
            };
            let selected = pic
                .buttons
                .iter()
                .find(|bttn| area_for(bttn.1).contains_point(b.mouse))
                .map(|v| v.0);
            if surface.disc.as_ref().map(|p| p.0) != Some(ui.disc_revision) {
                surface.disc = None;
                if let Ok(mut tex) = surface.creator.create_texture_streaming(
                    PixelFormatEnum::RGB24,
                    pic.width as u32,
                    pic.height as u32,
                ) && tex
                    .update(None, &pic.composite(selected), pic.width * 3)
                    .is_ok()
                {
                    surface.disc = Some((ui.disc_revision, selected, tex));
                }
            } else if let Some((_, old, tex)) = &mut surface.disc
                && (menu_changed || *old != selected)
            {
                if tex
                    .update(None, &pic.composite(selected), pic.width * 3)
                    .is_ok()
                {
                    *old = selected;
                } else {
                    surface.disc = None;
                }
            }
            if let Some((_, _, tex)) = &surface.disc
                && b.c.copy(tex, None, rect(left, top, dx, dy)).is_ok()
            {
                for &(index, bounds) in &pic.buttons {
                    let area = area_for(bounds);
                    let hover = area.contains_point(b.mouse);
                    b.c.set_draw_color(if hover { accent } else { WHITE });
                    b.c.draw_rect(area)?;
                    if hover {
                        b.c.draw_rect(rect(
                            area.x() - 1,
                            area.y() - 1,
                            area.width() as i32 + 2,
                            area.height() as i32 + 2,
                        ))?;
                    }
                    b.buttons.push((area, DiscButton(index)));
                }
            }
        }
        fill(
            b.c,
            rect(x, 54, 318, (rows.min(items.len()) * 36 + 12) as i32),
            theme.panel,
        );
        for (i, (name, a, active)) in items.into_iter().skip(page).take(rows).enumerate() {
            b.button(rect(x + 6, 60 + i as i32 * 36, 306, 33), &name, a, active)
        }
        p.ui.page = page;
    }
    p.ui.buttons = b.buttons;
    b.c.present();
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
                    c.set_draw_color(Color::RGB(q, 255 - q, 90));
                    let _ = c.draw_rect(cell);
                }
                if mode == 2 {
                    for (list, v) in block.motion.iter().enumerate() {
                        if let Some([dx, dy]) = v {
                            let a = (l + r) / 2;
                            let z = (t + b) / 2;
                            let u = (a + scale(*dx, w, 4 * m.w)).clamp(x, x + w - 1);
                            let v = (z + scale(*dy, h, 4 * m.h)).clamp(y, y + h - 1);
                            c.set_draw_color(if list == 0 {
                                Color::RGB(58, 244, 239)
                            } else {
                                GOLD
                            });
                            let _ = c.draw_line((a, z), (u, v));
                            let _ = c.draw_point((u, v));
                        }
                    }
                }
                if cell.contains_point(p.ui.mouse) {
                    c.set_draw_color(WHITE);
                    let _ = c.draw_rect(cell);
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
