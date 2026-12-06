//! Background work runs below the visitors' searches.
//!
//! The learner (embedding a book) and the layout's refits run on a dedicated thread pool of
//! fewer threads than the CPUs this process may use ([`default_threads`]: half of them, at
//! least one; `--learn-threads`), each at a lower scheduling priority (on Linux, `nice`
//! +[`NICE`] for that thread only). The learner also embeds with its own copy of the
//! embedding model ([`private_embedder`]): fastembed gives every model one ONNX Runtime
//! session whose intra-op threads are shared by all its callers, so a search's query
//! embedding would otherwise queue behind a book's batch on the same threads. The copy's
//! threads are created on a background thread, so they inherit its priority, and there are
//! [`threads`] of them.
//!
//! Searches keep the shared model, the global rayon pool and normal priority. In a container
//! with a CPU limit of 2 the learner gets 1 thread.
//!
//! A lower priority only helps on a CPU both want. Under a CPU quota (a Kubernetes limit) the
//! learner's thread runs on another CPU and still spends the quota the search needs, so the
//! container is throttled mid-search. So the learner also steps aside: it embeds a few passages
//! at a time and waits, between model runs, while a search is in flight ([`Yield`],
//! [`Yielding`]).

use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::embed::{EmbedError, Embedder};

/// Passages the learner embeds between two looks at [`Yield`] (a book passage is one model run).
pub const YIELD_STEP: usize = 2;
/// The longest the learner waits for searches at one time (it makes progress under any load).
pub const YIELD_MAX_WAIT: Duration = Duration::from_secs(2);

/// How much lower background threads run (Linux `nice`; 0 is normal, 19 the lowest).
pub const NICE: i32 = 10;

static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();

/// Searches in flight. A search holds a [`YieldGuard`] while it runs; background work waits
/// for none to be running ([`Yield::wait_idle`]).
#[derive(Debug, Default)]
pub struct Yield {
    busy: Mutex<usize>,
    idle: Condvar,
}

/// One search in flight (until dropped).
pub struct YieldGuard(Arc<Yield>);

impl Drop for YieldGuard {
    fn drop(&mut self) {
        let mut busy = self.0.busy.lock().unwrap_or_else(|p| p.into_inner());
        *busy = busy.saturating_sub(1);
        if *busy == 0 {
            self.0.idle.notify_all();
        }
    }
}

impl Yield {
    /// A search starts.
    pub fn enter(self: &Arc<Self>) -> YieldGuard {
        *self.busy.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        YieldGuard(Arc::clone(self))
    }

    pub fn in_flight(&self) -> usize {
        *self.busy.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Wait until no search is running, at most `max`. Returns how long it waited.
    pub fn wait_idle(&self, max: Duration) -> Duration {
        let start = Instant::now();
        let busy = self.busy.lock().unwrap_or_else(|p| p.into_inner());
        let _unused = self.idle.wait_timeout_while(busy, max, |b| *b > 0).unwrap_or_else(|p| p.into_inner());
        start.elapsed()
    }
}

/// An embedder that embeds [`YIELD_STEP`] documents at a time and waits for searches in
/// between ([`Yield::wait_idle`]). The vectors are the inner embedder's (a text's vector
/// doesn't depend on its batch).
pub struct Yielding {
    inner: Box<dyn Embedder>,
    gate: Arc<Yield>,
}

impl Yielding {
    pub fn new(inner: Box<dyn Embedder>, gate: Arc<Yield>) -> Self {
        Yielding { inner, gate }
    }
}

impl Embedder for Yielding {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn dim(&self) -> usize {
        self.inner.dim()
    }

    fn max_tokens(&self) -> usize {
        self.inner.max_tokens()
    }

    fn embed_documents(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut out = Vec::with_capacity(texts.len());
        for step in texts.chunks(YIELD_STEP) {
            self.gate.wait_idle(YIELD_MAX_WAIT);
            let t = Instant::now();
            out.extend(self.inner.embed_documents(step)?);
            crate::knowledge::timing::mark("learner_step", t);
        }
        Ok(out)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.inner.embed_query(text)
    }

    fn remote_host(&self) -> Option<String> {
        self.inner.remote_host()
    }
}

/// The CPUs this process may use (its CPU affinity and cgroup quota, as the standard library
/// counts them).
pub fn available() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}

/// Half the available CPUs, at least one.
pub fn default_threads() -> usize {
    (available() / 2).max(1)
}

/// Set up the pool with `threads` threads (`0`: [`default_threads`]). Only the first call (or
/// the first use of the pool) decides; returns the pool's size.
pub fn init(threads: usize) -> usize {
    pool_of(if threads == 0 { default_threads() } else { threads }).current_num_threads()
}

fn pool_of(threads: usize) -> &'static rayon::ThreadPool {
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads.max(1))
            .thread_name(|i| format!("sage-bg-{i}"))
            .start_handler(|_| lower_this_thread())
            .build()
            .expect("the background thread pool starts")
    })
}

/// The background pool (with [`default_threads`] unless [`init`] said otherwise).
pub fn pool() -> &'static rayon::ThreadPool {
    pool_of(default_threads())
}

/// Background threads.
pub fn threads() -> usize {
    pool().current_num_threads()
}

/// Run `f` on a background thread and wait for it; rayon work inside `f` stays on the
/// background pool.
///
/// One job at a time: a pool thread that waits inside a parallel loop runs other queued pool
/// jobs meanwhile, so a job that takes a lock held further up that thread (the layout sync
/// lock across a refit, which another refresh wants) would wait for good, and with it both
/// learning loops (the Dec 2026 silent stall). Jobs queue at [`GATE`] instead, outside the
/// pool; a loop's thread counts as alive while it waits there behind a working loop
/// ([`watchdog::lock_patiently`]). Called from a pool thread, `f` just runs there.
pub fn run<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    let pool = pool();
    if pool.current_thread_index().is_some() {
        return f();
    }
    let _one = super::watchdog::lock_patiently(&GATE, "waiting for the background threads");
    pool.install(f)
}

/// Taken (outside the pool) by each [`run`] for the length of its job.
static GATE: Mutex<()> = Mutex::new(());

/// Lower the calling thread's scheduling priority by [`NICE`] (Linux: this thread only;
/// threads it creates from now on inherit it; at most to 19). Elsewhere it does nothing.
pub fn lower_this_thread() {
    #[cfg(target_os = "linux")]
    {
        let current = this_thread_nice().unwrap_or(0);
        // SAFETY: plain system calls on the calling thread's own id.
        unsafe {
            let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
            let _ = libc::setpriority(libc::PRIO_PROCESS, tid, (current + NICE).min(19));
        }
    }
}

/// The calling thread's nice value (Linux; `None` elsewhere or if it can't be read).
pub fn this_thread_nice() -> Option<i32> {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").ok()?;
    // Fields after the command name (which may hold spaces) are space-separated; nice is the 19th field.
    let rest = &stat[stat.rfind(')')? + 2..];
    rest.split(' ').nth(16)?.parse().ok()
}

/// The learner's own copy of embedder `id`. Call it on a background thread ([`run`]): a
/// fastembed model's ONNX Runtime threads are created here and inherit this thread's
/// priority, and there are at most `threads` of them. The shared model is loaded first, so a
/// model that isn't on disk yet is downloaded once, never twice at the same time.
pub fn private_embedder(id: &str, threads: usize) -> Result<Box<dyn Embedder>, EmbedError> {
    drop(crate::embed::embedder_for_id(id)?);
    with_cpu_limit(threads, || crate::embed::private_embedder_for_id(id))
}

/// Run `f` with the calling thread limited to `threads` CPUs, then give it, and the threads
/// `f` created, all of them back. fastembed sizes ONNX Runtime's thread pool by
/// `available_parallelism`, which follows the calling thread's CPU affinity: this is how the
/// learner's model gets `threads` threads that still run on any CPU.
#[cfg(target_os = "linux")]
fn with_cpu_limit<R>(threads: usize, f: impl FnOnce() -> R) -> R {
    use std::mem::{size_of, zeroed};
    let size = size_of::<libc::cpu_set_t>();
    // SAFETY: cpu_set_t is plain data; the calls get its real size and act on this thread
    // (0) or on threads of this process.
    unsafe {
        let mut all: libc::cpu_set_t = zeroed();
        if libc::sched_getaffinity(0, size, &mut all) != 0 {
            return f();
        }
        let cpus: Vec<usize> = (0..libc::CPU_SETSIZE as usize).filter(|&c| libc::CPU_ISSET(c, &all)).collect();
        if threads == 0 || threads >= cpus.len() || threads >= available() {
            return f();
        }
        let mut some: libc::cpu_set_t = zeroed();
        libc::CPU_ZERO(&mut some);
        // The highest-numbered CPUs (on hybrid Intel parts, the efficiency cores).
        for &c in cpus.iter().rev().take(threads) {
            libc::CPU_SET(c, &mut some);
        }
        let before = task_ids();
        if libc::sched_setaffinity(0, size, &some) != 0 {
            return f();
        }
        let r = f();
        let _ = libc::sched_setaffinity(0, size, &all);
        for tid in task_ids().difference(&before) {
            let _ = libc::sched_setaffinity(*tid, size, &all);
        }
        r
    }
}

#[cfg(not(target_os = "linux"))]
fn with_cpu_limit<R>(_threads: usize, f: impl FnOnce() -> R) -> R {
    f()
}

/// This process's thread ids.
#[cfg(target_os = "linux")]
fn task_ids() -> std::collections::HashSet<libc::pid_t> {
    std::fs::read_dir("/proc/self/task")
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_embedding_waits_for_searches() {
        let gate = Arc::new(Yield::default());
        let e = Yielding::new(crate::embed::embedder_for_id(crate::embed::HASH_V1).unwrap(), Arc::clone(&gate));
        let plain = crate::embed::embedder_for_id(crate::embed::HASH_V1).unwrap();
        let texts = ["one passage", "two", "three passages here", "four", "five"];
        assert_eq!(e.embed_documents(&texts).unwrap(), plain.embed_documents(&texts).unwrap(), "the same vectors");
        assert!(gate.wait_idle(Duration::from_secs(5)) < Duration::from_millis(100), "no wait when idle");
        // A search in flight holds the learner up until it ends (or the longest wait).
        let search = gate.enter();
        assert_eq!(gate.in_flight(), 1);
        let g = Arc::clone(&gate);
        let waiter = std::thread::spawn(move || g.wait_idle(Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(300));
        drop(search);
        let waited = waiter.join().unwrap();
        assert!(waited >= Duration::from_millis(250) && waited < Duration::from_secs(3), "{waited:?}");
        assert_eq!(gate.in_flight(), 0);
        let _stuck = gate.enter();
        let waited = gate.wait_idle(Duration::from_millis(200));
        assert!(waited >= Duration::from_millis(200) && waited < Duration::from_secs(2), "bounded: {waited:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn background_threads_run_at_a_lower_priority() {
        let base = this_thread_nice().expect("nice is readable on Linux");
        let inside = run(this_thread_nice).unwrap();
        assert_eq!(inside, (base + NICE).min(19), "background nice {inside}, caller {base}");
        assert_eq!(this_thread_nice(), Some(base), "the caller is untouched");
        // Threads a background thread starts inherit its priority.
        let child = run(|| std::thread::spawn(this_thread_nice).join().unwrap()).unwrap();
        assert_eq!(child, inside);
        assert!(threads() >= 1 && threads() <= available().max(1));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_cpu_limit_narrows_available_parallelism_only_while_it_lasts() {
        let all = available();
        if all < 2 {
            return;
        }
        assert_eq!(with_cpu_limit(1, available), 1);
        assert_eq!(available(), all, "the thread gets every CPU back");
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (htx, hrx) = std::sync::mpsc::channel();
        let handle = with_cpu_limit(1, || {
            std::thread::spawn(move || {
                let _ = rx.recv();
                htx.send(available()).unwrap();
            })
        });
        tx.send(()).unwrap();
        assert_eq!(hrx.recv().unwrap(), all, "threads created inside get every CPU back");
        handle.join().unwrap();
    }

    /// The Dec 4 stall: a pool thread that waits inside a parallel loop runs other queued pool
    /// jobs meanwhile. A job that takes a lock held further up the same thread (here as in
    /// `Shared::sync_layout`: a lock across a parallel refit) then waits for good.
    #[test]
    fn jobs_sharing_a_lock_across_a_parallel_loop_never_deadlock() {
        use rayon::prelude::*;
        static ONE: Mutex<()> = Mutex::new(());
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..4 {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for _ in 0..25 {
                    run(|| {
                        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
                        (0..64).into_par_iter().for_each(|_| std::thread::sleep(Duration::from_millis(1)));
                    });
                }
                let _ = tx.send(i);
            });
        }
        drop(tx);
        for _ in 0..4 {
            rx.recv_timeout(Duration::from_secs(60)).expect("a pool job waits for a lock held further up its own thread");
        }
    }
}
