//! Verify exact cutting, container round trips and cleanup after cancellation.
use super::*;

fn clip(path: PathBuf) -> Clip {
    Clip {
        path,
        start: 0.25,
        end: 0.75,
        track: 0,
        cancel: Arc::default(),
    }
}

fn stereo() -> Media {
    let mut media = Media::default();
    media.rate = 8000;
    media.samples.extend_from_slice(&vec![[0.25, -0.5]; 8000]);
    media
}

#[test]
fn original_pcm_samples_are_retained_without_overwriting_the_input() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("sound.wav");
    let mut data = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    data.extend(8000u32.to_le_bytes());
    data.extend(24000u32.to_le_bytes());
    data.extend(b"\x03\0\x18\0data");
    data.extend(24000u32.to_le_bytes());
    data.extend((0..24000).map(|i| i as u8));
    data[4..8].copy_from_slice(&24036u32.to_le_bytes());
    fs::write(&source, &data).unwrap();
    let path = clip(source.clone()).export().unwrap();
    let output = fs::read(path).unwrap();
    assert_eq!(fs::read(source).unwrap(), data);
    assert_eq!(&output[44..], &data[6044..18044]);
    assert_eq!(&output[4..8], &12036u32.to_le_bytes());
    assert_eq!(&output[40..44], &12000u32.to_le_bytes());
}

#[test]
fn y4m_keeps_frame_tags_and_removes_incomplete_exports() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("film.y4m");
    let head = "YUV4MPEG2 W2 H1 Cmono F4:1\n";
    let frames = "FRAME\n01FRAME Xtag\n23FRAME\n45FRAME\n67";
    fs::write(&source, format!("{head}{frames}")).unwrap();
    let path = clip(source.clone()).export().unwrap();
    let data = fs::read_to_string(&path).unwrap();
    assert_eq!(data, format!("{head}FRAME Xtag\n23FRAME\n45"));
    fs::remove_file(path).unwrap();
    fs::write(&source, format!("{head}FRAME\n0")).unwrap();
    assert!(clip(source.clone()).export().is_err());
    let cancelled = clip(source);
    cancelled.cancel.store(true, Ordering::Relaxed);
    assert!(cancelled.export().is_err());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    assert!(!local(Path::new("https://host/secret.mov")));
    assert!(!local(Path::new("//host/share/clip.mp4")));
}

#[test]
fn rendered_stereo_wave_has_the_requested_samples() {
    let mut out = tempfile::tempfile().unwrap();
    let reader = Playback::new(stereo()).unwrap();
    let clip = clip("sound.flac".into());
    assert_eq!(render::export(&clip, &mut out, reader).unwrap(), "wav");
    assert_eq!(out.metadata().unwrap().len(), 44 + 4000 * 4);
}

#[test]
fn avi_round_trip_preserves_picture_rows_and_stereo_timing() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("clip.avi");
    let mut source = stereo();
    source.w = 2;
    source.h = 2;
    source.fps = 4.;
    let picture = vec![2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2, 3];
    source.frames = vec![picture.clone(); 4];
    let reader = Playback::new(source).unwrap();
    let clip = clip("film.mp4".into());
    let mut output = File::create_new(&path).unwrap();
    let ext = render::export(&clip, &mut output, reader).unwrap();
    assert_eq!(ext, "avi");
    drop(output);
    let data = fs::read(&path).unwrap();
    assert_eq!(data[4..8], ((data.len() - 8) as u32).to_le_bytes());
    let mut media = Media::playback(&path).unwrap();
    assert_eq!((media.w, media.h, media.rate), (2, 2, 8000));
    assert!((media.duration() - 0.5).abs() < 0.001);
    media.prepare(0).unwrap();
    assert_eq!(media.frames[0], picture);
}
