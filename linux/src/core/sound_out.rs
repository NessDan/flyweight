use crate::core::child_process_guard::CancelToken;
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

// PulseAudio / PipeWire-Pulse C ABI subset loaded dynamically via dlopen("libpulse-simple.so.0")
// so Flyweight builds with zero extra -dev headers and degrades silently on headless machines.
#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct PaBufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

const PA_STREAM_PLAYBACK: c_int = 1;
const PA_SAMPLE_S16LE: c_int = 3;

type PaSimpleNewFn = unsafe extern "C" fn(
    server: *const c_char,
    name: *const c_char,
    dir: c_int,
    dev: *const c_char,
    stream_name: *const c_char,
    ss: *const PaSampleSpec,
    map: *const c_void,
    attr: *const PaBufferAttr,
    error: *mut c_int,
) -> *mut c_void;
type PaSimpleWriteFn = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
type PaSimpleGetLatencyFn = unsafe extern "C" fn(*mut c_void, *mut c_int) -> u64;
type PaSimpleFlushFn = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
type PaSimpleFreeFn = unsafe extern "C" fn(*mut c_void);

struct PulseLib {
    _handle: *mut c_void,
    simple_new: PaSimpleNewFn,
    simple_write: PaSimpleWriteFn,
    simple_get_latency: PaSimpleGetLatencyFn,
    simple_flush: PaSimpleFlushFn,
    simple_free: PaSimpleFreeFn,
}

unsafe impl Send for PulseLib {}
unsafe impl Sync for PulseLib {}

impl PulseLib {
    fn load() -> Option<Self> {
        unsafe {
            let handle = libc::dlopen(b"libpulse-simple.so.0\0".as_ptr() as *const c_char, libc::RTLD_LAZY);
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let ptr = libc::dlsym(handle, concat!($name, "\0").as_ptr() as *const c_char);
                    if ptr.is_null() {
                        libc::dlclose(handle);
                        return None;
                    }
                    std::mem::transmute::<*mut c_void, $ty>(ptr)
                }};
            }
            Some(Self {
                _handle: handle,
                simple_new: sym!("pa_simple_new", PaSimpleNewFn),
                simple_write: sym!("pa_simple_write", PaSimpleWriteFn),
                simple_get_latency: sym!("pa_simple_get_latency", PaSimpleGetLatencyFn),
                simple_flush: sym!("pa_simple_flush", PaSimpleFlushFn),
                simple_free: sym!("pa_simple_free", PaSimpleFreeFn),
            })
        }
    }
}

struct HandlePtr(*mut c_void);
unsafe impl Send for HandlePtr {}

/// Plays 48 kHz 16-bit stereo PCM via PipeWire/PulseAudio and reports heard seconds for video sync.
pub struct SoundOut {
    lib: Option<PulseLib>,
    stream: Mutex<Option<HandlePtr>>,
    written_bytes: AtomicU64,
    paused: AtomicBool,
    started: AtomicBool,
}

impl SoundOut {
    pub const RATE: i32 = 48_000;
    pub const BYTES_PER_SECOND: usize = Self::RATE as usize * 2 * 2;
    pub const BLOCK_BYTES: usize = Self::BYTES_PER_SECOND / 10;

    pub fn new() -> Self {
        Self {
            lib: PulseLib::load(),
            stream: Mutex::new(None),
            written_bytes: AtomicU64::new(0),
            paused: AtomicBool::new(true),
            started: AtomicBool::new(false),
        }
    }

    pub fn open(&self) -> bool {
        let Some(lib) = &self.lib else { return false };
        let spec = PaSampleSpec {
            format: PA_SAMPLE_S16LE,
            rate: Self::RATE as u32,
            channels: 2,
        };
        let attr = PaBufferAttr {
            maxlength: u32::MAX,
            tlength: (Self::BLOCK_BYTES * 2) as u32,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: u32::MAX,
        };
        let mut err: c_int = 0;
        let ptr = unsafe {
            (lib.simple_new)(
                std::ptr::null(),
                b"Flyweight\0".as_ptr() as *const c_char,
                PA_STREAM_PLAYBACK,
                std::ptr::null(),
                b"Preview\0".as_ptr() as *const c_char,
                &spec,
                std::ptr::null(),
                &attr,
                &mut err,
            )
        };
        if ptr.is_null() {
            return false;
        }
        *self.stream.lock().unwrap() = Some(HandlePtr(ptr));
        self.paused.store(true, Ordering::SeqCst);
        true
    }

    pub fn write(&self, sound: &[u8], count: usize, cancel: &CancelToken) -> bool {
        let Some(lib) = &self.lib else { return false };
        let count = count.min(sound.len()).min(Self::BLOCK_BYTES);
        if count == 0 {
            return true;
        }

        // Hold off writing until resumed (after first frame is ready), matching Windows/macOS.
        while self.paused.load(Ordering::SeqCst) {
            if cancel.is_cancelled() || self.stream.lock().unwrap().is_none() {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }

        let guard = self.stream.lock().unwrap();
        let Some(handle) = guard.as_ref() else { return false };
        let mut err: c_int = 0;
        let ok = unsafe { (lib.simple_write)(handle.0, sound.as_ptr() as *const c_void, count, &mut err) } == 0;
        if ok {
            self.written_bytes.fetch_add(count as u64, Ordering::Relaxed);
            self.started.store(true, Ordering::Relaxed);
        }
        ok
    }

    pub fn seconds(&self) -> f64 {
        let Some(lib) = &self.lib else { return 0.0 };
        if !self.started.load(Ordering::Relaxed) {
            return 0.0;
        }
        let guard = self.stream.lock().unwrap();
        let Some(handle) = guard.as_ref() else { return 0.0 };
        let mut err: c_int = 0;
        let latency_us = unsafe { (lib.simple_get_latency)(handle.0, &mut err) };
        let written_secs = self.written_bytes.load(Ordering::Relaxed) as f64 / Self::BYTES_PER_SECOND as f64;
        if err == 0 {
            (written_secs - latency_us as f64 / 1_000_000.0).max(0.0)
        } else {
            written_secs
        }
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn close(&self) {
        self.paused.store(false, Ordering::SeqCst);
        let handle = self.stream.lock().unwrap().take();
        if let (Some(lib), Some(h)) = (&self.lib, handle) {
            let mut err: c_int = 0;
            unsafe {
                (lib.simple_flush)(h.0, &mut err);
                (lib.simple_free)(h.0);
            }
        }
    }
}

impl Default for SoundOut {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SoundOut {
    fn drop(&mut self) {
        self.close();
    }
}
