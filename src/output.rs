//! Where the sound goes: a device, or nowhere at the same pace.
use sdl2::{
    AudioSubsystem, Sdl,
    audio::{AudioQueue, AudioSpecDesired, AudioStatus},
};
use std::time::{Duration, Instant};

const RATE: i32 = 48000;

pub struct Spec {
    pub freq: i32,
    pub channels: u8,
}
pub struct Output {
    ctx: Sdl,
    line: Line,
    /// Channels to open a device with, or as many as it has speakers.
    wanted: u8,
    watch: Watch,
    /// Bytes that the line was given since it was last cleared.
    given: u64,
    /// When to look for a device again after one stopped.
    again: Option<Instant>,
    /// How often in a row a device had stopped.
    stops: u32,
    /// Since when it pauses.
    paused: Option<Instant>,
    /// The device is closed until something plays again.
    asleep: bool,
}
/// A paused device plays silence, and Windows does not sleep while one plays.
const REST: Duration = Duration::from_secs(30);
/// Notices that a device no longer takes any sound, although it reports no
/// error. The picture would wait for it for ever.
#[derive(Default)]
struct Watch {
    /// Bytes that were played so far, and since when it is that many.
    last: Option<(u64, Instant)>,
    /// The last look. Time in which nobody looked does not count.
    seen: Option<Instant>,
}
impl Watch {
    fn stuck(&mut self, played: u64, waiting: bool, now: Instant) -> bool {
        let long = |t: Instant| now.duration_since(t) > Duration::from_millis(500);
        if self.seen.replace(now).is_some_and(long) {
            self.last = None
        }
        match self.last {
            // Wireless headphones may take more than a second to start.
            Some((old, since)) if old == played && waiting => {
                now.duration_since(since) > Duration::from_secs(3)
            }
            _ => {
                self.last = Some((played, now));
                false
            }
        }
    }
}
enum Line {
    Device(AudioQueue<f32>),
    Silent(Silent),
}
/// Uses up sound like a device, so that the picture keeps its time.
struct Silent {
    channels: u8,
    /// Sample frames that waited when the clock was last read.
    waiting: f64,
    /// Since when it runs, unless it pauses.
    since: Option<Instant>,
    /// Kept open so that SDL reports a device that arrives.
    system: Option<AudioSubsystem>,
}
impl Silent {
    fn new(channels: u8, system: Option<AudioSubsystem>) -> Self {
        Self {
            channels,
            waiting: 0.,
            since: None,
            system,
        }
    }
    fn left(&self) -> f64 {
        let used = self.since.map_or(0., |t| t.elapsed().as_secs_f64());
        (self.waiting - used * RATE as f64).max(0.)
    }
    fn set(&mut self, waiting: f64, running: bool) {
        self.waiting = waiting;
        self.since = running.then(Instant::now);
    }
}
fn device(system: &AudioSubsystem, name: Option<&str>, channels: u8) -> Result<Line, String> {
    let desired = AudioSpecDesired {
        freq: Some(RATE),
        channels: Some(channels),
        samples: Some(512),
    };
    system.open_queue(name, &desired).map(Line::Device)
}
/// How many speakers a device has, if that is a number that sound is mixed for.
fn speakers(system: &AudioSubsystem, name: Option<&str>) -> u8 {
    use sdl2::sys;
    let index = name.map(|name| {
        let count = system.num_audio_playback_devices().unwrap_or(0);
        (0..count).find(|&i| {
            system
                .audio_playback_device_name(i)
                .is_ok_and(|n| n == name)
        })
    });
    // SDL fills in the description, and `system` keeps it running.
    #[allow(unsafe_code)]
    let (done, spec) = unsafe {
        let mut spec: sys::SDL_AudioSpec = std::mem::zeroed();
        let done = match index {
            Some(Some(i)) => sys::SDL_GetAudioDeviceSpec(i as i32, 0, &mut spec),
            Some(None) => -1,
            None => sys::SDL_GetDefaultAudioInfo(std::ptr::null_mut(), &mut spec, 0),
        };
        (done == 0, spec)
    };
    match spec.channels {
        n @ (6 | 8) if done => n,
        _ => 2,
    }
}
/// Stereo sound always plays, whatever a device says of itself.
fn open(system: &AudioSubsystem, name: Option<&str>, wanted: u8) -> Result<Line, String> {
    match wanted {
        0 => device(system, name, speakers(system, name)).or_else(|_| device(system, name, 2)),
        n => device(system, name, n),
    }
}
impl Output {
    /// The default device. Without one, the player stays silent.
    pub fn start(ctx: &Sdl) -> Self {
        let system = ctx.audio().ok();
        let line = system
            .as_ref()
            .and_then(|s| open(s, None, 0).ok())
            .unwrap_or_else(|| Line::Silent(Silent::new(2, system)));
        Self {
            ctx: ctx.clone(),
            line,
            wanted: 0,
            watch: Watch::default(),
            given: 0,
            again: None,
            stops: 0,
            paused: Some(Instant::now()),
            asleep: false,
        }
    }
    /// Change to a device. The current output stays if that fails.
    pub fn switch(&mut self, name: Option<&str>, wanted: u8) -> Result<(), String> {
        let system = self.system().map_or_else(|| self.ctx.audio(), Ok)?;
        let line = open(&system, name, wanted)?;
        self.wanted = wanted;
        self.pause();
        self.line = line;
        self.asleep = false;
        self.given = 0;
        self.watch = Watch::default();
        Ok(())
    }
    pub fn wanted(&self) -> u8 {
        self.wanted
    }
    /// Whether stereo sound shall come from all speakers.
    pub fn spread(&self) -> bool {
        self.wanted > 2
    }
    /// Whether the device has stopped. Only while sound is meant to play.
    pub fn stuck(&mut self) -> bool {
        let waiting = self.size();
        let played = self.given.saturating_sub(waiting as u64);
        matches!(self.line, Line::Device(_))
            && self.watch.stuck(played, waiting > 0, Instant::now())
    }
    /// Go on without sound, and look for a device a little later.
    pub fn hush(&mut self) {
        let (channels, system) = (self.spec().channels, self.system());
        self.line = Line::Silent(Silent::new(channels, system));
        self.asleep = false;
        self.given = 0;
        self.watch = Watch::default();
        // Less and less often, as every try is a short interruption.
        self.stops = (self.stops + 1).min(6);
        self.again = Some(Instant::now() + Duration::from_secs(3 << (self.stops - 1)));
    }
    /// Whether the device has paused for so long that it can be closed.
    pub fn tired(&self) -> bool {
        matches!(self.line, Line::Device(_)) && self.paused.is_some_and(|t| t.elapsed() > REST)
    }
    /// Close the device. What waits in it is lost.
    pub fn sleep(&mut self) {
        let (channels, system) = (self.spec().channels, self.system());
        self.line = Line::Silent(Silent::new(channels, system));
        self.given = 0;
        self.asleep = true
    }
    pub fn asleep(&self) -> bool {
        self.asleep
    }
    /// Whether it is time to look for a device again.
    pub fn due(&mut self) -> bool {
        let now = Instant::now();
        if self.again.is_none_or(|t| now < t) {
            return false;
        }
        self.again = None;
        self.silent()
    }
    pub fn silent(&self) -> bool {
        matches!(self.line, Line::Silent(_)) && !self.asleep
    }
    /// Whether nothing can be heard, also because the device was unplugged.
    pub fn lost(&self) -> bool {
        match &self.line {
            Line::Device(q) => q.status() == AudioStatus::Stopped,
            Line::Silent(_) => !self.asleep,
        }
    }
    pub fn system(&self) -> Option<AudioSubsystem> {
        match &self.line {
            Line::Device(q) => Some(q.subsystem().clone()),
            Line::Silent(s) => s.system.clone(),
        }
    }
    pub fn spec(&self) -> Spec {
        match &self.line {
            Line::Device(q) => Spec {
                freq: q.spec().freq,
                channels: q.spec().channels,
            },
            Line::Silent(s) => Spec {
                freq: RATE,
                channels: s.channels,
            },
        }
    }
    /// Bytes that wait to be played.
    pub fn size(&self) -> u32 {
        match &self.line {
            Line::Device(q) => q.size(),
            Line::Silent(s) => s.left().ceil() as u32 * 4 * s.channels as u32,
        }
    }
    pub fn queue_audio(&mut self, data: &[f32]) -> Result<(), String> {
        self.given += std::mem::size_of_val(data) as u64;
        match &mut self.line {
            Line::Device(q) => q.queue_audio(data),
            Line::Silent(s) => {
                let waiting = s.left() + (data.len() / s.channels as usize) as f64;
                s.set(waiting, s.since.is_some());
                Ok(())
            }
        }
    }
    pub fn pause(&mut self) {
        self.paused.get_or_insert_with(Instant::now);
        self.watch = Watch::default();
        match &mut self.line {
            Line::Device(q) => q.pause(),
            Line::Silent(s) => s.set(s.left(), false),
        }
    }
    pub fn resume(&mut self) {
        self.paused = None;
        match &mut self.line {
            Line::Device(q) => q.resume(),
            Line::Silent(s) => s.set(s.left(), true),
        }
    }
    pub fn clear(&mut self) {
        self.given = 0;
        self.watch = Watch::default();
        match &mut self.line {
            Line::Device(q) => q.clear(),
            Line::Silent(s) => s.set(0., s.since.is_some()),
        }
    }
}
#[cfg(test)]
pub fn exercise(p: &mut crate::Player, ctx: &Sdl) {
    use sdl2::hint::{Hint, set_with_priority};
    let driver = |name| assert!(set_with_priority("SDL_AUDIODRIVER", name, &Hint::Override));
    // SDL looks for a driver only once nobody uses the last one.
    p.audio.line = Line::Silent(Silent::new(2, None));
    driver("none-such");
    p.audio = Output::start(ctx);
    assert!(p.audio.silent() && p.audio.lost() && p.audio.system().is_none());
    p.revive();
    p.output(None, 2);
    assert!(p.audio.silent() && p.msg.starts_with("Could not switch output"));

    play_silently(p);
    driver("dummy");
    p.revive();
    assert!(!p.audio.silent() && !p.audio.lost());
    assert_eq!(p.pos, 0.3);
    play_on_device(p);
    recover_after_stall(p);
    reopen_after_pause(p);
}

#[test]
fn watchdog_discounts_sleep_and_idle_time() {
    // A device that no longer takes sound is noticed after a while.
    let (mut watch, start) = (Watch::default(), Instant::now());
    let at = |ms| start + Duration::from_millis(ms);
    for ms in (0..3000).step_by(100) {
        assert!(!watch.stuck(800, true, at(ms)))
    }
    assert!(watch.stuck(800, true, at(3100)));
    // The computer slept, or a menu held the program up.
    assert!(!watch.stuck(800, true, at(60000)));
    for ms in (60000..70000).step_by(100) {
        assert!(!watch.stuck(ms, true, at(ms)) && !watch.stuck(ms, false, at(ms)))
    }
}

#[test]
fn watchdog_restarts_on_progress_and_after_a_gap() {
    let mut watch = Watch::default();
    let start = Instant::now();
    let mut tick =
        |millis, played| watch.stuck(played, true, start + Duration::from_millis(millis));
    for t in (0..=3000).step_by(500) {
        assert!(!tick(t, 1));
    }
    assert!(!tick(3100, 2));
    assert!(!tick(3601, 2));
    for t in (4101..=6601).step_by(500) {
        assert!(!tick(t, 2));
    }
    assert!(tick(6602, 2));
}

#[cfg(test)]
fn play_silently(p: &mut crate::Player) {
    // One second of a tone, as a WAV file.
    let mut wave = b"RIFF\xa4\xbb\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    wave.extend(24000u32.to_le_bytes());
    wave.extend(48000u32.to_le_bytes());
    wave.extend(b"\x02\0\x10\0data\x80\xbb\0\0");
    wave.extend((0..24000i32).flat_map(|i| ((i % 100 * 100) as i16).to_le_bytes()));
    p.media = bear_player::Media::decode(&wave).map(|m| crate::Playback::new(m).unwrap());
    p.speed = 1.;
    p.repeat = false;
    p.msg.clear();
    p.seek(0.);
    p.wait_ready();
    p.playing = true;
    let start = Instant::now();
    while p.pos < 0.5 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(start.elapsed() >= Duration::from_millis(480));
    p.playing = false;
    p.tick(0.).unwrap();
    let left = p.audio.size();
    std::thread::sleep(Duration::from_millis(20));
    assert!(left > 0 && left == p.audio.size());
    p.seek(0.3);
    assert_eq!(p.audio.size(), 0);
}

#[cfg(test)]
fn play_on_device(p: &mut crate::Player) {
    // One that works is left alone.
    p.playing = true;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1100) {
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        if p.pos > 0.8 {
            p.seek(0.3)
        }
    }
    assert!(!p.audio.silent());
    p.seek(0.3);
}

#[cfg(test)]
fn recover_after_stall(p: &mut crate::Player) {
    // It stops. The picture goes on, and later the sound comes back.
    p.playing = true;
    p.tick(0.01).unwrap();
    p.unstick();
    assert!(p.audio.silent() && !p.audio.due());
    let start = Instant::now();
    while p.pos < 0.5 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    p.audio.again = Some(Instant::now());
    p.tick(0.01).unwrap();
    assert!(!p.audio.silent() && p.pos >= 0.5);
    p.playing = false;
}

#[cfg(test)]
fn reopen_after_pause(p: &mut crate::Player) {
    // A long pause closes the device, and playing opens it again.
    p.tick(0.).unwrap();
    assert!(!p.audio.tired());
    let (place, msg) = (p.pos, p.msg.clone());
    p.audio.paused = Instant::now().checked_sub(REST + Duration::from_secs(1));
    p.tick(0.).unwrap();
    assert!(p.audio.asleep() && !p.audio.silent() && !p.audio.lost() && !p.audio.tired());
    p.revive();
    assert!(p.audio.asleep() && p.pos == place && p.msg == msg);
    p.playing = true;
    let start = Instant::now();
    while p.pos < place + 0.1 {
        assert!(start.elapsed() < Duration::from_secs(5));
        p.tick(0.01).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(p.audio.line, Line::Device(_)) && p.audio.paused.is_none());
    p.playing = false;
    p.media = None;
}
