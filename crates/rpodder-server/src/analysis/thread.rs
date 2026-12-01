//! A long-lived, low-priority OS thread for decoding and matching, so
//! CPU-heavy analysis never runs on the async runtime's threads.

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::time::Duration;

type Task = Box<dyn FnOnce() + Send>;

const STOPPED: &str = "analysis thread stopped";

/// Handle to one analysis thread. Tasks run one at a time, in order.
pub struct AnalysisThread {
    tasks: mpsc::Sender<Task>,
}

impl AnalysisThread {
    /// Start the thread. On Linux it lowers its own priority to nice 19
    /// (nice is per thread there).
    pub fn spawn(name: &str) -> std::io::Result<Self> {
        let (tasks, queue) = mpsc::channel::<Task>();
        std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                lower_priority();
                while let Ok(task) = queue.recv() {
                    task();
                }
            })?;
        Ok(Self { tasks })
    }

    /// Run `f` on the thread and return its result with the thread CPU time
    /// it took (wall time where thread CPU time is unavailable). A panic in
    /// `f` is caught and returned as `Err(message)`.
    ///
    /// `f` is handed to the thread when this is called, not when the returned
    /// future is first polled, so it can run while the caller does other work
    /// (feeding it data, for instance).
    pub fn run<R: Send + 'static>(
        &self,
        f: impl FnOnce() -> R + Send + 'static,
    ) -> impl Future<Output = Result<(R, Duration), String>> + Send + 'static {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let task: Task = Box::new(move || {
            let clock = CpuClock::start();
            let result = catch_unwind(AssertUnwindSafe(f));
            let cpu = clock.elapsed();
            let _ = reply.send(result.map(|r| (r, cpu)).map_err(panic_message));
        });
        let sent = self.tasks.send(task).is_ok();
        async move {
            if !sent {
                return Err(STOPPED.to_string());
            }
            answer.await.map_err(|_| STOPPED.to_string())?
        }
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic".to_string()
    }
}

#[cfg(target_os = "linux")]
fn lower_priority() {
    // SAFETY: nice() only changes the calling thread's scheduling priority;
    // a failure (-1 with errno) leaves it unchanged, which is harmless.
    let _ = unsafe { libc::nice(19) };
}

#[cfg(not(target_os = "linux"))]
fn lower_priority() {}

/// Thread CPU time on Unix, wall time elsewhere.
struct CpuClock {
    #[cfg(unix)]
    start: Duration,
    #[cfg(not(unix))]
    start: std::time::Instant,
}

impl CpuClock {
    #[cfg(unix)]
    fn start() -> Self {
        Self {
            start: thread_cpu_time(),
        }
    }

    #[cfg(unix)]
    fn elapsed(&self) -> Duration {
        thread_cpu_time().saturating_sub(self.start)
    }

    #[cfg(not(unix))]
    fn start() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }

    #[cfg(not(unix))]
    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }
}

#[cfg(unix)]
fn thread_cpu_time() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec for the duration of the call.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    if rc != 0 {
        return Duration::ZERO;
    }
    let secs = u64::try_from(ts.tv_sec).unwrap_or(0);
    let nanos = u32::try_from(ts.tv_nsec).unwrap_or(0);
    Duration::new(secs, nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn runs_tasks_and_survives_panics() {
        let thread = AnalysisThread::spawn("test-analysis").unwrap();
        let (value, _cpu) = thread.run(|| (0..1000u64).sum::<u64>()).await.unwrap();
        assert_eq!(value, 499_500);

        let err = thread.run(|| -> u32 { panic!("boom") }).await.unwrap_err();
        assert_eq!(err, "boom");

        // The thread carries on after a panic.
        let (name, _) = thread
            .run(|| std::thread::current().name().map(str::to_string))
            .await
            .unwrap();
        assert_eq!(name.as_deref(), Some("test-analysis"));
    }
}
