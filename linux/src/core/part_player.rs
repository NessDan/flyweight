use crate::core::child_process_guard::{attach_pid, configure_child, detach_pid, kill_pid, CancelToken};
use crate::core::command_builder::CommandBuilder;
use crate::core::ffmpeg_locator::FFmpegTools;
use crate::core::media_info::MediaInfo;
use crate::core::sound_out::SoundOut;
use crate::core::trim_crop::{Seeking, TrimRange};
use std::collections::VecDeque;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct Picture {
    dots: Vec<u8>,
    index: i32,
}

struct BlockingQueue<T> {
    items: Mutex<(VecDeque<T>, bool)>,
    cv: Condvar,
}

impl<T> BlockingQueue<T> {
    fn new() -> Self {
        Self {
            items: Mutex::new((VecDeque::new(), false)),
            cv: Condvar::new(),
        }
    }

    fn add(&self, item: T) {
        let mut guard = self.items.lock().unwrap();
        guard.0.push_back(item);
        self.cv.notify_one();
    }

    fn try_take(&self) -> Option<T> {
        self.items.lock().unwrap().0.pop_front()
    }

    fn take(&self, cancel: &CancelToken) -> Option<T> {
        let mut guard = self.items.lock().unwrap();
        while guard.0.is_empty() && !guard.1 && !cancel.is_cancelled() {
            let (g, _) = self.cv.wait_timeout(guard, Duration::from_millis(20)).unwrap();
            guard = g;
        }
        if guard.1 || cancel.is_cancelled() {
            return None;
        }
        guard.0.pop_front()
    }

    fn len(&self) -> usize {
        self.items.lock().unwrap().0.len()
    }

    fn close(&self) {
        let mut guard = self.items.lock().unwrap();
        guard.1 = true;
        self.cv.notify_all();
    }
}

struct Run {
    stopping: CancelToken,
    spare: BlockingQueue<Picture>,
    ready: BlockingQueue<Picture>,
    due_index: AtomicI32,
    has_plenty_ready: AtomicBool,
    pictures_pid: Mutex<Option<u32>>,
    sounds_pid: Mutex<Option<u32>>,
    sound: Mutex<Option<Arc<SoundOut>>>,
    pictures_read: AtomicUsize,
    pictures_over: AtomicBool,
    could_not_read: AtomicBool,
    sound_ready: AtomicBool,
}

pub struct PartPlayer {
    tools: FFmpegTools,
    input: String,
    media: MediaInfo,
    pub frames_per_second: f64,
    pub width: i32,
    pub height: i32,
    pub seconds: f64,

    run: Option<Arc<Run>>,
    length: f64,
    started: bool,
    waiting: bool,
    heard: f64,
    clock_from: f64,
    watch_start: Option<Instant>,
    watch_elapsed: f64,
    next: Option<Picture>,
    showing: Option<Picture>,
}

impl PartPlayer {
    pub const SURROUND: &'static str = "0x101010";
    const AHEAD: usize = 4;
    const PATIENCE: f64 = 0.25;
    const MOST_FPS: f64 = 60.0;
    const FEWEST_STEADY_FPS: f64 = 20.0;
    const ASSUMED_FPS: f64 = 30.0;

    pub fn new(tools: FFmpegTools, input: String, media: MediaInfo) -> Self {
        let fps = Self::rate_for(media.video.as_ref().map(|v| v.fps).unwrap_or(0.0));
        Self {
            tools,
            input,
            media,
            frames_per_second: fps,
            width: 0,
            height: 0,
            seconds: 0.0,
            run: None,
            length: 0.0,
            started: false,
            waiting: false,
            heard: 0.0,
            clock_from: 0.0,
            watch_start: None,
            watch_elapsed: 0.0,
            next: None,
            showing: None,
        }
    }

    pub fn rate_for(fps: f64) -> f64 {
        if fps >= Self::FEWEST_STEADY_FPS {
            fps.min(Self::MOST_FPS)
        } else {
            Self::ASSUMED_FPS
        }
    }

    pub fn is_playing(&self) -> bool {
        self.run.is_some()
    }

    pub fn has_ended(&mut self) -> bool {
        let Some(run) = self.run.clone() else {
            return false;
        };
        if self.started {
            self.now(&run) >= self.length
        } else {
            run.pictures_over.load(Ordering::Relaxed)
                && run.pictures_read.load(Ordering::Relaxed) == 0
                && !run.could_not_read.load(Ordering::Relaxed)
        }
    }

    pub fn has_failed(&self) -> bool {
        self.run.as_ref().is_some_and(|r| {
            r.pictures_over.load(Ordering::Relaxed) && r.could_not_read.load(Ordering::Relaxed)
        })
    }

    pub fn play(&mut self, from: f64, length: f64, width: i32, height: i32, tone_map: bool) {
        self.stop();

        let run = Arc::new(Run {
            stopping: CancelToken::new(),
            spare: BlockingQueue::new(),
            ready: BlockingQueue::new(),
            due_index: AtomicI32::new(0),
            has_plenty_ready: AtomicBool::new(false),
            pictures_pid: Mutex::new(None),
            sounds_pid: Mutex::new(None),
            sound: Mutex::new(None),
            pictures_read: AtomicUsize::new(0),
            pictures_over: AtomicBool::new(false),
            could_not_read: AtomicBool::new(false),
            sound_ready: AtomicBool::new(false),
        });

        self.width = width;
        self.height = height;
        self.length = length;
        let bytes = (width * height * 4) as usize;
        for _ in 0..(Self::AHEAD + 2) {
            run.spare.add(Picture {
                dots: vec![0u8; bytes],
                index: 0,
            });
        }

        let pic_args = Self::picture_args(
            &self.input,
            &self.media,
            from,
            length,
            width,
            height,
            self.frames_per_second,
            tone_map,
        );
        let ffmpeg = self.tools.ffmpeg.clone();
        let run_pic = Arc::clone(&run);
        thread::spawn(move || read_pictures(run_pic, ffmpeg, pic_args));

        if !self.media.audio.is_empty() {
            let snd_args = Self::sound_args(&self.input, &self.media, from, length);
            let ffmpeg_snd = self.tools.ffmpeg.clone();
            let run_snd = Arc::clone(&run);
            thread::spawn(move || feed_sound(run_snd, ffmpeg_snd, snd_args));
        } else {
            run.sound_ready.store(true, Ordering::SeqCst);
        }

        self.run = Some(run);
    }

    pub fn next_picture(&mut self) -> Option<Vec<u8>> {
        let run = self.run.clone()?;
        if !self.started {
            if run.ready.len() == 0 || !run.sound_ready.load(Ordering::SeqCst) {
                return None;
            }
            self.started = true;
            self.go(&run);
        }

        let now = self.now(&run);
        run.due_index.store((now * self.frames_per_second) as i32, Ordering::Relaxed);
        let had_plenty = run.has_plenty_ready.load(Ordering::Relaxed);

        let mut newest: Option<Picture> = None;
        loop {
            if self.next.is_none() {
                self.next = run.ready.try_take();
                if self.next.is_none() {
                    break;
                }
            }
            if self.next.as_ref().unwrap().index as f64 / self.frames_per_second > now {
                break;
            }
            if let Some(prev) = newest.take() {
                run.spare.add(prev);
            }
            newest = self.next.take();
        }

        let out = if let Some(pic) = newest {
            let bytes = pic.dots.clone();
            self.seconds = pic.index as f64 / self.frames_per_second;
            if let Some(prev) = self.showing.replace(pic) {
                run.spare.add(prev);
            }
            Some(bytes)
        } else {
            None
        };

        let awaited = self.showing.as_ref().map(|s| s.index + 1).unwrap_or(0);
        let late = !had_plenty
            && self.next.is_none()
            && !run.pictures_over.load(Ordering::Relaxed)
            && now > awaited as f64 / self.frames_per_second + Self::PATIENCE;
        if late != self.waiting {
            self.waiting = late;
            if late {
                self.hold(&run);
            } else {
                self.go(&run);
            }
        }
        out
    }

    pub fn stop(&mut self) {
        let Some(run) = self.run.take() else { return };
        self.started = false;
        self.waiting = false;
        self.next = None;
        self.showing = None;
        self.heard = 0.0;
        self.clock_from = 0.0;
        self.seconds = 0.0;
        self.watch_start = None;
        self.watch_elapsed = 0.0;

        run.stopping.cancel();
        run.spare.close();
        run.ready.close();
        if let Some(pid) = run.pictures_pid.lock().unwrap().take() {
            kill_pid(pid);
        }
        if let Some(pid) = run.sounds_pid.lock().unwrap().take() {
            kill_pid(pid);
        }
        let snd = run.sound.lock().unwrap().take();
        if let Some(snd) = snd {
            snd.close();
        }
    }

    fn go(&mut self, run: &Run) {
        if self.watch_start.is_none() {
            self.watch_start = Some(Instant::now());
        }
        if let Some(snd) = run.sound.lock().unwrap().as_ref() {
            snd.resume();
        }
    }

    fn hold(&mut self, run: &Run) {
        if let Some(start) = self.watch_start.take() {
            self.watch_elapsed += start.elapsed().as_secs_f64();
        }
        if let Some(snd) = run.sound.lock().unwrap().as_ref() {
            snd.pause();
        }
    }

    fn now(&mut self, run: &Run) -> f64 {
        let heard = run
            .sound
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.seconds())
            .unwrap_or(0.0);
        if (heard - self.heard).abs() > f64::EPSILON {
            if heard > self.heard {
                self.clock_from += heard - self.heard;
                self.watch_elapsed = 0.0;
                if self.watch_start.is_some() {
                    self.watch_start = Some(Instant::now());
                }
            }
            self.heard = heard;
        }
        let elapsed = self.watch_elapsed
            + self
                .watch_start
                .map(|s| s.elapsed().as_secs_f64())
                .unwrap_or(0.0);
        self.clock_from + elapsed
    }

    #[allow(clippy::too_many_arguments)]
    pub fn picture_args(
        input: &str,
        media: &MediaInfo,
        from: f64,
        length: f64,
        width: i32,
        height: i32,
        fps: f64,
        tone_map: bool,
    ) -> Vec<String> {
        let (mut args, end) = reading(input, media, from, length);
        let idx = media.video.as_ref().map(|v| v.index).unwrap_or(0);
        args.extend(["-map".into(), format!("0:{idx}"), "-an".into(), "-sn".into(), "-dn".into()]);
        let fps_str = TrimRange::seconds(fps);
        let wider = format!("gt(dar,{width}/{height})");
        let filters = format!(
            "trim=end={end},fps={fps_str}:start_time=0,\
             scale='if({wider},{width},max(2,round({height}*dar/2)*2))':'if({wider},max(2,round({width}/dar/2)*2),{height})',setsar=1\
             {},format=bgr0,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color={}",
            if tone_map { format!(",{}", CommandBuilder::TONE_MAP_TO_SDR) } else { String::new() },
            Self::SURROUND
        );
        args.extend(["-vf".into(), filters, "-f".into(), "rawvideo".into(), "-".into()]);
        args
    }

    pub fn sound_args(input: &str, media: &MediaInfo, from: f64, length: f64) -> Vec<String> {
        let (mut args, _) = reading(input, media, from, length);
        args.extend([
            "-map".into(),
            format!("0:{}", media.audio[0].index),
            "-vn".into(),
            "-sn".into(),
            "-dn".into(),
            "-af".into(),
            "aresample=async=1:first_pts=0".into(),
            "-ac".into(),
            "2".into(),
            "-ar".into(),
            SoundOut::RATE.to_string(),
            "-f".into(),
            "s16le".into(),
            "-".into(),
        ]);
        args
    }
}

impl Drop for PartPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn reading(input: &str, media: &MediaInfo, from: f64, length: f64) -> (Vec<String>, String) {
    let run_up = Seeking::run_up(Some(media), from);
    let end = TrimRange::seconds(run_up + length);
    let mut args = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-loglevel".into(),
        "error".into(),
        "-ss".into(),
        TrimRange::seconds(from - run_up),
        "-t".into(),
        end.clone(),
        "-i".into(),
        input.to_string(),
    ];
    if run_up > 0.0 {
        args.extend(["-ss".into(), TrimRange::seconds(run_up)]);
    }
    (args, end)
}

fn fill_exact<R: Read>(reader: &mut R, buf: &mut [u8]) -> usize {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    filled
}

fn read_pictures(run: Arc<Run>, ffmpeg: String, args: Vec<String>) {
    let mut cmd = Command::new(&ffmpeg);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_child(&mut cmd, false);

    let Ok(mut child) = cmd.spawn() else {
        run.could_not_read
            .store(!run.stopping.is_cancelled(), Ordering::Relaxed);
        run.pictures_over.store(true, Ordering::SeqCst);
        return;
    };
    let pid = child.id();
    attach_pid(pid);
    {
        let mut slot = run.pictures_pid.lock().unwrap();
        if run.stopping.is_cancelled() {
            kill_pid(pid);
            run.pictures_over.store(true, Ordering::SeqCst);
            return;
        }
        *slot = Some(pid);
    }

    let mut stdout = child.stdout.take().unwrap();
    let mut index = 0i32;
    let mut more = true;

    while more && !run.stopping.is_cancelled() {
        let (mut pic, had_to_wait) = match run.spare.try_take() {
            Some(p) => (p, false),
            None => {
                run.has_plenty_ready.store(true, Ordering::Relaxed);
                let taken = run.spare.take(&run.stopping);
                run.has_plenty_ready.store(false, Ordering::Relaxed);
                match taken {
                    Some(p) => (p, true),
                    None => break,
                }
            }
        };

        loop {
            let got = fill_exact(&mut stdout, &mut pic.dots);
            more = got == pic.dots.len();
            if !more {
                break;
            }
            pic.index = index;
            index += 1;
            run.pictures_read.fetch_add(1, Ordering::Relaxed);
            if !(had_to_wait && pic.index < run.due_index.load(Ordering::Relaxed)) {
                break;
            }
        }
        if more {
            run.ready.add(pic);
        }
    }

    let status = child.wait().ok();
    detach_pid(pid);
    let _ = run.pictures_pid.lock().unwrap().take();
    run.could_not_read.store(
        run.pictures_read.load(Ordering::Relaxed) == 0 && !status.is_some_and(|s| s.success()),
        Ordering::Relaxed,
    );
    run.pictures_over.store(true, Ordering::SeqCst);
}

fn feed_sound(run: Arc<Run>, ffmpeg: String, args: Vec<String>) {
    let sound = Arc::new(SoundOut::new());
    if !sound.open() {
        run.sound_ready.store(true, Ordering::SeqCst);
        return;
    }
    {
        let mut slot = run.sound.lock().unwrap();
        if run.stopping.is_cancelled() {
            sound.close();
            run.sound_ready.store(true, Ordering::SeqCst);
            return;
        }
        *slot = Some(Arc::clone(&sound));
    }

    let mut cmd = Command::new(&ffmpeg);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    configure_child(&mut cmd, false);

    let Ok(mut child) = cmd.spawn() else {
        run.sound_ready.store(true, Ordering::SeqCst);
        return;
    };
    let pid = child.id();
    attach_pid(pid);
    {
        let mut slot = run.sounds_pid.lock().unwrap();
        if run.stopping.is_cancelled() {
            kill_pid(pid);
            run.sound_ready.store(true, Ordering::SeqCst);
            return;
        }
        *slot = Some(pid);
    }

    let mut stdout = child.stdout.take().unwrap();
    let mut block = vec![0u8; SoundOut::BLOCK_BYTES];
    run.sound_ready.store(true, Ordering::SeqCst);

    while !run.stopping.is_cancelled() {
        let filled = fill_exact(&mut stdout, &mut block);
        if filled == 0 {
            break;
        }
        if !sound.write(&block, filled, &run.stopping) {
            break;
        }
    }

    kill_pid(pid);
    let _ = child.wait();
    let _ = run.sounds_pid.lock().unwrap().take();
    run.sound_ready.store(true, Ordering::SeqCst);
}
