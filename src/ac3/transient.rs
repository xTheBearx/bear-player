//! E-AC-3 transient correction on original samples before mixing.

#[derive(Default)]
pub(super) struct Transient {
    // A short delay line of original, pre-downmix samples. The longest
    // synthesis delay is 256 + 508 samples. Never feed a fade back into it.
    history: Vec<f64>,
    cursor: usize,
    events: Vec<Correction>,
}
struct Correction {
    remaining: usize,
    span: usize,
    lag: usize,
}
impl Transient {
    pub(super) fn finish_frame(&mut self) {
        self.events.retain(|event| event.remaining > 0);
    }

    pub(super) fn schedule(&mut self, onset: usize, extension: usize) {
        // The affected interval begins one block before the onset block.
        let pre = 256 + onset % 256;
        self.events.push(Correction {
            remaining: onset,
            span: pre + extension + 256,
            lag: 256 + pre - extension,
        });
    }
    pub(super) fn sample(&mut self, x: f64) -> f64 {
        if self.history.is_empty() {
            self.history.resize(768, 0.);
        }
        let mut value = x;
        for event in &mut self.events {
            let n = event.remaining;
            if n == 0 {
                continue;
            }
            event.remaining -= 1;
            if n > event.span {
                continue;
            }
            let phase = if n <= 128 {
                (n - 1) as f64 / 127.
            } else {
                ((event.span - n) as f64 / 255.).min(1.)
            };
            let blend = 0.5 - 0.5 * (std::f64::consts::PI * phase).cos();
            let prior = self.history[(self.cursor + 768 - event.lag) % 768];
            value += (prior - value) * blend;
        }
        self.history[self.cursor] = x;
        self.cursor = (self.cursor + 1) % 768;
        value
    }
}

#[test]
fn corrections_expire_on_a_frame_boundary() {
    let mut line = Transient::default();
    line.schedule(0, 0);
    line.schedule(4, 3);
    line.finish_frame();
    assert_eq!(line.events.len(), 1);
    for _ in 0..4 {
        line.sample(0.);
    }
    line.finish_frame();
    assert!(line.events.is_empty());
    assert_eq!(line.sample(1.), 1.);
}
