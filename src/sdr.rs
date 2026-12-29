//! Background thread talking to the SDR device.
//!
//! The UI sends commands (frequency, gain, sample rate); the thread reads
//! samples, computes the spectrum and sends it back as events.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use num_complex::Complex;
use soapysdr::Direction::Rx;

use qoda::dsp::Spectrum;

use qoda::iio::IioRadio;
use qoda::rsp::{self, Rsp};
use qoda::sigmf::{self, LoopReader};

/// Approximate number of spectrum frames produced per second.
const FRAMES_PER_SECOND: f64 = 25.0;

/// Receiver kind; sets the back end and its limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    /// Generic receiver over SoapySDR (RTL-SDR and others).
    Soapy,
    /// HackRF over SoapySDR: it has a strong DC spike at its centre and no
    /// automatic gain.
    HackRf,
    /// SDRplay RSP over SoapySDR: its module has gain reductions instead of gains.
    SdrPlay,
    /// AD9361-based receivers over libiio (ADALM-Pluto, LibreSDR).
    Iio,
    /// A SigMF recording played in a loop at its own rate; frequency and rate are fixed.
    File,
}

impl DeviceKind {
    /// Sample rates offered in the UI (MS/s). The AD9361 cannot go below 2.08 MS/s
    /// without extra filtering; the RTL-SDR drops samples above 2.4 MS/s.
    /// 10–12 MS/s shows the whole wideband transponder; it needs gigabit Ethernet
    /// (use 2.4 MS/s on a 100 Mbit link).
    pub fn sample_rates(self) -> &'static [f64] {
        match self {
            DeviceKind::Soapy => &[1.024, 1.4, 2.048, 2.4],
            DeviceKind::HackRf => &[4.0, 8.0, 10.0, 12.0, 16.0, 20.0],
            DeviceKind::SdrPlay => rsp::SAMPLE_RATES,
            DeviceKind::Iio => &[2.4, 3.0, 4.0, 6.0, 8.0, 10.0, 12.0],
            DeviceKind::File => &[],
        }
    }

    /// Sample rate used when the device is selected (MS/s). On the HackRF the window is
    /// kept wider so the signal can stay away from the DC spike.
    pub fn default_rate(self) -> f64 {
        match self {
            DeviceKind::HackRf => 8.0,
            // The highest rate with 12 bits and the narrowest filter with room for the beacon.
            DeviceKind::SdrPlay => 6.0,
            DeviceKind::Soapy | DeviceKind::Iio | DeviceKind::File => 2.4,
        }
    }

    /// Adjustable gain range (dB). On the HackRF, LNA (0–40) + VGA (0–62).
    pub fn gain_range(self) -> (f64, f64) {
        match self {
            DeviceKind::Soapy => (0.0, 50.0),
            DeviceKind::HackRf => (0.0, 102.0),
            DeviceKind::SdrPlay => (0.0, rsp::MAX_GAIN),
            DeviceKind::Iio => (0.0, 71.0),
            DeviceKind::File => (0.0, 0.0),
        }
    }

    /// Gain used when the device kind changes (dB).
    pub fn default_gain(self) -> f64 {
        match self {
            DeviceKind::Soapy => 30.0,
            DeviceKind::HackRf => 44.0,
            DeviceKind::SdrPlay => 35.0,
            DeviceKind::Iio => 38.0,
            DeviceKind::File => 0.0,
        }
    }

    pub fn supports_auto_gain(self) -> bool {
        !matches!(self, DeviceKind::HackRf | DeviceKind::File)
    }

    /// How far beside a signal the receiver is tuned when centring on it (MHz).
    /// On receivers with a strong DC spike at the centre, it moves outside the signal band.
    pub fn center_offset_mhz(self, occupied_mhz: f64) -> f64 {
        match self {
            DeviceKind::HackRf | DeviceKind::SdrPlay => occupied_mhz / 2.0 + 0.2,
            DeviceKind::Soapy | DeviceKind::Iio | DeviceKind::File => 0.0,
        }
    }
}

/// A selectable receiver.
#[derive(Clone)]
pub struct DeviceInfo {
    pub label: String,
    /// "key=value,..." arguments for SoapySDR, a URI for libiio (e.g. "ip:192.168.2.1").
    pub args: String,
    pub kind: DeviceKind,
}

impl DeviceInfo {
    /// A Pluto/LibreSDR on the network; `address` is an IP address or a full libiio URI.
    pub fn network(address: &str) -> Self {
        let uri = if address.contains(':') { address.to_string() } else { format!("ip:{address}") };
        Self { label: format!("Pluto/LibreSDR ({uri})"), args: uri, kind: DeviceKind::Iio }
    }

    /// A SigMF recording to play as if it were being received.
    pub fn recording(path: &std::path::Path) -> Self {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Self { label: name, args: path.with_extension("sigmf-meta").display().to_string(), kind: DeviceKind::File }
    }
}

/// SoapySDR's search folders and the modules it found (for diagnostics). For each
/// module, the loader's result: the drivers it registered and any error messages.
pub fn soapy_modules() -> (Vec<String>, Vec<(String, String)>) {
    use std::ffi::{CStr, CString};
    unsafe {
        let take = |list: *mut *mut std::os::raw::c_char, len: usize| -> Vec<String> {
            let v = (0..len).map(|i| CStr::from_ptr(*list.add(i)).to_string_lossy().into_owned()).collect();
            let mut list = list;
            soapysdr_sys::SoapySDRStrings_clear(&mut list, len);
            v
        };
        let mut len = 0;
        let paths = take(soapysdr_sys::SoapySDR_listSearchPaths(&mut len), len);
        soapysdr_sys::SoapySDR_loadModules();
        let mut len = 0;
        let modules = take(soapysdr_sys::SoapySDR_listModules(&mut len), len)
            .into_iter()
            .map(|path| {
                let c = CString::new(path.clone()).unwrap_or_default();
                let mut result = soapysdr_sys::SoapySDR_getLoaderResult(c.as_ptr());
                let errors: Vec<String> = (0..result.size)
                    .map(|i| {
                        // Key is the driver name, value the error message (empty if fine).
                        let key = CStr::from_ptr(*result.keys.add(i)).to_string_lossy();
                        let val = CStr::from_ptr(*result.vals.add(i)).to_string_lossy();
                        if val.is_empty() { format!("{key} ok") } else { format!("{key}: {val}") }
                    })
                    .collect();
                soapysdr_sys::SoapySDRKwargs_clear(&mut result);
                (path, errors.join("; "))
            })
            .collect();
        (paths, modules)
    }
}

/// Lists SoapySDR devices other than sound cards.
pub fn list_devices() -> Vec<DeviceInfo> {
    let Ok(found) = soapysdr::enumerate("") else {
        return Vec::new();
    };
    found
        .iter()
        .filter(|a| a.get("driver") != Some("audio"))
        .map(|a| {
            let args = a.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(",");
            let label = a.get("label").unwrap_or(&args).to_string();
            let kind = match a.get("driver") {
                Some("hackrf") => DeviceKind::HackRf,
                Some("sdrplay") => DeviceKind::SdrPlay,
                _ => DeviceKind::Soapy,
            };
            DeviceInfo { label, args, kind }
        })
        .collect()
}

pub struct Settings {
    pub if_hz: f64,
    pub sample_rate: f64,
    /// Fixed gain in dB; None for automatic gain.
    pub gain: Option<f64>,
    pub fft_size: usize,
}

/// A decoder the samples go to, and the count of blocks it could not take.
pub type IqTap = (SyncSender<Arc<Vec<Complex<f32>>>>, Arc<AtomicU64>);

pub enum Command {
    Tune(f64),
    Gain(Option<f64>),
    SampleRate(f64),
    /// Start recording raw IQ samples as SigMF. The path has no extension;
    /// `.sigmf-data` and `.sigmf-meta` files are created.
    StartRecording { path: PathBuf, rf_hz: f64 },
    StopRecording,
    /// Send every IQ block read to these decoders. Blocks dropped while a channel is full are counted.
    IqTaps(Vec<IqTap>),
}

pub struct Frame {
    pub if_hz: f64,
    pub sample_rate: f64,
    pub db: Vec<f32>,
    /// None until it has been measured.
    pub link: Option<Link>,
}

/// How well the samples get from the device to the computer.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    /// Share of the asked samples that arrived.
    pub delivered: f32,
    /// The device reported lost samples.
    pub overflow: bool,
}

impl Link {
    pub fn is_good(&self) -> bool {
        !self.overflow && self.delivered > 0.99
    }
}

pub enum Event {
    Frame(Frame),
    /// Recording in progress; the number of samples written so far.
    Recording { path: PathBuf, samples: u64 },
    /// Everything is on the disk. `too_slow`: the disk could not keep up, so the recording ended early.
    RecordingStopped { too_slow: bool },
    Error(SdrError),
}

/// Errors of the SDR thread; the UI turns them into text in its own language.
#[derive(Debug, Clone)]
pub enum SdrError {
    /// Device, SoapySDR or libiio error (with the library's own message).
    Device(String),
    RecordingOpen(String),
    RecordingWrite(String),
}

/// A block of samples shared by the decoders, the spectrum and the recording.
type Block = Arc<Vec<Complex<f32>>>;

/// Blocks (about 40 ms each) that may wait for the disk: 4 s, at 12 MS/s up to 400 MB. A mechanical
/// disk now and then stops for half a second.
const RECORDING_QUEUE: usize = 100;

/// A recording in progress. It is written on a thread of its own: while reading the samples waits
/// for the disk, a network receiver's queue overflows and the broadcasts lose frames.
struct Recording {
    blocks: SyncSender<Block>,
    too_slow: Arc<AtomicBool>,
}

impl Recording {
    fn start<W: Write + Send + 'static>(path: PathBuf, mut writer: sigmf::Writer<W>, events: Sender<Event>, notify: Arc<Notify>) -> Self {
        let (blocks, queue) = mpsc::sync_channel::<Block>(RECORDING_QUEUE);
        let too_slow = Arc::new(AtomicBool::new(false));
        let cut = Arc::clone(&too_slow);
        thread::spawn(move || {
            for block in queue {
                if let Err(e) = writer.write(&block) {
                    let _ = events.send(Event::Error(SdrError::RecordingWrite(e.to_string())));
                    notify();
                    return;
                }
                let _ = events.send(Event::Recording { path: path.clone(), samples: writer.samples() });
            }
            let _ = events.send(Event::RecordingStopped { too_slow: cut.load(Ordering::Relaxed) });
            notify();
        });
        Self { blocks, too_slow }
    }

    /// Hands a block to the disk without waiting for it. False if the recording has ended: the disk
    /// failed or is too slow. What it has so far is kept, without gaps.
    fn write(&self, samples: &Block) -> bool {
        match self.blocks.try_send(Arc::clone(samples)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.too_slow.store(true, Ordering::Relaxed);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

/// Handle to the running thread. Dropping it stops the thread.
pub struct Handle {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

/// Starts the thread. `notify` is called on every new event (e.g. to repaint the UI).
pub fn spawn(device: DeviceInfo, settings: Settings, notify: impl Fn() + Send + Sync + 'static) -> Handle {
    let notify: Arc<Notify> = Arc::new(notify);
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ev_tx, ev_rx) = mpsc::channel();
    thread::spawn(move || {
        if let Err(e) = run(&device, settings, &cmd_rx, &ev_tx, Arc::clone(&notify)) {
            let _ = ev_tx.send(Event::Error(SdrError::Device(e)));
            notify();
        }
    });
    Handle { commands: cmd_tx, events: ev_rx }
}

/// Called when there is a new event.
type Notify = dyn Fn() + Send + Sync;

/// Compares the samples received with the clock to notice a link that cannot keep up.
struct RateMeter {
    since: Instant,
    /// Measuring starts after this; old blocks are still queued right after a rate change.
    settle: bool,
    samples: u64,
    link: Option<Link>,
}

impl RateMeter {
    const SETTLE: f64 = 1.0;
    /// Long enough for the ~27 ms blocks to matter little.
    const WINDOW: f64 = 4.0;

    fn new() -> Self {
        Self { since: Instant::now(), settle: true, samples: 0, link: None }
    }

    /// `overflow` asks the device whether it lost samples since the last time.
    fn add(&mut self, samples: usize, sample_rate: f64, overflow: impl FnOnce() -> bool) {
        let elapsed = self.since.elapsed().as_secs_f64();
        self.samples += samples as u64;
        if self.settle && elapsed >= Self::SETTLE {
            // The rate change itself loses samples; forget those.
            overflow();
            (self.since, self.settle, self.samples) = (Instant::now(), false, 0);
        } else if !self.settle && elapsed >= Self::WINDOW {
            let delivered = (self.samples as f64 / elapsed / sample_rate) as f32;
            self.link = Some(Link { delivered, overflow: overflow() });
            (self.since, self.samples) = (Instant::now(), 0);
        }
    }
}

/// An SDRplay RSP. The module takes several calls for what is one setting elsewhere.
struct RspRadio {
    device: soapysdr::Device,
    stream: soapysdr::RxStream<Complex<f32>>,
    model: Rsp,
    if_hz: f64,
    gain: Option<f64>,
    /// Reads without samples since the last one that had some.
    silent_reads: u32,
    /// The module reported lost samples.
    overflow: bool,
}

impl RspRadio {
    /// The module stops for a moment after a rate change; a receiver that was unplugged stays silent.
    const MAX_SILENT_READS: u32 = 3;

    fn open(args: &str) -> Result<Self, soapysdr::Error> {
        let device = soapysdr::Device::new(args)?;
        let model = Rsp::new(&device.hardware_key()?);
        // Level the automatic gain aims at (dBFS). Older modules leave it at SDRplay's -60,
        // which is only a few bits of the converter.
        device.write_setting("agc_setpoint", "-30")?;
        let stream = device.rx_stream::<Complex<f32>>(&[0])?;
        Ok(Self { device, stream, model, if_hz: 0.0, gain: None, silent_reads: 0, overflow: false })
    }

    fn set_frequency(&mut self, hz: f64) -> Result<(), soapysdr::Error> {
        self.device.set_frequency(Rx, 0, hz, ())?;
        let before = std::mem::replace(&mut self.if_hz, hz);
        // The steps of the RF gain mean something else in another band.
        if Rsp::band_changes(before, hz) { self.set_gain(self.gain) } else { Ok(()) }
    }

    fn set_sample_rate(&mut self, rate: f64) -> Result<(), soapysdr::Error> {
        self.device.set_sample_rate(Rx, 0, rate)?;
        self.device.set_bandwidth(Rx, 0, rsp::bandwidth(rate))
    }

    fn set_gain(&mut self, gain: Option<f64>) -> Result<(), soapysdr::Error> {
        self.gain = gain;
        let (rf, if_db) = self.model.reduction(gain, self.if_hz);
        // IFGR is ignored while the automatic gain is on.
        self.device.set_gain_mode(Rx, 0, if_db.is_none())?;
        self.device.set_gain_element(Rx, 0, "RFGR", rf)?;
        if_db.map_or(Ok(()), |db| self.device.set_gain_element(Rx, 0, "IFGR", db))
    }

    fn read(&mut self, out: &mut [Complex<f32>]) -> Result<usize, String> {
        match self.stream.read(&mut [out], 1_000_000) {
            Ok(n) => {
                self.silent_reads = 0;
                Ok(n)
            }
            Err(e) if e.code == soapysdr::ErrorCode::Overflow => {
                self.overflow = true;
                Ok(0)
            }
            Err(e) if e.code == soapysdr::ErrorCode::Timeout => {
                self.silent_reads += 1;
                if self.silent_reads > Self::MAX_SILENT_READS { Err("no samples from the SDRplay receiver".into()) } else { Ok(0) }
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Receiver for using all back ends the same way.
enum Radio {
    Soapy { device: soapysdr::Device, stream: soapysdr::RxStream<Complex<f32>>, hackrf: bool, overflow: bool },
    SdrPlay(RspRadio),
    Iio(IioRadio),
    File { reader: LoopReader, started: Instant, samples: u64 },
}

impl Radio {
    fn open(info: &DeviceInfo, s: &Settings) -> Result<Self, String> {
        let mut radio = match info.kind {
            DeviceKind::Soapy | DeviceKind::HackRf => {
                let device = soapysdr::Device::new(info.args.as_str()).map_err(|e| e.to_string())?;
                let stream = device.rx_stream::<Complex<f32>>(&[0]).map_err(|e| e.to_string())?;
                Radio::Soapy { device, stream, hackrf: info.kind == DeviceKind::HackRf, overflow: false }
            }
            DeviceKind::SdrPlay => Radio::SdrPlay(RspRadio::open(&info.args).map_err(|e| e.to_string())?),
            DeviceKind::Iio => Radio::Iio(IioRadio::open(&info.args)?),
            DeviceKind::File => {
                let reader = LoopReader::open(std::path::Path::new(&info.args)).map_err(|e| e.to_string())?;
                Radio::File { reader, started: Instant::now(), samples: 0 }
            }
        };
        radio.set_sample_rate(s.sample_rate)?;
        radio.set_frequency(s.if_hz)?;
        radio.set_gain(s.gain)?;
        if let Radio::Soapy { stream, .. } | Radio::SdrPlay(RspRadio { stream, .. }) = &mut radio {
            stream.activate(None).map_err(|e| e.to_string())?;
        }
        Ok(radio)
    }

    fn set_frequency(&mut self, hz: f64) -> Result<(), String> {
        match self {
            Radio::Soapy { device, .. } => device.set_frequency(Rx, 0, hz, ()).map_err(|e| e.to_string()),
            Radio::SdrPlay(r) => r.set_frequency(hz).map_err(|e| e.to_string()),
            Radio::Iio(r) => r.set_frequency(hz),
            Radio::File { .. } => Ok(()),
        }
    }

    /// Changed without stopping the stream: some rtlsdr.dll versions crash during deactivate.
    fn set_sample_rate(&mut self, rate: f64) -> Result<(), String> {
        match self {
            Radio::Soapy { device, .. } => device.set_sample_rate(Rx, 0, rate).map_err(|e| e.to_string()),
            Radio::SdrPlay(r) => r.set_sample_rate(rate).map_err(|e| e.to_string()),
            Radio::Iio(r) => r.set_sample_rate(rate),
            Radio::File { .. } => Ok(()),
        }
    }

    fn set_gain(&mut self, gain: Option<f64>) -> Result<(), String> {
        match self {
            Radio::Soapy { device, hackrf: true, .. } => {
                // A single gain value is split between the LNA (8 dB steps) and the VGA (2 dB steps).
                // The RF amplifier stays off: it could overdrive the LNB output.
                let db = gain.unwrap_or(44.0).clamp(0.0, 102.0);
                // The LNA gets priority (better for noise): 44 dB → LNA 24 + VGA 20.
                let lna = ((db * 0.6 / 8.0).floor() * 8.0).min(40.0);
                let vga = (((db - lna) / 2.0).round() * 2.0).clamp(0.0, 62.0);
                [("AMP", 0.0), ("LNA", lna), ("VGA", vga)]
                    .into_iter()
                    .try_for_each(|(name, value)| device.set_gain_element(Rx, 0, name, value))
                    .map_err(|e| e.to_string())
            }
            Radio::Soapy { device, .. } => {
                let result = match gain {
                    Some(db) => device.set_gain_mode(Rx, 0, false).and_then(|_| device.set_gain(Rx, 0, db)),
                    None => device.set_gain_mode(Rx, 0, true),
                };
                result.map_err(|e| e.to_string())
            }
            Radio::SdrPlay(r) => r.set_gain(gain).map_err(|e| e.to_string()),
            Radio::Iio(r) => r.set_gain(gain),
            Radio::File { .. } => Ok(()),
        }
    }

    fn take_overflow(&mut self) -> bool {
        match self {
            Radio::Soapy { overflow, .. } | Radio::SdrPlay(RspRadio { overflow, .. }) => std::mem::take(overflow),
            Radio::Iio(r) => r.take_overflow(),
            Radio::File { .. } => false,
        }
    }

    /// Number of samples read; 0 on transient conditions such as overflow.
    fn read(&mut self, out: &mut [Complex<f32>]) -> Result<usize, String> {
        match self {
            Radio::Soapy { stream, overflow, .. } => match stream.read(&mut [out], 1_000_000) {
                Ok(n) => Ok(n),
                Err(e) if e.code == soapysdr::ErrorCode::Overflow => {
                    *overflow = true;
                    Ok(0)
                }
                Err(e) => Err(e.to_string()),
            },
            Radio::SdrPlay(r) => r.read(out),
            Radio::Iio(r) => r.read(out),
            Radio::File { reader, started, samples } => {
                reader.read(out).map_err(|e| e.to_string())?;
                *samples += out.len() as u64;
                // Hand the samples over at the rate they were recorded.
                let due = Duration::from_secs_f64(*samples as f64 / reader.sample_rate);
                thread::sleep(due.saturating_sub(started.elapsed()));
                Ok(out.len())
            }
        }
    }
}

/// Creates the two files of a SigMF recording.
fn create_recording(path: &Path, sample_rate: f64, rf_hz: f64, if_hz: f64) -> std::io::Result<sigmf::Writer<File>> {
    let description = format!("QO-100 DATV IQ recording, LNB output IF {:.6} MHz", if_hz / 1e6);
    sigmf::Writer::create(path, sample_rate, rf_hz, &description)
}

/// Closes the device and opens it again with all settings. Used when the device rejects
/// a setting while streaming: over USB/IP (WSL) the RTL-SDR stalls every control transfer
/// once streaming has started, but opening it with the new settings still works.
fn reopen(radio: Radio, device: &DeviceInfo, s: &Settings) -> Result<Radio, String> {
    drop(radio);
    Radio::open(device, s)
}

fn run(
    device: &DeviceInfo,
    mut s: Settings,
    commands: &Receiver<Command>,
    events: &Sender<Event>,
    notify: Arc<Notify>,
) -> Result<(), String> {
    let mut radio = Radio::open(device, &s)?;
    // The spectrum is computed on its own thread: at 12 MS/s it takes long enough for a network
    // receiver's queue to overflow if reading waits for it.
    let (to_spectrum, blocks) = mpsc::sync_channel::<(Block, Frame)>(2);
    let fft_size = s.fft_size;
    let frame_events = events.clone();
    let frame_notify = Arc::clone(&notify);
    thread::spawn(move || {
        let mut spectrum = Spectrum::new(fft_size);
        for (samples, mut frame) in blocks {
            frame.db = spectrum.compute(&samples);
            if frame_events.send(Event::Frame(frame)).is_err() {
                return;
            }
            frame_notify();
        }
    });
    let mut meter = RateMeter::new();
    let mut recording: Option<Recording> = None;
    let mut taps: Vec<IqTap> = Vec::new();

    loop {
        loop {
            match commands.try_recv() {
                Ok(Command::Tune(hz)) => {
                    s.if_hz = hz;
                    if radio.set_frequency(hz).is_err() {
                        radio = reopen(radio, device, &s)?;
                    }
                    // Recording metadata holds a single frequency; close the recording when the frequency changes.
                    recording = None;
                }
                Ok(Command::Gain(g)) => {
                    s.gain = g;
                    if radio.set_gain(g).is_err() {
                        radio = reopen(radio, device, &s)?;
                    }
                }
                Ok(Command::SampleRate(rate)) => {
                    s.sample_rate = rate;
                    recording = None;
                    if radio.set_sample_rate(rate).is_err() {
                        radio = reopen(radio, device, &s)?;
                    }
                    meter = RateMeter::new();
                }
                Ok(Command::StartRecording { path, rf_hz }) => {
                    recording = None;
                    match create_recording(&path, s.sample_rate, rf_hz, s.if_hz) {
                        Ok(writer) => recording = Some(Recording::start(path, writer, events.clone(), Arc::clone(&notify))),
                        Err(e) => {
                            let _ = events.send(Event::Error(SdrError::RecordingOpen(e.to_string())));
                        }
                    }
                }
                // What is still queued is written before the end is reported.
                Ok(Command::StopRecording) => recording = None,
                Ok(Command::IqTaps(t)) => taps = t,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }

        let blocks = (s.sample_rate / (s.fft_size as f64 * FRAMES_PER_SECOND)).max(1.0) as usize;
        let mut samples = vec![Complex::default(); blocks * s.fft_size];
        let mut filled = 0;
        while filled < samples.len() {
            filled += radio.read(&mut samples[filled..])?;
        }
        meter.add(samples.len(), s.sample_rate, || radio.take_overflow());

        // If a decoder cannot keep up its block is dropped; SDR reading never waits.
        let samples = Arc::new(samples);
        taps.retain(|(t, dropped)| match t.try_send(Arc::clone(&samples)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                dropped.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        });
        if recording.as_ref().is_some_and(|r| !r.write(&samples)) {
            recording = None;
        }

        let frame = Frame {
            if_hz: s.if_hz,
            sample_rate: s.sample_rate,
            db: Vec::new(),
            link: meter.link,
        };
        // If the spectrum is still busy with earlier blocks this one is not drawn.
        if let Err(TrySendError::Disconnected(_)) = to_spectrum.try_send((samples, frame)) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk that takes this long for each block.
    struct SlowDisk(Duration);

    impl Write for SlowDisk {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            thread::sleep(self.0);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Records up to `count` blocks; returns how many it took, how long handing them over lasted,
    /// the samples on the disk and whether the disk was found too slow.
    fn record(disk: Duration, count: usize) -> (usize, Duration, u64, bool) {
        let (events, received) = mpsc::channel();
        let recording = Recording::start(PathBuf::new(), sigmf::Writer::new(SlowDisk(disk)), events, Arc::new(|| ()));
        let block: Block = Arc::new(vec![Complex::default(); 10]);
        let start = Instant::now();
        let taken = (0..count).take_while(|_| recording.write(&block)).count();
        let duration = start.elapsed();
        drop(recording);
        let (mut written, mut cut) = (0, None);
        for event in received {
            match event {
                Event::Recording { samples, .. } => written = samples,
                Event::RecordingStopped { too_slow } => cut = Some(too_slow),
                _ => panic!("unexpected event"),
            }
        }
        (taken, duration, written, cut.expect("the end is reported"))
    }

    #[test]
    fn recording_never_waits_for_the_disk_and_writes_what_is_queued() {
        let (taken, duration, written, too_slow) = record(Duration::from_millis(20), 30);
        assert_eq!((taken, written, too_slow), (30, 300, false));
        // The disk needs 600 ms for them.
        assert!(duration < Duration::from_millis(300), "waited {duration:?}");
    }

    #[test]
    fn recording_ends_without_a_gap_when_the_disk_is_too_slow() {
        let (taken, _, written, too_slow) = record(Duration::from_millis(5), 10 * RECORDING_QUEUE);
        assert!(too_slow && taken >= RECORDING_QUEUE && taken < 10 * RECORDING_QUEUE);
        assert_eq!(written, taken as u64 * 10);
    }

    /// SigMF recording from a real SoapySDR device (for development):
    /// `QODA_CAPTURE="driver=hackrf" QODA_CAPTURE_OUT=path QODA_RATE=10e6 QODA_IF=745.25e6 QODA_RF=10495.25e6
    ///  QODA_GAINS="LNA=24,VGA=20,AMP=0" cargo test --bin qoda capture -- --ignored`
    #[test]
    #[ignore]
    fn capture_from_soapy_device() {
        let (Some(args), Some(out)) = (std::env::var_os("QODA_CAPTURE"), std::env::var_os("QODA_CAPTURE_OUT")) else {
            return;
        };
        let env = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let (rate, if_hz, rf_hz) = (env("QODA_RATE", 10e6), env("QODA_IF", 745.25e6), env("QODA_RF", 10495.25e6));
        let device = soapysdr::Device::new(args.to_str().unwrap()).unwrap();
        device.set_sample_rate(Rx, 0, rate).unwrap();
        device.set_frequency(Rx, 0, if_hz, ()).unwrap();
        for item in std::env::var("QODA_GAINS").unwrap_or_default().split(',').filter(|s| !s.is_empty()) {
            let (name, value) = item.split_once('=').unwrap();
            device.set_gain_element(Rx, 0, name, value.parse().unwrap()).unwrap();
        }
        let mut stream = device.rx_stream::<Complex<f32>>(&[0]).unwrap();
        stream.activate(None).unwrap();
        let mut buf = vec![Complex::default(); (rate * 3.0) as usize];
        let mut filled = 0;
        while filled < buf.len() {
            filled += stream.read(&mut [&mut buf[filled..]], 1_000_000).unwrap_or(0);
        }
        let rms = (buf.iter().map(|z| z.norm_sqr()).sum::<f32>() / buf.len() as f32).sqrt();
        let peak = buf.iter().map(|z| z.re.abs().max(z.im.abs())).fold(0.0, f32::max);
        println!("RMS {rms:.4}, tepe {peak:.4}");
        create_recording(Path::new(&out), rate, rf_hz, if_hz).unwrap().write(&buf).unwrap();
    }
}

#[cfg(test)]
mod listing_tests {
    /// Prints the kinds of connected devices: `cargo test --bin qoda listing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn print_device_kinds() {
        for d in super::list_devices() {
            println!("{:?} | {} | {}", d.kind, d.label, d.args);
        }
    }
}

#[cfg(test)]
mod radio_tests {
    use super::*;

    /// Recording along the path the UI uses (Radio + device-kind gain):
    /// `QODA_RADIO_OUT=path cargo test --bin qoda radio_path -- --ignored`
    /// QODA_RADIO_DEVICE=ip:192.168.1.47 picks a network receiver instead of the first device;
    /// QODA_RADIO_GAIN=20 sets the gain (dB), e.g. to weaken the signal for sensitivity tests;
    /// QODA_RADIO_RATE=4 the sample rate (MS/s).
    #[test]
    #[ignore]
    fn radio_path_capture() {
        let Some(out) = std::env::var_os("QODA_RADIO_OUT") else { return };
        let device = match std::env::var("QODA_RADIO_DEVICE") {
            Ok(uri) => DeviceInfo::network(&uri),
            Err(_) => list_devices().into_iter().next().expect("no device"),
        };
        let kind = device.kind;
        let rate = std::env::var("QODA_RADIO_RATE").ok().and_then(|v| v.parse().ok()).unwrap_or(kind.default_rate()) * 1e6;
        let gain = std::env::var("QODA_RADIO_GAIN").ok().and_then(|v| v.parse().ok()).unwrap_or(kind.default_gain());
        // Put the signal beside the centre (the UI's centring offset); QODA_RADIO_RF=10495.25 (MHz) sets the centre.
        let rf = match std::env::var("QODA_RADIO_RF").ok().and_then(|v| v.parse::<f64>().ok()) {
            Some(mhz) => mhz * 1e6,
            None => 10_491.53e6 + kind.center_offset_mhz(1.8) * 1e6,
        };
        let s = Settings { if_hz: rf - 9_750e6, sample_rate: rate, gain: Some(gain), fft_size: 2048 };
        let mut radio = Radio::open(&device, &s).unwrap();
        let mut buf = vec![Complex::default(); (rate * 3.0) as usize];
        let mut filled = 0;
        while filled < buf.len() {
            filled += radio.read(&mut buf[filled..]).unwrap();
        }
        let peak = buf.iter().map(|z| z.re.abs().max(z.im.abs())).fold(0.0, f32::max);
        println!("{kind:?} {} MS/s, gain {gain} dB, peak {peak:.3}", rate / 1e6);
        create_recording(Path::new(&out), rate, rf, s.if_hz).unwrap().write(&buf).unwrap();
    }
}
