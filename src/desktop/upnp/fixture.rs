//! Loopback media server for the desktop browser integration test.
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream, UdpSocket},
    time::Duration,
};

pub(super) fn serve(udp: UdpSocket, tcp: TcpListener, base: String) {
    let mut buf = [0; 8192];
    let (_, peer) = udp.recv_from(&mut buf).unwrap();
    for host in ["http://192.168.1.99", &base] {
        let msg = format!(
            "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:MediaServer:1\r\n\
                 Location: {host}/server.xml\r\n\r\n"
        );
        udp.send_to(msg.as_bytes(), peer).unwrap();
    }
    for step in 0..3 {
        let (mut stream, _) = tcp.accept().unwrap();
        let req = read_request(&mut stream, step, &mut buf);
        let body = response(step, &req, &base);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
}

fn read_request(stream: &mut TcpStream, step: usize, buf: &mut [u8]) -> String {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut req = String::new();
    while !req.contains(if step == 0 {
        "\r\n\r\n"
    } else {
        "</s:Envelope>"
    }) {
        let n = stream.read(buf).unwrap();
        assert!(n > 0);
        req.push_str(std::str::from_utf8(&buf[..n]).unwrap());
    }
    req
}

fn response(step: usize, req: &str, base: &str) -> String {
    // Literal wire responses keep the fixture independent of the player's
    // XML escaping code, including the second layer of DIDL escaping.
    match step {
        0 => concat!(
            "<service><serviceType>urn:schemas-upnp-org:service:ContentDirectory:2",
            "</serviceType><controlURL>/browse</controlURL></service>"
        )
        .into(),
        1 => {
            assert!(req.starts_with("POST /browse"));
            concat!(
                "<Result>&lt;container id=\"a&amp;amp;b\"&gt;",
                "&lt;dc:title&gt;Music&lt;/dc:title&gt;&lt;/container&gt;</Result>"
            )
            .into()
        }
        _ => {
            assert!(req.contains("<ObjectID>a&amp;b</ObjectID>"));
            format!(
                "<Result>&lt;item&gt;&lt;dc:title&gt;Track&lt;/dc:title&gt;\
                &lt;res&gt;http://192.168.1.99/bad&lt;/res&gt;\
                &lt;res&gt;{base}/track.mp3?a=1&amp;amp;b=2&lt;/res&gt;&lt;/item&gt;</Result>\
                <NumberReturned>1</NumberReturned><TotalMatches>4</TotalMatches>"
            )
        }
    }
}
