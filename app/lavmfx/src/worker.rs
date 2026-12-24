//! One thread for background work on the whole composition: undo steps, the
//! saved state, cue values. Jobs run one after the other, in order.
//!
//! Always the same thread on purpose. A job builds hundreds of MB of JSON for
//! a big show, and the C allocator keeps freed memory per thread pool: with a
//! new thread for every edit the jobs left it in one pool after another: a
//! minute of edits took 3 GB, a night's show ended at 21 GB.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};

type Job = Box<dyn FnOnce() + Send>;

/// Run `f` on the worker; its result arrives in the returned channel, which
/// disconnects without one if `f` panics.
pub fn run<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("composition".into())
            .spawn(move || {
                for job in rx {
                    // The panic is logged by its hook; the next job still runs.
                    let _ = catch_unwind(AssertUnwindSafe(job));
                }
            })
            .expect("spawn composition worker");
        tx
    });
    let (tx, rx) = channel();
    let _ = jobs.send(Box::new(move || {
        let _ = tx.send(f());
    }));
    rx
}

#[cfg(test)]
mod tests {
    #[test]
    fn jobs_share_a_thread_and_survive_a_panic() {
        let id = || std::thread::current().id();
        let first = super::run(id).recv().unwrap();
        assert!(super::run(|| -> u8 { panic!("expected in this test") }).recv().is_err());
        assert_eq!(super::run(id).recv().unwrap(), first);
        assert_ne!(first, id());
    }
}
