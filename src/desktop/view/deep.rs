//! Prefer native photo texture uploads where the renderer supports them.
use super::*;
type Out = WindowCanvas;

pub(super) fn eligible(p: &Player, m: &Playback) -> bool {
    let photo = m.output.photo.as_ref();
    m.source.still
        && p.ui.picture.card
        && p.ui.card == bear_player::Card::Any
        && !p.ui.compare.active()
        && p.loader.interval == 0
        && !p.ui.picture.toned()
        && photo.is_some_and(|v| !v.rgba16.is_empty() && v.alpha.is_empty())
}

pub(super) fn show(s: &mut Surface, c: &mut Out, p: &Player, r: Rect) -> bool {
    let area = r;
    let Some(m) = &p.media else { return false };
    if !eligible(p, m) || s.deep_failed {
        return false;
    }
    let key = (p.ui.generation, m.output.shown.unwrap_or(0), None);
    let mut draw = || -> Result<(), String> {
        if s.program.as_ref().is_none_or(|d| d.lost(c)) {
            s.program = Some(card::Card::new(c)?);
            s.uploaded = None;
        }
        let device = s.program.as_mut().unwrap();
        if !device.deep() || s.uploaded != Some(key) {
            device.load_deep(c, m)?;
            s.cached = None;
            s.uploaded = Some(key);
        }
        device.draw(c, p.ui.picture.place(m.source.w, m.source.h), area)
    };
    if draw().is_ok() {
        return true;
    }
    s.deep_failed = true;
    s.uploaded = None;
    s.program = None;
    false
}

#[test]
#[ignore = "requires an OpenGL or Direct3D 11 renderer"]
fn native_photo_texture_survives_reset() -> Result<(), String> {
    let (mut p, mut c, _sdl, _font) = initialize()?;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep.png");
    fs::write(&path, engine::test_photos::fixture("deep.png")).unwrap();
    p.ui.card = capable(&c);
    p.list = vec![path];
    p.start(0, false);
    p.wait_ready();
    let m = p.media.as_mut().unwrap();
    m.output.photo.as_mut().unwrap().alpha.clear();
    let creator = c.texture_creator();
    let dst = Rect::new(0, 0, 64, 64);
    for _ in 0..2 {
        let mut surface = Surface::new(&creator);
        assert!(show(&mut surface, &mut c, &p, dst), "{}", c.info().name);
        assert!(surface.program.as_ref().unwrap().deep());
        c.present();
        p.reset_display(&c);
        p.prepare_video()?;
    }
    Ok(())
}
