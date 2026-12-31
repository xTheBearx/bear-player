// Check font parsing, layout and glyph rendering.
use super::*;
/// A font with one table each. All letters are glyph 1.
fn font(glyphs: &[Vec<u8>], units: u16) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&units.to_be_bytes());
    head[51] = 1;
    let mut loca = vec![];
    let mut glyf = vec![];
    for g in glyphs {
        loca.extend((glyf.len() as u32).to_be_bytes());
        glyf.extend(g)
    }
    loca.extend((glyf.len() as u32).to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[35] = 1;
    let mut maxp = vec![0; 6];
    maxp[5] = glyphs.len() as u8;
    let mut cmap = vec![0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 12, 0, 0, 1, 6, 0, 0];
    cmap.extend([1; 256]);
    let tables = [
        (b"head", head),
        (b"loca", loca),
        (b"glyf", glyf),
        (b"hhea", hhea),
        (b"maxp", maxp),
        (b"hmtx", vec![2, 0, 0, 0]),
        (b"cmap", cmap),
    ];
    pack(&tables)
}
fn pack(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 1, 0, 0, 0, tables.len() as u8, 0, 0, 0, 0, 0, 0];
    let mut at = 12 + 16 * tables.len();
    for (name, t) in tables {
        out.extend(*name);
        out.extend([0; 4]);
        out.extend((at as u32).to_be_bytes());
        out.extend((t.len() as u32).to_be_bytes());
        at += t.len()
    }
    tables.iter().for_each(|t| out.extend(&t.1));
    out
}
fn polygon(points: &[[i16; 2]]) -> Vec<u8> {
    let mut out = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend((points.len() as u16 - 1).to_be_bytes());
    out.extend([0, 0]);
    out.extend(vec![1; points.len()]);
    for axis in 0..2 {
        let mut last = 0i16;
        for p in points {
            out.extend(p[axis].wrapping_sub(last).to_be_bytes());
            last = p[axis]
        }
    }
    out
}
fn composite(parts: &[u8]) -> Vec<u8> {
    let mut out = vec![255; 2];
    out.extend([0; 8]);
    for (i, &g) in parts.iter().enumerate() {
        let more = if i + 1 < parts.len() { 0x20 } else { 0 };
        out.extend([0, 2 | more, 0, g, 0, 0])
    }
    out
}
#[test]
fn coverage_of_a_rectangle() {
    let square = polygon(&[[100, 0], [100, 350], [600, 350], [600, 0]]);
    let f = Font::from_bytes(font(&[vec![], square], 1000)).unwrap();
    let l = f.letter('x', 10.);
    let (m, mask) = &*l;
    assert_eq!((m.xmin, m.ymin, m.width, m.height), (1, 0, 5, 4));
    assert_eq!(m.advance_width, 5.12);
    assert_eq!(mask[..5], [127; 5]);
    assert_eq!(mask[5..], [255; 15]);
    let m = f.metrics('x', f32::NAN);
    assert!(m.width <= 2)
}
#[test]
fn giant_letters_are_left_out() {
    // This made another library write behind its picture.
    let e = 4001;
    let giant = polygon(&[[0, 0], [e - 5, 1], [e, e], [3, e - 5]]);
    let f = Font::from_bytes(font(&[vec![], giant], 16)).unwrap();
    let l = f.letter('x', 64.);
    assert_eq!((l.0.width, l.1.len()), (0, 0));
    assert_eq!(l.0.advance_width, 2048.);
    let l = f.letter('x', 3.);
    assert_eq!(l.1.len(), l.0.width * l.0.height);
    assert!(l.0.width > 700)
}
#[test]
fn letters_of_letters_have_an_end() {
    let square = polygon(&[[0, 0], [0, 500], [500, 500], [500, 0]]);
    // It contains itself, and each level has many of the next.
    let own = Font::from_bytes(font(&[vec![], composite(&[1])], 1000)).unwrap();
    assert_eq!(own.metrics('x', 20.).width, 0);
    let many: Vec<_> = (2..8).map(|i| composite(&[i; 40])).collect();
    let mut glyphs = vec![vec![]];
    glyphs.extend(many);
    glyphs.push(square.clone());
    let f = Font::from_bytes(font(&glyphs, 1000)).unwrap();
    assert_eq!(f.metrics('x', 20.).width, 0);
    let f = Font::from_bytes(font(&[vec![], composite(&[2, 2]), square], 1000)).unwrap();
    assert_eq!(f.metrics('x', 20.).width, 10)
}
#[test]
fn damaged_fonts() {
    let square = polygon(&[[0, 0], [0, 500], [500, 500], [500, 0]]);
    let good = font(&[vec![], composite(&[2, 2]), square], 1000);
    for n in 0..good.len() {
        for v in [0, 1, 127, 128, 255] {
            let mut b = good.clone();
            b[n] = v;
            if let Some(f) = Font::from_bytes(b) {
                let l = f.letter('x', 20.);
                assert_eq!(l.1.len(), l.0.width * l.0.height)
            }
        }
        if let Some(f) = Font::from_bytes(good[..n].to_vec()) {
            f.letter('x', 20.);
        }
    }
}

#[test]
fn dictionary_keeps_operand_boundaries_across_escapes() {
    let d = dictionary(&[
        28, 1, 255, 29, 0, 1, 0, 2, 12, 36, 30, 0x12, 0x3f, 247, 0, 250, 255, 254, 2, 17, 140, 12,
    ]);
    assert_eq!(d[&1236], [511, 65538]);
    assert_eq!(d[&17], [0, 108, 1131, 0]);
    assert_eq!(d[&1200], [1]);
}

#[test]
fn composite_glyph_applies_scale_and_signed_translation() {
    let square = polygon(&[[0, 0], [0, 500], [500, 500], [500, 0]]);
    let mut child = composite(&[2]);
    child[11] |= 8;
    child[14] = 100;
    child[15] = (-100i8) as u8;
    child.extend(8192u16.to_be_bytes());
    let f = Font::from_bytes(font(&[vec![], child, square], 1000)).unwrap();
    let m = f.metrics('x', 20.);
    assert_eq!((m.xmin, m.ymin, m.width, m.height), (2, -2, 5, 5));
}

#[test]
fn windows_symbols_only_fall_back_when_the_mapping_allows_it() {
    let cmap = [
        0u16, 1, 3, 0, 0, 12, 4, 24, 0, 2, 2, 0, 0, 0xf041, 0, 0xf041, 0x0fc0, 0,
    ];
    let bytes = cmap.into_iter().flat_map(u16::to_be_bytes).collect();
    let data = Directory::new(pack(&[(b"cmap", bytes)])).unwrap();
    let mapping = Mapping::new(&data, 2).unwrap();
    assert_eq!(mapping.glyph(&data, 'A'), 1);
    assert_eq!(mapping.glyph(&data, 'B'), 0);
    assert_eq!(Mapping::new(&data, 1).unwrap().glyph(&data, 'A'), 0);
}
