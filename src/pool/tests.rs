//! Check worker lifetimes, cancellation and row buffer ownership.

use super::{Crew, Field, FieldWriter, Shelf, Ticket, promise};
use std::time::{Duration, Instant};
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering::Relaxed},
};

const ROWS: usize = 40;
const WIDTH: usize = 8;
fn write_rows(mut to: FieldWriter<u32>, from: Option<Field<u32>>, n: usize) -> Option<u32> {
    for y in 0..ROWS {
        // Reach ahead, as vectors do.
        let last = (y + n % 7).min(ROWS - 1);
        for x in 0..WIDTH {
            let old = from
                .as_ref()
                .map_or(1, |f| f.get(last + 1)[last * WIDTH + x]);
            to.cells[y * WIDTH + x] = old.wrapping_mul(31).wrapping_add((x * y) as u32)
        }
        to.finish(y + 1, WIDTH)
    }
    Some(
        to.cells
            .all()
            .iter()
            .fold(0, |a: u32, v| a.wrapping_add(*v)),
    )
}
/// Fill rows from those of the job before, like pictures do.
fn chain(crew: &Crew, jobs: usize) -> Vec<u32> {
    let shelf = Arc::new(Shelf::default());
    let mut before: Option<Field<u32>> = None;
    let mut tickets = VecDeque::new();
    let mut sums = vec![];
    for n in 0..jobs {
        let to = FieldWriter::new(shelf.writer(ROWS * WIDTH, 0));
        let from = before.replace(to.field());
        tickets.push_back(crew.run(move |_| write_rows(to, from, n)));
        if tickets.len() > 6 {
            sums.extend(tickets.pop_front().unwrap().wait())
        }
    }
    sums.extend(tickets.into_iter().filter_map(Ticket::wait));
    sums
}
#[test]
fn jobs_that_follow_each_other() {
    let expected = chain(&Crew::new(1), 200);
    assert_eq!(expected.len(), 200);
    for size in [2, 3, 4, 7] {
        assert_eq!(chain(&Crew::new(size), 200), expected)
    }
}
#[test]
fn a_panic_is_an_error_of_one_job() {
    for size in [1, 3] {
        let crew = Crew::new(size);
        let (promise, later) = promise::<u8>();
        let bad = crew.run(move |_| -> Option<u8> {
            let _promise = promise;
            panic!("on purpose")
        });
        // This one waits for a value that never comes.
        let next = crew.run(move |_| later.get().copied());
        let good = crew.run(|_| Some(3));
        assert_eq!(bad.wait(), None);
        assert_eq!(next.wait(), None);
        assert_eq!(good.wait(), Some(3));
    }
}
#[test]
fn dropping_a_crew_ends_its_threads() {
    let crew = Crew::new(3);
    let office = Arc::downgrade(&crew.office);
    let (promise, later) = promise::<()>();
    for _ in 0..8 {
        let later = later.clone();
        drop(crew.run(move |_| later.get().copied()))
    }
    // Neither busy threads nor waiting jobs block this.
    drop(crew);
    drop(promise);
    let start = Instant::now();
    while office.upgrade().is_some() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1))
    }
}
#[test]
fn dropped_tickets_stop_their_jobs() {
    let crew = Crew::new(2);
    let (promise, later) = promise();
    let ticket = crew.run(move |stop| {
        while !stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(1))
        }
        promise.keep(());
        Some(())
    });
    drop(ticket);
    assert!(later.get().is_some())
}
#[test]
#[should_panic]
fn unfinished_values_cannot_be_read() {
    let mut w = Shelf::default().writer(8, 0u8);
    w.open(4);
    assert_eq!(w.rows().read(0..4), [0; 4]);
    w.rows().read(3..5);
}
#[test]
#[should_panic]
fn finished_values_cannot_be_changed() {
    let mut w = Shelf::default().writer(8, 0u8);
    w.open(4);
    w[3] = 1
}
#[test]
fn buffers_have_the_size_asked_for() {
    // Others release buffers of both sizes meanwhile.
    let shelf = Arc::new(Shelf::default());
    let crew = Crew::new(3);
    for i in 0..5000 {
        let n = 8 + i / 3 % 2;
        let w = shelf.writer(n, 0u8);
        assert_eq!(w.all().len(), n);
        drop(crew.run(move |_| {
            drop(w);
            Some(())
        }))
    }
}
#[test]
fn buffers_return_when_nobody_reads_them() {
    let shelf = Shelf::default();
    let w = shelf.writer(8, 0u8);
    let rows = w.rows().clone();
    drop(w);
    let first = Arc::as_ptr(&rows);
    assert_ne!(Arc::as_ptr(shelf.writer(8, 0).rows()), first);
    drop(rows);
    assert_eq!(Arc::as_ptr(shelf.writer(8, 0).rows()), first);
}
