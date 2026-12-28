// Compare the bounded desktop playback path with a complete decode of short fixtures.
use bear_player::Media;
use std::path::Path;
fn main() {
    if let Some(dir) = std::env::var_os("BEAR_TEST_CACHE") {
        bear_player::set_index_directory(dir.into()).unwrap();
    }
    let mut paths = std::env::args().skip(1).peekable();
    let exact_audio = paths.next_if(|s| s == "--exact-audio").is_some();
    assert!(paths.peek().is_some(), "expected at least one fixture");
    for name in paths {
        let path = Path::new(&name);
        let reference = if name.ends_with("VIDEO_TS.IFO") {
            path.with_file_name("audio.vob")
        } else if name.ends_with("Title 01 Angle 2.dvd") {
            path.parent().unwrap().with_file_name("second.vob")
        } else if name.ends_with("sparse.mp4") {
            path.with_file_name("movie.mp4")
        } else {
            path.to_path_buf()
        };
        let all = Media::open(&reference).unwrap();
        let mut live = Media::playback(path).unwrap();
        if name.ends_with("VIDEO_TS.IFO") {
            assert_eq!(live.chapters().len(), 2);
            assert_eq!(live.chapters()[1].0, 0.2);
            let title = bear_player::dvd::titles(path).unwrap().remove(0);
            let buttons = bear_player::dvd::menu(&title);
            assert_eq!(buttons[0].1, title);
            let disc: Vec<_> = buttons
                .iter()
                .filter(|row| row.0.starts_with("Disc "))
                .collect();
            assert_eq!(disc.len(), 1);
            assert_eq!(disc[0].0, "Disc 2 · Title 2 / Chapter 1");
            assert_eq!(disc[0].1, title);
            assert_eq!(bear_player::dvd::menu_at(&title, 0.199), buttons);
            let later = bear_player::dvd::menu_at(&title, 0.2);
            assert_eq!(later.len(), buttons.len() + 1);
            assert_eq!(later.last().unwrap().1, title);
            assert_eq!(later.last().unwrap().2, 0.);
            assert!(later[later.len() - 2].0.starts_with("Root 2 "));
            assert!(buttons.last().unwrap().0.starts_with("Root 4 "));
            assert!(later.last().unwrap().0.starts_with("Root 4 "));
            if path.parent().unwrap().ends_with("angles") {
                assert_eq!(buttons.len(), 5);
                let mut nav = bear_player::dvd::Navigation::default();
                assert!(nav.enter(&title).is_none());
                let (choices, _) = nav.presentation(&title, 0.2);
                assert_eq!(choices, later);
                assert!(nav.finish(&title).is_none());
                nav.activate(choices.len() - 1);
                let (branch, time) = nav.finish(&title).unwrap();
                assert_eq!(branch, title);
                assert_eq!(time, 0.2);
                let (reopened, _) = nav.presentation(&title, 0.);
                assert!(reopened.iter().any(|v| v.0.starts_with("Root 3 ")));
                nav.enter(Path::new("another.mp4"));
                assert_eq!(nav.presentation(&title, 0.).0, buttons);
                let (actions, picture) = bear_player::dvd::presentation(&title, 0.);
                assert_eq!(actions, buttons);
                let menu = path.with_file_name("VTS_01_0.VOB");
                if menu.metadata().unwrap().len() > 2048 {
                    let set = path.with_file_name("VTS_02_0.IFO");
                    let titles = bear_player::dvd::titles(&set).unwrap();
                    assert_eq!(titles.len(), 2);
                    assert!(nav.enter(&titles[0]).is_none());
                    let (other, t) = nav.finish(&titles[0]).unwrap();
                    assert_eq!((other.as_path(), t), (titles[1].as_path(), 0.2));
                    let mut branched = Media::playback(&other).unwrap();
                    assert!(branched.is_streaming());
                    branched.prepare(5).unwrap();
                    assert!(branched.frames[0] == all.frames[5]);
                    let mut pic = picture.unwrap();
                    assert_eq!((pic.width, pic.height), (160, 120));
                    assert!(pic.rgb == all.frames[0], "DVD menu first frame");
                    let lit = pic.composite(Some(3));
                    for y in 8..10 {
                        let start = (160 * y + 16) * 3;
                        assert_eq!(&lit[start..start + 6], &[255; 6]);
                    }
                    assert!(pic.composite(Some(4)).as_ref() == pic.rgb);
                    for i in [1, 3, 4, 0, 2, 15, 47, 59] {
                        assert!(pic.advance(std::time::Duration::from_millis(i * 40)));
                        assert!(pic.rgb == all.frames[i as usize], "menu frame {i}");
                        assert!(!pic.advance(std::time::Duration::from_millis(i * 40 + 1)));
                    }
                    assert!(pic.advance(std::time::Duration::from_millis(2400)));
                    assert!(pic.rgb == all.frames[0], "DVD menu first frame");
                    assert_eq!(
                        pic.buttons,
                        vec![(3, [16, 8, 144, 28]), (4, [16, 86, 144, 106])]
                    );
                } else {
                    assert!(picture.is_none());
                }
                assert_eq!(buttons[1].1, title.with_file_name("Title 01 Angle 2.dvd"));
                let alternate = bear_player::dvd::menu(&buttons[1].1);
                assert_eq!(alternate[3].1, buttons[1].1);
                assert_eq!(alternate[3].2, 0.2);
            }
            assert_eq!(buttons.last().unwrap().2, 0.2);
            assert_eq!(Media::playback(&title).unwrap().duration(), live.duration());
        }
        assert!(
            live.is_streaming(),
            "{name} silently fell back to full decoding"
        );
        assert_eq!(all.duration(), live.duration(), "{name}");
        let count = all.samples.len();
        if exact_audio {
            assert!(count > 0, "{name} has no audio");
            assert_eq!(live.rate, all.rate, "{name} sample rate");
            // Seek to the final sample before any sequential reads have
            // populated the history cache. Then compare every sample,
            // including both sides of each refill and several back-seeks.
            for n in [count - 1, count / 2, 0]
                .into_iter()
                .chain(0..count)
                .chain([count - 1, count / 3, count / 2, 0])
            {
                let pair = live.sample(n).unwrap();
                assert_eq!(
                    pair.map(f32::to_bits),
                    all.samples[n].map(f32::to_bits),
                    "{name} sample {n}: {pair:?} vs {:?}",
                    all.samples[n]
                );
                assert!(live.samples.len() <= 65536);
            }
        } else if count > 0 {
            for n in (0..count)
                .step_by(401)
                .chain([count - 1, 0, count / 2, count - 1, 1])
            {
                let pair = live.sample(n).unwrap();
                for j in 0..2 {
                    assert!(
                        (pair[j] - all.samples[n][j]).abs() < 0.001,
                        "{name} sample {n} {:?} {:?}",
                        pair,
                        all.samples[n]
                    )
                }
                assert!(live.samples.len() <= 65536);
            }
        }
        let count = all.frames.len();
        if path.ends_with("late-video.wmv") {
            // The audio presentation origin follows 93 ms of WMA priming.
            for media in [&all, &live] {
                assert_eq!(media.timeline.frame(0.106, media.fps), 0);
                assert_eq!(media.timeline.frame(0.108, media.fps), 1);
                assert_eq!(media.timeline.frame(0.148, media.fps), 2);
            }
        }
        if path.file_stem().is_some_and(|s| s == "vfr") {
            for i in 0..count {
                let t = (i + i / 2) as f64 / 25.;
                assert!((live.timeline.start(i, live.fps) - t).abs() < 0.0001);
                assert_eq!(live.timeline.frame(t + 0.001, live.fps), i);
                if i > 0 {
                    assert_eq!(live.timeline.frame(t - 0.001, live.fps), i - 1);
                }
            }
        }
        if count > 0 {
            for n in (0..count).chain([count - 1, 0, count / 2, 0]) {
                live.prepare(n).unwrap();
                assert_eq!(live.frames.len(), 1, "{name}");
                assert!(live.frames[0] == all.frames[n], "{name} frame {n}")
            }
        }
        if path
            .file_stem()
            .is_some_and(|v| v.to_string_lossy().starts_with("bidirectional-"))
        {
            for n in (0..count).rev() {
                live.prepare(n).unwrap();
                assert!(live.frames[0] == all.frames[n], "{name} reverse frame {n}");
            }
        }
        println!("Seek OK {name}")
    }
}
