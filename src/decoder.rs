//! Live decoder: passes IQ blocks from the SDR through the DVB-S2 receiver and sends
//! the resulting MPEG-TS to ffmpeg for video and for audio; the audio is scaled here
//! and played by a windowless ffplay.
//!
//! ffmpeg decodes the TS into fixed-size raw RGBA frames, which the UI shows as a
//! texture. AV1, which ffmpeg does not find in a TS, is taken out of it here. The decoder never waits for a player: writes happen on separate
//! threads, and when a queue is full a TS chunk is dropped, never IQ.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread;

use num_complex::Complex;
use qoda::av1;
use qoda::dvbs2::receiver::{Receiver as DvbReceiver, ReceiverConfig, ReceiverStats};

use qoda::monitor::{Monitor, MonitorConfig};
use qoda::tsinfo::{self, ServiceInfo};

/// Maximum number of IQ blocks that may wait between the SDR and the decoder.
const QUEUE_BLOCKS: usize = 64;
/// Maximum number of TS chunks that may wait between the decoder and each player.
const TS_QUEUE_CHUNKS: usize = 1024;
/// Frame size produced by ffmpeg; the picture is fitted keeping its aspect ratio.
pub const VIDEO_WIDTH: usize = 1280;
pub const VIDEO_HEIGHT: usize = 720;
/// The same for the small pictures shown side by side.
const SMALL_SIZE: [usize; 2] = [640, 360];
/// LDPC threads of a decoder beside the watched one.
const SMALL_LDPC_WORKERS: usize = 2;

/// Player problems; the UI turns them into text in its own language.
#[derive(Debug, Clone)]
pub enum PlayerIssue {
    FfmpegMissing,
    FfplayMissing,
    StartFailed { program: &'static str, error: String },
    Closed,
}

#[derive(Default, Clone)]
pub struct DecoderStatus {
    pub stats: ReceiverStats,
    pub player: Option<PlayerIssue>,
    /// TS chunks dropped because the players could not keep up.
    pub ts_dropped: u64,
}

/// Last decoded video frame.
pub struct VideoFrame {
    pub rgba: Vec<u8>,
    /// Width and height.
    pub size: [usize; 2],
    /// Increases with every new frame; the UI updates the texture only when it changes.
    pub seq: u64,
}

/// Handle to the running decoder. Dropping it shuts down the decoder and the players.
pub struct Decoder {
    pub iq: SyncSender<Arc<Vec<Complex<f32>>>>,
    pub status: Arc<Mutex<DecoderStatus>>,
    /// IQ blocks dropped on the SDR side because the decoder could not keep up.
    pub dropped: Arc<AtomicU64>,
    pub video: Arc<Mutex<Option<VideoFrame>>>,
    role: Arc<Mutex<Role>>,
}

/// What a decoder delivers; it can change while the decoder runs.
#[derive(Clone, Default)]
struct Role {
    /// The watched broadcast: with sound, recording and monitor output. The others are silent.
    main: bool,
    /// Full-size picture.
    large: bool,
    monitor: Option<MonitorConfig>,
    /// Increases with every change.
    version: u32,
}

impl Decoder {
    fn change(&self, f: impl FnOnce(&mut Role)) {
        let mut role = self.role.lock().unwrap();
        f(&mut role);
        role.version += 1;
    }

    /// Sound, recording and monitor output come from this decoder from now on.
    pub fn make_main(&self, monitor: Option<MonitorConfig>) {
        self.change(|r| (r.main, r.monitor) = (true, monitor));
    }

    /// Only the picture goes on.
    pub fn release(&self) {
        self.change(|r| (r.main, r.monitor) = (false, None));
    }

    /// Full-size picture; it starts at the broadcast's next key frame.
    pub fn enlarge(&self) {
        if !self.role.lock().unwrap().large {
            self.change(|r| r.large = true);
        }
    }
}

/// Writes the received TS to a file while a recording runs. Shared with the UI so a recording
/// goes on when the decoder restarts (e.g. for the automatic frequency correction).
#[derive(Default)]
pub struct TsRecorder {
    file: Mutex<Option<(PathBuf, BufWriter<File>)>>,
    bytes: AtomicU64,
}

impl TsRecorder {
    pub fn start(&self, path: PathBuf) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = BufWriter::new(File::create(&path)?);
        self.bytes.store(0, Ordering::Relaxed);
        *self.file.lock().unwrap() = Some((path, file));
        Ok(())
    }

    /// Ends the recording and returns its path.
    pub fn stop(&self) -> Option<PathBuf> {
        let (path, mut file) = self.file.lock().unwrap().take()?;
        let _ = file.flush();
        Some(path)
    }

    /// Bytes written so far; None when not recording.
    pub fn progress(&self) -> Option<u64> {
        self.file.lock().unwrap().is_some().then(|| self.bytes.load(Ordering::Relaxed))
    }

    fn write(&self, ts: &[u8]) {
        let mut file = self.file.lock().unwrap();
        let Some((_, f)) = file.as_mut() else { return };
        if f.write_all(ts).is_ok() {
            self.bytes.fetch_add(ts.len() as u64, Ordering::Relaxed);
        } else {
            // The disk is full or gone; the UI sees the recording end.
            *file = None;
        }
    }
}

/// Starts a decoder. The `main` one is the watched broadcast, with sound, recording, monitor output
/// (unless None) and a full-size picture; another one only delivers a small picture.
/// `notify` is called on every new frame.
pub fn spawn(
    cfg: ReceiverConfig,
    main: bool,
    audio: Arc<AudioControl>,
    monitor: Option<MonitorConfig>,
    recorder: Arc<TsRecorder>,
    notify: impl Fn() + Send + Sync + 'static,
) -> Decoder {
    let (tx, rx) = sync_channel(QUEUE_BLOCKS);
    let status = Arc::new(Mutex::new(DecoderStatus::default()));
    let video = Arc::new(Mutex::new(None));
    let role = Arc::new(Mutex::new(Role { main, large: main, monitor, version: 1 }));
    let receiver = if main { DvbReceiver::new(cfg) } else { DvbReceiver::with_ldpc_workers(cfg, SMALL_LDPC_WORKERS) };
    let mut outputs = Outputs {
        audio_control: audio,
        recorder,
        notify: Arc::new(notify),
        status: Arc::clone(&status),
        frames: Arc::clone(&video),
        role: Role::default(),
        video: None,
        av1: None,
        audio: None,
        monitor: None,
        playing: None,
    };
    let wanted = Arc::clone(&role);
    thread::spawn(move || run(receiver, rx, &wanted, &mut outputs));
    Decoder { iq: tx, status, dropped: Arc::new(AtomicU64::new(0)), video, role }
}

fn run(mut receiver: DvbReceiver, rx: Receiver<Arc<Vec<Complex<f32>>>>, wanted: &Mutex<Role>, outputs: &mut Outputs) {
    let mut ts = Vec::new();
    let mut ts_dropped = 0u64;
    loop {
        let role = wanted.lock().unwrap().clone();
        outputs.apply(role);
        let Ok(block) = rx.recv() else { return };
        ts.clear();
        receiver.process(&block, &mut ts);
        if !ts.is_empty() {
            outputs.follow_station(&receiver.stats);
            ts_dropped += outputs.send(&ts);
        }
        if let Some(m) = &mut outputs.monitor {
            m.maybe_send_telemetry(&receiver.stats);
        }
        let mut st = outputs.status.lock().unwrap();
        st.stats = receiver.stats.clone();
        st.ts_dropped = ts_dropped;
    }
}

/// Where the TS of a decoder goes.
struct Outputs {
    audio_control: Arc<AudioControl>,
    recorder: Arc<TsRecorder>,
    notify: Arc<dyn Fn() + Send + Sync>,
    status: Arc<Mutex<DecoderStatus>>,
    frames: Arc<Mutex<Option<VideoFrame>>>,
    /// The role the outputs below were set up for.
    role: Role,
    video: Option<Player>,
    /// Takes the video out of the TS if it is AV1; otherwise the player gets the whole TS.
    av1: Option<av1::Demuxer>,
    audio: Option<Player>,
    monitor: Option<Monitor>,
    /// The station the players were started for, and the receiver's count of broadcasts then.
    playing: Option<(ServiceInfo, u32)>,
}

impl Outputs {
    /// Starts and stops players as the role asks for.
    fn apply(&mut self, wanted: Role) {
        if wanted.version == self.role.version {
            return;
        }
        let first = self.role.version == 0;
        if first || wanted.large != self.role.large {
            self.start_video(wanted.large);
        }
        if first || wanted.main != self.role.main {
            self.start_audio(wanted.main);
        }
        self.monitor = wanted.monitor.clone().and_then(|m| Monitor::new(m).ok());
        self.role = wanted;
    }

    fn start_video(&mut self, large: bool) {
        let size = if large { [VIDEO_WIDTH, VIDEO_HEIGHT] } else { SMALL_SIZE };
        // The old player ends first, so that no late frame of it follows the new ones.
        self.video = None;
        let format = self.av1.as_mut().map(|a| {
            a.restart();
            "ivf"
        });
        let started = start_video(size, format, Arc::clone(&self.frames), Arc::clone(&self.notify));
        self.video = self.player(started.map(|(child, stdin)| (vec![child], stdin)));
    }

    fn start_audio(&mut self, on: bool) {
        self.audio = None;
        if on {
            let started = start_audio(Arc::clone(&self.audio_control));
            self.audio = self.player(started);
        }
    }

    /// Keeps the players right for the station received: after a break another one, with other
    /// formats, may have taken the frequency.
    fn follow_station(&mut self, stats: &ReceiverStats) {
        let service = &stats.service;
        // The stream list comes a moment after the lock, the name after that.
        if service.streams.is_empty() {
            return;
        }
        // AV1 the PMT does not announce is recognized a little later still.
        let undecided = |a: &av1::Demuxer| service.av1.is_none() && service.streams.contains(&(a.pid(), tsinfo::PRIVATE_PES));
        if !self.av1.as_ref().is_some_and(undecided) {
            self.follow_video(service.av1);
        }
        if service.name.is_none() {
            return;
        }
        match &self.playing {
            Some((_, broadcast)) if *broadcast == stats.broadcasts => {}
            Some((known, _)) if known.name == service.name && known.streams == service.streams => {
                self.playing = Some((service.clone(), stats.broadcasts));
            }
            known => {
                if known.is_some() {
                    self.status.lock().unwrap().player = None;
                    self.start_video(self.role.large);
                    self.start_audio(self.role.main);
                }
                self.playing = Some((service.clone(), stats.broadcasts));
            }
        }
    }

    /// Changes the player when the video turns out to be AV1 (on this PID) or no longer is.
    fn follow_video(&mut self, av1: Option<u16>) {
        if av1 == self.av1.as_ref().map(|a| a.pid()) {
            return;
        }
        self.av1 = av1.map(av1::Demuxer::new);
        self.start_video(self.role.large);
        // The one before may have given up on video it does not know.
        let mut status = self.status.lock().unwrap();
        if matches!(status.player, Some(PlayerIssue::Closed)) {
            status.player = None;
        }
    }

    fn player(&self, started: Result<(Vec<Child>, ChildStdin), PlayerIssue>) -> Option<Player> {
        match started {
            Ok((children, stdin)) => Some(Player::new(children, stdin, Arc::clone(&self.status))),
            Err(e) => {
                self.status.lock().unwrap().player = Some(e);
                None
            }
        }
    }

    /// Passes on the TS; returns the number of chunks players could not take.
    fn send(&mut self, ts: &[u8]) -> u64 {
        if self.role.main {
            self.recorder.write(ts);
        }
        let chunk = Arc::new(ts.to_vec());
        let video_chunk = match &mut self.av1 {
            Some(demuxer) => {
                let mut ivf = Vec::new();
                demuxer.push(ts, &mut ivf);
                Arc::new(ivf)
            }
            None => Arc::clone(&chunk),
        };
        let dropped = [(&self.video, video_chunk), (&self.audio, chunk)]
            .into_iter()
            .filter(|(player, chunk)| {
                let Some(p) = player else { return false };
                !chunk.is_empty() && matches!(p.sink.try_send(Arc::clone(chunk)), Err(TrySendError::Full(_)))
            })
            .count();
        if let Some(m) = &mut self.monitor {
            m.send_ts(ts);
        }
        dropped as u64
    }
}

/// Player processes fed with the TS; they end when it is dropped.
struct Player {
    sink: SyncSender<Arc<Vec<u8>>>,
    children: Vec<Child>,
    /// Ended on purpose, not by itself.
    ending: Arc<AtomicBool>,
}

impl Player {
    fn new(children: Vec<Child>, stdin: ChildStdin, status: Arc<Mutex<DecoderStatus>>) -> Self {
        let ending = Arc::new(AtomicBool::new(false));
        Self { sink: spawn_writer(stdin, status, Arc::clone(&ending)), children, ending }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.ending.store(true, Ordering::Relaxed);
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Thread that writes TS chunks to a player's standard input.
fn spawn_writer(mut stdin: ChildStdin, status: Arc<Mutex<DecoderStatus>>, ending: Arc<AtomicBool>) -> SyncSender<Arc<Vec<u8>>> {
    let (tx, rx) = sync_channel::<Arc<Vec<u8>>>(TS_QUEUE_CHUNKS);
    thread::spawn(move || {
        while let Ok(chunk) = rx.recv() {
            if stdin.write_all(&chunk).is_err() {
                if !ending.load(Ordering::Relaxed) {
                    status.lock().unwrap().player = Some(PlayerIssue::Closed);
                }
                break;
            }
        }
        // Keep draining the queue so the sender does not block.
        while rx.recv().is_ok() {}
    });
    tx
}

/// Starts ffmpeg to produce raw RGBA frames from the TS, or from the given ffmpeg input
/// format, and sets up the thread that reads the frames.
fn start_video(
    [width, height]: [usize; 2],
    format: Option<&str>,
    video: Arc<Mutex<Option<VideoFrame>>>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> Result<(Child, ChildStdin), PlayerIssue> {
    let exe = find_ffmpeg_tool("ffmpeg").ok_or(PlayerIssue::FfmpegMissing)?;
    let filter = format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease,\
         pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
    );
    let mut child = background(Command::new(exe))
        // Not "-fflags nobuffer": it throws away what was read while looking at the stream, often
        // with the first key frame. The pictures kept are shown at once and cause no lasting delay.
        .args(["-hide_banner", "-loglevel", "error", "-flags", "low_delay"])
        .args(match format {
            Some(f) => vec!["-f", f],
            None => vec!["-probesize", "500000", "-analyzeduration", "1000000"],
        })
        .args(["-i", "-", "-an", "-sn", "-vf", &filter, "-pix_fmt", "rgba", "-f", "rawvideo", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| PlayerIssue::StartFailed { program: "ffmpeg", error: e.to_string() })?;
    let stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    thread::spawn(move || {
        loop {
            let mut rgba = vec![0u8; width * height * 4];
            if stdout.read_exact(&mut rgba).is_err() {
                return;
            }
            let mut last = video.lock().unwrap();
            // The count goes on when the picture size changes.
            let seq = last.as_ref().map_or(0, |f| f.seq) + 1;
            *last = Some(VideoFrame { rgba, size: [width, height], seq });
            drop(last);
            notify();
        }
    });
    Ok((child, stdin))
}

/// Volume settings shared between the UI and the audio thread; changes apply at once.
pub struct AudioControl {
    /// Linear gain stored as f32 bits.
    volume: AtomicU32,
    /// Keeps the loudness near `AUTO_TARGET`.
    auto_level: AtomicBool,
    muted: AtomicBool,
}

impl AudioControl {
    pub fn new(volume: f32, auto_level: bool, muted: bool) -> Self {
        Self {
            volume: AtomicU32::new(volume.to_bits()),
            auto_level: AtomicBool::new(auto_level),
            muted: AtomicBool::new(muted),
        }
    }
    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }
    pub fn set_muted(&self, on: bool) {
        self.muted.store(on, Ordering::Relaxed);
    }
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn auto_level(&self) -> bool {
        self.auto_level.load(Ordering::Relaxed)
    }
    pub fn set_auto_level(&self, on: bool) {
        self.auto_level.store(on, Ordering::Relaxed);
    }
}

const AUDIO_RATE: f32 = 48_000.0;
/// RMS level the automatic level aims for (about -20 dBFS).
const AUTO_TARGET: f32 = 0.1;
/// Limits of the automatic gain.
const AUTO_MIN_GAIN: f32 = 0.1;
const AUTO_MAX_GAIN: f32 = 10.0;
/// Block RMS below which the audio is taken as a pause and the level is held, so
/// pauses and noise between programmes are not brought up (-46 dBFS).
const SILENCE: f32 = 0.005;
/// Audio frames per level measurement (about 21 ms).
const LEVEL_BLOCK: usize = 1024;

/// Automatic level: measures the RMS level per block and follows it quickly when it
/// rises and slowly when it falls, so loud passages are pulled down at once and quiet
/// ones brought up gently. The gain glides sample by sample to avoid clicks.
struct AutoLevel {
    power: f32,
    gain: f32,
    wanted: f32,
    block_sum: f32,
    block_len: usize,
}

impl AutoLevel {
    fn new() -> Self {
        Self { power: AUTO_TARGET * AUTO_TARGET, gain: 1.0, wanted: 1.0, block_sum: 0.0, block_len: 0 }
    }

    /// Gain for the next frame, given its mean square.
    fn next(&mut self, square: f32) -> f32 {
        self.block_sum += square;
        self.block_len += 1;
        if self.block_len == LEVEL_BLOCK {
            let block = self.block_sum / LEVEL_BLOCK as f32;
            self.block_sum = 0.0;
            self.block_len = 0;
            if block.sqrt() > SILENCE {
                // Time constants: 0.1 s rising, 3 s falling.
                let seconds = if block > self.power { 0.1 } else { 3.0 };
                let a = LEVEL_BLOCK as f32 / (seconds * AUDIO_RATE);
                self.power += (block - self.power) * a.min(1.0);
                self.wanted = (AUTO_TARGET / self.power.sqrt()).clamp(AUTO_MIN_GAIN, AUTO_MAX_GAIN);
            }
        }
        self.gain += (self.wanted - self.gain) * (1.0 / (0.05 * AUDIO_RATE));
        self.gain
    }
}

/// Decodes the audio with ffmpeg to 48 kHz stereo PCM, applies the volume and the
/// automatic level, and plays it with a windowless ffplay.
fn start_audio(control: Arc<AudioControl>) -> Result<(Vec<Child>, ChildStdin), PlayerIssue> {
    let ffmpeg = find_ffmpeg_tool("ffmpeg").ok_or(PlayerIssue::FfmpegMissing)?;
    let ffplay = find_ffmpeg_tool("ffplay").ok_or(PlayerIssue::FfplayMissing)?;
    let mut decoder = background(Command::new(ffmpeg))
        .args(["-hide_banner", "-loglevel", "error", "-fflags", "nobuffer"])
        .args(["-probesize", "500000", "-analyzeduration", "1000000", "-i", "-"])
        .args(["-vn", "-sn", "-ac", "2", "-ar", "48000", "-f", "s16le", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| PlayerIssue::StartFailed { program: "ffmpeg", error: e.to_string() })?;
    let mut player = match background(Command::new(ffplay))
        // It ends with its input, so it does not stay behind if QODA is closed abruptly.
        .args(["-hide_banner", "-loglevel", "error", "-nodisp", "-autoexit", "-infbuf"])
        .args(["-f", "s16le", "-ch_layout", "stereo", "-sample_rate", "48000", "-i", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(p) => p,
        Err(e) => {
            let _ = decoder.kill();
            return Err(PlayerIssue::StartFailed { program: "ffplay", error: e.to_string() });
        }
    };
    let stdin = decoder.stdin.take().unwrap();
    let mut pcm_in = decoder.stdout.take().unwrap();
    let mut pcm_out = player.stdin.take().unwrap();
    thread::spawn(move || {
        let mut auto = AutoLevel::new();
        let mut buf = vec![0u8; 4096];
        loop {
            if pcm_in.read_exact(&mut buf).is_err() {
                return;
            }
            let volume = if control.muted() { 0.0 } else { control.volume() };
            let auto_on = control.auto_level();
            // Interleaved stereo: one gain per frame of two samples.
            for frame in buf.chunks_exact_mut(4) {
                let l = i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0;
                let r = i16::from_le_bytes([frame[2], frame[3]]) as f32 / 32768.0;
                let mut gain = volume;
                if auto_on {
                    gain *= auto.next(0.5 * (l * l + r * r));
                }
                for (i, s) in [l, r].into_iter().enumerate() {
                    let v = ((s * gain).clamp(-1.0, 1.0) * 32767.0) as i16;
                    frame[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
                }
            }
            if pcm_out.write_all(&buf).is_err() {
                return;
            }
        }
    });
    Ok((vec![decoder, player], stdin))
}

/// Stops the child process from opening its own console window on Windows.
#[cfg(windows)]
fn background(mut cmd: Command) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(not(windows))]
fn background(cmd: Command) -> Command {
    cmd
}

pub use qoda::ffmpeg::find_tool as find_ffmpeg_tool;

#[cfg(test)]
mod tests {
    use super::*;

    /// Output RMS after `seconds` of a sine wave of the given amplitude.
    fn settled_rms(amplitude: f32, seconds: f32) -> f32 {
        let mut auto = AutoLevel::new();
        let n = (seconds * AUDIO_RATE) as usize;
        let mut sum = 0.0;
        let tail = AUDIO_RATE as usize / 10;
        for i in 0..n {
            let s = amplitude * (i as f32 * 0.05).sin();
            let out = s * auto.next(s * s);
            if i >= n - tail {
                sum += out * out;
            }
        }
        (sum / tail as f32).sqrt()
    }

    #[test]
    fn automatic_level_brings_loud_and_quiet_audio_together() {
        let loud = settled_rms(0.9, 3.0);
        let quiet = settled_rms(0.03, 20.0);
        assert!((loud / AUTO_TARGET - 1.0).abs() < 0.2, "loud {loud}");
        assert!((quiet / AUTO_TARGET - 1.0).abs() < 0.2, "quiet {quiet}");
    }

    #[test]
    fn automatic_level_holds_its_gain_through_silence() {
        let mut auto = AutoLevel::new();
        for _ in 0..AUDIO_RATE as usize {
            auto.next(0.0);
        }
        assert!(auto.gain <= 1.0 + 1e-6);
    }
}
