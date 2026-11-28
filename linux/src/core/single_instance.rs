use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub struct SingleInstance {
    id: String,
    lock_file: Option<File>,
    stop: Arc<AtomicBool>,
}

impl SingleInstance {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            lock_file: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    fn runtime_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir);
            }
        }
        PathBuf::from("/tmp")
    }

    fn uid_suffix() -> u32 {
        unsafe { libc::geteuid() }
    }

    fn lock_path(id: &str) -> PathBuf {
        Self::runtime_dir().join(format!("{id}-{}.lock", Self::uid_suffix()))
    }

    fn socket_path(id: &str) -> PathBuf {
        Self::runtime_dir().join(format!("{id}-{}.sock", Self::uid_suffix()))
    }

    pub fn try_become_primary(&mut self) -> bool {
        let path = Self::lock_path(&self.id);
        let Ok(file) = OpenOptions::new().create(true).read(true).write(true).open(path) else {
            return false;
        };
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        if locked {
            self.lock_file = Some(file);
            true
        } else {
            false
        }
    }

    pub fn start_listening<F: Fn(String) + Send + 'static>(&self, on_message: F) {
        let sock_path = Self::socket_path(&self.id);
        let _ = std::fs::remove_file(&sock_path);
        let Ok(listener) = UnixListener::bind(&sock_path) else {
            return;
        };
        let _ = listener.set_nonblocking(false);
        let stop = Arc::clone(&self.stop);

        thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(mut conn) = stream {
                    let mut msg = String::new();
                    if conn.read_to_string(&mut msg).is_ok() && !msg.is_empty() {
                        on_message(msg);
                    }
                }
            }
        });
    }

    pub fn send(id: &str, message: &str, timeout_ms: u64) -> bool {
        let sock_path = Self::socket_path(id);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while Instant::now() < deadline {
            if let Ok(mut stream) = UnixStream::connect(&sock_path) {
                if stream.write_all(message.as_bytes()).is_ok() {
                    let _ = stream.flush();
                    return true;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let sock = Self::socket_path(&self.id);
        let _ = UnixStream::connect(&sock);
        let _ = std::fs::remove_file(&sock);
    }
}
