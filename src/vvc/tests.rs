use super::*;
fn streams() -> Vec<std::path::PathBuf> {
    let filter = std::env::var("BEAR_VVC_ONLY").unwrap_or_default();
    let mut list = vec![];
    for dir in std::env::var("BEAR_VVC_STREAMS")
        .unwrap_or_default()
        .split(':')
    {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_some_and(|e| e == "bit")
                && path.to_string_lossy().contains(&filter)
            {
                list.push(path)
            }
        }
    }
    list.sort();
    list
}
#[test]
#[ignore]
fn headers() {
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let mut d = Decoder::default();
        let mut m = Media::default();
        let (mut good, mut bad) = (0, vec![]);
        for (i, u) in units(&data).enumerate() {
            if d.nal(&mut m, u).is_some() {
                good += 1
            } else {
                bad.push((i, u[1] >> 3))
            }
        }
        let s = d.sequences.iter().flatten().next();
        println!(
            "{} good {good} bad {} {:?} profile {:?} {:?}",
            path.file_name().unwrap().display(),
            bad.len(),
            &bad[..bad.len().min(6)],
            s.map(|s| (s.1.profile, s.1.format, s.1.depth)),
            d.shape()
        );
    }
}
