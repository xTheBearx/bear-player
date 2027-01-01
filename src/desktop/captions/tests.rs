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
    p.click_test_control(c, area);
}

pub(crate) fn exercise(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let before = p.ui.sub.applied;
    p.action(Action::Menu(Menu::Style), c).unwrap();
    for (field, i) in [(Size, 5), (Color, 2), (Outline, 3), (Position, 1)] {
        if field.dropdown(p.ui.sub.fonts.len()) {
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
    font_controls(p, c, f);
}

fn font_controls(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let saved = std::mem::take(&mut p.ui.sub);
    let enabled = p.ui.labels.enabled;
    p.ui.labels.enabled = true;
    let face = Field::Font;
    for i in 1..=3 {
        p.ui.sub.fonts = vec![unnamed_font(); i];
        p.action(Action::Menu(Menu::Style), c).unwrap();
        click(p, c, f, Edit::Pick(face, i));
        assert_eq!(p.ui.sub.selected(face), i);
        assert_eq!(p.ui.sub.applied.value(face), 0);
        assert_eq!(p.ui.caption_pills[face as usize].chosen(), i);
        assert_eq!(p.ui.pills[2].chosen(), p.sound.dynamics);
        view::draw(c, f, p).unwrap();
        access::caption_option(p, i);
        p.check_caption_tab_order(c);
        click(p, c, f, Edit::Cancel);
    }
    p.ui.sub.fonts = vec![unnamed_font(); 4];
    p.action(Action::Menu(Menu::Style), c).unwrap();
    click(p, c, f, Edit::Toggle(face));
    click(p, c, f, Edit::Pick(face, 4));
    click(p, c, f, Edit::Apply);
    assert_eq!(p.ui.sub.applied.value(face), 4);
    p.ui.sub = saved;
    p.ui.labels.enabled = enabled;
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
    assert!(Color.dropdown(0) && Size.dropdown(0));
    assert!(!Outline.dropdown(0) && !Background.dropdown(0));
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

#[test]
fn automatic_counts_toward_the_font_option_group() {
    let mut cc = Captions::default();
    for embedded in 0..=5 {
        cc.fonts = vec![unnamed_font(); embedded];
        cc.begin_style();
        key(&mut cc, K::Tab);
        let list = !matches!(embedded, 1..=3);
        assert_eq!(Field::Font.dropdown(embedded), list);
        assert_eq!(cc.style_key(K::Space, false).is_some(), list);
        key(&mut cc, K::End);
        assert_eq!(cc.selected(Field::Font), embedded);
        key(&mut cc, K::Up);
        assert_eq!(cc.selected(Field::Font), embedded.saturating_sub(1));
        assert_eq!(cc.focused_field(), Some(Field::Font));
        key(&mut cc, K::Home);
        cc.style_text("embedded");
        assert_eq!(cc.selected(Field::Font), usize::from(embedded > 0));
    }
}

#[test]
fn late_font_metadata_replaces_an_open_list_without_changing_the_draft() {
    let mut cc = Captions::default();
    cc.begin_style();
    cc.edit(Edit::Toggle(Field::Font));
    assert_eq!(cc.list_cursor(), Some(0));
    cc.fonts.push(unnamed_font());
    assert_eq!(cc.list_cursor(), None);
    key(&mut cc, K::Right);
    assert_eq!(cc.selected(Field::Font), 1);
    cc.fonts.extend(vec![unnamed_font(); 3]);
    assert_eq!(cc.selected(Field::Font), 1);
    key(&mut cc, K::Space);
    assert_eq!(cc.list_cursor(), Some(1));
    key(&mut cc, K::Escape);
    key(&mut cc, K::Escape);
    assert_eq!(cc.applied, Appearance::default());
}

#[test]
fn screen_reader_focus_moves_without_choosing_an_embedded_font() {
    let mut cc = Captions {
        fonts: vec![unnamed_font(); 3],
        ..Captions::default()
    };
    let face = Field::Font;
    cc.begin_style();
    cc.focus_control(Edit::Pick(face, 2));
    assert_eq!(cc.focused_option(face), 2);
    assert_eq!(cc.selected(face), 0);
    assert_eq!(cc.list_cursor(), None);
    key(&mut cc, K::Space);
    assert_eq!(cc.selected(face), 2);
    assert_eq!(cc.applied.value(face), 0);
    cc.focus_control(Edit::Pick(face, 1));
    key(&mut cc, K::Left);
    assert_eq!(cc.selected(face), 0);
    cc.focus_control(Edit::Cancel);
    assert!(key(&mut cc, K::Return));
    assert_eq!(cc.applied.value(face), 0);
}

#[test]
fn dragging_the_font_thumb_moves_the_list_without_committing_a_selection() {
    let mut ui = Desktop {
        menu: Some(Menu::Style),
        page: 9,
        ..Desktop::default()
    };
    ui.sub.fonts = vec![unnamed_font(); 45];
    ui.sub.begin_style();
    ui.sub.edit(Edit::Toggle(Field::Font));
    let r = Rect::new(14, 10, 12, 440);
    ui.buttons.push((r, Action::Scroll(0, 20, 46)));
    ui.grab_scroll((20, 15), (0, 20, 46));
    assert_eq!(ui.sub.list_cursor(), Some(0));
    assert!(ui.drag_to(140));
    assert_eq!(ui.sub.list_cursor(), Some(23));
    assert!(ui.drag_to(480));
    assert_eq!(ui.sub.list_cursor(), Some(45));
    assert_eq!(ui.sub.selected(Field::Font), 0);
    assert!(ui.drag_to(0));
    assert_eq!(ui.sub.list_cursor(), Some(0));
    assert_eq!(ui.page, 9);
}
