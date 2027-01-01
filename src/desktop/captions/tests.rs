//! Verify caption appearance transactions, keyboard selection and SDL hits.
use super::*;
use Field::{Background, Color, Outline, Position, Size};

#[test]
fn appearance_edits_only_affect_playback_after_apply() {
    let mut cc = Captions::default();
    cc.begin_style();
    let before = cc.applied;
    for (field, i) in [(Size, 5), (Color, 2), (Outline, 3), (Background, 1)] {
        assert!(!cc.edit(Edit::Pick(field, i)));
        assert_eq!(cc.selected(field), i);
        assert_eq!(cc.applied, before);
    }
    assert!(cc.edit(Edit::Apply));
    let after = cc.applied;
    assert_eq!(SIZES[after.value(Size)], 40);
    assert_eq!(COLORS[after.value(Color)].1, GOLD);
    assert_eq!(after.value(Outline), 3);
    assert_eq!(ALPHA[after.value(Background)], 102);
    assert!(cc.edit(Edit::Cancel));
    cc.begin_style();
    assert_eq!(cc.editor.draft, after);
    assert!(!cc.edit(Edit::Reset));
    assert_eq!(cc.editor.draft, before);
    assert!(cc.edit(Edit::Cancel));
    assert_eq!(cc.applied, after);
    assert_eq!(cc.editor.draft, after);
}

#[test]
fn appearance_and_timing_resets_are_independent() {
    let mut cc = Captions {
        scale: 1.12,
        anchor: Some((2., 4.)),
        second: Some(2),
        ..Captions::default()
    };
    cc.begin_style();
    cc.edit(Edit::Pick(Size, 5));
    cc.edit(Edit::Apply);
    cc.edit(Edit::Reset);
    cc.edit(Edit::Apply);
    assert_eq!(cc.applied, Appearance::default());
    assert_eq!(cc.rate(), 1.12);
    assert_eq!(cc.anchor, Some((2., 4.)));
    assert_eq!(cc.second, Some(2));
    cc.edit(Edit::Pick(Size, 0));
    cc.edit(Edit::Apply);
    cc.reset_timing();
    assert_eq!(cc.rate(), 1.);
    assert!(cc.anchor.is_none());
    assert_eq!(SIZES[cc.applied.value(Size)], 17);
}

#[test]
fn position_respects_authored_alignment_and_keeps_tracks_apart() {
    let mut cc = Captions::default();
    cc.begin_style();
    assert_eq!(cc.applied.place(5, false), 1);
    for (index, main, other) in [(1, 2, 0), (2, 0, 2)] {
        cc.edit(Edit::Pick(Position, index));
        cc.edit(Edit::Apply);
        assert_eq!(cc.applied.place(5, false), main);
        assert_eq!(cc.applied.place(5, true), other);
    }
}

fn key(cc: &mut Captions, k: K) -> bool {
    cc.edit(cc.style_key(k, false).unwrap())
}

#[test]
fn enter_uses_the_focused_dialog_button() {
    let mut cc = Captions::default();
    cc.begin_style();
    cc.edit(Edit::Pick(Size, 4));
    cc.edit(Edit::Focus(Field::ALL.len()));
    assert!(!key(&mut cc, K::Return));
    assert_eq!(cc.selected(Size), 1);
    cc.edit(Edit::Pick(Size, 3));
    cc.edit(Edit::Focus(Field::ALL.len() + 2));
    assert!(key(&mut cc, K::KpEnter));
    assert_eq!(cc.applied, Appearance::default());
}

#[test]
fn keys_close_the_font_list_before_canceling_the_dialog() {
    let mut cc = Captions::default();
    cc.begin_style();
    for k in [K::Tab, K::Space, K::Down, K::Escape] {
        assert!(!key(&mut cc, k));
    }
    assert_eq!(cc.editor.cursor, None);
    assert_eq!(cc.font_label(0), "Automatic");
    for k in [K::Tab, K::End, K::Right, K::Left] {
        assert!(!key(&mut cc, k));
    }
    assert_eq!(cc.selected(Size), 4);
    assert!(key(&mut cc, K::Escape));
    assert_eq!(cc.selected(Size), 1);
}

#[test]
fn stale_indices_and_fonts_from_an_old_file_are_ignored() {
    let mut cc = Captions::default();
    cc.begin_style();
    for field in Field::ALL {
        cc.edit(Edit::Pick(field, usize::MAX));
    }
    cc.edit(Edit::Pick(Field::Font, 1));
    cc.edit(Edit::Apply);
    assert_eq!(cc.applied, Appearance::default());
    cc.edit(Edit::Pick(Size, 4));
    cc.edit(Edit::Toggle(Field::Font));
    cc.reset();
    assert!(cc.editor.cursor.is_none());
    assert_eq!(cc.editor.draft, cc.applied);
}

fn click(p: &mut Player, c: &mut WindowCanvas, f: &Font, pick: Edit) {
    view::draw(c, f, p).unwrap();
    assert!(p.ui.titles.is_empty());
    let mut hits = p.ui.buttons.iter().rev();
    let area = hits
        .find(|b| matches!(b.1, Action::Edit(edit) if edit == pick))
        .map(|b| b.0)
        .expect("missing caption control");
    let at = area.center();
    let action = p.hit(at.x, at.y).unwrap();
    assert!(matches!(action, Action::Edit(edit) if edit == pick));
    p.action(action, c).unwrap();
}

pub(crate) fn exercise(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let before = p.ui.sub.applied;
    p.action(Action::Menu(Menu::Style), c).unwrap();
    for (field, i) in [(Size, 5), (Color, 2), (Outline, 3), (Position, 1)] {
        if field.dropdown() {
            click(p, c, f, Edit::Toggle(field));
        }
        click(p, c, f, Edit::Pick(field, i));
        assert_eq!(p.ui.sub.applied, before);
    }
    click(p, c, f, Edit::Cancel);
    assert!(p.ui.menu.is_none());
    assert_eq!(p.ui.sub.applied, before);
    p.action(Action::Menu(Menu::Style), c).unwrap();
    click(p, c, f, Edit::Pick(Background, 0));
    click(p, c, f, Edit::Apply);
    assert!(p.ui.menu.is_none());
    assert_eq!(p.ui.sub.applied.value(Background), 0);
    p.action(Action::Menu(Menu::Style), c).unwrap();
    click(p, c, f, Edit::Reset);
    click(p, c, f, Edit::Apply);
    assert_eq!(p.ui.sub.applied, Appearance::default());
    p.ui.sub.applied = before;
}

// Small nameless font for selection tests without platform dependencies.
fn unnamed_font() -> std::sync::Arc<Font> {
    let mut bytes = vec![0; 102];
    bytes[1] = 1;
    bytes[5] = 4;
    for (i, name) in [b"head", b"maxp", b"hmtx", b"glyf"].iter().enumerate() {
        let start = 12 + 16 * i;
        bytes[start..start + 4].copy_from_slice(*name);
        bytes[start + 11] = 76;
        bytes[start + 15] = 20;
    }
    bytes[94..96].copy_from_slice(&1000_u16.to_be_bytes());
    std::sync::Arc::new(Font::from_bytes(bytes).unwrap())
}

#[test]
fn a_scrolled_font_stays_selected_until_the_movie_changes() {
    let mut cc = Captions {
        fonts: (0..14).map(|_| unnamed_font()).collect(),
        ..Captions::default()
    };
    cc.begin_style();
    cc.edit(Edit::Toggle(Field::Font));
    cc.style_wheel(-50);
    assert_eq!(cc.editor.cursor, Some(14));
    cc.style_wheel(3);
    assert!(!key(&mut cc, K::Return));
    assert_eq!(cc.selected(Field::Font), 11);
    assert_eq!(cc.font_label(11), "Embedded font 11");
    assert!(key(&mut cc, K::Return));
    let face = cc.applied.face(&cc, &Style::default()).unwrap();
    assert!(std::ptr::eq(face, cc.fonts[10].as_ref()));
    cc.reset();
    assert_eq!(cc.applied.value(Field::Font), 0);
}

#[test]
fn numeric_size_and_named_colors_work_closed_or_in_a_list() {
    let mut cc = Captions::default();
    cc.begin_style();
    cc.edit(Edit::Focus(Size as usize));
    cc.style_text("3");
    cc.style_text("4");
    assert_eq!(cc.selected(Size), 4);
    key(&mut cc, K::Down);
    assert_eq!(cc.selected(Size), 5);
    key(&mut cc, K::Tab);
    key(&mut cc, K::Space);
    cc.style_text("green");
    assert_eq!(cc.selected(Color), 0);
    key(&mut cc, K::Return);
    assert_eq!(cc.selected(Color), 4);
    assert_eq!(Color.labels()[4], "Green");
    assert!(Color.dropdown() && Size.dropdown());
    assert!(!Outline.dropdown() && !Background.dropdown());
    key(&mut cc, K::Escape);
    assert_eq!(cc.editor.draft, cc.applied);
}

#[test]
fn reverse_tab_visits_each_caption_field_and_footer_button_once() {
    let mut cc = Captions::default();
    cc.begin_style();
    let rows = Field::ALL.len() + 3;
    for i in (0..rows).rev().chain([rows - 1]) {
        assert!(!cc.edit(cc.style_key(K::Tab, true).unwrap()));
        assert_eq!(cc.editor.focus, Some(i));
    }
    for i in 0..rows {
        assert!(!key(&mut cc, K::Tab));
        assert_eq!(cc.editor.focus, Some(i));
    }
    assert_eq!(cc.applied, Appearance::default());
}

#[test]
fn tab_leaves_the_list_without_committing_an_unconfirmed_choice() {
    for (shift, destination) in [(true, Size), (false, Outline)] {
        let mut cc = Captions::default();
        cc.begin_style();
        cc.edit(Edit::Toggle(Color));
        key(&mut cc, K::Down);
        assert_eq!(cc.editor.cursor, Some(1));
        cc.edit(cc.style_key(K::Tab, shift).unwrap());
        assert_eq!(cc.editor.cursor, None);
        assert_eq!(cc.focused_field(), Some(destination));
        assert_eq!(cc.selected(Color), 0);
    }
}
