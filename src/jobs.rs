//! Bounded blocking work. Only the UI holds strong references to request owners.
//! Replacing a tab, preview or window invalidates queued and in-flight work.
use anyhow::{Result, ensure};
use std::{
    cell::OnceCell,
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};

type Work = Box<dyn FnOnce() + Send>;
#[derive(Default)]
pub struct Workers(OnceCell<SyncSender<Work>>);

pub struct Task {
    owner: Weak<()>,
    deadline: Instant,
}
impl Task {
    pub fn check(&self) -> Result<()> {
        ensure!(self.owner.strong_count() != 0, "Cancelled");
        ensure!(Instant::now() < self.deadline, "Operation timed out");
        Ok(())
    }
}
impl Workers {
    fn enqueue(&self, work: Work) -> Result<()> {
        if self.0.get().is_none() {
            let (tx, rx) = mpsc::sync_channel::<Work>(16);
            let rx = Arc::new(Mutex::new(rx));
            for n in 0..2 {
                let rx = rx.clone();
                std::thread::Builder::new()
                    .name(format!("tdesk-io-{n}"))
                    .spawn(move || {
                        loop {
                            let next = rx.lock().unwrap().recv();
                            let Ok(job) = next else { break };
                            job()
                        }
                    })?;
            }
            self.0.set(tx).unwrap();
        }
        self.0
            .get()
            .unwrap()
            .try_send(work)
            .map_err(|e| anyhow::anyhow!("Background queue · {e}"))
    }
    pub fn submit<T: Send + 'static>(
        &self,
        owner: &Arc<()>,
        timeout: Duration,
        run: impl FnOnce(&Task) -> Result<T> + Send + 'static,
        complete: impl FnOnce(Result<T>) + Send + 'static,
    ) -> Result<()> {
        let task = Task {
            owner: Arc::downgrade(owner),
            deadline: Instant::now() + timeout,
        };
        self.enqueue(Box::new(move || {
            let result = task.check().and_then(|_| run(&task));
            if task.owner.strong_count() != 0 {
                complete(result);
            }
        }))
    }
}
