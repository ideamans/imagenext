//! The built-in worker threads: `jobs` threads convert the images whose
//! originals were just served. No queue on disk: an image is queued once in
//! memory, and `Worker::convert_now` keeps the `jobs` slots shared with other
//! processes of the site (a batch next to the server). When the queue is
//! full, nothing is queued; a later request tries again.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use imagenext_core::RelPath;

const QUEUE: usize = 256;

/// Converts one image; errors are logged by the callee.
pub type Convert = Arc<dyn Fn(&RelPath) + Send + Sync>;

#[derive(Default)]
struct Shared {
    queued: Mutex<HashSet<RelPath>>,
    idle: Condvar,
    stop: AtomicBool,
    /// Conversions finished (or skipped), for tests.
    done: std::sync::atomic::AtomicU64,
}

pub struct Pool {
    tx: Mutex<Option<SyncSender<RelPath>>>,
    shared: Arc<Shared>,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl Pool {
    /// `convert` converts one image (the app's current worker, `convert_now`).
    pub fn start(convert: Convert, jobs: usize) -> Pool {
        let (tx, rx) = sync_channel::<RelPath>(QUEUE);
        let rx = Arc::new(Mutex::new(rx));
        let shared = Arc::new(Shared::default());
        let handles = (0..jobs.max(1))
            .map(|i| {
                let rx = rx.clone();
                let shared = shared.clone();
                let convert = convert.clone();
                std::thread::Builder::new()
                    .name(format!("convert-{i}"))
                    .spawn(move || run(&*convert, &rx, &shared))
                    .expect("spawn a conversion thread")
            })
            .collect();
        Pool {
            tx: Mutex::new(Some(tx)),
            shared,
            handles: Mutex::new(handles),
        }
    }

    /// Queues `rel` unless it is queued already, the queue is full or the
    /// server is stopping. True when queued.
    pub fn enqueue(&self, rel: RelPath) -> bool {
        if self.shared.stop.load(Ordering::Relaxed) {
            return false;
        }
        let mut q = self.shared.queued.lock().unwrap();
        if q.contains(&rel) {
            return true; // already on its way
        }
        let tx = self.tx.lock().unwrap();
        let Some(tx) = tx.as_ref() else { return false };
        match tx.try_send(rel.clone()) {
            Ok(()) => {
                q.insert(rel);
                true
            }
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// Waits until nothing is queued or converting (tests, shutdown).
    pub fn wait_idle(&self) {
        let mut q = self.shared.queued.lock().unwrap();
        while !q.is_empty() {
            q = self.shared.idle.wait(q).unwrap();
        }
    }

    /// Waits until `n` queued images have been handled since the start (tests).
    pub fn wait_done(&self, n: u64) {
        let mut q = self.shared.queued.lock().unwrap();
        while self.shared.done.load(Ordering::SeqCst) < n {
            q = self.shared.idle.wait(q).unwrap();
        }
    }

    /// Stops taking work, lets the conversions in progress finish, drops what
    /// is still queued, and joins the threads.
    pub fn shutdown(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.tx.lock().unwrap().take();
        for h in self.handles.lock().unwrap().drain(..) {
            let _ = h.join();
        }
    }
}

fn run(convert: &(dyn Fn(&RelPath) + Send + Sync), rx: &Mutex<Receiver<RelPath>>, shared: &Shared) {
    lower_priority();
    loop {
        let rel = match rx.lock().unwrap().recv() {
            Ok(r) => r,
            Err(_) => return,
        };
        if !shared.stop.load(Ordering::Relaxed) {
            // A panic outside the codec (which catches its own) must not cost a worker thread for good, nor leave
            // `rel` queued until a restart.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| convert(&rel)));
        }
        let mut q = shared.queued.lock().unwrap();
        q.remove(&rel);
        shared.done.fetch_add(1, Ordering::SeqCst);
        shared.idle.notify_all();
    }
}

/// Conversions run at a lower priority than serving (Linux: per thread).
fn lower_priority() {
    #[cfg(target_os = "linux")]
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn rel(s: &str) -> RelPath {
        RelPath::parse(s).unwrap()
    }

    /// A fake conversion that waits for the test's go and records what it did.
    fn gated() -> (Convert, std::sync::mpsc::Sender<()>, Arc<Mutex<Vec<String>>>) {
        let (go, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let convert: Convert = Arc::new(move |r: &RelPath| {
            let _ = wait.lock().unwrap().recv();
            s2.lock().unwrap().push(r.to_string());
        });
        (convert, go, seen)
    }

    #[test]
    fn an_image_is_queued_once_and_converted_once() {
        let (convert, go, seen) = gated();
        let pool = Pool::start(convert, 1);
        assert!(pool.enqueue(rel("a.jpg")));
        assert!(pool.enqueue(rel("a.jpg")), "already on its way");
        assert!(pool.enqueue(rel("b.jpg")));
        go.send(()).unwrap();
        go.send(()).unwrap();
        pool.wait_done(2);
        pool.wait_idle();
        assert_eq!(*seen.lock().unwrap(), vec!["a.jpg", "b.jpg"]);
        // Done: the same image may be queued again.
        assert!(pool.enqueue(rel("a.jpg")));
        go.send(()).unwrap();
        pool.wait_done(3);
        pool.shutdown();
    }

    #[test]
    fn a_full_queue_drops_new_images() {
        let (convert, go, _seen) = gated();
        let pool = Pool::start(convert, 1);
        // One converting (blocked) + QUEUE waiting.
        let mut queued = 0;
        for i in 0..QUEUE + 10 {
            if pool.enqueue(rel(&format!("{i}.jpg"))) {
                queued += 1;
            }
        }
        assert!((QUEUE..=QUEUE + 1).contains(&queued), "{queued}");
        assert!(!pool.enqueue(rel("late.jpg")), "full: a later request tries again");
        drop(go); // every conversion returns at once
        pool.wait_idle();
        pool.shutdown();
    }

    #[test]
    fn a_panicking_conversion_keeps_the_thread_and_frees_the_image() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let pool = Pool::start(
            Arc::new(move |r: &RelPath| {
                if r.as_str() == "bad.jpg" {
                    panic!("boom");
                }
                s2.lock().unwrap().push(r.to_string());
            }),
            1,
        );
        assert!(pool.enqueue(rel("bad.jpg")));
        pool.wait_done(1);
        assert!(pool.enqueue(rel("good.jpg")), "the one thread still works");
        pool.wait_done(2);
        assert!(pool.enqueue(rel("bad.jpg")), "no longer counted as queued");
        pool.wait_done(3);
        assert_eq!(*seen.lock().unwrap(), vec!["good.jpg"]);
        pool.shutdown();
    }

    #[test]
    fn shutdown_stops_taking_work_and_skips_the_queue() {
        let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let c2 = count.clone();
        let pool = Pool::start(
            Arc::new(move |_r: &RelPath| {
                c2.fetch_add(1, Ordering::SeqCst);
            }),
            2,
        );
        pool.shutdown();
        assert!(!pool.enqueue(rel("a.jpg")));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        pool.shutdown(); // twice is harmless
    }
}
