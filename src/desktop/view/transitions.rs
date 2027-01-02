//! Retain at most one outgoing SDL texture during a timed slideshow.
use super::*;
use gallery::Effect;
use sdl2::render::WindowCanvas as Canvas;
type Draw = Result<(), String>;
use sdl2::render::{BlendMode, Texture};

#[derive(Default)]
pub(super) struct Blend<'a> {
    armed: bool,
    previous: Option<Slide<'a>>,
}

struct Slide<'a> {
    texture: Texture<'a>,
    area: Rect,
    place: picture::Place,
    target: PathBuf,
    effect: Effect,
    start: Option<Instant>,
}

fn choose(effect: Effect, seed: u32) -> Effect {
    match effect {
        Effect::Random if seed & 1 == 0 => Effect::Fade,
        Effect::Random => Effect::Dissolve,
        mode => mode,
    }
}

pub(super) fn prepare(surface: &mut Surface, p: &Player) {
    let effect = p.ui.gallery.effect;
    let active = p.playing && effect != Effect::None && p.loader.interval != 0;
    let blend = &mut surface.transition;
    if !active || p.ui.compare.active() {
        *blend = Blend::default();
        return;
    }
    let armed = std::mem::take(&mut blend.armed);
    if armed
        && let Some((previous, area, place, false)) = &surface.last
        && let Some(target) = p.list.get(p.idx)
        && previous != target
        && associations::image_extension(&extension(target))
        && let Some((_, _, None, texture)) = surface.cached.take()
    {
        let seed = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        surface.uploaded = None;
        blend.previous = Some(Slide {
            texture,
            area: *area,
            place: *place,
            target: target.clone(),
            effect: choose(effect, seed.subsec_nanos() >> 8),
            start: None,
        });
    }
}

pub(super) fn draw(s: &mut Surface, c: &mut Canvas, p: &Player) -> Draw {
    let blend = &mut s.transition;
    let ready = p
        .media
        .as_ref()
        .is_some_and(|m| m.source.still && !m.output.frames.is_empty());
    blend.armed = ready && p.playing && !p.ui.compare.active();
    let Some(slide) = &mut blend.previous else {
        return Ok(());
    };
    let ended = !p.loader.busy() && !p.is_still();
    if p.list.get(p.idx) != Some(&slide.target) || ended {
        blend.previous = None;
        return Ok(());
    }
    if !ready {
        return slide.place.draw(c, &slide.texture, slide.area);
    }
    let started = slide.start.get_or_insert_with(Instant::now);
    let part = started.elapsed().as_secs_f32() / 0.35;
    if part >= 1. {
        blend.previous = None;
        return Ok(());
    }
    slide.overlay(c, part)
}

impl Slide<'_> {
    fn overlay(&mut self, c: &mut Canvas, part: f32) -> Draw {
        if self.effect == Effect::Dissolve {
            return self.dissolve(c, part);
        }
        self.texture.set_blend_mode(BlendMode::BLEND);
        self.texture.set_alpha_mod(((1. - part) * 255.) as u8);
        self.place.draw(c, &self.texture, self.area)
    }

    fn dissolve(&self, c: &mut Canvas, part: f32) -> Draw {
        let original = c.clip_rect();
        let (w, h) = c.viewport().size();
        let width = w.div_ceil(10);
        let height = h.div_ceil(6);
        let mut result = Ok(());
        for index in (part * 60.) as u32..60 {
            let cell = (index * 37) % 60;
            let x = (cell % 10 * width) as i32;
            let y = (cell / 10 * height) as i32;
            c.set_clip_rect(Rect::new(x, y, width, height));
            result = self.place.draw(c, &self.texture, self.area);
            if result.is_err() {
                break;
            }
        }
        c.set_clip_rect(original);
        result
    }
}

#[test]
fn random_transitions_always_use_a_supported_effect() {
    assert_eq!(Effect::default(), Effect::None);
    assert_eq!(choose(Effect::Random, 0), Effect::Fade);
    assert_eq!(choose(Effect::Random, 1), Effect::Dissolve);
    assert_eq!(choose(Effect::None, 1), Effect::None);
}
