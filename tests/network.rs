// Check remote playback, playlists and streaming with local servers.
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
#[test]
fn scan_requires_a_complete_download_before_decoding() {
    use bear_player::network::{Source, fetch};
    for ended in [true, false] {
        let mut playlist = b"#EXTM3U\n#EXTINF:1,\npart.mp3\n".to_vec();
        if ended {
            playlist.extend_from_slice(b"#EXT-X-ENDLIST\n");
        }
        // This is deliberately not audio. The caller must receive the
        // untouched bytes for scanning before a media parser runs.
        let part = b"data for scanner";
        let (url, server) = serve(vec![("index.m3u8", playlist), ("part.mp3", part.to_vec())]);
        let result = fetch(
            Path::new(&format!("{url}/index.m3u8")),
            0,
            Default::default(),
            true,
        );
        server.join().unwrap();
        if ended {
            let Source::File(temp) = result.unwrap() else {
                panic!("expected a completed file")
            };
            assert_eq!(std::fs::read(temp.path()).unwrap(), part);
        } else {
            assert!(matches!(result,Err(e) if e.contains("complete file")));
        }
    }
}
fn rtp(seq: u16, time: u32, pt: u8) -> Vec<u8> {
    let mut pkt = vec![0x80, pt];
    pkt.extend(seq.to_be_bytes());
    pkt.extend(time.to_be_bytes());
    pkt.extend(1u32.to_be_bytes());
    pkt.extend([0x40, 0, 0xc0, 0]);
    pkt
}
#[test]
fn rtsp_interleaved() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("rtsp://{}/sample", listener.local_addr().unwrap());
    let job = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for (i, method) in ["DESCRIBE", "SETUP", "PLAY", "TEARDOWN"].iter().enumerate() {
            let mut buf = vec![];
            while !buf.ends_with(b"\r\n\r\n") {
                let mut v = [0];
                stream.read_exact(&mut v).unwrap();
                buf.push(v[0])
            }
            let request = String::from_utf8(buf).unwrap();
            assert!(request.starts_with(method));
            if i > 1 {
                assert!(request.contains("Session: bear-test"))
            }
            if i == 3 {
                break;
            }
            let body = if i == 0 {
                "v=0\r\nm=audio 0 RTP/AVP 96\r\na=rtpmap:96 L16/48000/1\r\na=control:audio\r\n"
            } else {
                ""
            };
            let extra = if i == 1 {
                "Transport: RTP/AVP/TCP;unicast;interleaved=2-3\r\n\
                    Session: bear-test;timeout=60\r\n"
            } else {
                ""
            };
            write!(
                stream,
                "RTSP/1.0 200 OK\r\nCSeq: {}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
                i + 1,
                body.len()
            )
            .unwrap();
            if i == 2 {
                for (seq, t) in [(65535, u32::MAX - 1), (0, 0), (0, 0), (2, 4)] {
                    stream.write_all(&[36, 2, 0, 16]).unwrap();
                    stream.write_all(&rtp(seq, t, 96)).unwrap()
                }
            }
        }
    });
    let mut m = Media::playback_track(Path::new(&url), 0).unwrap();
    assert_eq!(m.rate, 48000);
    for _ in 0..2 {
        assert_eq!(m.radio_packet().unwrap().unwrap(), [[0.5; 2], [-0.5; 2]])
    }
    assert_eq!(
        m.radio_packet().unwrap().unwrap(),
        [[0.; 2], [0.; 2], [0.5; 2], [-0.5; 2]]
    );
    drop(m);
    job.join().unwrap();
}
#[test]
fn udp_audio() {
    use std::net::UdpSocket;
    let addr = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    let job = thread::spawn(move || {
        for seq in 0..15 {
            thread::sleep(Duration::from_millis(10));
            sender.send_to(&rtp(seq, seq as u32 * 2, 11), addr).unwrap();
        }
    });
    let mut m = Media::playback_track(Path::new(&format!("rtp://{addr}")), 0).unwrap();
    assert_eq!(m.rate, 44100);
    assert_eq!(m.radio_packet().unwrap().unwrap(), [[0.5; 2], [-0.5; 2]]);
    job.join().unwrap();
}

#[test]
fn udp_audio_reorders_then_conceals_loss() {
    use std::net::UdpSocket;
    let addr = UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    let job = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        for (seq, ts) in [(65534, 0), (0, 4), (0, 4), (65535, 2), (2, 8)] {
            sender.send_to(&rtp(seq, ts, 11), addr).unwrap();
        }
    });
    let mut m = Media::playback_track(Path::new(&format!("rtp://{addr}")), 0).unwrap();
    for _ in 0..3 {
        assert_eq!(m.radio_packet().unwrap().unwrap(), [[0.5; 2], [-0.5; 2]]);
    }
    assert_eq!(
        m.radio_packet().unwrap().unwrap(),
        [[0.; 2], [0.; 2], [0.5; 2], [-0.5; 2]]
    );
    job.join().unwrap();
}
