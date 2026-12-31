//! Schedule software VP9 jobs without waiting for dependency rows.
use super::*;

struct Job {
    task: Task,
    after: Promise<Probs>,
    data: Vec<u8>,
    order: Order,
}
impl Job {
    fn run(self, shop: &Shop, stop: &Arc<AtomicBool>) -> Option<()> {
        let Self {
            task,
            after,
            data,
            order,
        } = self;
        task.run(
            &data,
            shop,
            Schedule {
                order,
                stop: Some(stop),
            },
            after,
        )
    }
}
#[derive(Default)]
struct Packet {
    shown: Option<Arc<Frame>>,
    before: Vec<Ticket<()>>,
    last: Option<Job>,
}
impl Packet {
    fn push(&mut self, decoder: &mut Decoder, crew: &Crew, h: Header, data: &[u8]) -> Option<()> {
        let (show, adapts) = (h.show, !h.error_resilient && !h.parallel);
        let (task, outcome, after) = decoder.prepare(h)?;
        let order = if adapts && crew.size() > 1 {
            Order::Split
        } else {
            Order::Rows
        };
        if show {
            self.shown = Some(outcome.frame.clone())
        }
        decoder.accept(&task.h, outcome);

        let job = Job {
            task,
            after,
            data: data.to_vec(),
            order,
        };
        if let Some(job) = self.last.replace(job) {
            let shop = decoder.shop.clone();
            self.before.push(crew.run(move |stop| job.run(&shop, stop)))
        }
        Some(())
    }
    fn finish(
        self,
        mut m: Media,
        shop: &Shop,
        stop: &Arc<AtomicBool>,
        wanted: bool,
    ) -> Option<Shot> {
        if let Some(job) = self.last {
            job.run(shop, stop)?
        }
        for t in self.before {
            t.wait()?
        }
        let mut shot = Shot::default();
        if let Some(f) = self.shown {
            f.lines.wait(usize::MAX);
            shot.show(wanted, move || output(&mut m, &f).map(|_| m))?
        }
        Some(shot)
    }
}
impl Decoder {
    /// Start jobs that decode the frames of a packet. The result is that of
    /// the last one. None if the packet needs `packet`, which the caller must
    /// then apply to the state before.
    pub(crate) fn start(
        &mut self,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        if let Some(card) = self.card.clone() {
            return self.send(&card, m, data, (crew, wanted));
        }
        self.hidden = false;

        let mut packet = Packet::default();
        for data in frames(data)? {
            match self.next(data)? {
                Next::Repeat(f) => packet.shown = Some(f),
                Next::Decode(h) => packet.push(self, crew, *h, data)?,
            }
        }
        match &packet.shown {
            None => self.hidden = true,
            Some(f) if m.w == 0 => (m.w, m.h) = (f.planes[0].w, f.planes[0].h),
            _ => (),
        }
        let (m, shop) = (m.apart(), self.shop.clone());

        Some(crew.run(move |stop| packet.finish(m, &shop, stop, wanted)))
    }
}
