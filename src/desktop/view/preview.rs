// Place both decodes of the same HEVC frame at equal scale.
use super::*;
use bear_player::RepairDepth::{Both, Eight, Ten};
use mend::{Choice, Prompt, Ready};
use sdl2::render::Texture;

pub(super) struct Pair<'a> {
    id: u64,
    textures: [Texture<'a>; 2],
}

impl<'a> Surface<'a> {
    fn cache(&mut self, ready: &Ready) -> Result<(), String> {
        if self.repair.as_ref().is_some_and(|p| p.id == ready.id) {
            return Ok(());
        }
        let image = &ready.image;
        let (w, h) = (image.width as u32, image.height as u32);
        let texture = |data: &[u8]| {
            let format = PixelFormatEnum::RGB24;
            let create = self.creator.create_texture_streaming(format, w, h);
            let mut tex = create.map_err(|e| e.to_string())?;
            upload(&mut tex, data, image.width * 3)?;
            Ok::<_, String>(tex)
        };
        self.repair = Some(Pair {
            id: ready.id,
            textures: [texture(&image.eight)?, texture(&image.ten)?],
        });
        Ok(())
    }

    pub(super) fn overlay(&mut self, b: &mut Bar, ui: &Desktop, s: (i32, i32)) {
        let (w, h) = s;
        let Some(Menu::Hevc(Prompt::Preview(id))) = ui.menu else {
            return b.defaults(w, h, &ui.defaults);
        };
        let area = rect(0, 0, w, h);
        fill(b.c, area, b.theme.panel);
        b.buttons.push((area, Action::Keep));
        let ready = ui.mend.ready.as_ref().filter(|r| r.id == id);
        if let Some(r) = ready
            && self.cache(r).is_ok()
            && let Some(pair) = &self.repair
            && pair.draw(b, r, s)
        {
            controls(b, r, &ui.mend, s);
        } else {
            let text = "Cannot show the comparison";
            title(b, text, (16, 30), w - 32);
        }
        let close = rect(w - 106, 10, 90, 28);
        b.button(close, "Close    Esc", Action::Hide, false);
    }
}

fn title(b: &mut Bar, text: &str, pos: (i32, i32), room: i32) {
    label(b.c, b.f, text, pos, 14., b.theme.ink, room);
}

fn fit(size: (i32, i32), frame: (usize, usize)) -> [Rect; 2] {
    let (w, h) = size;
    let (a, b) = (frame.0.max(1) as f64, frame.1.max(1) as f64);
    let width = (w - 48) / 2;
    let high = (h - 136).max(1);
    let scale = (width as f64 / a).min(high as f64 / b);
    let (dx, dy) = ((a * scale) as i32, (b * scale) as i32);
    let y = 74 + (high - dy) / 2;
    let x = 16 + (width - dx) / 2;
    [x, x + width + 16].map(|left| rect(left, y, dx, dy))
}

impl Pair<'_> {
    fn draw(&self, bar: &mut Bar, ready: &Ready, size: (i32, i32)) -> bool {
        let (w, _) = size;
        let image = &ready.image;
        let places = fit(size, (image.width, image.height));
        for (texture, place) in self.textures.iter().zip(places) {
            if bar.c.copy(texture, None, zoom::area(place)).is_err() {
                return false;
            }
        }
        title(bar, "Compare HEVC bit depth", (16, 29), w - 130);
        title(bar, "8-bit", (16, 62), w / 2 - 20);
        title(bar, "10-bit", (w / 2 + 8, 62), w / 2 - 24);
        true
    }
}

fn controls(b: &mut Bar, ready: &Ready, mend: &mend::Mend, size: (i32, i32)) {
    let (w, h) = size;
    let id = ready.generation;
    if ready.comparison {
        if let Some(offer) = &mend.offer {
            let bits = if offer.other == Ten { 10 } else { 8 };
            let text = format!("Save {bits}-bit copy too");
            let place = rect(w / 2 - 80, h - 46, 160, 30);
            b.button(place, &text, Action::Repair(Choice::Also(id)), false);
        }
        return;
    }
    let width = ((w - 48) / 3).min(180);
    let x = (w - 3 * width - 16) / 2;
    let names = ["Save 8-bit", "Save both if uncertain", "Save 10-bit"];
    for (i, depth) in [Eight, Both, Ten].into_iter().enumerate() {
        let area = rect(x + i as i32 * (width + 8), h - 46, width, 30);
        let action = Action::Repair(Choice::Start(depth, id));
        b.button(area, names[i], action, false);
    }
}

#[test]
fn both_frames_use_equal_scale_even_for_portrait_video() {
    for (w, h) in [(640, 360), (1111, 770), (800, 600)] {
        for frame in [(1280, 720), (180, 320), (1, 1)] {
            let [left, right] = fit((w, h), frame);
            assert_eq!(left.size(), right.size());
            assert!(left.right() < right.x());
            assert!(left.x() >= 0 && right.right() <= w);
            assert!(left.y() >= 74 && left.bottom() <= h - 62);
        }
    }
}
