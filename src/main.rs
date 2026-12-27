use bear_player::{Media, text::*};
use fontdue::Font;
use sdl2::{
    audio::{AudioQueue, AudioSpecDesired},
    event::Event,
    keyboard::Keycode as K,
    pixels::{Color, PixelFormatEnum},
    rect::Rect,
    render::WindowCanvas,
    video::FullscreenType,
};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
const GOLD: Color = Color::RGB(255, 184, 92);
const WHITE: Color = Color::RGB(241, 245, 251);
const GRAY: Color = Color::RGB(162, 176, 196);
const PANEL: Color = Color::RGB(25, 33, 47);
const BG: Color = Color::RGB(12, 17, 26);
struct Player {
    list: Vec<PathBuf>,
    idx: usize,
    media: Option<Media>,
    cues: Vec<Cue>,
    playing: bool,
    repeat: bool,
    cc: bool,
    volume: f32,
    speed: f64,
    delay: f64,
    pos: f64,
    head: f64,
    msg: String,
    audio: AudioQueue<f32>,
}
impl Player {
    fn seek(&mut self, t: f64) {
        self.audio.clear();
        self.pos = t.clamp(0., self.media.as_ref().map_or(0., Media::duration));
        self.head = self.pos
    }
    fn add(&mut self, p: PathBuf) {
        match extension(&p).as_str() {
            "srt" | "vtt" | "ass" | "ssa" => {
                self.cues = fs::read_to_string(p)
                    .map(|s| subtitles(&s))
                    .unwrap_or_default();
                self.cc = true;
            }
            "m3u8" | "m3u" | "pls" => match fs::read_to_string(&p) {
                Ok(s) => self.list.extend(playlist(&p, &s)),
                Err(e) => self.msg = e.to_string(),
            },
            _ => self.list.push(p),
        }
    }
    fn load(&mut self, i: usize) {
        if self.list.is_empty() {
            return;
        }
        self.idx = i % self.list.len();
        self.seek(0.);
        self.cues.clear();
        self.msg.clear();
        self.media = None;
        let p = &self.list[self.idx];
        match Media::playback(p) {
            Ok(m) => {
                self.media = Some(m);
                self.playing = true;
                for ext in ["srt", "vtt", "ass", "ssa"] {
                    let side = p.with_extension(ext);
                    if side.is_file() {
                        self.add(side);
                        break;
                    }
                }
            }
            Err(e) => {
                self.msg = e;
                self.playing = false
            }
        }
    }
    fn tick(&mut self, dt: f64) -> Result<(), String> {
        if !self.playing {
            self.audio.pause();
            return Ok(());
        }
        let Some(m) = &mut self.media else {
            return Ok(());
        };
        if m.samples.is_empty() {
            self.pos += dt * self.speed
        } else {
            let step = self.speed / self.audio.spec().freq as f64;
            let mut data = Vec::new();
            for _ in self.audio.size() / 8..4096 {
                if self.head >= m.duration() {
                    break;
                }
                let pair = m.sample((self.head * m.rate as f64) as usize)?;
                data.extend(pair.map(|v| {
                    if v.is_finite() {
                        (v * self.volume).clamp(-1., 1.)
                    } else {
                        0.
                    }
                }));
                self.head += step
            }
            if !data.is_empty() {
                self.audio.queue_audio(&data)?
            }
            self.audio.resume();
            self.pos = (self.head - self.audio.size() as f64 / 8. * step).max(0.);
        }
        if self.pos >= m.duration() {
            if self.repeat {
                self.seek(0.)
            } else if self.idx + 1 < self.list.len() {
                self.load(self.idx + 1)
            } else {
                self.playing = false;
                self.seek(0.)
            }
        }
        Ok(())
    }
    fn key(&mut self, k: K) {
        match k {
            K::Space => self.playing = !self.playing,
            K::S => {
                self.playing = false;
                self.seek(0.)
            }
            K::Left => self.seek(self.pos - 5.),
            K::Right => self.seek(self.pos + 5.),
            K::N => self.load(self.idx + 1),
            K::P => self.load(self.idx.saturating_sub(1)),
            K::R => self.repeat = !self.repeat,
            K::C => self.cc = !self.cc,
            K::G => self.delay -= 0.1,
            K::H => self.delay += 0.1,
            K::Up | K::Down | K::M => {
                self.volume = if k == K::M {
                    if self.volume == 0. { 0.8 } else { 0. }
                } else {
                    (self.volume + if k == K::Up { 0.05 } else { -0.05 }).clamp(0., 1.)
                };
                self.seek(self.pos)
            }
            K::Minus | K::Equals => {
                self.speed =
                    (self.speed + if k == K::Minus { -0.25 } else { 0.25 }).clamp(0.25, 3.);
                self.seek(self.pos)
            }
            _ => (),
        }
    }
}
fn fill(c: &mut WindowCanvas, r: Rect, col: Color) {
    c.set_draw_color(col);
    let _ = c.fill_rect(r);
}
fn label(
    c: &mut WindowCanvas,
    font: &Font,
    s: &str,
    x: i32,
    y: i32,
    size: f32,
    col: Color,
    width: i32,
) {
    let mut x0 = x;
    for ch in s.chars().take(300) {
        let (m, mask) = font.rasterize(ch, size);
        if x0 + m.width as i32 > x + width {
            break;
        }
        for (i, a) in mask.iter().enumerate() {
            if *a > 0 {
                c.set_draw_color(Color::RGBA(col.r, col.g, col.b, *a));
                let _ = c.draw_point((
                    x0 + m.xmin + (i % m.width) as i32,
                    y - m.ymin - m.height as i32 + (i / m.width) as i32,
                ));
            }
        }
        x0 += m.advance_width.round() as i32
    }
}
fn clock(t: f64) -> String {
    format!("{:02}:{:02}", t as usize / 60, t as usize % 60)
}
fn draw(c: &mut WindowCanvas, f: &Font, p: &Player, offset: usize) -> Result<(), String> {
    let (w, h) = c.output_size()?;
    let (w, h) = (w as i32 - 268, h as i32 - 118);
    c.set_draw_color(BG);
    c.clear();
    fill(c, Rect::new(w, 0, 268, h as u32), PANEL);
    label(c, f, "BEAR  /  PLAYER", w + 20, 36, 19., GOLD, 230);
    label(
        c,
        f,
        &format!("PLAYLIST     {}", p.list.len()),
        w + 20,
        71,
        13.,
        GRAY,
        230,
    );
    for (i, path) in p
        .list
        .iter()
        .enumerate()
        .skip(offset)
        .take(((h - 88) / 34).max(0) as usize)
    {
        let y = 88 + 34 * (i - offset) as i32;
        if i == p.idx {
            fill(c, Rect::new(w + 9, y, 250, 32), Color::RGB(53, 59, 70))
        }
        label(
            c,
            f,
            &path.file_name().unwrap_or_default().to_string_lossy(),
            w + 20,
            y + 22,
            15.,
            if i == p.idx { GOLD } else { WHITE },
            225,
        )
    }
    let mut duration = 0.;
    if let Some(m) = &p.media {
        duration = m.duration();
        if m.frames.is_empty() {
            label(c, f, "NOW PLAYING", 32, h / 3 - 34, 13., GOLD, w - 60);
            label(
                c,
                f,
                &p.list[p.idx]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
                32,
                h / 3,
                26.,
                WHITE,
                w - 60,
            );
            label(
                c,
                f,
                &format!("{} Hz", m.rate),
                32,
                h / 3 + 33,
                15.,
                GRAY,
                w - 60,
            );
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
                        GOLD
                    } else {
                        GRAY
                    },
                )
            }
        } else {
            let creator = c.texture_creator();
            let mut tex = creator
                .create_texture_streaming(PixelFormatEnum::RGB24, m.w as u32, m.h as u32)
                .map_err(|e| e.to_string())?;
            tex.update(
                None,
                &m.frames[((p.pos * m.fps) as usize)
                    .saturating_sub(m.origin())
                    .min(m.frames.len() - 1)],
                m.w * 3,
            )
            .map_err(|e| e.to_string())?;
            let scale = (w as f64 / m.w as f64).min(h as f64 / m.h as f64);
            let (a, b) = ((m.w as f64 * scale) as i32, (m.h as f64 * scale) as i32);
            c.copy(
                &tex,
                None,
                Rect::new((w - a) / 2, (h - b) / 2, a as u32, b as u32),
            )?
        }
        if p.cc {
            let t = p.pos - p.delay;
            for (i, s) in p
                .cues
                .iter()
                .filter(|(a, b, _)| *a <= t && t < *b)
                .flat_map(|x| x.2.lines())
                .collect::<Vec<_>>()
                .iter()
                .rev()
                .take(5)
                .enumerate()
            {
                let y = h - 30 - i as i32 * 30;
                fill(
                    c,
                    Rect::new(12, y - 24, (w - 24) as u32, 30),
                    Color::RGBA(0, 0, 0, 190),
                );
                label(c, f, s, 24, y, 21., WHITE, w - 48)
            }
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
        label(c, f, &p.msg, 36, h / 2 + 64, 15., GOLD, w - 60)
    }
    let w = w + 268;
    fill(c, Rect::new(0, h, w as u32, 118), PANEL);
    fill(c, Rect::new(24, h + 12, (w - 48) as u32, 5), GRAY);
    if duration > 0. {
        fill(
            c,
            Rect::new(24, h + 12, ((w - 48) as f64 * p.pos / duration) as u32, 5),
            GOLD,
        )
    }
    for (i, name) in [
        "Prev",
        if p.playing { "Pause" } else { "Play" },
        "Next",
        "Stop",
        "Loop",
        "CC",
    ]
    .iter()
    .enumerate()
    {
        let x = 24 + 78 * i as i32;
        let active = i == 1 || i == 4 && p.repeat || i == 5 && p.cc;
        fill(
            c,
            Rect::new(x, h + 32, 70, 36),
            if active { GOLD } else { BG },
        );
        label(
            c,
            f,
            name,
            x + 11,
            h + 55,
            15.,
            if active { BG } else { WHITE },
            60,
        )
    }
    label(
        c,
        f,
        &format!(
            "{} / {}     {:.0}%    {:.2}x    CC {:+.1}s",
            clock(p.pos),
            clock(duration),
            p.volume * 100.,
            p.speed,
            p.delay
        ),
        505,
        h + 55,
        15.,
        WHITE,
        w - 510,
    );
    label(
        c,
        f,
        "Space  Play/Pause      Left/Right  Seek      Up/Down  Volume      -/+  Speed      G/H  Subtitle delay      F  Fullscreen",
        24,
        h + 97,
        14.,
        GRAY,
        w - 36,
    );
    c.present();
    Ok(())
}
fn main() -> Result<(), String> {
    let font = std::env::var("BEAR_FONT")
        .into_iter()
        .chain(
            [
                "C:/Windows/Fonts/segoeui.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            ]
            .map(String::from),
        )
        .find_map(|p| Font::from_bytes(fs::read(p).ok()?, Default::default()).ok())
        .ok_or("Set BEAR_FONT to a TrueType font")?;
    let ctx = sdl2::init()?;
    let mut window = ctx
        .video()?
        .window("Bear Player", 1100, 680)
        .position_centered()
        .resizable()
        .build()
        .map_err(|e| e.to_string())?;
    window
        .set_minimum_size(860, 480)
        .map_err(|e| e.to_string())?;
    let mut c = window.into_canvas().build().map_err(|e| e.to_string())?;
    c.set_blend_mode(sdl2::render::BlendMode::Blend);
    let audio = ctx.audio()?.open_queue(
        None,
        &AudioSpecDesired {
            freq: Some(48000),
            channels: Some(2),
            samples: Some(512),
        },
    )?;
    let mut p = Player {
        list: vec![],
        idx: 0,
        media: None,
        cues: vec![],
        playing: false,
        repeat: false,
        cc: true,
        volume: 0.8,
        speed: 1.,
        delay: 0.,
        pos: 0.,
        head: 0.,
        msg: String::new(),
        audio,
    };
    let mut subs = None;
    for a in std::env::args_os().skip(1) {
        let path = PathBuf::from(a);
        if matches!(extension(&path).as_str(), "vtt" | "srt" | "ass" | "ssa") {
            subs = Some(path)
        } else {
            p.add(path)
        }
    }
    p.load(0);
    if let Some(s) = subs {
        p.add(s)
    }
    let mut events = ctx.event_pump()?;
    let mut last = Instant::now();
    let mut offset = 0usize;
    loop {
        let (w, h) = c.output_size()?;
        let (w, h) = (w as i32, h as i32 - 118);
        for e in events.poll_iter() {
            match e {
                Event::Quit { .. }
                | Event::KeyDown {
                    keycode: Some(K::Escape),
                    ..
                } => return Ok(()),
                Event::DropFile { filename, .. } => {
                    let empty = p.list.is_empty();
                    p.add(filename.into());
                    if empty {
                        p.load(0)
                    }
                }
                Event::KeyDown {
                    keycode: Some(K::F),
                    ..
                } => {
                    let state = c.window().fullscreen_state();
                    c.window_mut()
                        .set_fullscreen(if state == FullscreenType::Off {
                            FullscreenType::Desktop
                        } else {
                            FullscreenType::Off
                        })?
                }
                Event::KeyDown {
                    keycode: Some(k), ..
                } => p.key(k),
                Event::MouseWheel { y, .. } => {
                    offset = offset
                        .saturating_add_signed(-(y as isize))
                        .min(p.list.len().saturating_sub(1))
                }
                Event::MouseButtonDown { x, y, .. } if y >= h && y < h + 28 => {
                    if let Some(m) = &p.media {
                        p.seek((x - 24) as f64 / (w - 48) as f64 * m.duration())
                    }
                }
                Event::MouseButtonDown { x, y, .. } if x >= 24 && y >= h + 32 && y < h + 68 => {
                    if let Some(k) =
                        [K::P, K::Space, K::N, K::S, K::R, K::C].get((x as usize - 24) / 78)
                    {
                        p.key(*k)
                    }
                }
                Event::MouseButtonDown { x, y, .. } if x >= w - 268 && y >= 88 && y < h => {
                    let i = offset + ((y - 88) / 34) as usize;
                    if i < p.list.len() {
                        p.load(i)
                    }
                }
                _ => (),
            }
        }
        let now = Instant::now();
        let result = p.tick((now - last).as_secs_f64().min(0.1)).and_then(|_| {
            if let Some(m) = p.media.as_mut() {
                if !m.frames.is_empty() {
                    m.prepare((p.pos * m.fps) as usize)?
                }
            }
            Ok(())
        });
        if let Err(e) = result {
            p.playing = false;
            p.audio.clear();
            p.media = None;
            p.msg = e
        }
        last = now;
        draw(&mut c, &font, &p, offset)?;
        std::thread::sleep(Duration::from_millis(16))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport() {
        if std::env::var("SDL_AUDIODRIVER").as_deref() != Ok("dummy") {
            return;
        }
        let ctx = sdl2::init().unwrap();
        let audio = ctx
            .audio()
            .unwrap()
            .open_queue(
                None,
                &AudioSpecDesired {
                    freq: Some(48000),
                    channels: Some(2),
                    samples: Some(512),
                },
            )
            .unwrap();
        let mut p = Player {
            list: vec![],
            idx: 0,
            media: Media::decode(b"YUV4MPEG2 W2 H1 Cmono F1:1\nFRAME\n\x10\xeb"),
            cues: vec![],
            playing: true,
            repeat: false,
            cc: true,
            volume: 0.8,
            speed: 1.,
            delay: 0.,
            pos: 0.,
            head: 0.,
            msg: String::new(),
            audio,
        };
        p.tick(0.25).unwrap();
        assert_eq!(p.pos, 0.25);
        p.key(K::Space);
        p.tick(0.25).unwrap();
        assert_eq!(p.pos, 0.25);
        p.key(K::Space);
        p.key(K::Equals);
        p.tick(0.2).unwrap();
        assert_eq!(p.pos, 0.5);
        p.key(K::R);
        p.tick(0.5).unwrap();
        assert!(p.playing);
        assert_eq!(p.pos, 0.);
        p.key(K::C);
        assert!(!p.cc);
        p.key(K::H);
        assert_eq!(p.delay, 0.1);
        p.key(K::S);
        assert!(!p.playing);
    }
}
