//! Validate the source pitch and buffer before uploading an SDL texture.

/// Give a whole picture to the graphics card. SDL reads as much as the size of
/// the texture says, so the data must not be shorter.
pub(crate) fn upload(
    tex: &mut sdl2::render::Texture,
    data: &[u8],
    line: usize,
) -> Result<(), String> {
    let q = tex.query();
    let size = (q.width, q.height);
    if !fits(size, q.format.byte_size_per_pixel(), line, data.len()) {
        return Err("The picture does not have its size".into());
    }
    tex.update(None, data, line).map_err(|e| e.to_string())
}

// SDL takes the pitch as a signed integer, including any row padding.
fn fits((width, height): (u32, u32), pixel: usize, pitch: usize, len: usize) -> bool {
    let Some(row) = (width as usize).checked_mul(pixel) else {
        return false;
    };
    pitch >= row
        && i32::try_from(pitch).is_ok()
        && pitch.checked_mul(height as usize).is_some_and(|n| n <= len)
}

#[test]
fn texture_pitch_must_fit_sdl_and_the_entire_buffer() {
    assert!(fits((3, 2), 3, 9, 18));
    assert!(fits((3, 2), 3, 12, 24));
    assert!(!fits((3, 2), 3, 12, 23));
    assert!(!fits((3, 2), 3, 8, 24));
    assert!(!fits((3, 2), 3, i32::MAX as usize + 1, usize::MAX));
    assert!(!fits((3, 2), usize::MAX, 12, usize::MAX));
}
