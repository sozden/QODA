//! QODA main window: receiver settings on the left, video and spectrum in the middle,
//! signal quality and the station log on the right. This file holds the state and what
//! the controls do; the panels are drawn in the files under `app/`.

mod header;
mod mosaic;
mod sidebar;
mod signal;
mod spectrum;
mod video;

use eframe::egui::{self, Color32, ColorImage, RichText, Sense, TextureHandle, TextureOptions};

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use num_complex::Complex;

use mosaic::Mosaic;

use crate::decoder::{self, AudioControl, Decoder, TsRecorder};
use crate::i18n::{Lang, Strings, fill};
use crate::logo;
use qoda::monitor::{COMMAND_PORT, CommandListener, MonitorCommand, MonitorConfig, SpectrumSender, SpectrumView};
use crate::sdr::{self, Command, DeviceInfo, DeviceKind, Event, Frame, Link, SdrError, Settings};
use crate::settings::{self, UserSettings};
use crate::stations::{self, Station, StationLog};
use qoda::detect::{self, Detection};
use qoda::dvbs2::receiver::{ReceiverConfig, ReceiverStats};
use qoda::iio::{self, Found};
use qoda::sigmf::LoopReader;
use qoda::tuning;
use qoda::ui::{Design, apply_design, dot, strong, theme};

/// 3 kHz per bin at 12 MS/s, so that a bare carrier is not taken for a 33 kS/s broadcast.
const FFT_SIZE: usize = 4096;
const WATERFALL_ROWS: usize = 300;
/// Exponential averaging factor of the spectrum line.
const SMOOTHING: f32 = 0.35;
/// Folder recordings are written to (relative to the working directory).
const RECORDINGS_DIR: &str = "recordings";
const ROLLOFFS: [f32; 3] = [0.35, 0.25, 0.20];
/// Pixel size of the header logo texture (a multiple of the drawn size for high DPI).
const LOGO_PIXELS: usize = 128;
/// Quiet time before the decoder restarts after the frequency changes while watching.
const RESTART_DELAY: Duration = Duration::from_millis(500);
/// The signals strip is refreshed once every this many spectrum frames.
const SCAN_EVERY_FRAMES: u32 = 12;
/// Centre of the QO-100 wideband transponder (10491–10499.5 MHz).
const WIDEBAND_CENTER_MHZ: f64 = 10495.25;
/// Lowest sample rate needed for the wideband view (MS/s).
const WIDEBAND_MIN_RATE: f64 = 10.0;
/// Automatic frequency correction: the decoder must have run this long before its carrier
/// offset is trusted, and the offset must exceed the larger of the two limits.
const AFC_SETTLE: Duration = Duration::from_secs(3);
const AFC_MIN_HZ: f64 = 1_000.0;
/// Share of the symbol rate.
const AFC_FRACTION: f64 = 0.015;
/// Watching from the wideband view: sample rate at least this many times the signal's bandwidth...
const WATCH_RATE_MARGIN: f64 = 2.0;
/// ...and at least this (MS/s).
const WATCH_MIN_RATE: f64 = 2.4;
/// The QO-100 beacon: 10491.5 MHz, 1500 kS/s. Other signals must stay weaker than it.
const BEACON_MHZ: f64 = 10491.5;
const BEACON_SYMBOL_RATES: std::ops::RangeInclusive<f32> = 1300.0..=1700.0;
/// SNR history: a point every this long...
const HISTORY_STEP: Duration = Duration::from_millis(500);
/// ...and this many points (two minutes).
const HISTORY_POINTS: usize = 240;
/// Frames whose symbols are shown together in the constellation.
const CONSTELLATION_FRAMES: usize = 4;
/// How often the decoded station is written to the station log.
const LOG_EVERY: Duration = Duration::from_secs(5);

/// Status bar message; shown in the selected language.
enum Status {
    NoDevice,
    DevicesFound(usize),
    /// Until the first samples arrive from this receiver.
    Connecting(String),
    Opened(String),
    Stopped,
    Saved(PathBuf),
    /// The disk was too slow; the recording holds what was received until then.
    SavedInPart(PathBuf),
    /// Receivers are being looked for.
    Searching,
    Error(SdrError),
    /// No receiver answers at this address, and no other one was found.
    NoAnswer(String),
    NoSignal(f64),
}

/// What to do right after the start; from the command line.
#[derive(Default)]
pub struct Launch {
    /// SigMF recording to play.
    pub play: Option<PathBuf>,
    pub start: bool,
    /// Watch the broadcast at this frequency (MHz).
    pub watch: Option<f64>,
    /// Show all broadcasts at once.
    pub all: bool,
}

/// A signal found in the visible band.
#[derive(Clone)]
struct Signal {
    mhz: f64,
    symbol_rate_ks: f32,
    rolloff: f32,
    /// Height above the noise floor (dB).
    level_db: f32,
    /// False if the band received shows no noise next to the signal to compare it with.
    level_known: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum PanelTab {
    Signal,
    Stations,
}

/// What is remembered of a receiver.
#[derive(Clone)]
struct ReceiverSettings {
    device: Option<String>,
    kind: Option<DeviceKind>,
    sample_rate_ms: f64,
    gain_db: f64,
    auto_gain: bool,
    center_mhz: f64,
    selected_mhz: f64,
    symbol_rate_ks: f32,
    rolloff: f32,
}

pub struct QodaApp {
    lang: Lang,
    design: Design,
    devices: Vec<DeviceInfo>,
    device_index: usize,
    /// libiio URIs of added network receivers (saved).
    network_devices: Vec<String>,
    /// Receivers found on USB and the network in this session.
    found_devices: Vec<DeviceInfo>,
    /// The running search for receivers.
    finder: Option<Receiver<Result<Vec<Found>, String>>>,
    /// Text in the add-network-receiver box.
    network_input: String,
    handle: Option<sdr::Handle>,
    status: Status,

    lo_mhz: f64,
    /// LO to return to after it was set to zero.
    saved_lo_mhz: f64,
    /// Volume and automatic level, shared with the audio thread.
    audio_control: Arc<AudioControl>,
    /// RF centre frequency the receiver is tuned to.
    center_mhz: f64,
    /// RF frequency of the signal selected on the spectrum.
    selected_mhz: f64,
    symbol_rate_ks: f32,
    rolloff: f32,
    sample_rate_ms: f64,
    auto_gain: bool,
    gain_db: f64,
    /// Send TS and telemetry over UDP while watching; the address comes from the settings file.
    monitor: bool,
    monitor_host: String,
    monitor_ts_port: u16,
    monitor_telemetry_port: u16,
    /// Spectrum to the monitor output; exists while `monitor` is on.
    spectrum_out: Option<SpectrumSender>,
    /// Commands from the external monitor; exists while `monitor` is on.
    commands_in: Option<CommandListener>,

    detection: Option<Detection>,
    /// Live DVB-S2 decoder (while watching).
    decoder: Option<Decoder>,
    video_tex: Option<TextureHandle>,
    video_seq: u64,
    /// The other broadcasts, when all are shown at once.
    mosaic: Mosaic,
    /// Device kind the settings were last fitted to.
    fitted_kind: Option<DeviceKind>,
    /// Path of the running recording and the number of samples written.
    recording: Option<(PathBuf, u64)>,
    /// SigMF recordings in the recordings folder, newest first.
    recordings: Vec<PathBuf>,
    /// Writes the watched broadcast to a .ts file.
    ts_recorder: Arc<TsRecorder>,
    /// Stations received, kept between sessions.
    stations: StationLog,
    /// Stations decoded in this session: (RF MHz, symbol rate kS/s, name).
    session_names: Vec<(f64, f32, String)>,
    last_logged: Option<Instant>,
    /// SNR of the watched broadcast over time (dB); None while there was no lock.
    snr_history: VecDeque<Option<f32>>,
    /// Frequency (MHz) and symbol rate (kS/s) of the broadcast the history belongs to.
    watched: Option<(f64, f32)>,
    watched_rolloff: f32,
    last_history: Instant,
    /// Symbols of the last frames, and the frame count they were taken at.
    constellation: VecDeque<Vec<Complex<f32>>>,
    constellation_frame: u64,
    tab: PanelTab,
    launch: Launch,
    /// Broadcast to watch once the spectrum has settled after the launch.
    launch_watch: Option<(f64, Instant)>,

    last_frame: Option<Frame>,
    smoothed: Vec<f32>,
    /// Displayed dB range (low, high); tracked automatically.
    range: (f32, f32),
    /// Levels of the waterfall (0 to 255), newest row first, and their colours in the design used.
    waterfall_levels: Vec<u8>,
    waterfall: ColorImage,
    waterfall_tex: Option<TextureHandle>,
    logo_tex: TextureHandle,
    /// Frequency changed while watching; the decoder restarts RESTART_DELAY after this moment.
    pending_restart: Option<Instant>,
    /// When the decoder was last started (for the automatic frequency correction).
    watch_started: Instant,
    signals: Vec<Signal>,
    frames_since_scan: u32,
    /// Scans for signals so far.
    scans: u64,
    /// Sample rate (MS/s) and centre (MHz) before the wideband view, to return to.
    before_wideband: Option<(f64, f64)>,
    /// Address that did not answer when the receiver was started; it is looked for in the network.
    unanswered: Option<String>,
    /// Settings of the receiver, kept while a recording is played.
    before_playback: Option<ReceiverSettings>,
    /// The video fills the whole screen.
    fullscreen: bool,
    /// When the mouse last moved in full screen; the controls hide a little later.
    mouse_moved: Instant,
}

impl QodaApp {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: Launch) -> Self {
        let logo_image = ColorImage::from_rgba_unmultiplied([LOGO_PIXELS, LOGO_PIXELS], &logo::rgba(LOGO_PIXELS));
        let logo_tex = cc.egui_ctx.load_texture("logo", logo_image, TextureOptions::LINEAR);
        let user = UserSettings::load();
        apply_design(&cc.egui_ctx, user.design);
        let devices = all_devices(&user.network_devices, &[]);
        let position = |wanted: &dyn Fn(&DeviceInfo) -> bool| devices.iter().position(wanted);
        // The device used last, or an RTL-SDR, or the first one.
        let device_index = position(&|d| Some(&d.args) == user.device.as_ref())
            .or_else(|| position(&|d| d.args.contains("driver=rtlsdr")))
            .unwrap_or(0);
        let same_device = devices.get(device_index).is_some_and(|d| Some(&d.args) == user.device.as_ref());
        let status = if devices.is_empty() { Status::NoDevice } else { Status::DevicesFound(devices.len()) };
        let mut app = Self {
            lang: user.lang,
            design: user.design,
            devices,
            device_index,
            network_devices: user.network_devices.clone(),
            found_devices: Vec::new(),
            finder: None,
            network_input: String::new(),
            handle: None,
            status,
            lo_mhz: user.lnb_lo_mhz,
            saved_lo_mhz: user.saved_lo_mhz,
            audio_control: Arc::new(AudioControl::new(user.volume, user.auto_level, user.muted)),
            center_mhz: user.center_mhz,
            selected_mhz: user.selected_mhz,
            symbol_rate_ks: user.symbol_rate_ks,
            rolloff: user.rolloff,
            sample_rate_ms: user.sample_rate_ms,
            auto_gain: user.gain_db.is_none(),
            gain_db: user.gain_db.unwrap_or(30.0),
            monitor: user.monitor,
            monitor_host: user.monitor_host.clone(),
            monitor_ts_port: user.monitor_ts_port,
            monitor_telemetry_port: user.monitor_telemetry_port,
            spectrum_out: None,
            commands_in: None,
            detection: None,
            decoder: None,
            video_tex: None,
            video_seq: 0,
            mosaic: Mosaic::new(),
            recording: None,
            recordings: Vec::new(),
            ts_recorder: Arc::default(),
            stations: StationLog::load(settings::folder().map(|f| f.join("stations.csv"))),
            session_names: Vec::new(),
            last_logged: None,
            snr_history: VecDeque::new(),
            watched: None,
            watched_rolloff: 0.2,
            last_history: Instant::now(),
            constellation: VecDeque::new(),
            constellation_frame: 0,
            tab: PanelTab::Signal,
            launch,
            launch_watch: None,
            fitted_kind: None,
            last_frame: None,
            smoothed: Vec::new(),
            range: (-100.0, -40.0),
            waterfall_levels: vec![0; FFT_SIZE * WATERFALL_ROWS],
            waterfall: ColorImage::new([FFT_SIZE, WATERFALL_ROWS], vec![user.design.theme().waterfall_colors()[0]; FFT_SIZE * WATERFALL_ROWS]),
            waterfall_tex: None,
            logo_tex,
            pending_restart: None,
            watch_started: Instant::now(),
            signals: Vec::new(),
            frames_since_scan: 0,
            scans: 0,
            before_wideband: None,
            unanswered: None,
            before_playback: None,
            fullscreen: false,
            mouse_moved: Instant::now(),
        };
        if same_device {
            // Keep the rate and gain used with this device last time.
            app.fitted_kind = Some(app.device_kind());
        }
        app.fit_to_device();
        app.list_recordings();
        // A Pluto plugged in over USB shows up by itself; the network is searched only when asked.
        app.find_devices(&cc.egui_ctx, false);
        app
    }

    fn t(&self) -> &'static Strings {
        self.lang.strings()
    }

    /// Settings of the receiver, also while a recording is played.
    fn receiver_settings(&self) -> ReceiverSettings {
        let current = || ReceiverSettings {
            device: self.devices.get(self.device_index).filter(|d| d.kind != DeviceKind::File).map(|d| d.args.clone()),
            kind: self.fitted_kind,
            sample_rate_ms: self.sample_rate_ms,
            gain_db: self.gain_db,
            auto_gain: self.auto_gain,
            center_mhz: self.center_mhz,
            selected_mhz: self.selected_mhz,
            symbol_rate_ks: self.symbol_rate_ks,
            rolloff: self.rolloff,
        };
        self.before_playback.clone().unwrap_or_else(current)
    }

    fn save_settings(&self) {
        let receiver = self.receiver_settings();
        UserSettings {
            lang: self.lang,
            design: self.design,
            lnb_lo_mhz: self.lo_mhz,
            saved_lo_mhz: self.saved_lo_mhz,
            volume: self.audio_control.volume(),
            auto_level: self.audio_control.auto_level(),
            muted: self.audio_control.muted(),
            device: receiver.device,
            sample_rate_ms: receiver.sample_rate_ms,
            gain_db: (!receiver.auto_gain).then_some(receiver.gain_db),
            center_mhz: receiver.center_mhz,
            selected_mhz: receiver.selected_mhz,
            symbol_rate_ks: receiver.symbol_rate_ks,
            rolloff: receiver.rolloff,
            network_devices: self.network_devices.clone(),
            monitor: self.monitor,
            monitor_host: self.monitor_host.clone(),
            monitor_ts_port: self.monitor_ts_port,
            monitor_telemetry_port: self.monitor_telemetry_port,
        }
        .save();
    }

    fn status_text(&self) -> String {
        let t = self.t();
        match &self.status {
            Status::NoDevice => t.status_no_device.to_string(),
            Status::DevicesFound(n) => fill(t.status_devices, &[n]),
            Status::Connecting(label) => fill(t.status_connecting, &[label]),
            Status::Opened(label) => fill(t.status_opened, &[label]),
            Status::Stopped => t.status_stopped.to_string(),
            Status::Searching => t.status_searching.to_string(),
            Status::Saved(path) => fill(t.status_saved, &[&path.display()]),
            Status::SavedInPart(path) => fill(t.status_saved_in_part, &[&path.display()]),
            Status::Error(SdrError::Device(e)) => fill(t.status_error, &[e]),
            Status::Error(SdrError::RecordingOpen(e)) => fill(t.status_recording_open, &[e]),
            Status::Error(SdrError::RecordingWrite(e)) => fill(t.status_recording_write, &[e]),
            Status::NoAnswer(address) => fill(t.status_no_answer, &[address]),
            Status::NoSignal(mhz) => fill(t.status_no_signal, &[&format!("{mhz:.3}")]),
        }
    }

    fn device_kind(&self) -> DeviceKind {
        self.devices.get(self.device_index).map_or(DeviceKind::Soapy, |d| d.kind)
    }

    /// Fits the sample rate and gain to the selected device's limits; if the device
    /// kind changed, switches to that kind's default rate and gain.
    fn fit_to_device(&mut self) {
        let kind = self.device_kind();
        if kind == DeviceKind::File {
            // A recording fixes the rate and, if it says so, the frequency.
            if let Ok(r) = LoopReader::open(Path::new(&self.devices[self.device_index].args)) {
                self.sample_rate_ms = r.sample_rate / 1e6;
                if r.frequency > 0.0 {
                    self.center_mhz = r.frequency / 1e6;
                }
            }
            self.fitted_kind = Some(kind);
            return;
        }
        // Back from a recording: the receiver goes on where it was.
        if let Some(r) = self.before_playback.take() {
            self.fitted_kind = r.kind;
            self.sample_rate_ms = r.sample_rate_ms;
            self.gain_db = r.gain_db;
            self.auto_gain = r.auto_gain;
            self.center_mhz = r.center_mhz;
            self.selected_mhz = r.selected_mhz;
            self.symbol_rate_ks = r.symbol_rate_ks;
            self.rolloff = r.rolloff;
        }
        let changed = self.fitted_kind != Some(kind);
        self.fitted_kind = Some(kind);
        if changed || !kind.sample_rates().contains(&self.sample_rate_ms) {
            self.sample_rate_ms = kind.default_rate();
        }
        let (lo, hi) = kind.gain_range();
        self.gain_db = if changed { kind.default_gain() } else { self.gain_db.clamp(lo, hi) };
        if !kind.supports_auto_gain() {
            self.auto_gain = false;
        }
    }

    /// Tunes the receiver to show the signal at `mhz`; on receivers with a strong
    /// DC spike the signal is kept slightly off centre.
    fn center_on(&mut self, mhz: f64) {
        let offset = self.device_kind().center_offset_mhz(self.occupied_khz() as f64 / 1000.0);
        self.retune(((mhz + offset) * 1000.0).round() / 1000.0);
    }

    /// Shows the whole wideband transponder: switches to the device's highest rate
    /// and tunes to the middle of the transponder.
    fn wideband_view(&mut self) {
        let Some(&rate) = self.device_kind().sample_rates().last() else { return };
        if rate < WIDEBAND_MIN_RATE {
            return;
        }
        self.before_wideband = Some((self.sample_rate_ms, self.center_mhz));
        // The retune restarts the decoder once, with the new rate and centre together.
        self.send_sample_rate(rate);
        self.retune(WIDEBAND_CENTER_MHZ);
    }

    /// The lowest rate that still holds the whole transponder, when the link loses samples at a higher one.
    fn lower_wideband_rate(&self) -> Option<f64> {
        let rate = self.device_kind().sample_rates().iter().copied().find(|&r| r >= WIDEBAND_MIN_RATE)?;
        (rate < self.sample_rate_ms && self.link().is_some_and(|l| !l.is_good())).then_some(rate)
    }

    /// Returns to the sample rate and centre used before the wideband view. If the selected
    /// broadcast (perhaps picked in the wideband view) would fall outside that narrower band,
    /// centres on it instead, so watching goes on.
    fn leave_wideband(&mut self) {
        let Some((rate, center)) = self.before_wideband.take() else { return };
        self.send_sample_rate(rate);
        let edge = rate / 2.0 - self.occupied_khz() as f64 / 2000.0;
        if (self.selected_mhz - center).abs() > edge * 0.9 {
            self.center_on(self.selected_mhz);
        } else {
            self.retune(center);
        }
    }

    fn send_sample_rate(&mut self, rate: f64) {
        if self.sample_rate_ms != rate {
            self.sample_rate_ms = rate;
            self.send(Command::SampleRate(rate * 1e6));
        }
    }

    fn set_sample_rate(&mut self, ctx: &egui::Context, rate: f64) {
        if self.sample_rate_ms != rate {
            self.send_sample_rate(rate);
            if self.decoder.is_some() {
                self.start_watch(ctx);
            }
        }
    }

    fn add_network_device(&mut self) {
        let address = self.network_input.trim().to_string();
        if address.is_empty() {
            return;
        }
        let info = DeviceInfo::network(&address);
        if !self.network_devices.contains(&info.args) {
            self.network_devices.push(info.args.clone());
            self.save_settings();
        }
        self.list_devices();
        self.select_device(&info.args);
        self.network_input.clear();
    }

    /// Keeps the network address of a receiver that works for the next time.
    fn remember_address(&mut self) {
        let Some(dev) = self.devices.get(self.device_index) else { return };
        if dev.kind == DeviceKind::Iio && dev.args.starts_with("ip:") && !self.network_devices.contains(&dev.args) {
            self.network_devices.push(dev.args.clone());
            self.save_settings();
        }
    }

    fn select_device(&mut self, args: &str) {
        if let Some(i) = self.devices.iter().position(|d| d.args == args) {
            self.device_index = i;
            self.fit_to_device();
        }
    }

    /// Reads the device list again, keeping the selection if it is still there.
    fn list_devices(&mut self) {
        let selected = self.devices.get(self.device_index).map(|d| d.args.clone());
        self.devices = all_devices(&self.network_devices, &self.found_devices);
        self.device_index = self.devices.iter().position(|d| Some(&d.args) == selected.as_ref()).unwrap_or(0);
        self.fit_to_device();
    }

    /// Looks for Pluto and LibreSDR receivers in the background: on USB, and with `network` also
    /// on the local network.
    fn find_devices(&mut self, ctx: &egui::Context, network: bool) {
        if self.finder.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(iio::discover(network));
            ctx.request_repaint();
        });
        self.finder = Some(rx);
        if network {
            self.status = Status::Searching;
        }
    }

    fn poll_finder(&mut self, ctx: &egui::Context) {
        // The search at the start may still be running; this one follows it.
        if self.unanswered.is_some() && self.handle.is_none() && !matches!(self.status, Status::Searching) {
            self.find_devices(ctx, true);
        }
        let Some(result) = self.finder.as_ref().and_then(|f| f.try_recv().ok()) else { return };
        self.finder = None;
        let asked = matches!(self.status, Status::Searching);
        // Without libiio there is nothing to list; the other receivers still work.
        let found = result.unwrap_or_default();
        self.found_devices = found
            .into_iter()
            .map(|f| DeviceInfo { label: format!("{} ({})", short_model(&f.model), f.uri), args: f.uri, kind: DeviceKind::Iio })
            .collect();
        if self.handle.is_some() {
            return;
        }
        let had_none = self.devices.is_empty();
        self.list_devices();
        let selected_found = self.found_devices.iter().any(|f| Some(&f.args) == self.devices.get(self.device_index).map(|d| &d.args));
        // A saved address that no longer answers (the router gave the receiver a new one) gives
        // way to the receiver just found.
        let stale = self.device_kind() == DeviceKind::Iio && !selected_found;
        if let Some(address) = self.unanswered.take_if(|_| asked) {
            // Goes on with the receiver only if there is no doubt which one it is.
            if let ([only], true) = (self.found_devices.as_slice(), stale) {
                let args = only.args.clone();
                self.select_device(&args);
                self.start(ctx);
                return;
            }
            if self.found_devices.is_empty() {
                self.status = Status::NoAnswer(address);
                return;
            }
        }
        if let (true, Some(first)) = (had_none || (asked && stale), self.found_devices.first().map(|d| d.args.clone())) {
            self.select_device(&first);
        }
        if asked || had_none {
            self.status = if self.devices.is_empty() { Status::NoDevice } else { Status::DevicesFound(self.devices.len()) };
        }
        ctx.request_repaint();
    }

    /// Plays a SigMF recording as if it were being received.
    fn play_recording(&mut self, ctx: &egui::Context, path: &Path) {
        if let Err(e) = LoopReader::open(path) {
            self.status = Status::Error(SdrError::Device(format!("{}: {e}", path.display())));
            return;
        }
        self.stop();
        self.before_playback = Some(self.receiver_settings());
        self.devices.retain(|d| d.kind != DeviceKind::File);
        self.devices.push(DeviceInfo::recording(path));
        self.device_index = self.devices.len() - 1;
        self.before_wideband = None;
        self.start(ctx);
        if (self.selected_mhz - self.center_mhz).abs() > self.sample_rate_ms / 2.0 {
            self.selected_mhz = self.center_mhz;
        }
    }

    fn list_recordings(&mut self) {
        let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(RECORDINGS_DIR)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "sigmf-meta"))
            .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        self.recordings = found.into_iter().map(|(_, p)| p).collect();
    }

    /// Carries out what the command line asked for.
    fn run_launch(&mut self, ctx: &egui::Context) {
        let launch = std::mem::take(&mut self.launch);
        if let Some(path) = &launch.play {
            self.play_recording(ctx, path);
        } else if launch.start || launch.watch.is_some() || launch.all {
            self.start(ctx);
        }
        if launch.all {
            self.toggle_mosaic();
        }
        if let Some(mhz) = launch.watch {
            self.selected_mhz = mhz;
            if (mhz - self.center_mhz).abs() > self.sample_rate_ms * 0.42 {
                self.center_on(mhz);
            }
            self.launch_watch = Some((mhz, Instant::now()));
        }
        // The spectrum needs a moment to average before signals are measured on it.
        if let Some((mhz, since)) = self.launch_watch {
            if self.last_frame.is_some() && since.elapsed() > Duration::from_secs(2) {
                self.launch_watch = None;
                self.auto_detect(mhz);
                if self.detection.is_some() {
                    self.watch(ctx);
                }
            }
        }
    }

    fn if_hz(&self) -> f64 {
        tuning::intermediate_frequency(self.center_mhz * 1e6, self.lo_mhz * 1e6)
    }

    fn gain(&self) -> Option<f64> {
        (!self.auto_gain).then_some(self.gain_db)
    }

    fn send(&self, cmd: Command) {
        if let Some(h) = &self.handle {
            let _ = h.commands.send(cmd);
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.fit_to_device();
        let Some(dev) = self.devices.get(self.device_index) else {
            return;
        };
        let settings = Settings {
            if_hz: self.if_hz(),
            sample_rate: self.sample_rate_ms * 1e6,
            gain: self.gain(),
            fft_size: FFT_SIZE,
        };
        let ctx = ctx.clone();
        self.handle = Some(sdr::spawn(dev.clone(), settings, move || ctx.request_repaint()));
        self.status = Status::Connecting(dev.label.clone());
        self.unanswered = None;
    }

    fn stop(&mut self) {
        self.mosaic.clear();
        self.stop_watch();
        self.stop_ts_recording();
        self.handle = None;
        self.recording = None;
        self.last_frame = None;
        self.signals.clear();
        self.status = Status::Stopped;
    }

    fn retune(&mut self, center_mhz: f64) {
        // A recording stays where it was made; only the LO may change.
        if self.device_kind() != DeviceKind::File {
            self.center_mhz = center_mhz;
        }
        self.send(Command::Tune(self.if_hz()));
        self.schedule_restart();
    }

    /// While watching, marks the decoder to restart with the new settings once they settle.
    fn schedule_restart(&mut self) {
        if self.decoder.is_some() {
            self.pending_restart = Some(Instant::now());
        }
    }

    /// The selected signal changed: recentre the receiver if it left the visible band.
    fn selection_changed(&mut self) {
        let (center, span) = self.frame_span();
        if (self.selected_mhz - center).abs() > span * 0.42 {
            self.center_on(self.selected_mhz);
        } else {
            self.schedule_restart();
        }
    }

    /// Selects a signal from the signals strip or from automatic detection.
    fn select_signal(&mut self, mhz: f64, symbol_rate_ks: f32, rolloff: f32) {
        self.selected_mhz = mhz;
        self.symbol_rate_ks = symbol_rate_ks;
        self.rolloff = rolloff;
        self.selection_changed();
    }

    /// The Watch button. If the link does not carry the wideband view's top rate without losing
    /// samples (which breaks the lock every second or so), watching from it first narrows to the
    /// lowest rate that holds the signal, centred on it.
    fn watch(&mut self, ctx: &egui::Context) {
        let link_good = self.link().is_some_and(|l| l.is_good());
        if self.before_wideband.is_some() && !link_good {
            self.narrow_to_selection();
        }
        self.start_watch(ctx);
    }

    /// Lowest sample rate that holds the selected signal (MS/s), if it is lower than the current one.
    fn narrower_rate(&self) -> Option<f64> {
        let needed = (self.occupied_khz() as f64 / 1000.0 * WATCH_RATE_MARGIN).max(WATCH_MIN_RATE);
        self.device_kind().sample_rates().iter().copied().find(|&r| r >= needed && r < self.sample_rate_ms)
    }

    /// Lowers the sample rate to what the selected signal needs and centres on it.
    fn narrow_to_selection(&mut self) {
        self.before_wideband = None;
        if let Some(rate) = self.narrower_rate() {
            self.send_sample_rate(rate);
            self.center_on(self.selected_mhz);
        }
    }

    /// How well the samples arrive, once measured. A recording has no link.
    fn link(&self) -> Option<Link> {
        self.last_frame.as_ref()?.link.filter(|_| self.device_kind() != DeviceKind::File)
    }

    /// Starts decoding the selected signal live and showing its video.
    fn start_watch(&mut self, ctx: &egui::Context) {
        // Among all broadcasts shown the selected one may already be decoded.
        if self.mosaic.on && self.adopt_tile() {
            return;
        }
        self.stop_watch();
        if self.handle.is_none() {
            return;
        }
        // The history goes on when the decoder restarts on the same broadcast, e.g. to follow its frequency.
        if !self.watched.is_some_and(|(mhz, rs)| rs == self.symbol_rate_ks && same_signal(mhz, rs, self.selected_mhz)) {
            self.snr_history.clear();
        }
        self.watched = Some((self.selected_mhz, self.symbol_rate_ks));
        self.watched_rolloff = self.rolloff;
        // A signal is there after all; the message about none is out of date.
        if let (Status::NoSignal(_), Some(dev)) = (&self.status, self.devices.get(self.device_index)) {
            self.status = Status::Opened(dev.label.clone());
        }
        // If the signal sits on the receiver's DC spike, shift the receiver aside first.
        let half = self.occupied_khz() as f64 / 2000.0;
        let offset = self.device_kind().center_offset_mhz(half * 2.0);
        if offset > 0.0 && (self.selected_mhz - self.center_mhz).abs() < half + 0.1 {
            self.center_mhz = ((self.selected_mhz + offset) * 1000.0).round() / 1000.0;
            self.send(Command::Tune(self.if_hz()));
        }
        self.decoder = Some(self.spawn_decoder(ctx, self.selected_mhz, self.symbol_rate_ks, self.rolloff, true));
        self.update_taps();
        self.video_seq = 0;
        self.watch_started = Instant::now();
        self.constellation_frame = 0;
        self.tab = PanelTab::Signal;
    }

    /// Starts a decoder: the `main` one of the watched broadcast, or a silent one beside it.
    fn spawn_decoder(&self, ctx: &egui::Context, mhz: f64, symbol_rate_ks: f32, rolloff: f32, main: bool) -> Decoder {
        let cfg = ReceiverConfig {
            sample_rate: self.sample_rate_ms * 1e6,
            offset_hz: (mhz - self.center_mhz) * 1e6,
            symbol_rate: symbol_rate_ks as f64 * 1e3,
            rolloff: rolloff as f64,
        };
        let monitor = if main { self.monitor_config() } else { None };
        let ctx = ctx.clone();
        decoder::spawn(cfg, main, Arc::clone(&self.audio_control), monitor, Arc::clone(&self.ts_recorder), move || {
            ctx.request_repaint()
        })
    }

    /// Monitor output of the watched broadcast, if it is on.
    fn monitor_config(&self) -> Option<MonitorConfig> {
        self.monitor.then(|| MonitorConfig {
            host: self.monitor_host.clone(),
            ts_port: self.monitor_ts_port,
            telemetry_port: self.monitor_telemetry_port,
            frequency_mhz: self.selected_mhz,
            symbol_rate_ks: self.symbol_rate_ks as f64,
        })
    }

    /// Tells the receiver which decoders the samples go to.
    fn update_taps(&self) {
        let decoders = self.decoder.iter().chain(self.mosaic.tiles.iter().map(|t| &t.decoder));
        self.send(Command::IqTaps(decoders.map(|d| (d.iq.clone(), d.dropped.clone())).collect()));
    }

    /// Automatic frequency correction: once locked, if the decoder measures the carrier well off
    /// the selected frequency, moves the selection onto it and restarts. The matched filter is
    /// centred on the selection, and a weak signal ~10 kHz off at 125 kS/s already loses frames;
    /// the spectrum's centre can be that far off on a distorted signal.
    fn auto_frequency_correction(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.decoder else { return };
        if self.pending_restart.is_some() || self.watch_started.elapsed() < AFC_SETTLE {
            return;
        }
        let error = frequency_error(&d.status.lock().unwrap().stats, self.symbol_rate_ks);
        if let Some(error) = error {
            self.selected_mhz += error;
            self.start_watch(ctx);
        }
    }

    fn stop_watch(&mut self) {
        if self.decoder.take().is_some() {
            self.update_taps();
        }
        self.pending_restart = None;
        self.video_tex = None;
        self.constellation.clear();
    }

    /// The user stops watching, as opposed to a restart with new settings.
    fn end_watch(&mut self) {
        self.mosaic.clear();
        self.stop_watch();
        self.update_taps();
        self.stop_ts_recording();
        self.snr_history.clear();
    }

    /// Follows the decoder for the history, the constellation and the station log.
    fn poll_decoder(&mut self) {
        let Some(d) = &self.decoder else { return };
        let mut s = d.status.lock().unwrap().stats.clone();
        if self.last_history.elapsed() >= HISTORY_STEP {
            self.last_history = Instant::now();
            self.snr_history.push_back(s.locked.then_some(s.snr_db));
            if self.snr_history.len() > HISTORY_POINTS {
                self.snr_history.pop_front();
            }
        }
        let frame = s.frames_ok + s.frames_failed;
        if s.locked && frame != self.constellation_frame && !s.constellation.is_empty() {
            self.constellation_frame = frame;
            self.constellation.push_back(std::mem::take(&mut s.constellation));
            if self.constellation.len() > CONSTELLATION_FRAMES {
                self.constellation.pop_front();
            }
        }
        // What the decoders work on, not what is selected.
        let due = self.last_logged.is_none_or(|t| t.elapsed() >= LOG_EVERY);
        let news = |mhz: f64, s: &ReceiverStats| {
            lock_state(s) == LockState::Decoding && s.service.name.is_some() && (due || self.station_at(mhz).is_none())
        };
        let mut heard: Vec<(f64, f32, ReceiverStats)> = Vec::new();
        for t in &self.mosaic.tiles {
            if let Some(s) = t.read(|s| news(t.mhz, s).then(|| s.clone())) {
                heard.push((t.mhz, t.symbol_rate_ks, s));
            }
        }
        if let (None, Some((mhz, symbol_rate_ks))) = (self.pending_restart, self.watched) {
            if news(mhz, &s) {
                heard.push((mhz, symbol_rate_ks, s));
            }
        }
        if due && !heard.is_empty() {
            self.last_logged = Some(Instant::now());
        }
        for (mhz, symbol_rate_ks, s) in heard {
            self.log_station(mhz, symbol_rate_ks, s);
        }
    }

    /// Notes the name of a decoded broadcast and writes it to the station log.
    fn log_station(&mut self, mhz: f64, symbol_rate_ks: f32, s: ReceiverStats) {
        let Some(call) = s.service.name else { return };
        self.session_names.retain(|(at, rs, name)| *name != call && !same_signal(*at, *rs, mhz));
        self.session_names.push((mhz, symbol_rate_ks, call.clone()));
        // The log holds what was received; a recording has its own date.
        if self.device_kind() == DeviceKind::File {
            return;
        }
        let now = stations::utc_minute();
        self.stations.seen(Station {
            call,
            provider: s.service.provider.unwrap_or_default(),
            frequency_mhz: mhz,
            symbol_rate_ks,
            mode: s.pls.and_then(|p| p.modulation_and_rate()).map_or(String::new(), |(m, (n, d))| format!("{} {n}/{d}", m.name())),
            best_snr_db: s.snr_db,
            first_seen: now.clone(),
            last_seen: now,
        });
    }

    /// Name of the station decoded at this frequency earlier in this session.
    fn station_at(&self, mhz: f64) -> Option<&str> {
        self.session_names.iter().find(|(f, rs, _)| same_signal(*f, *rs, mhz)).map(|(_, _, name)| name.as_str())
    }

    /// Level of the QO-100 beacon above the noise if it is in the visible band (dB).
    fn beacon_level(&self) -> Option<f32> {
        self.signals.iter().find(|s| is_beacon(s) && s.level_known).map(|s| s.level_db)
    }

    fn toggle_mute(&mut self) {
        self.audio_control.set_muted(!self.audio_control.muted());
        self.save_settings();
    }

    /// Name for a file about the watched broadcast: station, frequency and time.
    fn media_path(&self, extension: &str) -> PathBuf {
        let name = self.service_title().map_or("qoda".to_string(), |(name, _)| name);
        // The name comes off the air; keep only what is safe in a file name.
        let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(40).collect();
        let file = format!("{name}_{:.0}kHz_{}.{extension}", self.selected_mhz * 1e3, stations::utc_stamp());
        Path::new(RECORDINGS_DIR).join(file)
    }

    fn toggle_ts_recording(&mut self) {
        if self.ts_recorder.progress().is_some() {
            self.stop_ts_recording();
        } else if let Err(e) = self.ts_recorder.start(self.media_path("ts")) {
            self.status = Status::Error(SdrError::RecordingOpen(e.to_string()));
        }
    }

    fn stop_ts_recording(&mut self) {
        if let Some(path) = self.ts_recorder.stop() {
            self.status = Status::Saved(path);
        }
    }

    /// Saves the current picture as PNG.
    fn save_snapshot(&mut self) {
        let Some(d) = &self.decoder else { return };
        let Some((rgba, size)) = d.video.lock().unwrap().as_ref().map(|f| (f.rgba.clone(), f.size)) else { return };
        let path = self.media_path("png");
        self.status = match write_png(&path, &rgba, size) {
            Ok(()) => Status::Saved(path),
            Err(e) => Status::Error(SdrError::RecordingWrite(e.to_string())),
        };
    }

    fn poll_events(&mut self) {
        let Some(h) = &self.handle else { return };
        let mut error = None;
        let mut newest = None;
        let mut saved = None;
        while let Ok(ev) = h.events.try_recv() {
            match ev {
                Event::Frame(f) => newest = Some(f),
                Event::Recording { path, samples } => self.recording = Some((path, samples)),
                Event::RecordingStopped { too_slow } => {
                    if let Some((path, _)) = self.recording.take() {
                        saved = Some((path, too_slow));
                    }
                }
                // Reception goes on without the recording.
                Event::Error(e @ (SdrError::RecordingOpen(_) | SdrError::RecordingWrite(_))) => {
                    self.recording = None;
                    self.status = Status::Error(e);
                }
                Event::Error(e) => error = Some(e),
            }
        }
        if let Some((path, too_slow)) = saved {
            let path = path.with_extension("sigmf-data");
            self.status = if too_slow { Status::SavedInPart(path) } else { Status::Saved(path) };
            self.list_recordings();
        }
        if let Some(e) = error {
            self.end_watch();
            if let (SdrError::Device(text), Some(dev)) = (&e, self.devices.get(self.device_index)) {
                self.unanswered = (dev.kind == DeviceKind::Iio && text.starts_with(iio::NO_ANSWER)).then(|| dev.args.clone());
            }
            self.status = Status::Error(e);
            self.handle = None;
            self.recording = None;
        }
        if let Some(f) = newest {
            if let Status::Connecting(label) = &self.status {
                self.status = Status::Opened(label.clone());
            }
            self.remember_address();
            self.push_frame(f);
        }
    }

    fn poll_video(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.decoder else { return };
        show_video(ctx, d, &mut self.video_tex, &mut self.video_seq);
    }

    fn push_frame(&mut self, frame: Frame) {
        if self.smoothed.len() != frame.db.len() {
            self.smoothed = frame.db.clone();
        } else {
            for (s, v) in self.smoothed.iter_mut().zip(&frame.db) {
                *s += SMOOTHING * (v - *s);
            }
        }

        // Slowly track the display range from the noise floor and the peak.
        let mut sorted = self.smoothed.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[sorted.len() / 10] - 5.0;
        let top = sorted[sorted.len() - 1] + 5.0;
        let top = top.max(floor + 20.0);
        if self.last_frame.is_none() {
            self.range = (floor, top);
        } else {
            self.range.0 += 0.1 * (floor - self.range.0);
            self.range.1 += 0.1 * (top - self.range.1);
        }

        self.send_spectrum(&frame);

        // Scroll the waterfall down one row and write the new row at the top.
        let w = self.waterfall.size[0];
        self.waterfall.pixels.copy_within(0..w * (WATERFALL_ROWS - 1), w);
        let (lo, hi) = self.range;
        self.waterfall_levels.copy_within(0..w * (WATERFALL_ROWS - 1), w);
        // From just below the noise to the strongest signal, without the room the spectrum leaves.
        let (lo, hi) = (lo + 3.0, hi - 5.0);
        let colors = theme().waterfall_colors();
        let row = self.waterfall.pixels[..w].iter_mut().zip(&mut self.waterfall_levels);
        for ((px, level), v) in row.zip(&frame.db) {
            *level = (((v - lo) / (hi - lo)).clamp(0.0, 1.0) * 255.0) as u8;
            *px = colors[*level as usize];
        }
        self.show_waterfall();

        self.last_frame = Some(frame);
        self.frames_since_scan += 1;
        if self.frames_since_scan >= SCAN_EVERY_FRAMES {
            self.frames_since_scan = 0;
            self.signals = self.scan_signals();
            self.scans += 1;
        }
    }

    /// Spectrum to the monitor output while it is on, also when not watching (to find signals).
    fn send_spectrum(&mut self, frame: &Frame) {
        if !self.monitor {
            self.spectrum_out = None;
            return;
        }
        if self.spectrum_out.is_none() {
            self.spectrum_out = SpectrumSender::new(&self.monitor_host, self.monitor_telemetry_port).ok();
        }
        let view = SpectrumView {
            center_mhz: frame.if_hz / 1e6 + self.lo_mhz,
            span_mhz: frame.sample_rate / 1e6,
            db: &self.smoothed,
            range: self.range,
            selected_mhz: self.selected_mhz,
            selected_bandwidth_mhz: self.occupied_khz() as f64 / 1000.0,
            watching: self.decoder.is_some(),
        };
        if let Some(out) = &mut self.spectrum_out {
            out.maybe_send(&view);
        }
    }

    /// Commands from the external monitor while the monitor output is on.
    fn poll_commands(&mut self, ctx: &egui::Context) {
        if !self.monitor {
            self.commands_in = None;
            return;
        }
        if self.commands_in.is_none() {
            // The port may be taken by another program; then there are simply no commands.
            self.commands_in = CommandListener::new(COMMAND_PORT).ok();
        }
        let Some(cmd) = self.commands_in.as_ref().and_then(|c| c.poll()) else { return };
        match cmd {
            MonitorCommand::Watch(mhz) => self.watch_from_monitor(ctx, mhz),
        }
    }

    /// A tap on the external monitor's spectrum: the same as clicking the spectrum here, then
    /// watching the signal found there (switching to it if another one is being watched).
    fn watch_from_monitor(&mut self, ctx: &egui::Context, mhz: f64) {
        if self.handle.is_none() {
            return;
        }
        let (center, span) = self.frame_span();
        if (mhz - center).abs() > span / 2.0 {
            return;
        }
        self.selected_mhz = mhz;
        self.auto_detect(mhz);
        if self.detection.is_none() {
            return; // auto_detect has already shown "no broadcast found"
        }
        if self.decoder.is_some() {
            self.start_watch(ctx);
        } else {
            self.watch(ctx);
        }
    }

    /// Signals found in the visible band.
    fn scan_signals(&self) -> Vec<Signal> {
        let (center, span) = self.frame_span();
        detect::scan(&self.smoothed, span * 1e6)
            .into_iter()
            .filter_map(|d| {
                let found = Signal {
                    mhz: center + d.center_offset_hz / 1e6,
                    symbol_rate_ks: (d.symbol_rate() / 1e3) as f32,
                    rolloff: nearest_rolloff(d.rolloff),
                    level_db: d.snr_db,
                    level_known: d.floor_seen,
                };
                let found = beacon_at_the_edge(&found, center - span / 2.0).unwrap_or(found);
                (!d.truncated || is_beacon(&found) && beacon_fits(center, span)).then_some(found)
            })
            .collect()
    }

    /// RF centre and width of the last frame (MHz).
    fn frame_span(&self) -> (f64, f64) {
        self.last_frame.as_ref().map_or((self.center_mhz, self.sample_rate_ms), |f| {
            (f.if_hz / 1e6 + self.lo_mhz, f.sample_rate / 1e6)
        })
    }

    /// Finds the signal near `mhz` on the spectrum and fills in the signal settings.
    fn auto_detect(&mut self, mhz: f64) {
        let (center, span) = self.frame_span();
        let n = self.smoothed.len();
        let pos = (mhz - center) / span + 0.5;
        if n == 0 || !(0.0..1.0).contains(&pos) {
            return;
        }
        let guess = (pos * n as f64) as usize;
        self.detection = detect::detect(&self.smoothed, span * 1e6, guess);
        match &self.detection {
            Some(d) => {
                self.selected_mhz = center + d.center_offset_hz / 1e6;
                self.symbol_rate_ks = (d.symbol_rate() / 1e3) as f32;
                self.rolloff = nearest_rolloff(d.rolloff);
                // While watching, the decoder moves to the broadcast selected.
                self.schedule_restart();
            }
            None => self.status = Status::NoSignal(mhz),
        }
    }

    fn toggle_recording(&mut self) {
        if self.recording.is_some() {
            self.send(Command::StopRecording);
            return;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // No dots in the name: extensions are added with `with_extension`.
        let name = format!(
            "qoda_{:.0}kHz_{:.0}ksps_{stamp}",
            self.center_mhz * 1e3,
            self.sample_rate_ms * 1e3
        );
        let path = std::path::Path::new(RECORDINGS_DIR).join(name);
        self.send(Command::StartRecording { path, rf_hz: self.center_mhz * 1e6 });
        // Show the button as "recording" until the first event arrives.
        self.recording = Some((PathBuf::new(), 0));
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        if self.fullscreen != on {
            self.fullscreen = on;
            self.mouse_moved = Instant::now();
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        }
    }

    fn occupied_khz(&self) -> f32 {
        self.symbol_rate_ks * (1.0 + self.rolloff)
    }

    /// The decoder's state on the selected signal (searching while settings are about to change).
    fn lock_on_selection(&self) -> LockState {
        match (&self.decoder, self.pending_restart) {
            (Some(d), None) => lock_state(&d.status.lock().unwrap().stats),
            _ => LockState::Searching,
        }
    }

    /// Service name and provider of the decoded signal (while watching, once read).
    fn service_title(&self) -> Option<(String, Option<String>)> {
        let d = self.decoder.as_ref()?;
        let service = d.status.lock().unwrap().stats.service.clone();
        Some((service.name?, service.provider))
    }

    // ---- Window ----

    fn design_name(&self, design: Design) -> &'static str {
        let t = self.t();
        match design {
            Design::Graphite => t.design_graphite,
            Design::Studio => t.design_studio,
            Design::Light => t.design_light,
        }
    }

    /// Gives the whole waterfall the colours of the design now in use.
    fn recolor_waterfall(&mut self) {
        let colors = theme().waterfall_colors();
        for (px, level) in self.waterfall.pixels.iter_mut().zip(&self.waterfall_levels) {
            *px = colors[*level as usize];
        }
        self.show_waterfall();
    }

    fn show_waterfall(&mut self) {
        if let Some(tex) = &mut self.waterfall_tex {
            tex.set(self.waterfall.clone(), TextureOptions::LINEAR);
        }
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            dot(ui, if self.handle.is_some() { theme().good } else { theme().muted });
            ui.label(RichText::new(self.status_text()).size(theme().small).color(theme().muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new("GPL-3.0").size(theme().small).color(theme().muted));
                ui.label(RichText::new("yAtölye").font(strong(theme().body)).color(theme().brand)).on_hover_text(self.t().yatolye_tooltip);
                ui.label(RichText::new(concat!("QODA ", env!("CARGO_PKG_VERSION"), " ·")).size(theme().small).color(theme().muted));
                if let Some(link) = self.link() {
                    ui.add_space(12.0);
                    let t = self.t();
                    let text = format!("{:.1} MS/s", self.sample_rate_ms * link.delivered.min(1.0) as f64);
                    let color = if link.is_good() { theme().muted } else { theme().warn };
                    let text = if link.is_good() { text } else { format!("{text} · {}", t.link_losing) };
                    ui.label(RichText::new(text).size(theme().small).color(color)).on_hover_text(t.link_tooltip);
                }
            });
        });
    }
}

impl eframe::App for QodaApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.run_launch(&ctx);
        self.poll_finder(&ctx);
        self.poll_events();
        self.poll_commands(&ctx);
        self.poll_video(&ctx);
        self.poll_decoder();
        if let Some(t) = self.pending_restart {
            if t.elapsed() >= RESTART_DELAY {
                self.pending_restart = None;
                self.start_watch(&ctx);
            } else {
                ctx.request_repaint_after(RESTART_DELAY);
            }
        }
        self.auto_frequency_correction(&ctx);
        self.poll_mosaic(&ctx);
        // A recording dropped on the window is played.
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone())) {
            self.play_recording(&ctx, &path);
        }

        // F11 anywhere, or F while no text field has the keyboard, toggles full screen; M mutes.
        let typing = ctx.egui_wants_keyboard_input();
        let letter = |key| !typing && ctx.input(|i| i.key_pressed(key) && i.modifiers.is_none());
        if self.decoder.is_some() || self.mosaic.on {
            if ctx.input(|i| i.key_pressed(egui::Key::F11)) || letter(egui::Key::F) {
                self.set_fullscreen(&ctx, !self.fullscreen);
            }
            if letter(egui::Key::M) {
                self.toggle_mute();
            }
        }

        if self.fullscreen {
            if self.decoder.is_none() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.set_fullscreen(&ctx, false);
            } else {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    ui.allocate_rect(rect, Sense::hover());
                    self.fullscreen_video(ui, rect);
                });
                return;
            }
        }

        let bar = egui::Frame::new().fill(theme().bar).inner_margin(egui::Margin::symmetric(14, 6));
        egui::Panel::top("header").frame(bar).show(ui, |ui| self.header(ui));
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(theme().bar).inner_margin(egui::Margin::symmetric(14, 5)))
            .show(ui, |ui| self.status_bar(ui));
        let side = egui::Frame::new().fill(theme().side).inner_margin(egui::Margin::same(8));
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(288.0)
            .size_range(260.0..=420.0)
            .frame(side)
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::right("signal")
            .resizable(true)
            .default_size(286.0)
            .size_range(260.0..=420.0)
            .frame(side)
            .show(ui, |ui| self.signal_panel(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme().bg).inner_margin(egui::Margin::symmetric(4, 8)))
            .show(ui, |ui| self.central(ui));
    }

    fn on_exit(&mut self) {
        self.stop();
        self.save_settings();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LockState {
    /// No frame sync.
    Searching,
    /// Frames are found but none decode.
    TooWeak,
    Decoding,
}

fn lock_state(s: &ReceiverStats) -> LockState {
    match (s.locked, s.decoding) {
        (true, true) => LockState::Decoding,
        (true, false) => LockState::TooWeak,
        (false, _) => LockState::Searching,
    }
}

/// How far a broadcast is off the frequency its decoder works at (MHz), if that is worth a restart.
/// The offset is measured on every frame found, decoded or not; a weak signal's lock comes and goes.
fn frequency_error(s: &ReceiverStats, symbol_rate_ks: f32) -> Option<f64> {
    let limit = AFC_MIN_HZ.max(symbol_rate_ks as f64 * 1e3 * AFC_FRACTION);
    (s.frames_ok + s.frames_failed >= 2 && s.carrier_offset_hz.abs() > limit).then_some(s.carrier_offset_hz / 1e6)
}

/// Copies the decoder's last frame to its texture if it is a new one.
fn show_video(ctx: &egui::Context, d: &Decoder, tex: &mut Option<TextureHandle>, seq: &mut u64) {
    let guard = d.video.lock().unwrap();
    let Some(frame) = guard.as_ref().filter(|f| f.seq != *seq) else { return };
    *seq = frame.seq;
    let image = ColorImage::from_rgba_unmultiplied(frame.size, &frame.rgba);
    drop(guard);
    match tex {
        Some(tex) => tex.set(image, TextureOptions::LINEAR),
        None => *tex = Some(ctx.load_texture("video", image, TextureOptions::LINEAR)),
    }
}

fn nearest_rolloff(r: f32) -> f32 {
    ROLLOFFS
        .iter()
        .copied()
        .min_by(|a, b| (a - r).abs().total_cmp(&(b - r).abs()))
        .unwrap_or(0.35)
}

/// SoapySDR devices, receivers found in this session and saved network receivers.
fn all_devices(network: &[String], found: &[DeviceInfo]) -> Vec<DeviceInfo> {
    let mut devices = sdr::list_devices();
    devices.extend(found.iter().cloned());
    for uri in network {
        if !devices.iter().any(|d| d.args == *uri) {
            devices.push(DeviceInfo::network(uri));
        }
    }
    devices
}

/// "Analog Devices PlutoSDR Rev.C (Z7010-AD9363A)" → "PlutoSDR Rev.C".
fn short_model(model: &str) -> &str {
    let model = model.split('(').next().unwrap_or(model).trim();
    model.strip_prefix("Analog Devices ").unwrap_or(model)
}

fn is_beacon(s: &Signal) -> bool {
    (s.mhz - BEACON_MHZ).abs() < 0.25 && BEACON_SYMBOL_RATES.contains(&s.symbol_rate_ks)
}

/// At 10 MS/s the beacon reaches into the receiver's filter at the lower edge of the band, which
/// makes it look narrower and further up than it is. Its place and symbol rate are known.
fn beacon_at_the_edge(s: &Signal, band_start_mhz: f64) -> Option<Signal> {
    let cut = (1000.0..1450.0).contains(&s.symbol_rate_ks) && (0.0..0.3).contains(&(s.mhz - BEACON_MHZ));
    (cut && BEACON_MHZ - band_start_mhz < 1.8).then(|| Signal { mhz: BEACON_MHZ, symbol_rate_ks: 1500.0, rolloff: 0.20, ..s.clone() })
}

/// Whether the band received holds enough of the beacon to decode it. In 2.4 MHz it always reaches
/// into the receiver's filter.
fn beacon_fits(center_mhz: f64, span_mhz: f64) -> bool {
    (BEACON_MHZ - center_mhz).abs() + 0.8 < span_mhz / 2.0
}

/// Whether `mhz` is close enough to a signal seen at `at_mhz` to be the same one.
fn same_signal(at_mhz: f64, symbol_rate_ks: f32, mhz: f64) -> bool {
    (at_mhz - mhz).abs() < (symbol_rate_ks as f64 / 1e3 * 0.2).max(0.015)
}

fn write_png(path: &Path, rgba: &[u8], [width, height]: [usize; 2]) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(rgba)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_are_shortened() {
        assert_eq!(short_model("Analog Devices PlutoSDR Rev.C (Z7010-AD9363A)"), "PlutoSDR Rev.C");
        assert_eq!(short_model("LibreSDR Rev.5 (Z7020-AD9361)"), "LibreSDR Rev.5");
    }

    #[test]
    fn the_beacon_is_known_at_the_edge_of_the_band() {
        let signal = |mhz, symbol_rate_ks| Signal { mhz, symbol_rate_ks, rolloff: 0.35, level_db: 9.0, level_known: true };
        let known = beacon_at_the_edge(&signal(10491.628, 1278.0), 10490.25).unwrap();
        assert!(is_beacon(&known) && known.symbol_rate_ks == 1500.0);
        // Another broadcast, and the beacon well inside the band, stay as measured.
        assert!(beacon_at_the_edge(&signal(10493.0, 1278.0), 10490.25).is_none());
        assert!(beacon_at_the_edge(&signal(10491.6, 1278.0), 10489.25).is_none());
        // An RTL-SDR's 2.4 MHz, with the beacon in the middle, at the side and cut off.
        assert!(beacon_fits(10491.53, 2.4) && beacon_fits(10491.8, 2.4));
        assert!(!beacon_fits(10492.1, 2.4) && !beacon_fits(10490.9, 2.4));
    }

    #[test]
    fn a_station_name_sticks_to_its_own_signal_only() {
        assert!(same_signal(10491.500, 1500.0, 10491.700));
        assert!(same_signal(10497.750, 33.0, 10497.760));
        assert!(!same_signal(10497.750, 333.0, 10498.000));
    }
}
