//! Measure frame throughput in process and across the worker boundary.

use super::*;
/// Pictures per second from the start of a film, with the colours that a
/// kind of card converts, here and by the worker.
#[test]
#[ignore = "requires BEAR_TEST_WORKER, and a film by BEAR_FILM to measure"]
fn pictures_per_second() {
    let path = PathBuf::from(std::env::var_os("BEAR_FILM").unwrap());
    let job = Request {
        slide: 5.,
        cancel: Arc::default(),
        path: path.clone(),
        track: 0,
        reply: mpsc::channel().0,
    };
    for card in [Card::Nothing, Card::Any] {
        for worker in [false, true] {
            let mut m = if worker {
                load(&job, &Mutex::default(), true).unwrap()
            } else {
                Playback::new(Media::playback(&path).unwrap()).unwrap()
            };
            m.keep_planes(card);
            m.seek(0.);
            let start = Instant::now();
            let mut n = 0;
            while start.elapsed() < Duration::from_secs(5) {
                let time = m.timeline.start(n, m.fps) + 1e-4;
                if time >= m.duration() {
                    break;
                }
                if m.poll(time).unwrap() {
                    n += 1
                } else {
                    std::thread::sleep(Duration::from_micros(200))
                }
            }
            let speed = n as f64 / start.elapsed().as_secs_f64();
            println!("{card:?} worker {worker}: {speed:.0} pictures/s");
        }
    }
}
