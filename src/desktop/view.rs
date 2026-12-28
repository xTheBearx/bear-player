use super::*;
use look::{Icon, Theme};
/// Size of ordinary text.
const TEXT: f32 = 12.;
/// Menus over the picture and their titles.
const TITLES: [(super::Menu, &str); 7] = [
    (super::Menu::Files, "File"),
    (super::Menu::View, "View"),
    (super::Menu::Play, "Playback"),
    (super::Menu::Audio, "Audio"),
    (super::Menu::Subtitles, "Captions"),
    (super::Menu::Video, "Video"),
    (super::Menu::Recent, "Recent"),
];
fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(x, y, w.max(1) as u32, h.max(1) as u32)
}
pub(super) struct Surface<'a> {
    creator: &'a sdl2::render::TextureCreator<sdl2::video::WindowContext>,
    cached: Option<(usize, usize, sdl2::render::Texture<'a>)>,
    uploaded: Option<(u64, usize)>,
    /// File and place of the last picture.
    last: Option<(std::path::PathBuf, Rect)>,
    disc: Option<(u64, Option<usize>, sdl2::render::Texture<'a>)>,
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
            last: None,
            disc: None,
            second: None,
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
    theme: Theme,
) -> Result<(), String> {
    let accent = theme.accent;
    if let Some(m) = &p.media {
        if m.frames.is_empty() && m.video {
            // Keep the picture until the one at the new position is ready.
            if let (Some((_, _, tex)), Some((path, area))) = (&surface.cached, &surface.last)
                && p.list.get(p.idx) == Some(path)
                && area.right() <= w
                && area.bottom() <= h
            {
                c.copy(tex, None, *area)?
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
            let area = Rect::new((w - a) / 2, (h - b) / 2, a as u32, b as u32);
            c.copy(&*tex, None, area)?;
            if surface
                .last
                .as_ref()
                .is_none_or(|l| l.1 != area || l.0 != p.list[p.idx])
            {
                surface.last = Some((p.list[p.idx].clone(), area))
            }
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
/// Width of a text in pixels.
fn measure(f: &Font, s: &str, px: f32) -> i32 {
    let advance = |ch| f.metrics(ch, px).advance_width.round() as i32;
    s.chars().take(300).map(advance).sum()
}
/// Break a text into lines of a limited width, between words if possible.
fn wrap(f: &Font, s: &str, px: f32, width: i32) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in s.split_inclusive(' ').take(2000) {
        let n: i32 = word
            .chars()
            .map(|ch| f.metrics(ch, px).advance_width.round() as i32)
            .sum();
        if used > 0 && used + n > width {
            lines.push(String::new());
            used = 0
        }
        for ch in word.chars() {
            let n = f.metrics(ch, px).advance_width.round() as i32;
            if used + n > width {
                lines.push(String::new());
                used = 0
            }
            lines.last_mut().unwrap().push(ch);
            used += n
        }
    }
    lines
}
struct Bar<'a> {
    c: &'a mut WindowCanvas,
    f: &'a Font,
    buttons: Vec<(Rect, Action)>,
    mouse: (i32, i32),
    theme: Theme,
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
        let theme = self.theme;
        theme.button(self.c, r, active, r.contains_point(self.mouse));
        let fg = if active { theme.on_chip } else { theme.ink };
        let width = r.width() as i32;
        let n = measure(self.f, s, TEXT);
        let inset = if width > 160 && n < width - 24 {
            10
        } else {
            ((width - n) / 2).max(5)
        };
        let y = r.center().y + 4;
        label(
            self.c,
            self.f,
            s,
            r.x() + inset,
            y,
            TEXT,
            fg,
            width - inset - 4,
        );
        self.buttons.push((r, a))
    }
    /// A tab with a line under the chosen one. Returns its width.
    fn tab(&mut self, x: i32, y: i32, icon: Icon, s: &str, a: Action, active: bool) -> i32 {
        let theme = self.theme;
        let r = rect(x, y, measure(self.f, s, TEXT) + 40, 27);
        if active || r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        if active {
            fill(
                self.c,
                rect(x, r.bottom() - 2, r.width() as i32, 2),
                theme.accent,
            )
        }
        let color = if active { theme.ink } else { theme.muted };
        theme.icon(self.c, icon, x + 17, y + 13, color);
        label(
            self.c,
            self.f,
            s,
            x + 31,
            y + 18,
            TEXT,
            color,
            r.width() as i32 - 31,
        );
        self.buttons.push((r, a));
        r.width() as i32
    }
    /// A button without a frame until the mouse is over it.
    fn flat(&mut self, r: Rect, icon: Icon, a: Action, active: bool) {
        let theme = self.theme;
        if active {
            fill(self.c, r, theme.chip)
        } else if r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        let color = if active { theme.on_chip } else { theme.ink };
        theme.icon(self.c, icon, r.center().x, r.center().y, color);
        self.buttons.push((r, a))
    }
    /// One line of a menu. Long gaps separate a value or key from the name.
    fn entry(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let theme = self.theme;
        if r.contains_point(self.mouse) {
            fill(self.c, r, theme.selection)
        }
        if active {
            for i in 0..3 {
                look::line(
                    self.c,
                    (r.x() + 9 + i, r.center().y + i),
                    (r.x() + 9 + i, r.center().y + 1 + i),
                    theme.accent,
                )
            }
            for i in 0..6 {
                look::line(
                    self.c,
                    (r.x() + 12 + i, r.center().y + 2 - i),
                    (r.x() + 12 + i, r.center().y + 3 - i),
                    theme.accent,
                )
            }
        }
        let width = r.width() as i32;
        let y = r.center().y + 4;
        let (name, more) = s.split_once("    ").unwrap_or((s, ""));
        let more = more.trim();
        let n = measure(self.f, more, TEXT).min(width / 2);
        label(
            self.c,
            self.f,
            name.trim(),
            r.x() + 26,
            y,
            TEXT,
            theme.ink,
            width - 40 - n,
        );
        label(
            self.c,
            self.f,
            more,
            r.right() - n - 12,
            y,
            TEXT,
            theme.muted,
            n + 4,
        );
        self.buttons.push((r, a))
    }
    /// What the current file is, in the side panel.
    fn details(&mut self, x: i32, y: i32, w: i32, h: i32, p: &Player) -> usize {
        let theme = self.theme;
        let Some(d) = p.loader.details() else {
            let text = if p.loader.busy() {
                "Reading…"
            } else {
                "No file is open"
            };
            label(
                self.c,
                self.f,
                text,
                x + 14,
                y + 22,
                TEXT,
                theme.muted,
                w - 28,
            );
            return 0;
        };
        self.button(rect(x + w - 82, y + 5, 70, 24), "Copy", Action::Copy, false);
        const NAME: i32 = 110;
        let mut lines: Vec<(bool, &str, String)> = vec![];
        for s in &d.sections {
            if !lines.is_empty() {
                lines.push((false, "", String::new()))
            }
            lines.push((true, "", s.title.to_uppercase()));
            for (name, value) in &s.rows {
                let mut name = name.as_str();
                for part in wrap(self.f, value, TEXT, w - NAME - 30) {
                    lines.push((false, name, part));
                    name = ""
                }
            }
        }
        let title = d.get("File", "Name").unwrap_or("File details");
        label(
            self.c,
            self.f,
            title,
            x + 14,
            y + 21,
            TEXT,
            theme.name,
            w - 104,
        );
        look::line(self.c, (x, y + 34), (x + w, y + 34), theme.edge);
        let (y, h) = (y + 34, h - 34);
        let rows = ((h - 10) / 18).max(1) as usize;
        let scroll = p.ui.scroll.min(lines.len().saturating_sub(rows));
        for (i, (head, name, value)) in lines.iter().skip(scroll).take(rows).enumerate() {
            let y = y + 18 + i as i32 * 18;
            if *head {
                label(self.c, self.f, value, x + 14, y, 11., theme.muted, w - 28);
                look::line(self.c, (x + 14, y + 5), (x + w - 15, y + 5), theme.edge);
                continue;
            }
            label(self.c, self.f, name, x + 14, y, TEXT, theme.muted, NAME - 6);
            label(
                self.c,
                self.f,
                value,
                x + NAME + 14,
                y,
                TEXT,
                theme.ink,
                w - NAME - 20,
            )
        }
        self.scrollbar(rect(x + w - 8, y + 2, 6, h - 4), scroll, rows, lines.len());
        scroll
    }
    fn queue(&mut self, x: i32, y: i32, width: i32, bottom: i32, p: &Player) {
        let (ui, theme) = (&p.ui, self.theme);
        self.button(
            rect(x + 10, y + 8, width - 170, 24),
            &format!("{}  {}  ▾", ui.lib.title(), p.list.len()),
            Action::Menu(Menu::Library),
            ui.menu == Some(Menu::Library),
        );
        self.button(
            rect(x + width - 154, y + 8, 62, 24),
            "Add…",
            Action::Dialog(Dialog::Add),
            false,
        );
        self.button(
            rect(x + width - 86, y + 8, 74, 24),
            "Remove",
            Action::Remove,
            false,
        );
        let mut at = x + 10;
        for (i, name) in ui
            .lib
            .tabs()
            .enumerate()
            .take(((width - 100) / 95).max(0) as usize)
        {
            self.button(rect(at, y + 38, 92, 22), name, Action::Tab(Some(i)), false);
            at += 96;
        }
        self.button(rect(at, y + 38, 30, 22), "+", Action::Tab(None), false);
        self.button(
            rect(at + 34, y + 38, 30, 22),
            "…",
            Action::Menu(Menu::Tabs),
            false,
        );
        look::line(self.c, (x, y + 66), (x + width, y + 66), theme.edge);
        let rows = ((bottom - y - 68) / 24).max(0) as usize;
        let visible = p.list.iter().enumerate();
        let visible: Vec<_> = visible.filter(|(_, p)| ui.lib.accepts(p)).collect();
        for (row, &(i, path)) in visible.iter().skip(ui.offset).take(rows).enumerate() {
            let r = rect(x + 1, y + 67 + 24 * row as i32, width - 1, 24);
            let active = i == p.idx;
            if active {
                fill(self.c, r, theme.selection)
            } else if r.contains_point(ui.mouse) {
                fill(self.c, r, theme.hover)
            }
            if ui.hover == Some(i) {
                fill(self.c, rect(r.x(), r.y(), width - 1, 2), theme.accent)
            }
            let base = r.y() + 16;
            label(
                self.c,
                self.f,
                &format!("{}", i + 1),
                x + 12,
                base,
                11.,
                theme.muted,
                32,
            );
            let name = match library::episode(path) {
                Some((s, e)) => format!("S{s:02}E{e:02}  {}", filename(path)),
                None => filename(path),
            };
            label(
                self.c,
                self.f,
                &name,
                x + 42,
                base,
                TEXT,
                theme.ink,
                width - 56,
            );
            self.buttons.push((r, Action::Track(i)))
        }
        let bar = rect(x + width - 7, y + 69, 5, bottom - y - 71);
        self.scrollbar(bar, ui.offset, rows, visible.len())
    }
    fn scrollbar(&mut self, r: Rect, first: usize, shown: usize, all: usize) {
        if all <= shown {
            return;
        }
        let h = r.height() as i32;
        let size = (h * shown as i32 / all as i32).max(16);
        let top = (h - size) * first as i32 / (all - shown) as i32;
        fill(
            self.c,
            rect(r.x(), r.y() + top, r.width() as i32, size),
            self.theme.edge,
        )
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
    let theme = ui.history.look.theme(ui.history.accent);
    let accent = theme.accent;
    let hidden = ui.hidden;
    let top = if hidden { 0 } else { 56 };
    let bottom = if hidden { h } else { h - 112 };
    let show = !hidden && (!ui.collapsed || ui.facts);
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
    stage(surface, c, f, p, w - side, vh, theme)?;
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
    fill(b.c, rect(0, 0, w, 56), theme.chrome);
    look::line(b.c, (0, 27), (w, 27), theme.edge);
    look::line(b.c, (0, 55), (w, 55), theme.edge);
    let mut x = 4;
    let mut places = vec![];
    for (menu, name) in TITLES {
        let r = rect(x, 1, measure(f, name, TEXT) + 18, 26);
        places.push((menu, x));
        if ui.menu == Some(menu) {
            fill(b.c, r, theme.selection)
        } else if r.contains_point(ui.mouse) {
            fill(b.c, r, theme.hover)
        }
        label(b.c, f, name, x + 9, 18, TEXT, theme.ink, r.width() as i32);
        x += r.width() as i32;
        b.buttons.push((r, Action::Menu(menu)))
    }
    if let Some(path) = p.list.get(p.idx) {
        let name = filename(path);
        let n = measure(f, &name, TEXT).min(w - x - 40);
        label(b.c, f, &name, w - n - 12, 18, TEXT, theme.name, n + 4)
    }
    let mut x = 0;
    for (icon, name, a, active) in [
        (
            Icon::Split,
            "Split",
            Action::View(Layout::Split),
            ui.layout == Layout::Split,
        ),
        (
            Icon::Cinema,
            "Cinema",
            Action::View(Layout::Cinema),
            ui.layout == Layout::Cinema,
        ),
        (
            Icon::Compact,
            "Compact",
            Action::View(Layout::Compact),
            ui.layout == Layout::Compact,
        ),
    ] {
        x += b.tab(x, 28, icon, name, a, active);
        look::line(b.c, (x, 28), (x, 54), theme.edge);
        x += 1
    }
    let n = measure(f, "Details", TEXT) + 40;
    b.tab(
        w - n,
        28,
        Icon::Details,
        "Details",
        Action::Details,
        ui.facts,
    );
    let n = n + measure(f, "Queue", TEXT) + 40;
    let queue = show && !ui.facts;
    b.tab(w - n, 28, Icon::Queue, "Queue", Action::ToggleQueue, queue);
    let mut scroll = ui.scroll;
    if show {
        let (x, y, width) = if compact {
            (0, top + vh, w)
        } else {
            (w - 300, top, 300)
        };
        fill(b.c, rect(x, y, width, bottom - y), theme.panel);
        if compact {
            look::line(b.c, (x, y), (x + width, y), theme.edge)
        } else {
            look::line(b.c, (x, y), (x, bottom), theme.edge)
        }
        if ui.facts {
            scroll = b.details(x, y, width, bottom - y, p)
        } else {
            b.queue(x, y, width, bottom, p)
        }
    }
    fill(b.c, rect(0, bottom, w, 112), theme.chrome);
    look::line(b.c, (0, bottom), (w, bottom), theme.edge);
    look::line(b.c, (0, bottom + 84), (w, bottom + 84), theme.edge);
    let duration = p.media.as_ref().map_or(0., Playback::duration);
    let progress = if duration > 0. {
        (p.pos / duration).clamp(0., 1.)
    } else {
        0.
    };
    let place = |t: f64| 20 + ((w - 40) as f64 * (t / duration).clamp(0., 1.)) as i32;
    let x = ((w - 40) as f64 * progress) as i32;
    fill(b.c, rect(20, bottom + 14, w - 40, 3), theme.outline);
    if x > 0 {
        fill(b.c, rect(20, bottom + 14, x, 3), accent)
    }
    if duration > 0.
        && let Some(m) = &p.media
    {
        // Parts of the file that are not there.
        for &(a, z) in &m.missing {
            let (a, z) = (place(a), place(z).max(place(a) + 2));
            fill(b.c, rect(a, bottom + 11, z - a, 9), theme.chrome);
            for x in (a..z).step_by(4) {
                fill(b.c, rect(x, bottom + 12, 2.min(z - x), 7), theme.warn)
            }
        }
        for (t, _) in &m.chapters {
            fill(b.c, rect(place(*t) - 1, bottom + 10, 2, 11), theme.muted)
        }
        for t in p.marks.into_iter().flatten() {
            fill(b.c, rect(place(t) - 1, bottom + 7, 3, 17), theme.ink)
        }
    }
    theme.thumb(b.c, 20 + x, bottom + 15, 6);
    b.buttons.push((rect(12, bottom, w - 24, 28), Action::Seek));
    let mut x = 14;
    let play = if p.playing { Icon::Pause } else { Icon::Play };
    for (icon, key, active) in [
        (Icon::Previous, K::P, false),
        (play, K::Space, false),
        (Icon::Next, K::N, false),
        (Icon::Stop, K::S, false),
        (Icon::Shuffle, K::X, ui.shuffle),
        (Icon::Repeat, K::R, p.repeat || ui.repeat_all),
    ] {
        let size = if key == K::Space { 40 } else { 32 };
        if key == K::X {
            look::line(b.c, (x + 5, bottom + 42), (x + 5, bottom + 66), theme.edge);
            x += 12
        }
        let r = rect(x, bottom + 54 - size / 2, size, size);
        b.flat(r, icon, Action::Key(key), active);
        if key == K::R && p.repeat {
            label(b.c, f, "1", x + 25, bottom + 66, 10., theme.on_chip, 8)
        }
        x += size + 2
    }
    let captions = p.cc && !p.cues.is_empty();
    let r = rect(x, bottom + 38, 32, 32);
    if captions {
        fill(b.c, r, theme.chip)
    } else if r.contains_point(ui.mouse) {
        fill(b.c, r, theme.hover)
    }
    let color = if captions { theme.on_chip } else { theme.ink };
    label(b.c, f, "CC", x + 8, bottom + 58, TEXT, color, 24);
    b.buttons.push((r, Action::Key(K::C)));
    x += 44;
    let time = format!(
        "{} / {}",
        clock(p.pos),
        if p.media.as_ref().is_some_and(|m| m.live) {
            "LIVE".to_string()
        } else {
            clock(duration)
        }
    );
    label(b.c, f, &time, x, bottom + 59, 14., theme.ink, w - 200 - x);
    let r = rect(w - 46, bottom + 38, 32, 32);
    b.flat(r, Icon::Full, Action::Key(K::F), false);
    let icon = if p.volume == 0. {
        Icon::Muted
    } else {
        Icon::Volume
    };
    b.flat(
        rect(w - 190, bottom + 38, 32, 32),
        icon,
        Action::Key(K::M),
        false,
    );
    fill(b.c, rect(w - 152, bottom + 53, 92, 3), theme.outline);
    let level = (92. * p.volume) as i32;
    if level > 0 {
        fill(b.c, rect(w - 152, bottom + 53, level, 3), accent)
    }
    theme.thumb(b.c, w - 152 + level, bottom + 54, 5);
    b.buttons
        .push((rect(w - 156, bottom + 40, 100, 28), Action::Volume));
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
    } else if let Some(notice) = p.media.as_ref().and_then(|m| m.notice.as_ref()) {
        notice.clone()
    } else if p.media.is_none() {
        "Ctrl+O opens files, Ctrl+D a folder".into()
    } else if p.playing {
        "Playing".into()
    } else {
        "Paused".into()
    };
    let mut parts = vec![];
    if let Some(d) = p.loader.details() {
        let short = |s: &String| s.split(" (").next().unwrap_or_default().to_string();
        parts.extend(d.summary.iter().map(short))
    }
    if p.media.as_ref().is_some_and(|m| m.audio_tracks() > 1) {
        parts.push(format!("Track {}", ui.audio_index + 1))
    }
    if p.delay.abs() > 0.01 {
        parts.push(format!("Captions {:+.1} s", p.delay))
    }
    if p.speed != 1. {
        parts.push(format!("{:.2}×", p.speed))
    }
    let mut end = w - 8;
    for part in parts.iter().rev().filter(|_| !p.diagnostics) {
        let n = measure(f, part, TEXT);
        if end - n < w / 2 {
            break;
        }
        label(
            b.c,
            f,
            part,
            end - n - 8,
            bottom + 103,
            TEXT,
            theme.muted,
            n + 4,
        );
        end -= n + 17;
        look::line(b.c, (end, bottom + 90), (end, bottom + 106), theme.edge)
    }
    let warn = !p.msg.is_empty() || p.media.as_ref().is_some_and(|m| m.notice.is_some());
    label(
        b.c,
        f,
        &status,
        14,
        bottom + 103,
        TEXT,
        if warn { theme.warn } else { theme.muted },
        end - 22,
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
        look::frame(b.c, rect(x - 4, bottom - 161, 232, 158), theme.edge);
        b.c.copy(&tex, None, rect(x, bottom - 157, 224, 126))?;
        label(
            b.c,
            f,
            &clock(tile.time),
            x + 92,
            bottom - 13,
            TEXT,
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
                for (s, d) in [
                    ("Open files…    Ctrl+O", D::Open),
                    ("Open folder…    Ctrl+D", D::Folder),
                    ("Add files…    Ctrl+A", D::Add),
                ] {
                    item(s, Dialog(d))
                }
                item(
                    "Open network address…    Ctrl+N",
                    Menu(super::Menu::Network),
                );
                item("Local media servers…", Browse(None));
                item("Reload this file    Ctrl+R", Reload);
                item("File details    Ctrl+I", Details);
                item("Open playlist…", Dialog(D::Playlist));
                item("Save playlist…    Ctrl+S", Dialog(D::Save));
                item(
                    "Playlists and bookmarks…    Ctrl+L",
                    Menu(super::Menu::Library),
                );
                item("Load subtitles…", Dialog(D::Subtitle));
                item("Clear queue", Clear);
                item("Default apps…", Menu(super::Menu::Defaults));
                item("Check for updates…", CheckUpdate);
                0
            }
            super::Menu::View => {
                for (name, v) in [
                    ("Split    1", Layout::Split),
                    ("Cinema    2", Layout::Cinema),
                    ("Compact    3", Layout::Compact),
                ] {
                    items.push((name.into(), View(v), ui.layout == v))
                }
                items.push(("Queue    Q".into(), ToggleQueue, show && !ui.facts));
                items.push(("File details    Ctrl+I".into(), Details, ui.facts));
                for v in Look::ALL {
                    items.push((
                        format!("{} colours", v.name()),
                        SelectLook(v),
                        v == ui.history.look,
                    ))
                }
                items.push(("Accent colour…".into(), Menu(super::Menu::Color), false));
                items.push(("Full screen    F".into(), Key(K::F), false));
                items.push((
                    "Picture in picture    Y".into(),
                    Key(K::Y),
                    ui.pip.is_some(),
                ));
                let top = b.c.window().is_always_on_top();
                items.push(("Always on top    U".into(), Key(K::U), top));
                items.push((
                    "Playback statistics    F3".into(),
                    Key(K::F3),
                    p.diagnostics,
                ));
                0
            }
            super::Menu::Play => {
                item(
                    if p.playing {
                        "Pause    Space"
                    } else {
                        "Play    Space"
                    },
                    Key(K::Space),
                );
                item("Stop    S", Key(K::S));
                item("Next    N", Key(K::N));
                item("Previous    P", Key(K::P));
                item("Chapters…    J", Menu(super::Menu::Chapters));
                item("Next picture    .", Key(K::Period));
                item("Previous picture    ,", Key(K::Comma));
                item("Faster    =", Key(K::Equals));
                item("Slower    -", Key(K::Minus));
                item("Loop from here    [", Key(K::LeftBracket));
                item("Loop until here    ]", Key(K::RightBracket));
                item("Clear loop    \\", Key(K::Backslash));
                items.push(("Shuffle    X".into(), Key(K::X), ui.shuffle));
                let repeat = if p.repeat {
                    "one"
                } else if ui.repeat_all {
                    "all"
                } else {
                    "off"
                };
                items.push((
                    format!("Repeat    {repeat}    R"),
                    Key(K::R),
                    p.repeat || ui.repeat_all,
                ));
                items.push(("Skip missing parts".into(), SkipMissing, ui.history.skip));
                0
            }
            super::Menu::Continue => {
                for (i, (path, time)) in ui.history.recent.iter().enumerate().filter(|v| v.1.1 > 0.)
                {
                    item(
                        &format!("{}    {}", filename(path), clock(*time)),
                        Recent(i),
                    );
                }
                if !ui.history.recent.iter().any(|v| v.1 > 0.) {
                    item("No unfinished tracks", Hide)
                }
                163
            }
            super::Menu::Recent => {
                let keep = ui.history.keep;
                items.push((
                    "Remember recently played files".into(),
                    Remember(!keep),
                    keep,
                ));
                if keep {
                    for (i, (name, time)) in ui.history.recent.iter().enumerate() {
                        items.push((
                            format!("{}    {}", filename(name), clock(*time)),
                            Recent(i),
                            false,
                        ))
                    }
                    items.push((
                        "Continue watching…".into(),
                        Menu(super::Menu::Continue),
                        false,
                    ));
                    items.push(("Clear the list".into(), Forget, false))
                } else {
                    items.push(("No list is kept while this is off".into(), Hide, false));
                    if ui.history.leftover {
                        items.push((
                            "Delete the list of an earlier version".into(),
                            Forget,
                            false,
                        ))
                    }
                }
                0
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
                item(
                    &format!("Deinterlace    {}    D", ui.adaptive.name()),
                    Key(K::D),
                );
                ui.picture.menu(&mut items);
                w - 332
            }
            super::Menu::Color => {
                items.push(("Blue".into(), Accent(None), ui.history.accent.is_none()));
                for (i, s) in ["Amber", "Mint", "Sky", "Violet", "Rose", "Lime"]
                    .iter()
                    .enumerate()
                {
                    items.push((s.to_string(), Accent(Some(i)), Some(i) == ui.history.accent))
                }
                w - 332
            }
        };
        use super::Menu as M;
        let home = match menu {
            M::Disc => M::Disc,
            M::Network | M::Servers | M::Updates | M::Files => M::Files,
            M::View | M::Color => M::View,
            M::Chapters | M::Play => M::Play,
            M::Audio | M::Sound | M::Devices => M::Audio,
            M::Subtitles | M::Style | M::Secondary | M::Find | M::Align => M::Subtitles,
            M::Video => M::Video,
            M::Recent | M::Continue => M::Recent,
            _ => M::Library,
        };
        let home = places.iter().find(|p| p.0 == home).map(|p| p.1);
        let (x, y) = match home {
            Some(x) => (x.min(w - 326), 28),
            None if menu == M::Disc => (x, 54),
            None => (w - 326, 90),
        };
        let rows = ((h - y - 14) / 26).max(1) as usize;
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
        let area = rect(x, y, 318, (rows.min(items.len()) * 26 + 8) as i32);
        fill(b.c, area, theme.panel);
        look::frame(b.c, area, theme.outline);
        let all = items.len();
        for (i, (name, a, active)) in items.into_iter().skip(page).take(rows).enumerate() {
            let y = y + 4 + i as i32 * 26;
            b.entry(rect(x + 1, y, 316, 26), &name, a, active)
        }
        let bar = rect(x + 311, y + 4, 5, area.height() as i32 - 8);
        b.scrollbar(bar, page, rows, all);
        p.ui.page = page;
    }
    p.ui.scroll = scroll;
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
