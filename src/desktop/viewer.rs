//! Image-specific commands, page navigation and camera information.
use super::*;

type Title = &'static str;
type Row = (String, Action, bool);

impl Player {
    pub(super) fn is_photo(&self) -> bool {
        self.media
            .as_ref()
            .is_some_and(|m| m.source.still || m.output.photo.is_some())
    }

    pub(super) fn menu_title(&self, menu: Menu, name: Title) -> Title {
        if menu == Menu::Video && self.is_photo() {
            "Image"
        } else {
            name
        }
    }

    fn compare_label(&self) -> Title {
        if self.ui.compare.active() {
            "Close comparison    F7"
        } else {
            "Compare image…    F7"
        }
    }
    pub(super) fn image_rows(&self) -> Vec<Row> {
        let mut items = vec![
            (
                "Image information…".into(),
                Action::Menu(Menu::Photograph),
                false,
            ),
            (self.compare_label().into(), Action::Key(K::F7), false),
            ("Save frame PNG    F8".into(), Action::Key(K::F8), false),
            (
                "Actual pixels    Ctrl+Shift+1".into(),
                Action::Pixels,
                self.ui.picture.native(),
            ),
        ];
        for (name, key) in [
            ("Zoom in", K::Equals),
            ("Zoom out", K::Minus),
            ("Fit image", K::Num0),
        ] {
            items.push((name.into(), Action::PhotoZoom(key), false));
        }
        self.entries(&mut items);
        items.extend(self.ui.picture.menu());
        self.picture_controls(&mut items);
        items
    }

    fn entries(&self, items: &mut Vec<Row>) {
        if let Some(m) = &self.media
            && m.source.pages.1 > 1
        {
            let (n, count) = m.source.pages;
            let label = format!("Page or entry    {} of {count}   ›", n + 1);
            let action = Action::Beside(dials::Side::Pages);
            items.push((label, action, false));
            items.push((
                "Previous entry".into(),
                Action::Page((n + count - 1) % count),
                false,
            ));
            let next = Action::Page((n + 1) % count);
            items.push(("Next entry".into(), next, false));
        }
    }

    pub(super) fn page_rows(&self) -> Vec<Row> {
        let (n, count) = self.media.as_ref().map_or((0, 0), |m| m.source.pages);
        (0..count)
            .map(|i| ((i + 1).to_string(), Action::Page(i), i == n))
            .collect()
    }

    fn picture_controls(&self, items: &mut Vec<Row>) {
        items.push(choices::row(self, choices::Kind::Slideshow));
        items.extend(self.gallery_rows());
        items.push(("Zoom".into(), Action::Slide(dials::Dial::Zoom), false));
        for (i, label) in ["Brightness", "Contrast", "Saturation", "Gamma"]
            .into_iter()
            .enumerate()
        {
            let dial = dials::Dial::Tone(i);
            items.push((label.into(), Action::Slide(dial), false));
        }
        items.push((
            "Reset picture".into(),
            Action::Adjust(picture::Adjustment::Reset),
            false,
        ));
    }

    pub(super) fn photo_page(&mut self, n: usize) {
        if let Some(m) = &self.media
            && n < m.source.pages.1
            && m.source.pages.1 > 1
            && let Some(path) = self.list.get(self.idx)
        {
            self.ui.health.opening();
            self.loader.open_page(path.clone(), n);
        }
    }

    pub(super) fn photo_info_rows(&self) -> Vec<Row> {
        let mut items = Vec::new();
        if let Some(m) = &self.media {
            let bits = m.output.photo.as_ref().map_or(8, |p| p.depth);
            let label = format!("{} × {} · {bits} bit", m.source.w, m.source.h);
            items.push((label, Action::Keep, false));
            if let Some((w, h)) = m.source.photo_source {
                items.push((
                    format!("Reduced preview · Original {w} × {h}"),
                    Action::Keep,
                    false,
                ));
            }
            items.extend(
                m.source
                    .photo_info
                    .iter()
                    .map(|s| (s.clone(), Action::Keep, false)),
            );
        }
        items.push(("‹ Image".into(), Action::Menu(Menu::Video), false));
        items
    }
}
