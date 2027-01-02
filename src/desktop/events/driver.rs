//! Pace the SDL loop and recover the active surface after display resets.

use super::*;
use WindowCanvas as Canvas;
use sdl2::keyboard::TextInputUtil;
use sdl2::{EventPump, Sdl, VideoSubsystem};
use sdl2::{render::TextureCreator, video::WindowContext};

#[cfg(test)]
mod redraw_tests;

type Creator = TextureCreator<WindowContext>;
type Next = Result<bool, String>;
type Draw = Result<(), String>;
type Batch = Vec<Event>;

pub(super) struct Driver<'a> {
    wake: crate::wake::Registration,
    #[cfg(windows)]
    timer: Option<modal::Timer>,
    ctx: Sdl,
    events: EventPump,
    video: VideoSubsystem,
    input: TextInputUtil,
    timing: Timing,
    creator: &'a Creator,
    surface: view::Surface<'a>,
    reader: access::Bridge,
    controls: integration::Controls,
    awake: awake::Awake,
    drawn: bool,
    #[cfg(test)]
    presentations: usize,
    redraw: redraw::Redraw,
}

impl<'a> Driver<'a> {
    pub fn new(
        ctx: Sdl,
        creator: &'a Creator,
        private: bool,
        c: &mut Canvas,
    ) -> Result<Self, String> {
        let video = ctx.video()?;
        Ok(Self {
            events: ctx.event_pump()?,
            wake: crate::wake::Registration::start(&ctx)?,
            ctx,
            #[cfg(windows)]
            timer: None,
            input: video.text_input(),
            video,
            timing: Timing::new(Instant::now()),
            creator,
            surface: view::Surface::new(creator),
            reader: access::Bridge::new(c),
            controls: integration::Controls::start(private),
            awake: awake::Awake::default(),
            drawn: false,
            #[cfg(test)]
            presentations: 0,
            redraw: redraw::Redraw::default(),
        })
    }

    pub fn step(&mut self, p: &mut Player, c: &mut Canvas, f: &Font) -> Next {
        self.wake.begin();
        let cycle = Instant::now();
        #[cfg(test)]
        restless::beat(p);
        p.ui.health.pulse("background tasks");
        if !self.controls.tick(p, c) && p.confirm_exit(false) {
            return Ok(false);
        }
        if !poll(p, c) {
            return Ok(false);
        }
        // poll also publishes saved Preferences. Never apply a preview.
        #[cfg(windows)]
        p.ui.sync_title_bar(c.window());
        let typing = mode(p, c, &self.input);
        p.remember_layout(c);
        p.update_menu(cycle);
        self.advance(p);
        self.paint_if_due(p, c, f)?;
        self.awake.update(p.need(), &self.video);
        self.controls.publish(p, c);
        let wait = self.wait(p);
        let events = self.poll_sdl(p, c, f, wait);
        if !p.playing {
            // A resume event must not charge time spent paused to the video.
            self.timing.last = Instant::now();
        }
        self.pump(p, c, events, typing)
    }

    fn paint_if_due(&mut self, p: &mut Player, c: &mut Canvas, f: &Font) -> Draw {
        self.reader.begin(p);
        if p.ui.feedback.expired() {
            view::feedback::tick(p);
            self.redraw.invalidate();
        }
        if crate::wake::take_invalid() {
            self.redraw.invalidate();
        }
        let interactive = self.timing.activity.elapsed()
            < look::tokens::DELAY + look::tokens::SLIDE
            || p.ui.scrub
            || p.ui.drag.is_some();
        if self.redraw.needed(p, self.timing.last, interactive) {
            let area = p.ui.film;
            self.draw(p, c, f)?;
            if area != p.ui.film && p.is_still() {
                // The layout now knows which pixels the photo decoder needs.
                crate::wake::notify();
            }
        }
        Ok(())
    }

    fn advance(&mut self, p: &mut Player) {
        // Select the due picture before drawing it. Sleeping between the
        // selection and the draw would add one entire event-loop interval.
        p.ui.health.pulse("playback");
        self.timing.advance(p, &self.ctx);
        p.warm_images();
        p.tile_tick();
    }

    fn wait(&self, p: &Player) -> Option<Duration> {
        let quiet = self.timing.activity.elapsed() >= look::tokens::DELAY + look::tokens::SLIDE;
        let next = pacing::budget(p, quiet).map(|d| d.saturating_sub(self.timing.last.elapsed()));
        let audio = if p.playing || p.ui.scrub || p.ui.rescue.opening || p.ui.compare.pending() {
            None
        } else {
            p.audio.sleep_deadline()
        };
        let ui = &p.ui;
        [
            next,
            audio,
            self.redraw.deadline(p),
            self.controls.deadline(),
            ui.feedback.deadline(),
            ui.session.deadline(),
            ui.tiles.deadline(),
            ui.preload.deadline(),
            ui.capture.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn draw(&mut self, p: &mut Player, c: &mut Canvas, f: &Font) -> Draw {
        p.ui.health.pulse("drawing");
        if self.redraw.picture_only
            && view::picture_only(&mut self.surface, (c, f), p, &self.events).unwrap_or(false)
        {
            #[cfg(test)]
            {
                self.presentations += 1;
            }
            return Ok(());
        }
        if let Err(e) = view::present(&mut self.surface, c, f, p) {
            // A desktop lock may invalidate the renderer. Retry after the
            // next event batch only if this window previously drew a frame.
            if !self.drawn {
                return Err(e);
            }
            self.surface = view::Surface::new(self.creator);
            self.redraw.invalidate();
        } else {
            self.reader.publish(c, p);
            self.drawn = true;
            #[cfg(test)]
            {
                self.presentations += 1;
            }
        }
        Ok(())
    }

    fn poll_sdl(
        &mut self,
        p: &mut Player,
        c: &mut Canvas,
        f: &Font,
        wait: Option<Duration>,
    ) -> Batch {
        // Windows only needs nested move/resize ticks during playback.
        #[cfg(windows)]
        if p.playing != self.timer.is_some() {
            self.timer = p.playing.then(modal::Timer::start);
        }
        p.ui.health.waiting(wait);
        let mut list = modal::collect(&mut self.events, wait, &mut || {
            p.ui.health.pulse("window move");
            let now = Instant::now();
            p.go_on((now - self.timing.last).as_secs_f64().min(0.1));
            self.timing.last = now;
            if view::present(&mut self.surface, c, f, p).is_err() {
                self.surface = view::Surface::new(self.creator);
            }
        });
        p.ui.health.pulse("event delivery");
        list.retain(|event| !crate::wake::marker(event));
        #[cfg(test)]
        let list = restless::focus::inject(list);
        list
    }

    fn pump(&mut self, p: &mut Player, c: &mut Canvas, events: Batch, typing: bool) -> Next {
        if !events.is_empty() {
            // Expose, resize, focus and reset events also invalidate the last draw.
            self.redraw.invalidate();
        }
        let mut outputs_changed = false;
        for e in events.into_iter().map(zoom::event) {
            match self.timing.handle(p, c, e, (&self.ctx, typing))? {
                Outcome::Handled => (),
                Outcome::Exit => return Ok(false),
                Outcome::OutputsChanged => outputs_changed = true,
                Outcome::Redraw => {
                    p.reset_display(c);
                    #[cfg(windows)]
                    {
                        // A display reset may have discarded the native frame settings.
                        p.ui.title_bar_dark = None;
                    }
                    self.surface = view::Surface::new(self.creator);
                }
            }
        }
        if outputs_changed {
            refresh_outputs(p);
        }
        Ok(true)
    }
}
