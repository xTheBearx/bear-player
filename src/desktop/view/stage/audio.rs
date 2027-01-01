//! Album art, metadata and waveform for audio-only playback.
use super::*;
type Track<'a> = (&'a Player, &'a Playback);
type Bounds = (i32, i32);

pub(super) fn draw(c: &mut WindowCanvas, f: &Font, t: Track<'_>, area: Stage) {
    let (p, m) = t;
    let ((w, h), theme) = area;
    fill(c, rect(0, 0, w, h), theme.window);
    let Some(path) = p.list.get(p.idx) else {
        return;
    };
    let name = filename(path);
    if h < 210 {
        label(c, &name, ((24, h / 2), w - 48), (f, 19., theme.ink));
        return;
    }
    let left = 32 + artwork(c, m, (w, h)).unwrap_or(0);
    let width = w - left - 28;
    let y = h / 3;
    let sub = theme.muted;
    let summary = p.loader.details().map_or_else(
        || format!("{} Hz", m.source.rate),
        |d| d.summary.join("  ·  "),
    );
    label(c, "Now playing", ((left, y - 34), width), (f, 13., sub));
    label(c, &name, ((left, y), width), (f, 26., theme.ink));
    label(c, &summary, ((left, y + 33), width), (f, 14., sub));
    spectrum(c, p, m, area);
}

fn artwork(c: &mut WindowCanvas, m: &Playback, size: Bounds) -> Option<i32> {
    let (w, h) = size;
    let art = m.output.art.as_ref()?;
    let creator = c.texture_creator();
    let size = (h / 3).min(w / 3).min(220);
    let format = PixelFormatEnum::RGB24;
    let mut tex = creator
        .create_texture_streaming(format, art.w as u32, art.h as u32)
        .ok()?;
    let scale = size as f64 / art.w.max(art.h) as f64;
    upload(&mut tex, &art.data, art.w * 3).ok()?;
    let place = rect(
        24,
        h / 3 - size / 2,
        (art.w as f64 * scale) as i32,
        (art.h as f64 * scale) as i32,
    );
    c.copy(&tex, None, zoom::area(place)).ok()?;
    Some(size + 12)
}

fn spectrum(c: &mut WindowCanvas, p: &Player, m: &Playback, area: Stage) {
    let ((w, h), theme) = area;
    if p.sound.spectrum {
        let width = (w - 64) / 31;
        for (i, &v) in p.sound.bars.iter().enumerate() {
            let height = (v * h as f32 * 0.32) as i32;
            let x = 32 + i as i32 * width;
            let bar = rect(x, h * 4 / 5 - height, width - 3, height);
            fill(c, bar, theme.accent);
        }
        return;
    }
    for i in 0..(w - 64) / 5 {
        let n = i as usize * 5 * m.output.samples.len() / (w - 64) as usize;
        let amplitude = m.output.samples[n..]
            .iter()
            .take(128)
            .map(|x| x[0].abs())
            .fold(0., f32::max)
            .min(1.);
        let a = (amplitude * 55.) as i32;
        let bar = rect(32 + 5 * i, h * 3 / 5 - a, 3, 2 * a + 2);
        let past = (n + m.origin()) as f64 / m.source.rate as f64 <= p.pos;
        fill(c, bar, if past { theme.accent } else { theme.faint })
    }
}
