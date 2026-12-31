//! Loopback media server for the desktop browser integration test.
use super::*;

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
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
    match step {
        0 => format!(
            "<service><serviceType>{TYPE}2</serviceType>\
                     <controlURL>/browse</controlURL></service>"
        ),
        1 => {
            assert!(req.starts_with("POST /browse"));
            format!(
                "<Result>{}</Result>",
                escape("<container id=\"a&amp;b\"><dc:title>Music</dc:title></container>")
            )
        }
        _ => {
            assert!(req.contains("<ObjectID>a&amp;b</ObjectID>"));
            format!(
                "<Result>{}</Result><NumberReturned>1</NumberReturned>\
                         <TotalMatches>4</TotalMatches>",
                escape(&format!(
                    "<item><dc:title>Track</dc:title>\
                             <res>http://192.168.1.99/bad</res>\
                             <res>{base}/track.mp3?a=1&amp;b=2</res></item>"
                ))
            )
        }
    }
}
