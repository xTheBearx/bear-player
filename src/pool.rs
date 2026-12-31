//! Threads that decode pictures side by side. A picture is decoded by one
//! job from top to bottom. Jobs of later pictures wait until the lines they
//! refer to are finished, so any stream gains, however it was encoded.
//!
//! Jobs start in the order they were given and wait only for earlier ones.
//! The oldest job therefore never waits, and there is always progress.
use std::{
    any::Any,
    cell::UnsafeCell,
    collections::VecDeque,
    ops::{Index, IndexMut, Range, RangeFrom},
    slice::SliceIndex,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
    },
};

static THREADS: AtomicUsize = AtomicUsize::new(0);
/// Choose how many threads decode, zero for as many as the machine has. Files
/// that are open already keep theirs.
#[doc(hidden)]
pub fn decoding_threads(n: usize) {
    THREADS.store(n, Relaxed)
}
/// Threads for a decoder: the choice of the program, that of the variable
/// BEAR_THREADS, or one for every processor.
pub(crate) fn threads() -> usize {
    static USUAL: OnceLock<usize> = OnceLock::new();
    if INSIDE.get() {
        return 1;
    }
    let n = match THREADS.load(Relaxed) {
        0 => *USUAL.get_or_init(|| {
            let wish = std::env::var("BEAR_THREADS").ok();
            wish.and_then(|v| v.trim().parse().ok())
                .filter(|&n| n > 0)
                .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
                .unwrap_or(1)
        }),
        n => n,
    };
    n.min(16)
}
thread_local! {
    /// This thread works for a crew, whose other threads are busy as well.
    static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// A lock whose data stays usable after a panic elsewhere.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// In tests, let other threads run at random moments to find races.
#[inline(always)]
fn shake() {
    #[cfg(debug_assertions)]
    {
        use std::cell::Cell;
        thread_local!(static SEED: Cell<u32> = const { Cell::new(1) });
        let v = SEED.get().wrapping_mul(1664525).wrapping_add(1013904223);
        SEED.set(v);
        if v >> 27 == 0 {
            std::thread::yield_now()
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    idle: usize,
    threads: usize,
    closed: bool,
}
#[derive(Default)]
struct Office {
    queue: Mutex<Queue>,
    bell: Condvar,
}
/// Threads of one decoder. They start when needed and end soon after the
/// crew is dropped, which does not wait for them.
pub(crate) struct Crew {
    office: Arc<Office>,
    size: usize,
}
impl Crew {
    /// A crew that keeps some processors busy. It has more threads than that,
    /// as some usually wait for the lines of others.
    pub fn new(busy: usize) -> Self {
        Self {
            office: Default::default(),
            size: if busy < 2 { 1 } else { busy + busy.div_ceil(2) },
        }
    }
    /// The number of threads.
    pub fn size(&self) -> usize {
        self.size
    }
    /// Run a job on another thread, or here if there is none.
    pub fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&Arc<AtomicBool>) -> Option<T> + Send + 'static,
    ) -> Ticket<T> {
        let stop = Arc::new(AtomicBool::new(false));
        let (promise, result) = promise();
        let ticket = Ticket {
            result,
            stop: stop.clone(),
        };
        let mut work: Job = Box::new(move || {
            // The caught panic counts as damage of the picture.
            let run = std::panic::AssertUnwindSafe(|| job(&stop));
            if let Ok(Some(v)) = std::panic::catch_unwind(run) {
                promise.keep(Mutex::new(Some(v)))
            }
        });
        if self.size < 2 {
            work();
            return ticket;
        }
        let mut q = lock(&self.office.queue);
        if q.idle <= q.jobs.len() && q.threads < self.size {
            let office = self.office.clone();
            let started = std::thread::Builder::new()
                .name("bear-picture".into())
                .stack_size(8 << 20)
                .spawn(move || office.serve());
            match started {
                Ok(_) => q.threads += 1,
                Err(_) if q.threads == 0 => {
                    drop(q);
                    work();
                    return ticket;
                }
                Err(_) => (),
            }
        }
        q.jobs
            .push_back(std::mem::replace(&mut work, Box::new(|| ())));
        drop(q);
        self.office.bell.notify_one();
        ticket
    }
}
impl Drop for Crew {
    fn drop(&mut self) {
        let mut q = lock(&self.office.queue);
        q.closed = true;
        let rest = std::mem::take(&mut q.jobs);
        drop(q);
        // Dropped jobs release those which wait for them.
        drop(rest);
        self.office.bell.notify_all()
    }
}
impl Office {
    fn serve(&self) {
        INSIDE.set(true);
        let mut q = lock(&self.queue);
        loop {
            if let Some(job) = q.jobs.pop_front() {
                drop(q);
                job();
                q = lock(&self.queue)
            } else if q.closed {
                return;
            } else {
                q.idle += 1;
                q = self.bell.wait(q).unwrap_or_else(|e| e.into_inner());
                q.idle -= 1
            }
        }
    }
}

struct Slot<T> {
    value: OnceLock<T>,
    /// Set after the value, or when there will be none.
    over: Progress,
}
/// The duty to deliver a value. Dropping it says that there is none.
pub(crate) struct Promise<T>(Arc<Slot<T>>);
/// A value that another job finds out.
pub(crate) struct Later<T>(Arc<Slot<T>>);
impl<T> Clone for Later<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
pub(crate) fn promise<T>() -> (Promise<T>, Later<T>) {
    let slot = Arc::new(Slot {
        value: OnceLock::new(),
        over: Progress::default(),
    });
    (Promise(slot.clone()), Later(slot))
}
impl<T> Promise<T> {
    pub fn keep(self, v: T) {
        let _ = self.0.value.set(v);
    }
}
impl<T> Drop for Promise<T> {
    fn drop(&mut self) {
        self.0.over.finish()
    }
}
impl<T> Later<T> {
    pub fn known(v: T) -> Self {
        let (promise, later) = promise();
        promise.keep(v);
        later
    }
    /// Wait for the value. None if its job failed.
    pub fn get(&self) -> Option<&T> {
        self.0.over.wait(1);
        self.0.value.get()
    }
}
/// The result of a job. Dropping it tells the job to stop.
pub(crate) struct Ticket<T> {
    result: Later<Mutex<Option<T>>>,
    stop: Arc<AtomicBool>,
}
impl<T> Ticket<T> {
    pub fn known(v: T) -> Self {
        Self {
            result: Later::known(Mutex::new(Some(v))),
            stop: Default::default(),
        }
    }
    /// Wait for the end of the job. None if it failed.
    pub fn wait(self) -> Option<T> {
        lock(self.result.get()?).take()
    }
}
impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed)
    }
}

/// How far a job has come. Counts only grow.
#[derive(Default)]
pub(crate) struct Progress {
    count: AtomicUsize,
    sleepers: AtomicUsize,
    lock: Mutex<()>,
    bell: Condvar,
}
impl Progress {
    /// Wait until the count is at least `n`.
    #[inline(always)]
    pub fn wait(&self, n: usize) {
        shake();
        if self.count.load(Acquire) < n {
            self.sleep(n)
        }
    }
    #[cold]
    fn sleep(&self, n: usize) {
        let mut guard = lock(&self.lock);
        // Either this thread sees the new count or `set` sees the sleeper,
        // because all four accesses have one order.
        self.sleepers.fetch_add(1, SeqCst);
        while self.count.load(SeqCst) < n {
            guard = self.bell.wait(guard).unwrap_or_else(|e| e.into_inner())
        }
        self.sleepers.fetch_sub(1, SeqCst);
    }
    pub fn set(&self, n: usize) {
        shake();
        if self.count.fetch_max(n, SeqCst) < n && self.sleepers.load(SeqCst) > 0 {
            // A sleeper holds the lock from its check until it sleeps.
            drop(lock(&self.lock));
            self.bell.notify_all()
        }
    }
    /// Nobody needs to wait any more.
    pub fn finish(&self) {
        self.set(usize::MAX)
    }
}
/// Ends all waiting for a picture when its job is over, however it ends.
/// Keep this behind the writers of the picture, so that it is dropped last.
pub(crate) struct Finish(pub Arc<Progress>);
impl Drop for Finish {
    fn drop(&mut self) {
        self.0.finish()
    }
}

/// Values that one `Writer` fills from start to end while other threads read
/// the finished part.
///
/// Everything before `open` is finished: nobody changes it again, and shared
/// references to it may be anywhere. The rest belongs to the writer alone.
pub(crate) struct Rows<T> {
    cells: Box<[UnsafeCell<T>]>,
    open: AtomicUsize,
}
// SAFETY: threads share only references to finished values, which nobody
// changes, and values move to the thread of the writer.
unsafe impl<T: Send + Sync> Sync for Rows<T> {}
impl<T> Rows<T> {
    /// Finished values. A range which is not finished is an error of the
    /// caller, who must have waited for it, and panics.
    #[inline(always)]
    pub fn read(&self, range: Range<usize>) -> &[T] {
        // This pairs with the store in `Writer::open`.
        let open = self.open.load(Acquire);
        assert!(range.start <= range.end && range.end <= open);
        // SAFETY: the range lies inside the buffer, as `open` does. The
        // writer gave up these values before it stored `open`.
        unsafe {
            let first = self.cells.as_ptr().add(range.start).cast::<T>();
            std::slice::from_raw_parts(first, range.end - range.start)
        }
    }
    #[inline(always)]
    pub fn get(&self, i: usize) -> &T {
        &self.read(i..i + 1)[0]
    }
    pub fn len(&self) -> usize {
        self.cells.len()
    }
    /// Everything that is finished by now.
    #[inline(always)]
    pub fn ready(&self) -> &[T] {
        self.read(0..self.open.load(Acquire))
    }
}
/// The only one who may change the unfinished part of some `Rows`.
pub(crate) struct Writer<T> {
    rows: Arc<Rows<T>>,
    /// Same as `rows.open`, which only this writer changes.
    base: usize,
}
impl<T> Writer<T> {
    /// All values from an index on, which must not be finished.
    #[inline(always)]
    pub fn from(&mut self, at: usize) -> &mut [T] {
        let n = self.rows.cells.len();
        assert!(self.base <= at && at <= n);
        // SAFETY: the range lies inside the buffer and behind `open`, where
        // only this writer has access. It is borrowed for as long as the
        // result lives, so there is no second reference.
        unsafe {
            let first = self.rows.cells.as_ptr().add(at);
            std::slice::from_raw_parts_mut(UnsafeCell::raw_get(first), n - at)
        }
    }
    /// All values, finished or not.
    #[inline(always)]
    pub fn all(&self) -> &[T] {
        // SAFETY: nobody can change a value while the writer is borrowed.
        unsafe {
            std::slice::from_raw_parts(self.rows.cells.as_ptr().cast::<T>(), self.rows.cells.len())
        }
    }
    /// The unfinished values and the index of the first one.
    #[inline(always)]
    pub fn tail(&mut self) -> (&mut [T], usize) {
        let base = self.base;
        (self.from(base), base)
    }
    /// Finish everything before an index and let other threads read it.
    pub fn open(&mut self, to: usize) {
        self.base = self.base.max(to.min(self.rows.cells.len()));
        self.rows.open.store(self.base, Release)
    }
    pub fn rows(&self) -> &Arc<Rows<T>> {
        &self.rows
    }
}
impl<T> Drop for Writer<T> {
    fn drop(&mut self) {
        self.open(usize::MAX)
    }
}

// A writer reads everything and changes what is unfinished.
impl<T, I: SliceIndex<[T]>> Index<I> for Writer<T> {
    type Output = I::Output;
    #[inline(always)]
    fn index(&self, i: I) -> &I::Output {
        &self.all()[i]
    }
}
impl<T> IndexMut<usize> for Writer<T> {
    #[inline(always)]
    fn index_mut(&mut self, i: usize) -> &mut T {
        &mut self.from(i)[0]
    }
}
impl<T> IndexMut<RangeFrom<usize>> for Writer<T> {
    #[inline(always)]
    fn index_mut(&mut self, r: RangeFrom<usize>) -> &mut [T] {
        self.from(r.start)
    }
}
impl<T> AsRef<[T]> for Writer<T> {
    fn as_ref(&self) -> &[T] {
        self.all()
    }
}
/// Values in rows, each of which can be waited for.
pub(crate) struct Field<T> {
    cells: Arc<Rows<T>>,
    rows: Arc<Progress>,
}
impl<T> Clone for Field<T> {
    fn clone(&self) -> Self {
        Self {
            cells: self.cells.clone(),
            rows: self.rows.clone(),
        }
    }
}
impl<T> Field<T> {
    /// Everything that is finished once there are at least `rows` rows.
    pub fn get(&self, rows: usize) -> &[T] {
        self.rows.wait(rows);
        self.cells.ready()
    }
    pub fn len(&self) -> usize {
        self.cells.len()
    }
}
/// Writes such rows.
pub(crate) struct FieldWriter<T> {
    pub cells: Writer<T>,
    end: Finish,
}
impl<T> FieldWriter<T> {
    pub fn new(cells: Writer<T>) -> Self {
        Self {
            cells,
            end: Finish(Default::default()),
        }
    }
    pub fn field(&self) -> Field<T> {
        Field {
            cells: self.cells.rows().clone(),
            rows: self.end.0.clone(),
        }
    }
    /// Publish all rows before one, which have `width` values each.
    pub fn finish(&mut self, rows: usize, width: usize) {
        self.cells.open(rows * width);
        self.end.0.set(rows)
    }
}

/// Buffers that wait for reuse. New ones cost much time to clear.
pub(crate) struct Shelf<T>(Mutex<Vec<Arc<Rows<T>>>>);
impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self(Default::default())
    }
}
impl<T: Clone> Shelf<T> {
    /// A writer for `n` values, which are any that were there before.
    pub fn writer(&self, n: usize, blank: T) -> Writer<T> {
        let mut shelf = lock(&self.0);
        // Buffers of another size belong to pictures of the past.
        shelf.retain(|r| r.len() == n || Arc::strong_count(r) > 1);
        let found = shelf.iter_mut().find_map(|r| {
            // One of another size may have come back just now.
            if r.len() != n {
                return None;
            }
            // Nobody else holds it, so nothing refers to its values.
            *Arc::get_mut(r)?.open.get_mut() = 0;
            Some(r.clone())
        });
        let rows = found.unwrap_or_else(|| {
            let cells = vec![blank; n].into_iter().map(UnsafeCell::new).collect();
            let rows = Arc::new(Rows {
                cells,
                open: AtomicUsize::new(0),
            });
            shelf.push(rows.clone());
            rows
        });
        Writer { rows, base: 0 }
    }
}
/// Large working memory of jobs, one piece for each that runs at a time.
#[derive(Default)]
pub(crate) struct Tools(Mutex<Vec<Box<dyn Any + Send>>>);
impl Tools {
    pub fn take<T: Any + Send + Default>(&self) -> Box<T> {
        let mut all = lock(&self.0);
        let found = all.iter().position(|b| b.is::<T>());
        let found = found.map(|i| all.swap_remove(i));
        drop(all);
        found.and_then(|b| b.downcast().ok()).unwrap_or_default()
    }
    pub fn give<T: Any + Send>(&self, tool: Box<T>) {
        lock(&self.0).push(tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Fill rows from those of the job before, like pictures do.
    fn chain(crew: &Crew, jobs: usize) -> Vec<u32> {
        const ROWS: usize = 40;
        const WIDTH: usize = 8;
        let shelf = Arc::new(Shelf::default());
        let mut before: Option<Field<u32>> = None;
        let mut tickets = VecDeque::new();
        let mut sums = vec![];
        for n in 0..jobs {
            let mut to = FieldWriter::new(shelf.writer(ROWS * WIDTH, 0));
            let from = before.replace(to.field());
            tickets.push_back(crew.run(move |_| {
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
            }));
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
}
