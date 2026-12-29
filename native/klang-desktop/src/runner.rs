//! Scheduling only. The job owns all decoder state and reports whether to poll while idle.
use std::sync::{
    Arc,
    atomic::{
        AtomicBool, AtomicU64,
        Ordering::{Acquire, Relaxed, Release},
    },
};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

pub trait Task: std::fmt::Debug + Send + 'static {
    fn turn(&mut self) -> bool;
    fn active(&self) -> bool;
    /// Bound first-start latency when there are assets but the host thread is busy.
    fn idle_poll_ms(&self) -> Option<f32> {
        None
    }
}

#[derive(Debug)]
struct Signals {
    stop: AtomicBool,
    idle: AtomicBool,
    cpu_ns: AtomicU64,
}
#[derive(Debug)]
pub struct Runner {
    signal: Arc<Signals>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    job: Box<dyn Task>,
}
#[cfg(target_os = "macos")]
fn cpu() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    // SAFETY: Darwin CLOCK_THREAD_CPUTIME_ID, only called by the worker.
    unsafe { clock_gettime_nsec_np(16) }
}
#[cfg(not(any(target_os = "macos", target_arch = "wasm32")))]
fn cpu() -> u64 {
    0
}

impl Runner {
    pub fn spawn(job: impl Task) -> std::io::Result<Self> {
        let signal = Arc::new(Signals {
            stop: false.into(),
            idle: false.into(),
            cpu_ns: 0.into(),
        });
        #[cfg(not(target_arch = "wasm32"))]
        let thread = {
            let signal = signal.clone();
            Some(
                std::thread::Builder::new()
                    .name("Klang decoder".into())
                    .spawn(move || {
                        let mut job = job;
                        let start = cpu();
                        while !signal.stop.load(Acquire) {
                            let again = job.turn();
                            signal.cpu_ns.store(cpu().saturating_sub(start), Relaxed);
                            if !again {
                                signal.idle.store(true, Release);
                                if job.active() {
                                    std::thread::park_timeout(Duration::from_millis(4));
                                } else if let Some(ms) = job.idle_poll_ms() {
                                    std::thread::park_timeout(Duration::from_secs_f32(ms / 1000.));
                                } else {
                                    std::thread::park();
                                }
                                signal.idle.store(false, Release);
                            }
                        }
                    })?,
            )
        };
        Ok(Self {
            signal,
            #[cfg(not(target_arch = "wasm32"))]
            thread,
            #[cfg(target_arch = "wasm32")]
            job: Box::new(job),
        })
    }
    pub fn wake(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }
    pub fn update(&mut self, active: impl FnOnce() -> bool) {
        #[cfg(target_arch = "wasm32")]
        {
            unsafe extern "C" {
                fn emscripten_get_now() -> f64;
            }
            // SAFETY: Unity Web uses Emscripten. This monotonic millisecond clock
            // is read only in the main-thread update, never by the render callback.
            let now = || unsafe { emscripten_get_now() };
            let until = now() + 2.;
            while now() < until && self.job.turn() {}
        }
        if self.signal.idle.load(Acquire) && active() {
            self.wake();
        }
    }
    pub fn cpu_ns(&self) -> u64 {
        self.signal.cpu_ns.load(Relaxed)
    }
    pub const OVERHEAD: usize = size_of::<Signals>();
}
impl Drop for Runner {
    fn drop(&mut self) {
        self.signal.stop.store(true, Release);
        self.wake();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
