use bear_player::{Media, text};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};
fn serve(data: Vec<(&'static str, Vec<u8>)>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = thread::spawn(move || {
        let start = Instant::now();
        for (path, bytes) in data {
            let mut client = loop {
                if let Ok((client, _)) = listener.accept() {
                    break client;
                }
                assert!(start.elapsed() < Duration::from_secs(20));
                thread::sleep(Duration::from_millis(5))
            };
            client.set_nonblocking(false).unwrap();
            let mut line = vec![];
            while !line.ends_with(b"\r\n\r\n") {
                let mut v = [0];
                client.read_exact(&mut v).unwrap();
                line.push(v[0]);
            }
            assert!(
                String::from_utf8(line)
                    .unwrap()
                    .starts_with(&format!("GET /{path} "))
            );
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            for chunk in bytes.chunks(51) {
                client.write_all(chunk).unwrap()
            }
        }
    });
    (url, task)
}
#[test]
fn network_paths() {
    let mut silence = vec![0u8; 417];
    silence[..4].copy_from_slice(&[255, 251, 144, 0]);
    let reference = Media::decode(&silence).unwrap();
    let (url, server) = serve(vec![
        ("sample.mp3", silence.clone()),
        ("station", silence.repeat(4)),
        (
            "index.m3u8",
            b"#EXTM3U\n#EXTINF:1,\npart0.mp3\n#EXTINF:1,\npart1.mp3\n#EXT-X-ENDLIST\n".to_vec(),
        ),
        ("part0.mp3", silence.clone()),
        ("part1.mp3", silence),
    ]);
    let load = |url: String| Media::playback_track(Path::new(&url), 0).unwrap();
    let mut file = load(format!("{url}/sample.mp3"));
    assert_eq!(file.sample(1111).unwrap(), [0.; 2]);
    let mut radio = load(format!("radio+{url}/station"));
    assert!(radio.is_radio());
    for _ in 0..4 {
        assert_eq!(radio.radio_packet().unwrap().unwrap(), reference.samples)
    }
    assert!(radio.radio_packet().unwrap().is_none());
    let mut hls = load(format!("{url}/index.m3u8"));
    assert_eq!(hls.duration(), reference.duration() * 2.);
    assert_eq!(hls.sample(2000).unwrap(), [0.; 2]);
    server.join().unwrap();
    assert_eq!(
        text::parse_playlist(Path::new("x.m3u"), &url, true),
        vec![Path::new(&url)]
    );
}
