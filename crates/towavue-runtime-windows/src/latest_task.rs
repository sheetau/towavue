use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use crate::Cancellation;

type Task = Box<dyn FnOnce(Cancellation) + Send>;

#[derive(Default)]
struct Mailbox {
    pending: Option<Task>,
    running: bool,
    closed: bool,
    cancellation: Cancellation,
}

/// Runs one task at a time, retaining only the latest unstarted task.
pub struct LatestTask {
    worker: Option<thread::JoinHandle<()>>,
    shared: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl LatestTask {
    pub fn new(name: &str) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new().name(name.into()).spawn(move || {
            let (mutex, ready) = &*worker_shared;
            loop {
                let (task, cancellation) = {
                    let mut mailbox = ready
                        .wait_while(mutex.lock().expect("task mailbox"), |mailbox| {
                            !mailbox.closed && mailbox.pending.is_none()
                        })
                        .expect("task mailbox");
                    if mailbox.closed {
                        return;
                    }
                    mailbox.running = true;
                    (
                        mailbox.pending.take().expect("pending task"),
                        mailbox.cancellation.clone(),
                    )
                };
                task(cancellation);
                mutex.lock().expect("task mailbox").running = false;
            }
        })?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn submit(&self, task: impl FnOnce(Cancellation) + Send + 'static) {
        let mut mailbox = self.shared.0.lock().expect("task mailbox");
        mailbox.cancellation.cancel();
        mailbox.cancellation = Cancellation::default();
        mailbox.pending = Some(Box::new(task));
        self.shared.1.notify_one();
    }

    pub fn clear(&self) {
        let mut mailbox = self.shared.0.lock().expect("task mailbox");
        mailbox.cancellation.cancel();
        mailbox.pending = None;
    }

    /// After clear, remains false until the cancelled closure and all its local
    /// native readers have been destroyed. The caller must prevent new submits.
    pub fn is_idle(&self) -> bool {
        let mailbox = self.shared.0.lock().expect("task mailbox");
        !mailbox.running && mailbox.pending.is_none()
    }
}

impl LatestTask {
    pub(crate) fn close_and_join(&mut self) {
        self.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    fn close(&self) {
        let mut mailbox = self.shared.0.lock().expect("task mailbox");
        mailbox.closed = true;
        mailbox.cancellation.cancel();
        mailbox.pending = None;
        self.shared.1.notify_one();
    }
}

impl Drop for LatestTask {
    fn drop(&mut self) {
        self.close();
        // In-flight preview work owns no window/GPU resources; do not block window close.
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn blocked_task_keeps_only_latest_pending_task_and_clear_discards_it() {
        for clear in [false, true] {
            let worker = LatestTask::new("latest-task-test").expect("worker");
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            worker.submit(move |_| {
                started_tx.send(()).expect("started");
                release_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("released");
            });
            started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("first task");
            assert!(!worker.is_idle());
            let (result_tx, result_rx) = mpsc::channel();
            for index in 0..1000 {
                let tx = result_tx.clone();
                worker.submit(move |_| {
                    tx.send(index).expect("result");
                });
            }
            if clear {
                worker.clear();
                assert!(
                    !worker.is_idle(),
                    "clear does not release an in-flight native reader"
                );
            }
            drop(result_tx);
            release_tx.send(()).expect("release");
            if !clear {
                assert_eq!(result_rx.recv_timeout(Duration::from_secs(5)), Ok(999));
            }
            assert_eq!(
                result_rx.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !worker.is_idle() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "closure destruction completes before idle"
                );
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn closing_a_busy_worker_discards_pending_work_without_joining() {
        let worker = LatestTask::new("closing-task-test").expect("worker");
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        worker.submit(move |_| {
            started_tx.send(()).expect("started");
            release_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("released");
            finished_tx.send(()).expect("finished");
        });
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("first task");
        let (pending_tx, pending_rx) = mpsc::channel();
        worker.submit(move |_| {
            pending_tx.send(()).expect("must not execute");
        });
        drop(worker);
        assert_eq!(pending_rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        release_tx.send(()).expect("release after close");
        finished_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("in-flight task finishes");
    }
}
