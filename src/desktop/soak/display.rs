//! Shared SDL setup and playback clock for long-running movie tests.
use crate::{Player, desktop::view, initialize};
use std::time::Instant;

pub(super) type Check = Result<(), String>;
pub(super) type Draw<'a> = dyn FnMut(&mut Player) -> Check + 'a;

pub(super) fn with_display(run: impl FnOnce(&mut Player, &mut Draw<'_>) -> Check) -> Check {
    let (mut p, mut canvas, _ctx, font) = initialize()?;
    let creator = canvas.texture_creator();
    let mut surface = view::Surface::new(&creator);

    run(&mut p, &mut |player| {
        view::present(&mut surface, &mut canvas, &font, player)
    })
}

pub(super) fn advance(
    p: &mut Player,
    previous: &mut Instant,
    now: Instant,
) -> Result<bool, String> {
    p.tick((now - *previous).as_secs_f64())?;
    *previous = now;
    if !p.playing {
        return Ok(false);
    }
    p.prepare_video()?;
    Ok(true)
}
