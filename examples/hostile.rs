// Play files that were damaged at random, as the player does it, and report
// what must never happen: a crash, a panic, an endless loop, too much memory
// or a picture of the wrong size. tests/hostile.py runs this.
//
//     hostile FOLDER FIRST COUNT [FILES…]
//
// Every number stands for the same damage each time. The case that ends the
// program is the last one on the standard output.
use bear_player::{Details, Media, Planes, bitmap, dvd, font::Font, text};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    io::Write,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc::RecvTimeoutError,
    },
    time::{Duration, Instant},
};

/// Counts what is in use, and ends the program where a computer would swap.
struct Meter;
static USED: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
const MOST: usize = 3 << 30;
fn count(more: usize) {
    let now = USED.fetch_add(more, Relaxed) + more;
    PEAK.fetch_max(now, Relaxed);
    if now > MOST {
        // Without allocating: the message is a literal.
        let _ = std::io::stderr().write_all(b"MEMORY\n");
        std::process::abort()
    }
}
// SAFETY: this only counts what the allocator of the system does.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        count(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        USED.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        count(n);
        USED.fetch_sub(l.size(), Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static METER: Meter = Meter;

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545f4914f6cdd1d) >> 16) as usize
    }
    fn below(&mut self, n: usize) -> usize {
        self.next() % n.max(1)
    }
}
/// Values at which counters and sizes go wrong.
const EDGES: [u64; 14] = [
    0,
    1,
    2,
    0x7f,
    0x80,
    0xff,
    0x7fff,
    0x8000,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    0x7fff_ffff_ffff_ffff,
    u64::MAX,
];

fn write_edge(d: &mut Dice, b: &mut [u8]) {
    let size = [1, 2, 4, 8, 3][d.below(5)];
    let v = EDGES[d.below(EDGES.len())];
    let bytes = if d.below(2) == 0 {
        v.to_be_bytes()[8 - size..].to_vec()
    } else {
        v.to_le_bytes()[..size].to_vec()
    };
    for (o, v) in b.iter_mut().zip(bytes) {
        *o = v
    }
}

fn change_tail(d: &mut Dice, b: &mut Vec<u8>, at: usize) {
    let n = b.len();
    if d.below(3) == 0 {
        b.truncate(at.max(n / 8))
    } else {
        let end = (at + d.below(64)).min(n);
        for v in &mut b[at..end] {
            *v = d.next() as u8
        }
    }
}

fn change(d: &mut Dice, b: &mut Vec<u8>, at: usize, other: &[u8]) {
    let n = b.len();
    match d.below(12) {
        0..3 => b[at] ^= 1 << d.below(8),
        3 => b[at] = d.next() as u8,
        4..8 => write_edge(d, &mut b[at..]),
        8 => {
            let end = (at + 1 + d.below(300)).min(n);
            b.drain(at..end);
        }
        9 => {
            let end = (at + 1 + d.below(2000)).min(n);
            let piece = b[at..end].to_vec();
            let to = d.below(n);
            for _ in 0..1 + d.below(4) {
                b.splice(to..to, piece.iter().copied());
            }
        }
        10 => {
            let from = d.below(other.len());
            let end = (from + 1 + d.below(3000)).min(other.len());
            let to = (at + end - from).min(n);
            b.splice(at..to, other[from..end].iter().copied());
        }
        _ => change_tail(d, b, at),
    }
}
fn damage(d: &mut Dice, b: &mut Vec<u8>, other: &[u8]) {
    let changes = [1, 1, 2, 3, 6, 20][d.below(6)];
    for _ in 0..changes {
        if b.is_empty() {
            return;
        }
        let n = b.len();
        // Headers decide more than data does.
        let at = match d.below(8) {
            0..3 => d.below(n.min(256)),
            3..5 => d.below(n.min(4096)),
            5 => n - 1 - d.below(n.min(4096)),
            _ => d.below(n),
        };
        change(d, b, at, other);
    }
}

/// When the case began, in milliseconds, or 0 between cases.
static START: AtomicU64 = AtomicU64::new(0);
static FAULTS: Mutex<Vec<String>> = Mutex::new(vec![]);
const PATIENCE: u64 = 20_000;

fn fault(text: String) {
    FAULTS.lock().unwrap_or_else(|e| e.into_inner()).push(text)
}
fn letters(font: &Font, text: &str) -> usize {
    for size in [13., 21., 64.] {
        for ch in text.chars() {
            let letter = font.letter(ch, size);
            if letter.1.len() != letter.0.width * letter.0.height {
                fault("SIZE of a letter".into())
            }
        }
    }
    text.len()
}
/// Repair a file, with the undamaged one as the example or without. A long
/// search is cancelled, which must work at any time.
fn mend(path: &Path, healthy: Option<&Path>) {
    let out = path.with_extension("mended.mp4");
    let cancel = Arc::new(AtomicBool::new(false));
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let flag = cancel.clone();
    let watch = std::thread::spawn(move || {
        if wait.recv_timeout(Duration::from_millis(1500)) == Err(RecvTimeoutError::Timeout) {
            flag.store(true, Relaxed)
        }
    });
    let options = bear_player::RepairOptions::automatic(cancel, &|_| ());
    let run = AssertUnwindSafe(|| bear_player::repair(path, healthy, &out, options));
    let result = std::panic::catch_unwind(run);
    drop(done);
    let _ = watch.join();
    if let Ok(Ok((file, _))) = result {
        let _ = Media::playback_track(&file, 0);
        let _ = std::fs::remove_file(file);
    }
}
/// A place for a file that needs those that lie beside it.
fn beside(folder: &Path, file: &Path) -> PathBuf {
    let folder = folder.join("disc");
    if std::fs::create_dir(&folder).is_ok() {
        for f in std::fs::read_dir(file.parent().unwrap()).unwrap().flatten() {
            let _ = std::fs::copy(f.path(), folder.join(f.file_name()));
        }
    }
    folder.join(file.file_name().unwrap())
}

fn follow(
    m: &mut Media,
    time: f64,
    start: Instant,
    mut rest: Option<std::sync::mpsc::Receiver<bear_player::Facts>>,
) -> Result<bool, String> {
    m.reach(time)?;
    let mut frame = m.timeline.frame(time, m.fps);
    let mut sample = (time * m.rate as f64) as usize;
    for turn in 0..12 {
        if turn == 6
            && let Some(rest) = rest.take()
        {
            let _ = rest.recv_timeout(Duration::from_secs(5));
        }
        // Huge pictures take their time, as some headers claim them.
        if start.elapsed() > Duration::from_secs(2) {
            return Ok(false);
        }
        let moved = m.follow(frame, sample)?;
        frame = frame.saturating_add_signed(moved);
        m.prepare(frame)?;
        for _ in 0..m.rate / 25 {
            m.sample(sample)?;
            sample += 1
        }
        frame += 1
    }
    Ok(true)
}
/// Plays a film before all of it is known, as the player does with large ones.
fn part(path: &Path) -> Result<(), String> {
    let Ok(mut m) = Media::soon(path, 0, 0) else {
        return Ok(());
    };
    let start = Instant::now();
    if !m.partly() {
        return Ok(());
    }
    m.enable_recovery();
    let mut rest = None;
    for (i, at) in [0., 0.7, 0.2, 0.95, 0.4].into_iter().enumerate() {
        if i == 3 {
            rest = m.read_rest(Arc::default())
        }
        let time = m.duration() * at;
        let wait = if i == 4 { rest.take() } else { None };
        if !follow(&mut m, time, start, wait)? {
            break;
        }
    }
    Ok(())
}

fn captions(path: &Path) -> Result<(usize, usize), String> {
    let list = bitmap::load(path).ok_or("No captions")?;
    for b in &list {
        if b.rgba().len() != b.w * b.h * 4 {
            fault(format!("SIZE of a caption of {}x{}", b.w, b.h))
        }
    }
    Ok((list.len(), 0))
}

fn disc(path: &Path) -> Result<(usize, usize), String> {
    let mut pictures = 0;
    for title in dvd::titles(path).ok_or("No disc")?.iter().take(4) {
        let _ = dvd::menu(title);
        let (_, menu) = dvd::presentation(title, 1.);
        if let Some(m) = menu
            && m.composite(None).len() != m.width * m.height * 3
        {
            fault(format!("SIZE of a menu of {}x{}", m.width, m.height))
        }
        if let Ok(mut m) = Media::playback_track(title, 0) {
            pictures += m.prepare(0).is_ok() as usize
        }
    }
    Ok((pictures, 0))
}

fn frames(m: &mut Media, duration: f64) -> Result<usize, String> {
    let mut pictures = 0;
    let (w, h) = (m.w, m.h);
    if !m.frames.is_empty() {
        m.keep_planes(bear_player::Card::Any);
        let last = m.timeline.frame(duration, m.fps);
        let mid = m.timeline.frame(duration / 2., m.fps);
        for i in (0..5).chain([mid, mid + 1, last, 0]) {
            m.prepare(i)?;
            pictures += 1;
            let k = i.saturating_sub(m.origin()).min(m.frames.len() - 1);
            let f = &m.frames[k];
            // The program gives this to the graphics card without looking.
            if f.len() != w * h * 3 && Planes::read(f, w, h).is_none() {
                fault(format!("SIZE {} for {w}x{h}", f.len()));
                break;
            }
        }
    }
    Ok(pictures)
}

fn movie(path: &Path) -> Result<(usize, usize), String> {
    let _ = part(path);
    let mut m = Media::playback_track(path, 0)?;
    let _: Details = bear_player::details(path, Some(&mut m));
    m.enable_recovery();
    for font in m.take_fonts().into_iter().filter_map(Font::from_bytes) {
        letters(&font, "Bear");
    }
    let duration = m.duration();
    let pictures = frames(&mut m, duration)?;
    let mut samples = 0;
    if !m.samples.is_empty() {
        let n = (duration * m.rate as f64) as usize;
        for start in [0, n / 2, n.saturating_sub(3000)] {
            for i in start..(start + 6000).min(n) {
                m.sample(i)?;
                samples += 1
            }
        }
    }
    Ok((pictures, samples))
}

/// Plays some of a file and returns how many pictures and samples there were.
fn play(path: &Path) -> Result<(usize, usize), String> {
    let end = text::extension(path);
    match end.as_str() {
        "ttf" | "otf" | "ttc" => {
            let font = Font::from_bytes(std::fs::read(path).unwrap()).ok_or("No font")?;
            Ok((letters(&font, "Hello, World! 123 éß @&%"), 0))
        }
        "srt" | "vtt" | "ass" | "ssa" => {
            let text = bear_player::system::read_text(path, 32 << 20)?;
            Ok((text::subtitles(&text).len(), 0))
        }
        "m3u" | "m3u8" | "pls" => {
            let text = bear_player::system::read_text(path, 16 << 20)?;
            Ok((text::parse_playlist(path, &text, true).len(), 0))
        }
        "chapters" => {
            let text = bear_player::system::read_text(path, 1 << 20)?;
            Ok((bear_player::chapters::sidecar(&text).len(), 0))
        }
        "sup" | "idx" => captions(path),
        "ifo" => disc(path),
        _ => movie(path),
    }
}

fn check_limits(time: u64, played: Option<u64>, before: usize) {
    let peak = PEAK.load(Relaxed).saturating_sub(before) >> 20;
    if time > 4000 {
        if let Some(play) = played {
            let repair = time.saturating_sub(play);
            println!("! SLOW {time} ms (play {play} ms, repair {repair} ms)")
        } else {
            println!("! SLOW {time} ms")
        }
    }
    if peak > 1000 {
        println!("! LARGE {peak} MiB")
    }
}

fn install_watchdog() -> Instant {
    // Most small films need two threads to have races.
    bear_player::decoding_threads(2);
    std::panic::set_hook(Box::new(|i| {
        let place = i
            .location()
            .map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        let text = i.to_string();
        let text = text.lines().nth(1).unwrap_or_default();
        FAULTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("PANIC {place} {text}"));
        if std::env::var_os("HOSTILE_TRACE").is_some() {
            eprintln!("{}", std::backtrace::Backtrace::force_capture())
        }
    }));
    let begin = Instant::now();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(200));
            let start = START.load(Relaxed);
            if start > 0 && begin.elapsed().as_millis() as u64 > start + PATIENCE {
                eprintln!("HANG");
                std::process::abort()
            }
        }
    });
    begin
}

struct Corpus {
    folder: PathBuf,
    files: Vec<PathBuf>,
    data: Vec<Vec<u8>>,
    begin: Instant,
}
impl Corpus {
    fn run(&self, case: u64) {
        let mut d = Dice(case.wrapping_mul(0x9e3779b97f4a7c15) | 1);
        for _ in 0..4 {
            d.next();
        }
        let i = d.below(self.files.len());
        let mut b = self.data[i].clone();
        let other = &self.data[d.below(self.data.len())];
        if case >= self.files.len() as u64 {
            damage(&mut d, &mut b, other)
        }
        let end = self.files[i]
            .extension()
            .unwrap_or_default()
            .to_string_lossy();
        let path = if matches!(&*end, "IFO" | "idx") {
            beside(&self.folder, &self.files[i])
        } else {
            self.folder.join(format!("case-{case}.{end}"))
        };
        println!("{case} {}", self.files[i].display());
        std::fs::write(&path, &b).unwrap();
        self.check(case, i, &path);
    }
    fn check(&self, case: u64, i: usize, path: &Path) {
        let before = USED.load(Relaxed);
        PEAK.store(before, Relaxed);
        let start = self.begin.elapsed().as_millis() as u64;
        START.store(start.max(1), Relaxed);
        let result = std::panic::catch_unwind(|| {
            let result = play(path);
            let played = self.begin.elapsed().as_millis() as u64 - start;
            if case % 12 == 0 && path.parent() == Some(self.folder.as_path()) {
                mend(path, (case % 24 == 0).then_some(&self.files[i]))
            }
            (result, played)
        });
        START.store(0, Relaxed);
        let time = self.begin.elapsed().as_millis() as u64 - start;
        check_limits(time, result.as_ref().ok().map(|v| v.1), before);
        for f in std::mem::take(&mut *FAULTS.lock().unwrap_or_else(|e| e.into_inner())) {
            let caught = if result.is_err() { "" } else { " (caught)" };
            println!("! {f}{caught}")
        }
        self.restore(i, path);
        // How far it came.
        match result.map(|v| v.0) {
            Ok(Ok((pictures, samples))) => println!("= {pictures} {samples}"),
            Ok(Err(e)) => println!("- {}", e.lines().next().unwrap_or_default()),
            Err(_) => (),
        }
    }
    fn restore(&self, i: usize, path: &Path) {
        if path.parent() == Some(self.folder.as_path()) {
            let _ = std::fs::remove_file(path);
        } else {
            let _ = std::fs::write(path, &self.data[i]);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("folder"));
    let first: u64 = args.next().and_then(|v| v.parse().ok()).expect("number");
    let count: u64 = args.next().and_then(|v| v.parse().ok()).expect("count");
    let files: Vec<PathBuf> = args.map(PathBuf::from).collect();
    assert!(!files.is_empty(), "files");
    let begin = install_watchdog();
    let data: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    let corpus = Corpus {
        folder,
        files,
        data,
        begin,
    };
    for case in first..first + count {
        corpus.run(case);
    }
}
