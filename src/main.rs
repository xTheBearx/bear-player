mod desktop;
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
    ui: desktop::Desktop,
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
        self.ui.adaptive.reset();
        self.ui.behind = false;
        self.audio.clear();
        self.pos = t.clamp(0., self.media.as_ref().map_or(0., Media::duration));
        self.head = self.pos
    }
    fn start(&mut self, i: usize, restore: bool) {
        self.remember();
        if self.list.is_empty() {
            return;
        }
        self.idx = i % self.list.len();
        self.seek(0.);
        self.cues.clear();
        self.ui.captions.clear();
        self.ui.audio_index = 0;
        self.msg.clear();
        self.media = None;
        let p = &self.list[self.idx];
        match Media::playback(p) {
            Ok(m) => {
                self.media = Some(m);
                self.playing = true;
                self.tracks(restore)
            }
            Err(e) => {
                self.msg = e;
                self.playing = false
            }
        }
    }
    fn prepare_video(&mut self) -> Result<(), String> {
        if let Some(m) = self.media.as_mut()
            && !m.frames.is_empty()
        {
            let i = (self.pos * m.fps) as usize;
            m.prepare(i)?;
            let raw = &m.frames[i.saturating_sub(m.origin()).min(m.frames.len() - 1)];
            self.ui.adaptive.update(
                i,
                if self.ui.weave { None } else { m.first_field },
                m.w,
                m.h,
                raw,
            );
        }
        Ok(())
    }
    fn tick(&mut self, dt: f64) -> Result<(), String> {
        self.ui.behind = false;
        if !self.playing {
            self.audio.pause();
            return Ok(());
        }
        let Some(m) = &mut self.media else {
            return Ok(());
        };
        let previous = self.pos;
        if m.samples.is_empty() {
            self.head = (self.head + dt * self.speed)
                .min(previous + (0.25 * self.speed).max(dt * self.speed));
            self.pos = self.head
        } else {
            let step = self.speed / self.audio.spec().freq as f64;
            let mut data = Vec::new();
            // Keep audio within a bounded lead when rendering falls behind.
            let horizon = if m.frames.is_empty() {
                m.duration()
            } else {
                m.duration().min(previous + 0.15 * self.speed)
            };
            for _ in self.audio.size() / 8..6144 {
                if self.head >= horizon {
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
        // When a tick spans several frame boundaries, present the oldest
        // due frame first. Immediate subsequent cycles drain the backlog.
        if !m.frames.is_empty() {
            let next = (previous * m.fps).floor() + 1.;
            if (self.pos * m.fps).floor() > next && next < m.duration() * m.fps {
                self.pos = (next + 0.001) / m.fps;
                self.ui.behind = true;
            }
        }
        if self.pos >= m.duration() {
            if self.repeat {
                self.seek(0.)
            } else {
                self.seek(0.);
                self.advance(false)
            }
        }
        Ok(())
    }
    fn key(&mut self, k: K) {
        match k {
            K::Space if self.media.is_some() => {
                self.playing = !self.playing;
                if !self.playing {
                    self.audio.pause();
                    self.remember()
                }
            }
            K::S => {
                self.playing = false;
                self.seek(0.)
            }
            K::Left => self.seek(self.pos - 5.),
            K::Right => self.seek(self.pos + 5.),
            K::N => self.advance(true),
            K::P => self.previous(),
            K::R => {
                let all = self.ui.repeat_all;
                self.ui.repeat_all = self.repeat;
                self.repeat = !self.repeat && !all
            }
            K::D => {
                self.ui.weave = !self.ui.weave;
                self.ui.adaptive.reset();
                self.msg = if self.ui.weave {
                    "Deinterlacing off"
                } else {
                    "Adaptive deinterlacing"
                }
                .into()
            }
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
    // Draw a whole line in one SDL copy. Per-pixel SDL calls made even
    // a paused playlist expensive on software renderers.
    if width <= 0 || s.is_empty() {
        return;
    }
    let height = (size * 1.6) as usize;
    let baseline = (size * 1.15) as i32;
    let mut rgba = vec![0u8; width as usize * height * 4];
    let mut pen = 0;
    for ch in s.chars().take(300) {
        let (m, mask) = font.rasterize(ch, size);
        if pen + m.width as i32 > width {
            break;
        }
        for (i, &a) in mask.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let dx = pen + m.xmin + (i % m.width) as i32;
            let dy = baseline - m.ymin - m.height as i32 + (i / m.width) as i32;
            if (0..width).contains(&dx) && (0..height as i32).contains(&dy) {
                let at = ((dy * width + dx) as usize) * 4;
                rgba[at..at + 4].copy_from_slice(&[col.r, col.g, col.b, a])
            }
        }
        pen += m.advance_width.round() as i32;
    }
    let creator = c.texture_creator();
    if let Ok(mut tex) =
        creator.create_texture_streaming(PixelFormatEnum::RGBA32, width as u32, height as u32)
    {
        tex.set_blend_mode(sdl2::render::BlendMode::Blend);
        if tex.update(None, &rgba, width as usize * 4).is_ok() {
            let _ = c.copy(
                &tex,
                None,
                Rect::new(x, y - baseline, width as u32, height as u32),
            );
        }
    }
}
fn clock(t: f64) -> String {
    let n = t as usize;
    if n >= 3600 {
        format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    } else {
        format!("{:02}:{:02}", n / 60, n % 60)
    }
}
fn main() -> Result<(), String> {
    let (p, c, ctx, font) = initialize()?;
    desktop::run(p, c, ctx, font)
}
fn initialize() -> Result<(Player, WindowCanvas, sdl2::Sdl, Font), String> {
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
    let p = Player {
        ui: Default::default(),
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
    Ok((p, c, ctx, font))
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
            ui: Default::default(),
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
        // Drain a four-frame delay without jumping over a picture.
        let mut clip = b"YUV4MPEG2 W2 H4 F25:1 It Cmono\n".to_vec();
        for _ in 0..8 {
            clip.extend_from_slice(b"FRAME\n\x10\x10\xeb\xeb\x10\x10\xeb\xeb");
        }
        p.media = Media::decode(&clip);
        p.speed = 1.;
        p.playing = true;
        p.repeat = false;
        p.seek(0.);
        p.prepare_video().unwrap();
        let pixels = |p: &Player| p.ui.adaptive.pixels(&p.media.as_ref().unwrap().frames[0])[6];
        assert_eq!(pixels(&p), 0);
        p.key(K::D);
        p.prepare_video().unwrap();
        assert_eq!(pixels(&p), 255);
        p.key(K::D);
        for n in 1..=4 {
            p.tick(if n == 1 { 0.165 } else { 0. }).unwrap();
            assert_eq!((p.pos * 25.) as usize, n);
        }
        p.seek(0.24);
        p.tick(0.).unwrap();
        assert_eq!(p.pos, 0.24);
        p.key(K::S);
        desktop::exercise(&mut p, &ctx);
    }
}
