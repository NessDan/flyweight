use std::collections::HashSet;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

fn tracked_pids() -> &'static Mutex<HashSet<u32>> {
    static PIDS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    PIDS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Configures a child command so the Linux kernel immediately kills it if Flyweight exits or crashes,
/// optionally lowering scheduling priority so interactive desktop work stays snappy.
pub fn configure_child(cmd: &mut Command, low_priority: bool) {
    // SAFETY: pre_exec runs in the forked child before exec; prctl and setpriority are async-signal-safe syscalls.
    unsafe {
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            if low_priority {
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            }
            Ok(())
        });
    }
}

pub fn attach_pid(pid: u32) {
    if let Ok(mut set) = tracked_pids().lock() {
        set.insert(pid);
    }
}

pub fn detach_pid(pid: u32) {
    if let Ok(mut set) = tracked_pids().lock() {
        set.remove(&pid);
    }
}

pub fn kill_pid(pid: u32) {
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
    detach_pid(pid);
}

pub fn kill_all() {
    let pids: Vec<u32> = tracked_pids()
        .lock()
        .map(|mut set| set.drain().collect())
        .unwrap_or_default();
    for pid in pids {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
    }
}

#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

#[derive(Default)]
struct CancelInner {
    cancelled: AtomicBool,
    handlers: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        if self.inner.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        let callbacks: Vec<Box<dyn FnOnce() + Send>> = self
            .inner
            .handlers
            .lock()
            .map(|mut h| std::mem::take(&mut *h))
            .unwrap_or_default();
        for cb in callbacks {
            cb();
        }
    }

    pub fn on_cancel<F: FnOnce() + Send + 'static>(&self, cb: F) {
        if self.is_cancelled() {
            cb();
            return;
        }
        let mut guard = self.inner.handlers.lock().unwrap();
        if self.is_cancelled() {
            drop(guard);
            cb();
        } else {
            guard.push(Box::new(cb));
        }
    }
}
