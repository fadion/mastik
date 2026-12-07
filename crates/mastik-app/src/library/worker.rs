//! A background thread for one of the library's machine caches (covers, the
//! content index): requests in, answers out, the dashboard draining them each
//! pass. A worker of its own rather than a job on `writer::Writer`'s queue: that
//! queue is FIFO and load-bearing for saves, and a job of hundreds of
//! milliseconds must not put an autosave behind a card's decoration.

use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

/// One worker thread and the answers coming back.
pub(crate) struct Worker<Req, Ans> {
    /// `None` only while [`Drop`] is taking it; dropping the sender ends the
    /// worker's loop.
    pub(super) tx: Option<Sender<Req>>,
    pub(super) done: Receiver<Ans>,
    /// Jobs sent and not yet answered.
    pub(super) in_flight: usize,
    pub(super) handle: Option<std::thread::JoinHandle<()>>,
    /// Set by [`Drop`], and read by the worker before each job. Dropping the
    /// sender alone does not stop the loop until every buffered job has been
    /// taken, so without it the join would wait on the whole backlog.
    pub(super) cancel: Arc<AtomicBool>,
}

impl<Req: Send + 'static, Ans: Send + 'static> Worker<Req, Ans> {
    /// A thread named `name` answering each request with `job` over the state
    /// `state` builds on the thread, waking `ctx` after each answer. A panic
    /// costs one answer, `panicked`'s, and not the worker: uncaught, it would end
    /// the thread for the session (`Cargo.toml`'s `panic = "abort"` note is why
    /// catching is sound). `None` when the thread cannot start.
    pub(crate) fn spawn<S>(
        name: &str,
        ctx: &egui::Context,
        state: impl FnOnce() -> S + Send + 'static,
        mut job: impl FnMut(&mut S, &Req) -> Ans + Send + 'static,
        panicked: impl Fn(&Req) -> Ans + Send + 'static,
    ) -> Option<Self> {
        let (tx, jobs) = std::sync::mpsc::channel::<Req>();
        let (report, done) = std::sync::mpsc::channel::<Ans>();
        let ctx = ctx.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&cancel);
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut state = state();
                for req in jobs {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        job(&mut state, &req)
                    }))
                    .unwrap_or_else(|_| panicked(&req));
                    if report.send(answer).is_err() {
                        return;
                    }
                    // eframe is reactive: without this an answer would sit in the
                    // channel until something else woke the app.
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Self {
            tx: Some(tx),
            done,
            in_flight: 0,
            handle: Some(handle),
            cancel,
        })
    }

    /// Hand the worker `req`; `false` when it has gone, and the caller should
    /// forget it so the next pass spawns another.
    pub(crate) fn send(&mut self, req: Req) -> bool {
        let sent = self.tx.as_ref().is_some_and(|tx| tx.send(req).is_ok());
        if sent {
            self.in_flight += 1;
        }
        sent
    }

    /// Every answer ready now, and whether the worker has gone — a hung-up
    /// channel, not an idle one, after which every job still owed is lost.
    pub(crate) fn drain(&mut self) -> (Vec<Ans>, bool) {
        let mut arrived = Vec::new();
        loop {
            match self.done.try_recv() {
                Ok(answer) => {
                    self.in_flight = self.in_flight.saturating_sub(1);
                    arrived.push(answer);
                }
                Err(TryRecvError::Empty) => return (arrived, false),
                Err(TryRecvError::Disconnected) => return (arrived, true),
            }
        }
    }

    /// The next answer, waiting for it while one is owed; `None` when none is
    /// owed or the worker has gone. For a test's `settle`.
    #[cfg(test)]
    pub(crate) fn wait(&mut self) -> Option<Ans> {
        if self.in_flight == 0 {
            return None;
        }
        let answer = self.done.recv().ok()?;
        self.in_flight -= 1;
        Some(answer)
    }
}

impl<Req, Ans> Drop for Worker<Req, Ans> {
    /// **Joined rather than detached**, so a worker dropped when the base folder
    /// changes does not leave a thread working for a library nobody is looking
    /// at. `cancel` is set first, so the join waits on one job, not the backlog.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.tx = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
