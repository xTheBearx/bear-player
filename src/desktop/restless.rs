// Uses the window like somebody in a hurry: opens menus, moves over others,
// chooses at random, loses the mouse button to another program and comes back.
// The window has to answer all the time, and the film has to go on.
use super::*;
pub(super) mod focus;
mod gestures;
mod rows;
use sdl2::{
    event::WindowEvent,
    keyboard::{Mod, Scancode},
    mouse::{MouseButton, MouseState, MouseWheelDirection},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
/// What the loop was at when it last came round.
#[derive(Clone)]
pub struct Beat {
    at: Instant,
    round: u64,
    menu: Option<Menu>,
    asking: bool,
    titles: Vec<(Rect, Menu)>,
    pip: bool,
    playing: bool,
    ready: bool,
    scanning: bool,
    scan_row: Option<Rect>,
    replace_row: Option<Rect>,
    quit_row: Option<Rect>,
    confirm_quit: Option<Rect>,
    pos: f64,
    shown: Option<usize>,
    about: String,
    /// What can be pressed. The first ones are below an open menu.
    places: Vec<Rect>,
    /// The seek bar.
    track: (i32, i32, i32),
}
static BEAT: Mutex<Option<Beat>> = Mutex::new(None);
/// The menus that were open so far, and how many file dialogs.
type Seen = (Vec<std::mem::Discriminant<Menu>>, usize, bool);
static SEEN: Mutex<Seen> = Mutex::new((vec![], 0, false));
static OVER: AtomicBool = AtomicBool::new(false);
/// The generated film and the scan preference it opened with.
static DROP: Mutex<Option<(String, bool)>> = Mutex::new(None);

fn record(menu: Option<Menu>, asking: bool) {
    let mut seen = SEEN.lock().unwrap();
    if let Some(menu) = menu.as_ref().map(std::mem::discriminant)
        && !seen.0.contains(&menu)
    {
        seen.0.push(menu)
    }
    seen.1 += usize::from(asking && !seen.2);
    seen.2 = asking;
}

pub fn beat(p: &mut Player) {
    if let Some((film, scan)) = DROP.lock().unwrap().take() {
        crate::antivirus::set(scan);
        p.ingest(vec![film.into()], true)
    }
    let mut last = BEAT.lock().unwrap();
    let round = last.as_ref().map_or(0, |b| b.round + 1);
    let asking = p.ui.asking.is_some();
    record(p.ui.menu, asking);

    *last = Some(snapshot(p, round, asking));
}

fn snapshot(p: &Player, round: u64, asking: bool) -> Beat {
    let m = p.media.as_ref();
    let scan = p.ui.buttons.iter().find(|b| matches!(b.1, Action::Scan));
    Beat {
        at: Instant::now(),
        round,
        menu: p.ui.menu,
        asking,
        titles: p.ui.titles.clone(),
        pip: p.ui.pip.is_some(),
        playing: p.playing,
        // A screenshot reopened by the random clicks has a slideshow
        // clock, but only one frame. Reopen the film before testing motion.
        ready: m.is_some_and(|m| m.source.video && !m.source.still),
        scanning: crate::antivirus::enabled(),
        scan_row: scan.map(|b| b.0),
        replace_row: rows::discard_row(p, p.ui.lib.replacing_queue()),
        quit_row: rows::quit_row(&p.ui.buttons),
        confirm_quit: rows::discard_row(p, p.ui.lib.quitting_player()),
        pos: p.pos,
        shown: m.and_then(|m| m.output.shown),
        about: status(p),
        places: p.ui.buttons.iter().map(|b| b.0).collect(),
        track: p.ui.track,
    }
}

fn status(p: &Player) -> String {
    let m = p.media.as_ref();
    format!(
        "menu {:?} scrub {} drag {:?} dial {:?} waiting {:?} busy {} \
             compare {}/{} asking {} silent {} marks {:?} speed {} msg {:?}",
        p.ui.menu,
        p.ui.scrub,
        p.ui.drag,
        p.ui.dial,
        m.map(|m| m.waiting),
        p.loader.busy(),
        p.ui.compare.active(),
        p.ui.compare.ready,
        p.ui.asking.is_some(),
        p.audio.silent(),
        p.marks,
        p.speed,
        p.msg
    )
}

fn mouse_button(window_id: u32, (x, y): (i32, i32), down: bool) -> Event {
    // SDL uses separate event variants with identical left-button fields.
    macro_rules! left {
        ($kind:ident) => {
            Event::$kind {
                timestamp: 0,
                window_id,
                which: 0,
                mouse_btn: MouseButton::Left,
                clicks: 1,
                x,
                y,
            }
        };
    }
    if down {
        left!(MouseButtonDown)
    } else {
        left!(MouseButtonUp)
    }
}

#[test]
fn click_events_share_the_window_and_mouse_position() {
    let press = mouse_button(8, (99, 24), true);
    let release = mouse_button(8, (99, 24), false);
    assert!(matches!(press, Event::MouseButtonDown { .. }));
    assert!(matches!(release, Event::MouseButtonUp { .. }));
    for event in [press, release] {
        let (Event::MouseButtonDown {
            window_id,
            x,
            y,
            mouse_btn,
            clicks,
            ..
        }
        | Event::MouseButtonUp {
            window_id,
            x,
            y,
            mouse_btn,
            clicks,
            ..
        }) = event
        else {
            unreachable!()
        };
        assert_eq!((window_id, x, y), (8, 99, 24));
        assert_eq!((mouse_btn, clicks), (MouseButton::Left, 1));
    }
}

struct Hand {
    send: sdl2::event::EventSender,
    window: u32,
    seed: u64,
    initial_scan: bool,
    mouse: (i32, i32),
    /// What was done last.
    trail: Vec<String>,
    worst: Duration,
    /// What goes wrong while it waits.
    fault: Option<String>,
}
impl Hand {
    /// Seed 3 chose Scan before playback. Exercise it on every run.
    fn toggle_scan(&mut self) {
        let Some(row) = self.look().scan_row else {
            self.fault.get_or_insert("Missing scan command".into());
            return;
        };
        let (x, y) = self.mouse;
        self.go(row.center().x, row.center().y, false);
        self.button(true);
        self.button(false);
        let initial = self.initial_scan;
        self.until("Scan did not toggle", |b| b.scanning != initial);
        self.go(x, y, false);
        self.settle()
    }
}

impl Hand {
    fn below(&mut self, n: i32) -> i32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % n as u64) as i32
    }
    fn push(&mut self, e: Event) {
        self.trail.push(format!("{e:?}"));
        self.send.push_event(e).unwrap()
    }
    fn look(&self) -> Beat {
        BEAT.lock().unwrap().clone().unwrap()
    }
    /// Let the window work, and watch whether it still does.
    fn rest(&mut self, ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            std::thread::sleep(Duration::from_millis(4));
            let pause = self.look().at.elapsed();
            self.worst = self.worst.max(pause);
            if OVER.load(Ordering::Relaxed) && self.fault.is_none() {
                self.fault = Some(format!("The player ended, {}", self.look().about))
            }
            if pause > Duration::from_millis(1500) && self.fault.is_none() {
                self.fault = Some(format!("The window stands still, {}", self.look().about))
            }
        }
    }
    /// Until the loop has seen what was pushed.
    fn settle(&mut self) {
        let round = self.look().round;
        while self.look().round < round + 3 && self.fault.is_none() {
            self.rest(4)
        }
    }
    fn until(&mut self, what: &str, done: impl Fn(&Beat) -> bool) {
        let start = Instant::now();
        while !done(&self.look()) && self.fault.is_none() {
            if start.elapsed() > Duration::from_secs(8) {
                self.fault = Some(format!("{what}, {}", self.look().about))
            }
            self.rest(10)
        }
    }
    fn go(&mut self, x: i32, y: i32, held: bool) {
        let (old, window_id) = (self.mouse, self.window);
        self.mouse = (x, y);
        self.push(Event::MouseMotion {
            timestamp: 0,
            window_id,
            which: 0,
            mousestate: MouseState::from_sdl_state(held as u32),
            x,
            y,
            xrel: x - old.0,
            yrel: y - old.1,
        })
    }
    fn button(&mut self, down: bool) {
        let ((x, y), window_id) = (self.mouse, self.window);
        // Exercise hover over Quit. Only request exit at the end of a run.
        let quit = self.look().quit_row;
        if down && quit.is_some_and(|r| r.contains_point((x, y))) {
            return;
        }
        self.push(mouse_button(window_id, (x, y), down))
    }
    fn key(&mut self, k: K) {
        self.push(Event::KeyDown {
            timestamp: 0,
            window_id: self.window,
            keycode: Some(k),
            scancode: Scancode::from_keycode(k),
            keymod: Mod::NOMOD,
            repeat: false,
        })
    }
    fn window(&mut self, win_event: WindowEvent) {
        self.push(Event::Window {
            timestamp: 0,
            window_id: self.window,
            win_event,
        })
    }
    fn known_menus(&mut self) {
        // Menus follow the mouse, but only while one is open.
        let titles = self.look().titles;
        let at = |i: usize| (titles[i].0.center().x, titles[i].0.center().y);
        let last = titles.len() - 1;
        self.go(at(1).0, at(1).1, false);
        self.settle();
        self.expect(None, "A menu opened by itself");
        self.button(true);
        self.button(false);
        for i in [1, 2, last, 0] {
            self.go(at(i).0, at(i).1, false);
            self.settle();
            self.expect(Some(titles[i].1), "The menu does not follow")
        }
        self.toggle_scan();
        self.button(true);
        self.button(false);
        self.settle();
        self.expect(None, "The menu does not close");
    }

    /// What went wrong before, each on its own.
    fn known(&mut self, film: &str) {
        self.known_menus();
        self.restore_film(film);
        // Another program takes the mouse while it holds the seek bar.
        let (left, width, top) = self.look().track;
        self.go(left + width / 3, top + 6, false);
        self.button(true);
        self.window(WindowEvent::FocusLost);
        self.back(film);
        // The dialog for a comparison takes its time.
        let old = SEEN.lock().unwrap().1;
        self.key(K::F7);
        self.settle();
        if SEEN.lock().unwrap().1 == old && self.fault.is_none() {
            self.fault = Some(format!("No dialog, {}", self.look().about))
        }
        self.back(film);
        self.until("The dialog does not end", |b| !b.asking);
        self.back(film)
    }
    fn expect(&mut self, menu: Option<Menu>, what: &str) {
        let b = self.look();
        if b.menu != menu && self.fault.is_none() {
            self.fault = Some(format!("{what}, {:?} and not {menu:?}", b.menu))
        }
    }

    fn close_menus(&mut self) {
        for _ in 0..8 {
            if self.look().menu.is_some() {
                self.key(K::Escape);
                self.settle()
            }
        }
        if self.look().menu.is_some() && self.fault.is_none() {
            self.fault = Some(format!("A menu stays open, {}", self.look().about))
        }
    }
    /// Close what is open. Then the film has to go on.
    fn back(&mut self, film: &str) {
        self.window(WindowEvent::FocusGained);
        self.go(700, 300, false);
        self.settle();
        self.settle();
        self.close_menus();
        if self.look().pip {
            self.key(K::Y);
            self.settle()
        }
        self.key(K::Backslash);
        self.restore_film(film);
        for _ in 0..3 {
            self.settle();
            if !self.look().playing {
                self.key(K::Space);
                self.settle()
            }
        }
        // It may have been at its end.
        let old = self.look();
        self.until("The film stands still", |b| {
            (b.pos - old.pos).abs() > 0.3 && b.shown.is_some() && b.shown != old.shown
        })
    }
}
fn number(name: &str, default: u64) -> u64 {
    let text = std::env::var(name).ok();
    text.map_or(default, |v| v.parse().unwrap())
}

fn stress(mut hand: Hand, film: &str, seconds: u64) {
    hand.exercise_focus(film);
    let (start, mut rounds) = (Instant::now(), 0);
    while hand.fault.is_none() && start.elapsed() < Duration::from_secs(seconds) {
        hand.trail.clear();
        for _ in 0..hand.below(60) + 5 {
            if hand.fault.is_none() {
                hand.step()
            }
        }
        if hand.fault.is_none() {
            hand.back(film)
        }
        rounds += 1
    }
    report(hand, rounds);
}

fn report(mut hand: Hand, rounds: usize) {
    if let Some(fault) = &hand.fault {
        let last = hand.trail.len().saturating_sub(12);
        println!("fault: {fault}\n{}", hand.trail[last..].join("\n"));
        // The loop may never look at an event again.
        std::process::exit(3)
    }
    hand.finish();
    let seen = SEEN.lock().unwrap();
    println!(
        "{rounds} rounds, {} menus, {} file dialogs, longest pause {:?}",
        seen.0.len(),
        seen.1,
        hand.worst
    );
}

#[test]
#[ignore = "takes minutes, see tests/restless.py"]
fn restless() {
    let film = std::env::var("BEAR_PLAY").expect("BEAR_PLAY names a film");
    let (seed, seconds) = (number("BEAR_SEED", 1), number("BEAR_SECONDS", 40));
    let (mut p, c, ctx, font) = crate::initialize().unwrap();
    p.ingest(vec![film.clone().into()], true);
    p.drain_storage().unwrap();
    let events = ctx.event().unwrap();
    let hand = Hand {
        send: events.event_sender(),
        window: c.window().id(),
        seed: seed.wrapping_mul(0x9e3779b97f4a7c15) | 1,
        initial_scan: crate::antivirus::enabled(),
        mouse: (0, 0),
        trail: vec![],
        worst: Duration::ZERO,
        fault: None,
    };
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        old(i);
        // Or the loop would go on without anybody who ends it.
        std::process::exit(4)
    }));
    let work = std::thread::spawn(move || stress(hand, &film, seconds));
    let end = run(p, c, ctx, font);
    OVER.store(true, Ordering::Relaxed);
    end.unwrap();
    work.join().unwrap()
}
