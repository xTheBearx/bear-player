//! Reuse a shared GPU surface across redraws and while waiting for a seek.
use super::*;

type View = (Rect, picture::Place);

pub(super) fn show_shared(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    p: &Player,
    view: View,
) -> bool {
    let Some(m) = &p.media else { return false };
    if m.output.direct.is_none() {
        if surface
            .program
            .as_mut()
            .is_some_and(card::Card::release_shared)
        {
            surface.uploaded = None;
        }
        return false;
    }
    if let Err(error) = import(surface, c, p, view) {
        eprintln!("Video surface import failed: {error}");
        surface.failed = true;
    }
    true
}

fn import(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    p: &Player,
    (area, place): View,
) -> Result<(), String> {
    let m = p.media.as_ref().ok_or("Missing video")?;
    let frame = m.output.direct.as_ref().ok_or("Missing video surface")?;
    let key = (
        p.ui.generation,
        m.output.shown.unwrap_or_default(),
        Some(frame.planes()),
    );
    if surface.program.as_ref().is_some_and(|card| card.lost(c)) {
        surface.program = None;
        surface.uploaded = None;
    }
    if surface.program.is_none() {
        surface.program = Some(card::Card::new(c)?);
    }
    let card = surface.program.as_mut().unwrap();
    if !card.shared() || surface.uploaded != Some(key) {
        card.import(c, frame, (m.source.w, m.source.h))?;
        surface.uploaded = Some(key);
    }
    card.draw(c, place, area)?;
    surface.remember(&p.list[p.idx], area, place, true);
    Ok(())
}
