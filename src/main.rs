#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#![deny(unsafe_code)]

mod antivirus;
mod desktop;
mod dsp;
mod engine;
mod isolation;
mod output;
mod transition;
use bear_player::font::Font;
use bear_player::{Card, Media, text::*};
use engine::Playback;
use sdl2::{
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
const BG: Color = Color::RGB(14, 14, 14);
const QUEUE_FRAMES: u32 = 6144;
/// Half as loud again as the file.
const LOUDEST: f32 = 1.5;
struct Player {
    ui: desktop::Desktop,
    list: Vec<PathBuf>,
    idx: usize,
    media: Option<Playback>,
    loader: engine::Loader,
    diagnostics: bool,
    cues: Vec<Cue>,
    playing: bool,
    stopped: bool,
    repeat: bool,
    marks: [Option<f64>; 2],
    cc: bool,
    volume: f32,
    speed: f64,
    delay: f64,
    pos: f64,
    head: f64,
    msg: String,
    audio: output::Output,
    next: transition::Next,
    fade: u8,
    sound: dsp::Sound,
    boost: dsp::Boost,
    stretch: dsp::Stretch,
    device: Option<String>,
}
impl Player {
    fn queued(&self) -> u32 {
        self.audio.size() / (4 * self.audio.spec().channels as u32)
    }
    fn output(&mut self, device: Option<String>, wanted: u8) {
        match self.audio.switch(device.as_deref(), wanted) {
            Ok(()) => {
                self.device = device;
                self.seek(self.pos);
                self.msg = format!("Output · {} channels", self.audio.spec().channels);
            }
            Err(e) => self.msg = format!("Could not switch output · {e}"),
        }
    }
    /// Take a device that has just arrived if nothing can be heard so far.
    fn revive(&mut self) {
        if self.audio.lost() && self.connect() {
            self.seek_quietly()
        }
    }
    /// Open the chosen device, or the default one.
    fn connect(&mut self) -> bool {
        let channels = self.audio.wanted();
        self.audio.switch(self.device.as_deref(), channels).is_ok()
            || self.device.take().is_some() && self.audio.switch(None, channels).is_ok()
    }
    /// Take up the sound again from the same place.
    fn seek_quietly(&mut self) {
        let msg = std::mem::take(&mut self.msg);
        self.seek(self.pos);
        self.msg = msg;
    }
    /// The picture follows the sound. When the device stops taking any, go on
    /// without it.
    fn unstick(&mut self) {
        self.audio.hush();
        self.seek(self.pos);
        self.msg = "The sound device stopped".into()
    }
    /// Let the time go on. Whatever fails, the program goes on as well.
    fn go_on(&mut self, dt: f64) {
        if self.ui.rescue.opening {
            self.poll_open();
            if self.loader.busy() {
                return;
            }
            self.ui.rescue.opening = false
        }
        let result = if self.ui.scrub {
            self.audio.pause();
            Ok(())
        } else {
            self.tick(dt)
        };
        if let Err(e) = result.and_then(|_| self.prepare_video()) {
            self.rescue(e)
        }
    }
    /// The decoder gave up. Open the file again behind the place, further
    /// away each time, and stop only if that does not help either.
    fn rescue(&mut self, error: String) {
        self.audio.clear();
        self.audio.pause();
        let last = &mut self.ui.rescue;
        if self.pos > last.place + 10. || self.pos < last.from {
            last.tries = 0
        }
        if last.tries == 0 {
            last.from = self.pos
        }
        let place = self.pos + f64::from(1 << last.tries);
        let begun = |m: &Playback| m.shown.is_some() || self.pos > 0.;
        let useful = |m: &&Playback| !m.live && place < m.duration() && begun(m);
        let path = self.list.get(self.idx).cloned();
        if last.tries < 6
            && self.media.as_ref().filter(useful).is_some()
            && let Some(path) = path
        {
            last.tries += 1;
            last.place = place;
            last.opening = true;
            self.msg = format!("Skipped a damaged part at {}", clock(self.pos));
            self.pos = place;
            self.loader.open(path, self.ui.audio_index, false);
            return;
        }
        self.playing = false;
        self.media = None;
        self.loader.cancel();
        self.msg = error
    }
    /// Go on behind parts of the file that are missing, unless they have
    /// arrived in the meantime.
    fn pass_gaps(&mut self) {
        let pos = self.pos;
        let Some(m) = &self.media else { return };
        let end = m.duration();
        let mut gaps = m.missing.iter();
        let Some(&(from, to)) = gaps.find(|g| g.0 <= pos + 0.02 && pos < g.1 - 0.5) else {
            return;
        };
        if self.loader.busy() || self.grown() {
            return;
        }
        if self.ui.history.skip {
            self.msg = format!(
                "Skipped {} that is missing in the file",
                clock((to - from).ceil())
            );
            self.seek(to.min(end))
        }
    }
    fn stop(&mut self) {
        self.playing = false;
        self.audio.pause();
        self.loader.cancel();
        self.discard_mark();
        // A live source cannot rewind. Release it now and reconnect on Play.
        if self.media.as_ref().is_some_and(|m| m.live) {
            self.media = None;
        }
        self.seek(0.);
        self.stopped = true;
    }
    fn seek(&mut self, t: f64) {
        if self.media.as_ref().is_some_and(|m| m.live) {
            self.msg = "Live radio cannot seek".into();
            return;
        }
        self.next.cancel();
        self.sound.reset(self.audio.spec().freq as f32);
        self.stretch = Default::default();
        self.ui.adaptive.reset();
        self.ui.picture.reset_frame();
        self.ui.generation = self.ui.generation.wrapping_add(1);
        self.ui.behind = false;
        self.audio.clear();
        self.pos = t.clamp(0., self.media.as_ref().map_or(0., Playback::duration));
        if self.pos > 0. {
            self.stopped = false;
        }
        if let Some(m) = &mut self.media {
            m.delay = self.sound.delay;
            m.seek(self.pos)
        }
        self.ui.compare.seek(self.pos);
        self.head = self.pos
    }
    fn start(&mut self, i: usize, restore: bool) {
        self.remember();
        if self.list.is_empty() {
            return;
        }
        self.marks = [None; 2];
        self.ui.rescue = Default::default();
        self.ui.compare.close();
        if self.media.as_ref().is_some_and(|m| m.live) {
            self.media = None
        }
        self.idx = i % self.list.len();
        self.seek(0.);
        self.discard_mark();
        self.enter_disc();
        self.clear_preview();
        self.cues.clear();
        self.ui.captions.clear();
        self.ui.audio_index = 0;
        self.msg.clear();
        self.media = None;
        self.stopped = false;
        self.playing = true;
        self.loader.clear_details();
        self.loader.open(self.list[self.idx].clone(), 0, restore);
    }
    fn poll_open(&mut self) {
        self.learn();
        let Some((result, track, restore)) = self.loader.poll() else {
            return;
        };
        match result {
            Ok(mut media) => {
                if media.live {
                    self.marks = [None; 2];
                }
                self.sound.set_track(media.replay);
                if self.sound.delay != 0 {
                    media.delay = self.sound.delay;
                    media.seek(0.);
                }

                let switching = self.media.is_some();
                if !switching {
                    self.ui.picture.turn(media.turns, media.pixel)
                }
                self.watch_growth(&media);
                self.media = Some(media);
                if switching {
                    self.ui.audio_index = track;
                    self.seek(self.pos);
                } else {
                    self.tracks(restore);
                }
            }
            Err(e) => {
                self.msg = e;
                if self.media.is_none() {
                    self.playing = false
                }
            }
        }
    }
    #[cfg(test)]
    fn wait_ready(&mut self) {
        let start = Instant::now();
        loop {
            self.poll_open();
            if !self.loader.busy() {
                let m = self.media.as_mut().expect(&self.msg);
                if m.poll(self.pos).unwrap() {
                    self.prepare_video().unwrap();
                    return;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(15), "worker timeout");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn prepare_video(&mut self) -> Result<(), String> {
        let card = Some(self.ui.card).filter(|_| self.ui.history.card);
        self.ui.picture.card = card.is_some_and(|c| c != Card::Nothing);
        let plain = !self.ui.picture.toned() && !self.ui.compare.active();
        let card = card.filter(|_| plain);
        if let Some(m) = self.media.as_mut()
            && m.poll(self.pos)?
            && !m.frames.is_empty()
        {
            let card = card.filter(|_| !self.ui.adaptive.wanted(m.first_field));
            m.keep_planes(card.unwrap_or_default());
            m.decode_on_card(self.ui.history.decode);
            let i = m.timeline.frame(self.pos, m.fps);

            let raw = &m.frames[i.saturating_sub(m.origin()).min(m.frames.len() - 1)];
            self.ui.adaptive.update(i, m.first_field, m.w, m.h, raw);
            self.ui
                .picture
                .update(i, m.w, m.h, self.ui.adaptive.pixels(raw));
        }
        Ok(())
    }
    fn tick(&mut self, dt: f64) -> Result<(), String> {
        self.poll_open();
        self.ui.behind = false;
        match self.ui.compare.poll(self.pos) {
            Ok(false) => {
                self.audio.pause();
                return Ok(());
            }
            Err(e) => {
                self.ui.compare.close();
                self.msg = e
            }
            _ => (),
        }
        if !self.playing {
            self.audio.pause();
            if self.audio.tired() {
                self.audio.sleep();
                // What had waited in the device is gone.
                self.seek_quietly()
            }
            return Ok(());
        }
        if self.audio.asleep() && !self.connect() {
            self.audio.hush()
        }
        if self.audio.due() {
            self.revive();
            if self.audio.silent() {
                self.audio.hush()
            }
        }
        self.preload();
        self.pass_gaps();
        let queued = self.queued();
        let Some(m) = &mut self.media else {
            return Ok(());
        };
        if !m.poll(self.pos)? {
            self.audio.pause();
            return Ok(());
        }
        let previous = self.pos;
        if !m.audio {
            self.head = (self.head + dt * self.speed)
                .min(previous + (0.25 * self.speed).max(dt * self.speed));
            self.pos = self.head
        } else {
            let step = self.speed / self.audio.spec().freq as f64;
            let mut data = Vec::new();
            let channels = self.audio.spec().channels;
            let wide = channels > 2 && m.wide;
            // Keep audio within a bounded lead when rendering falls behind.
            let mut horizon = if m.frames.is_empty() {
                m.duration()
            } else {
                m.duration().min(previous + 0.15 * self.speed)
            };
            if let [Some(_), Some(b)] = self.marks {
                horizon = horizon.min(b)
            }
            for _ in queued..QUEUE_FRAMES {
                if self.head + 1e-9 >= horizon {
                    self.head = self.head.max(horizon);
                    break;
                }
                let Some(x) = self.stretch.next(
                    self.head,
                    self.speed,
                    m.rate,
                    self.audio.spec().freq as u32,
                    |i| m.channels(i, wide).map(|x| dsp::fold(x, channels)),
                ) else {
                    break;
                };
                let x = self.next.mix(
                    x,
                    wide,
                    m.duration() - self.head,
                    (self.fade as f64).min(m.duration() * 0.5),
                    step,
                );
                let x = self.sound.process(
                    dsp::Now {
                        x: x.map(|v| if v.is_finite() { v } else { 0. }),
                        wide,
                    },
                    self.audio.spec().freq as f32,
                );
                dsp::route(
                    self.boost
                        .apply(x, self.volume, self.audio.spec().freq as f32),
                    channels,
                    self.audio.spread(),
                    &mut data,
                );
                self.head += step
            }
            if !data.is_empty() {
                self.audio.queue_audio(&data)?
            }
            self.audio.resume();
            if self.audio.stuck() {
                self.unstick();
                return Ok(());
            }
            if self.head + 1e-9 >= m.duration() && self.next.ready {
                self.promote();
                return Ok(());
            }
            self.pos = (self.head
                - (self.audio.size() / (4 * self.audio.spec().channels as u32)) as f64 * step)
                .max(previous);
        }
        // When a tick spans several frame boundaries, present the oldest
        // due frame first. Immediate subsequent cycles drain the backlog.
        if !m.frames.is_empty() {
            let next = m.timeline.frame(previous, m.fps) + 1;
            let deadline = m.timeline.start(next, m.fps);
            if (m.timeline.frame(self.pos, m.fps) > next || self.pos >= m.duration())
                && deadline < m.duration()
            {
                self.pos = deadline;
                self.ui.behind = true;
            }
        }
        if let [Some(a), Some(b)] = self.marks
            && self.pos + 1e-9 >= b
        {
            self.seek(a);
            return Ok(());
        }
        if self.pos < m.duration() && self.ui.compare.active() {
            match self.ui.compare.poll(self.pos) {
                Ok(false) => {
                    self.audio.pause();
                    self.ui.behind = false;
                    return Ok(());
                }
                Err(e) => {
                    self.ui.compare.close();
                    self.msg = e
                }
                _ => (),
            }
        }
        if self.pos < m.duration() && !m.poll(self.pos)? {
            self.pos = previous;
            self.audio.pause();
            self.ui.behind = false;
            return Ok(());
        }
        if self.pos >= m.duration() {
            if m.live {
                self.stop();
                self.msg = "Radio stream ended".into();
                return Ok(());
            }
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
            K::Comma | K::Period if self.media.as_ref().is_some_and(|m| m.video) => {
                let m = self.media.as_ref().unwrap();
                let i = m.timeline.frame(self.pos, m.fps);
                let t = m.timeline.start(
                    if k == K::Comma {
                        i.saturating_sub(1)
                    } else {
                        i + 1
                    },
                    m.fps,
                );
                self.playing = false;
                self.audio.pause();
                if t < m.duration() {
                    self.seek(t);
                }
            }
            K::LeftBracket | K::RightBracket if self.media.as_ref().is_some_and(|m| m.live) => {
                self.msg = "Live streams cannot loop".into();
            }
            K::LeftBracket if self.media.is_some() => {
                self.marks = [Some(self.pos), None];
                self.msg = format!("Loop start {:.3}s", self.pos);
            }
            K::RightBracket if self.media.is_some() => {
                let a = self.marks[0].unwrap_or(0.);
                if self.pos > a + 0.001 {
                    self.marks = [Some(a), Some(self.pos)];
                    self.msg = format!("Repeat {:.3} – {:.3}s", a, self.pos);
                    self.seek(a)
                } else {
                    self.msg = "Set the end after the loop start".into()
                }
            }
            K::Backslash => {
                self.marks = [None; 2];
                self.msg = "Loop cleared".into();
            }
            K::PageUp | K::PageDown if self.media.is_some() => {
                let c = &self.media.as_ref().unwrap().chapters;
                let i = if k == K::PageUp {
                    c.partition_point(|(t, _)| *t < self.pos - 0.15)
                        .saturating_sub(1)
                } else {
                    c.partition_point(|(t, _)| *t <= self.pos + 0.001)
                };
                if let Some((t, _)) = c.get(i) {
                    self.seek(*t);
                }
            }
            K::F3 => self.diagnostics = !self.diagnostics,
            K::Space if self.stopped && self.media.is_none() && !self.list.is_empty() => {
                self.start(self.idx, false);
            }
            K::Space if self.media.is_some() || self.loader.busy() => {
                self.stopped = false;
                if !self.playing
                    && self
                        .media
                        .as_ref()
                        .is_some_and(|m| !m.live && self.pos >= m.duration())
                {
                    self.seek(0.);
                }
                self.playing = !self.playing;
                if !self.playing {
                    self.audio.pause();
                    self.remember()
                }
            }
            K::S => self.stop(),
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
                self.ui.adaptive.cycle();
                self.ui.picture.reset_frame();
                self.ui.generation = self.ui.generation.wrapping_add(1);
                self.msg = format!("Deinterlace · {}", self.ui.adaptive.name());
            }
            K::C => {
                self.keep_caption();
                self.cc = !self.cc;
            }
            K::G => self.delay -= 0.1,
            K::H => self.delay += 0.1,
            K::Up | K::Down | K::M => {
                self.volume = if k == K::M {
                    if self.volume == 0. { 0.8 } else { 0. }
                } else {
                    let volume = self.volume + if k == K::Up { 0.05 } else { -0.05 };
                    // Steps meet 0, 100 and 150 % exactly.
                    ((volume * 100.).round() / 100.).clamp(0., LOUDEST)
                }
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
    let _ = c.fill_rect(desktop::zoom::area(r));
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
    // Everything from here on is counted in pixels.
    use desktop::zoom;
    let (x, y, width, size) = (
        zoom::at(x),
        zoom::at(y),
        zoom::at(width),
        size * zoom::get(),
    );
    let height = (size * 1.6) as usize;
    let baseline = (size * 1.15) as i32;
    let mut rgba = vec![0u8; width as usize * height * 4];
    let mut pen = 0;
    for ch in s.chars().take(300) {
        let letter = font.letter(ch, size);
        let (m, mask) = &*letter;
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
        pen += zoom::advance(m);
    }
    let creator = c.texture_creator();
    if let Ok(mut tex) =
        creator.create_texture_streaming(PixelFormatEnum::RGBA32, width as u32, height as u32)
    {
        tex.set_blend_mode(sdl2::render::BlendMode::Blend);
        if upload(&mut tex, &rgba, width as usize * 4).is_ok() {
            let _ = c.copy(
                &tex,
                None,
                Rect::new(x, y - baseline, width as u32, height as u32),
            );
        }
    }
}
/// Give a whole picture to the graphics card. SDL reads as much as the size of
/// the texture says, so the data must not be shorter.
fn upload(tex: &mut sdl2::render::Texture, data: &[u8], line: usize) -> Result<(), String> {
    let q = tex.query();
    let bytes = q.width as usize * q.format.byte_size_per_pixel();
    if line < bytes || data.len() < line * q.height as usize {
        return Err("The picture does not have its size".into());
    }
    tex.update(None, data, line).map_err(|e| e.to_string())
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
    bear_player::system::harden();
    if isolation::child_requested() {
        return isolation::child();
    }
    antivirus::set(std::env::args_os().any(|s| s == "--scan"));
    let (p, c, ctx, font) = initialize()?;
    let result = desktop::run(p, c, ctx, font);
    engine::settle();
    result
}
fn initialize() -> Result<(Player, WindowCanvas, sdl2::Sdl, Font), String> {
    let font = std::env::var("BEAR_FONT")
        .into_iter()
        .chain(
            [
                "C:/Windows/Fonts/segoeui.ttf",
                "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            ]
            .map(String::from),
        )
        .find_map(|p| Font::from_bytes(fs::read(p).ok()?))
        .ok_or("Set BEAR_FONT to a TrueType font")?;
    // The click that brings the window to the front counts as well. Otherwise
    // a double click there is only a single one if another program was active.
    sdl2::hint::set("SDL_MOUSE_FOCUS_CLICKTHROUGH", "1");
    // Windows would otherwise draw the window small and stretch it.
    sdl2::hint::set("SDL_WINDOWS_DPI_AWARENESS", "permonitorv2");
    // What the desktop says about who keeps the screen on.
    sdl2::hint::set("SDL_APP_NAME", "Bear Player");
    sdl2::hint::set("SDL_SCREENSAVER_INHIBIT_ACTIVITY_NAME", "Playing a video");
    let ctx = sdl2::init()?;
    let video = ctx.video()?;
    let (w, h) = desktop::zoom::first(&video);
    let mut window = video
        .window("Bear Player", w, h)
        .position_centered()
        .resizable()
        .allow_highdpi()
        .build()
        .map_err(|e| e.to_string())?;
    // Windows takes the icon of the program file, which has more sizes.
    #[cfg(not(windows))]
    if let Some((mut rgba, n)) = desktop::icon()
        && let Ok(s) = sdl2::surface::Surface::from_data(
            &mut rgba,
            n as u32,
            n as u32,
            4 * n as u32,
            sdl2::pixels::PixelFormatEnum::RGBA32,
        )
    {
        window.set_icon(s)
    }
    let mut c = window.into_canvas().build().map_err(|e| e.to_string())?;
    c.set_blend_mode(sdl2::render::BlendMode::Blend);
    let audio = output::Output::start(&ctx);
    let p = Player {
        ui: Default::default(),
        loader: Default::default(),
        diagnostics: false,
        next: Default::default(),
        fade: 0,
        sound: Default::default(),
        boost: Default::default(),
        stretch: Default::default(),
        device: None,
        list: vec![],
        idx: 0,
        media: None,
        cues: vec![],
        playing: false,
        stopped: true,
        repeat: false,
        marks: [None; 2],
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
        let audio = output::Output::start(&ctx);
        let mut p = Player {
            ui: Default::default(),
            loader: Default::default(),
            diagnostics: false,
            next: Default::default(),
            fade: 0,
            sound: Default::default(),
            boost: Default::default(),
            stretch: Default::default(),
            device: None,
            list: vec![],
            idx: 0,
            media: Media::decode(b"YUV4MPEG2 W2 H1 Cmono F1:1\nFRAME\n\x10\xeb")
                .map(|m| Playback::new(m).unwrap()),
            cues: vec![],
            playing: true,
            stopped: false,
            repeat: false,
            marks: [None; 2],
            cc: true,
            volume: 0.8,
            speed: 1.,
            delay: 0.,
            pos: 0.,
            head: 0.,
            msg: String::new(),
            audio,
        };
        p.wait_ready();
        p.tick(0.25).unwrap();
        assert_eq!(p.pos, 0.25);
        p.key(K::Space);
        p.wait_ready();
        p.tick(0.25).unwrap();
        assert_eq!(p.pos, 0.25);
        p.key(K::Space);
        p.key(K::Equals);
        p.wait_ready();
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
        p.media = Media::decode(&clip).map(|m| Playback::new(m).unwrap());
        p.speed = 1.;
        p.playing = true;
        p.repeat = false;
        p.seek(0.);
        p.wait_ready();
        p.prepare_video().unwrap();
        let pixels = |p: &Player| p.ui.adaptive.pixels(&p.media.as_ref().unwrap().frames[0])[6];
        assert_eq!(pixels(&p), 0);
        p.key(K::D);
        p.wait_ready();
        p.prepare_video().unwrap();
        assert_eq!(pixels(&p), 255);
        p.key(K::D);
        let start = Instant::now();
        while p.media.as_ref().unwrap().buffered() < 4 {
            assert!(start.elapsed() < Duration::from_secs(5));
            p.wait_ready();
            std::thread::sleep(Duration::from_millis(1));
        }
        for n in 1..=4 {
            p.tick(if n == 1 { 0.165 } else { 0. }).unwrap();
            assert_eq!((p.pos * 25.) as usize, n);
        }
        p.key(K::Comma);
        p.wait_ready();
        assert!(!p.playing);
        assert_eq!(p.pos, 0.12);
        p.key(K::LeftBracket);
        p.key(K::Period);
        p.wait_ready();
        assert_eq!(p.pos, 0.16);
        p.key(K::RightBracket);
        p.wait_ready();
        p.key(K::Space);
        p.tick(0.041).unwrap();
        assert_eq!(p.pos, 0.12);
        p.key(K::Backslash);
        assert_eq!(p.marks, [None; 2]);
        p.seek(0.24);
        p.tick(0.).unwrap();
        assert_eq!(p.pos, 0.24);
        p.key(K::S);
        // A paused scrub to the right edge should display the last frame.
        // Play from there must restart without advancing the playlist.
        p.seek(10.);
        p.wait_ready();
        assert!(!p.playing);
        assert_eq!(p.pos, 0.32);
        p.key(K::Space);
        assert_eq!(p.pos, 0.);
        p.wait_ready();
        p.tick(0.041).unwrap();
        assert!(p.playing && p.pos > 0.);
        p.key(K::S);
        transition::exercise(&mut p);
        desktop::exercise(&mut p, &ctx);
        output::exercise(&mut p, &ctx);
        engine::exercise(&mut p);
    }
}
