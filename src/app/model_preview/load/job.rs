//! Work of a preview on a thread ([`LoadJob`]): a level, an object, a list, a
//! clip. Whoever wants the result holds the job; dropping it ends the work.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use blam_render::main::load_pool::panic_detail;
use blam_render::main::preview_load::{Cancel, LoadError, LoadProgress};
use eframe::egui;

use crate::app::ui_kit::pace;

/// Work on a thread for one holder. Dropping it cancels: the work stops at its next check, its result is dropped on the worker.
pub(in crate::app) struct LoadJob<T> {
    answer: Arc<Mutex<Answer<T>>>,
    cancel: Cancel,
    progress: Arc<LoadProgress>,
    since: f64,
    /// The line it waits or runs in, and its number there.
    line: Option<&'static Line>,
    id: u64,
    /// Lets go of a result nobody took, off this thread.
    discard: fn(Result<T, LoadError>, usize),
    bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum JobKind {
    /// At most one at a time.
    Level,
    /// At most two at a time.
    Object,
    /// Lists, one clip, one material, a HUD: no limit.
    Small,
}

impl JobKind {
    fn line(self) -> Option<&'static Line> {
        static LEVELS: Line = Line::new(1);
        static OBJECTS: Line = Line::new(2);
        match self {
            Self::Level => Some(&LEVELS),
            Self::Object => Some(&OBJECTS),
            Self::Small => None,
        }
    }

    /// What stopped, when the work panics.
    fn name(self) -> &'static str {
        match self {
            Self::Level => "The level load",
            Self::Object => "The object load",
            Self::Small => "The work",
        }
    }

    fn bytes(self) -> usize {
        match self {
            Self::Level => 256 << 20,
            Self::Object | Self::Small => 0,
        }
    }
}

/// What the work gets of its job.
pub(in crate::app) struct JobCx {
    pub(in crate::app) cancel: Cancel,
    pub(in crate::app) progress: Arc<LoadProgress>,
}

/// Where a job's result is.
enum Answer<T> {
    Working,
    Here(Result<T, LoadError>),
    /// Taken, or nobody wants it any more.
    Gone,
}

impl<T: Send + 'static> LoadJob<T> {
    /// `visible` jobs start before waiting hidden ones; a waiting job can still be dropped. A panic becomes
    /// [`LoadError::Failed`] and is logged. The app is woken when the result is there.
    pub(in crate::app) fn start(
        ctx: &egui::Context,
        kind: JobKind,
        visible: bool,
        work: impl FnOnce(&JobCx) -> Result<T, LoadError> + Send + 'static,
    ) -> Self {
        let mut job = Self::start_in(ctx, kind.line(), kind.name(), visible, work);
        job.bytes = kind.bytes();
        job
    }

    fn start_in(
        ctx: &egui::Context,
        line: Option<&'static Line>,
        name: &'static str,
        visible: bool,
        work: impl FnOnce(&JobCx) -> Result<T, LoadError> + Send + 'static,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let answer = Arc::new(Mutex::new(Answer::Working));
        let (cancel, progress) = (Cancel::default(), Arc::new(LoadProgress::default()));
        let cx = JobCx { cancel: cancel.clone(), progress: Arc::clone(&progress) };
        let reply = Reply { answer: Arc::clone(&answer), ctx: ctx.clone(), sent: false };
        let work: Work = Box::new(move || {
            let result = if cx.cancel.is_set() {
                Err(LoadError::Cancelled)
            } else {
                catch_unwind(AssertUnwindSafe(|| work(&cx))).unwrap_or_else(|panic| {
                    let text = format!("{name} stopped: {}", panic_detail(panic.as_ref()));
                    eprintln!("{text}");
                    Err(LoadError::Failed(text))
                })
            };
            reply.send(result);
        });
        match line {
            Some(line) => line.enter(Waiting { id, visible, work }),
            // A thread that cannot be started drops the work, and with it the reply, which then answers.
            None => drop(spawn(move || run(work))),
        }
        Self {
            answer,
            cancel,
            progress,
            since: ctx.input(|input| input.time),
            line,
            id,
            discard: drop_off_thread,
            bytes: 0,
        }
    }

    /// The result, once. `None`: still working, or already taken.
    pub(in crate::app) fn poll(&mut self) -> Option<Result<T, LoadError>> {
        let mut answer = lock(&self.answer);
        match std::mem::replace(&mut *answer, Answer::Gone) {
            Answer::Here(result) => Some(result),
            Answer::Working => {
                *answer = Answer::Working;
                None
            }
            Answer::Gone => None,
        }
    }

    pub(in crate::app) fn progress(&self) -> &Arc<LoadProgress> {
        &self.progress
    }

    /// egui's time when it was started, for the card's clock.
    pub(in crate::app) fn since(&self) -> f64 {
        self.since
    }

    /// The page may come on screen or leave it while the job still waits.
    pub(super) fn set_visible(&self, visible: bool) {
        if let Some(line) = self.line {
            line.set_visible(self.id, visible);
        }
    }
}

impl<T> Drop for LoadJob<T> {
    fn drop(&mut self) {
        let answer = std::mem::replace(&mut *lock(&self.answer), Answer::Gone);
        match answer {
            Answer::Working => {
                self.cancel.set();
                if let Some(waiting) = self.line.and_then(|line| line.withdraw(self.id)) {
                    drop_off_thread(waiting.work, 0);
                }
            }
            Answer::Here(result) => (self.discard)(result, self.bytes),
            // Not cancelled: what was loaded may read on through the load's own reader (clips).
            Answer::Gone => {}
        }
    }
}

/// The worker's end of a job. It always answers: dropped without a result (a thread that could not start), it says so.
struct Reply<T> {
    answer: Arc<Mutex<Answer<T>>>,
    ctx: egui::Context,
    sent: bool,
}

impl<T> Reply<T> {
    fn send(mut self, result: Result<T, LoadError>) {
        self.put(result);
    }

    fn put(&mut self, result: Result<T, LoadError>) {
        self.sent = true;
        let unwanted = {
            let mut answer = lock(&self.answer);
            if matches!(*answer, Answer::Working) {
                *answer = Answer::Here(result);
                None
            } else {
                Some(result)
            }
        };
        match unwanted {
            None => pace::answer(&self.ctx),
            Some(result) => drop(result),
        }
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        if !self.sent {
            self.put(Err(LoadError::Failed("It stopped before it began: no thread could be started.".to_owned())));
        }
    }
}

type Work = Box<dyn FnOnce() + Send>;

struct Waiting {
    id: u64,
    visible: bool,
    work: Work,
}

/// Jobs of one kind that run a few at a time.
struct Line {
    most: usize,
    queue: Mutex<Queue>,
}

struct Queue {
    running: usize,
    waiting: VecDeque<Waiting>,
}

impl Line {
    const fn new(most: usize) -> Self {
        Self { most, queue: Mutex::new(Queue { running: 0, waiting: VecDeque::new() }) }
    }

    /// Run `job` now, or as soon as it is its turn.
    fn enter(&'static self, job: Waiting) {
        {
            let mut queue = lock(&self.queue);
            if queue.running >= self.most {
                queue.waiting.push_back(job);
                return;
            }
            queue.running += 1;
        }
        let started = spawn(move || {
            let mut work = job.work;
            loop {
                run(work);
                match self.next() {
                    Some(next) => work = next,
                    None => break,
                }
            }
        });
        if !started {
            // No thread to be had: those that wait would wait for good, so they answer too.
            while let Some(work) = self.next() {
                drop(work);
            }
        }
    }

    /// The next job's work, visible ones first; `None` gives the thread's place back.
    fn next(&self) -> Option<Work> {
        let mut queue = lock(&self.queue);
        let at = queue.waiting.iter().position(|job| job.visible).unwrap_or(0);
        let next = queue.waiting.remove(at);
        if next.is_none() {
            queue.running -= 1;
        }
        next.map(|job| job.work)
    }

    fn withdraw(&self, id: u64) -> Option<Waiting> {
        let mut queue = lock(&self.queue);
        let at = queue.waiting.iter().position(|job| job.id == id)?;
        queue.waiting.remove(at)
    }

    fn set_visible(&self, id: u64, visible: bool) {
        if let Some(job) = lock(&self.queue).waiting.iter_mut().find(|job| job.id == id) {
            job.visible = visible;
        }
    }
}

/// Run one job's work. It catches its own panics; this is for one in the drop of a result nobody wanted.
fn run(work: Work) {
    let _ = catch_unwind(AssertUnwindSafe(work));
}

/// Whether the thread was started. If not, `work` was dropped.
fn spawn(work: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name("preview load".to_owned()).spawn(work).is_ok()
}

/// A panic while one of these locks is held cannot leave its data half changed.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Free something big on one background thread (a level: hundreds of thousands of allocations). `bytes`: about how much it holds, 0
/// when small. When more than 512 MiB wait, the caller frees it itself: memory that is asked for again must not wait in a line.
pub(in crate::app) fn drop_off_thread<T: Send + 'static>(value: T, bytes: usize) {
    type PendingDrop = (Box<dyn Send>, usize);
    const MOST_WAITING: usize = 512 << 20;
    static WAITING: AtomicUsize = AtomicUsize::new(0);
    static WORKER: OnceLock<Option<Sender<PendingDrop>>> = OnceLock::new();
    if WAITING.try_update(Ordering::Relaxed, Ordering::Relaxed, |waiting| {
        waiting.checked_add(bytes).filter(|total| *total <= MOST_WAITING)
    }).is_err() {
        return;
    }
    let worker = WORKER.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::channel::<PendingDrop>();
        let started = std::thread::Builder::new().name("preview drop".to_owned()).spawn(move || {
            for (value, bytes) in receiver {
                let _ = catch_unwind(AssertUnwindSafe(|| drop(value)));
                WAITING.fetch_sub(bytes, Ordering::Relaxed);
            }
        });
        started.is_ok().then_some(sender)
    });
    if let Some(worker) = worker {
        // The thread ends only with the program; a value that comes back is freed here.
        if worker.send((Box::new(value), bytes)).is_ok() {
            return;
        }
    }
    WAITING.fetch_sub(bytes, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn result<T: Send + 'static>(job: &mut LoadJob<T>) -> Result<T, LoadError> {
        loop {
            if let Some(result) = job.poll() {
                return result;
            }
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_result_is_given_once_and_a_panic_is_an_error_with_its_text() {
        let ctx = egui::Context::default();
        let mut job = LoadJob::start(&ctx, JobKind::Small, true, |_| Ok(7));
        assert!(matches!(result(&mut job), Ok(7)));
        assert!(job.poll().is_none(), "taken");

        let mut job = LoadJob::<()>::start(&ctx, JobKind::Small, true, |_| panic!("no such block"));
        let Err(LoadError::Failed(why)) = result(&mut job) else { panic!("a panic is a failure") };
        assert!(why.contains("stopped: no such block"), "{why}");
    }

    /// With one place in the line: the job that runs holds it, a hidden and a visible one wait. The visible one starts first though
    /// it came last, and one that is dropped while it waits never runs.
    #[test]
    fn a_visible_job_goes_first_and_a_dropped_one_never_runs() {
        static LINE: Line = Line::new(1);
        let ctx = egui::Context::default();
        let (open, gate) = channel::<()>();
        let (ran, order) = channel::<&'static str>();
        let noted = |name: &'static str| {
            let ran = ran.clone();
            move |_: &JobCx| {
                let _ = ran.send(name);
                Ok(())
            }
        };
        let mut running = LoadJob::start_in(&ctx, Some(&LINE), "It", true, move |_| {
            let _ = gate.recv();
            Ok(())
        });
        let mut hidden = LoadJob::start_in(&ctx, Some(&LINE), "It", false, noted("hidden"));
        let dropped = LoadJob::start_in(&ctx, Some(&LINE), "It", true, noted("dropped"));
        let mut visible = LoadJob::start_in(&ctx, Some(&LINE), "It", true, noted("visible"));
        drop(dropped);
        let _ = open.send(());
        assert!(result(&mut running).is_ok());
        assert!(result(&mut hidden).is_ok() && result(&mut visible).is_ok());
        assert_eq!(order.try_iter().collect::<Vec<_>>(), ["visible", "hidden"]);
    }

    #[test]
    fn dropping_a_job_cancels_its_work() {
        let ctx = egui::Context::default();
        let (began, begins) = channel::<()>();
        let (stopped, stops) = channel::<()>();
        let job = LoadJob::<()>::start(&ctx, JobKind::Small, true, move |cx| {
            let _ = began.send(());
            while !cx.cancel.is_set() {
                std::thread::yield_now();
            }
            let _ = stopped.send(());
            Err(LoadError::Cancelled)
        });
        assert!(begins.recv().is_ok());
        drop(job);
        assert!(stops.recv().is_ok(), "the work never heard of it");
    }
}
