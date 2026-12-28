// Print the same information carried by each desktop video queue entry.
use bear_player::Media;
fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut media = Media::playback(std::path::Path::new(&args.next().unwrap())).unwrap();
    for arg in args {
        let frame = arg.to_str().unwrap().parse().unwrap();
        media.prepare(frame).unwrap();
        let info = media.info.as_ref().unwrap();
        assert_eq!(
            info.blocks.len(),
            media.w.div_ceil(16) * media.h.div_ceil(16)
        );
        assert!(info.blocks.iter().all(|b| (-24..=51).contains(&b.qp)));
        let moving = info
            .blocks
            .iter()
            .filter(|b| b.motion.iter().flatten().any(|&v| v != [0, 0]))
            .count();
        println!("{} {} {} {}", frame, info.kind, info.bytes, moving)
    }
}
