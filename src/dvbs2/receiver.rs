//! Streaming DVB-S2 receiver: IQ samples go in chunk by chunk, MPEG-TS comes out.
//!
//! Chain: DC blocking → frequency shift → (decimation if needed) → RRC matched filter → AGC → Gardner timing →
//! PL header sync → descrambling + carrier tracking + demap → LDPC → BCH →
//! BBFRAME → TS. Once synced, every header is verified at its expected position.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;
use std::sync::mpsc::{self, Receiver as ChannelReceiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use num_complex::Complex;

use super::bbframe::{self, TsDepacketizer};
use super::fec::{Bch, FecParams};
use super::filters;
use super::ldpc::{Decoded, LdpcCode};
use super::modulation::Mapping;
use super::plframe::{self, CarrierState};
use super::plheader::{HEADER_LEN, HeaderHit, HeaderSearch, Modulation, Pls};
use super::timing::TimingRecovery;
use crate::tsinfo::{ServiceInfo, TsInfo};

const TIMING_BANDWIDTH: f64 = 0.005;
/// Mean tracking factor of the DC blocker (per sample). It learns local oscillator
/// leakage (the HackRF and RTL-SDR centre spike) in about 1/α samples; its notch
/// is narrow enough not to affect the signal itself.
const DC_ALPHA: f32 = 1e-5;
/// At least this many samples per symbol remain after decimation.
const MIN_SAMPLES_PER_SYMBOL: f64 = 2.4;
/// Bandwidth of the carrier tracking loop (relative to the symbol rate). A wider
/// loop slips on weak signals and on receivers with high phase noise such as the HackRF.
const CARRIER_BANDWIDTH: f32 = 0.002;
const LDPC_MAX_ITERATIONS: usize = 50;
/// Maximum number of threads for LDPC decoding.
const MAX_LDPC_WORKERS: usize = 8;
/// If this many frames wait for LDPC the receiver waits for them instead of queueing more.
const MAX_LDPC_BACKLOG: u64 = 64;
/// Number of symbols collected to search for headers while unlocked (more than one normal frame).
const SEARCH_WINDOW: usize = 40_000;
/// Symbol margin searched around the expected header while locked.
const VERIFY_SLACK: usize = 16;
/// The lock is dropped if this many headers in a row cannot be verified.
const MAX_MISSES: u32 = 3;
/// Number of most recent frames `ReceiverStats::decoding` looks at.
const RECENT_FRAMES: u32 = 4;
/// Minimum SOF correlation and PLS confidence for a header found while unlocked.
const ACQUIRE_SOF: f32 = 0.7;
const ACQUIRE_PLS_MARGIN: f32 = 0.5;
/// Minimum PLS confidence for accepting a header.
const MIN_PLS_MARGIN: f32 = 0.3;
/// Minimum SOF correlation for a header to count as in place while locked.
const MIN_LOCKED_SOF: f32 = 0.8;
/// Weight of the PLL frequency in the common estimate at the end of each frame.
const FREQ_TRACKING: f32 = 0.5;
/// Share of each frame's pilot frequency error applied to the common estimate on weak signals:
/// averages the noisy per-frame measurement over about 1 / x frames.
const PILOT_FREQ_GAIN: f32 = 0.2;
/// Largest per-frame pilot frequency error taken into account (radians/symbol), about twice the
/// measurement's spread at 1 dB SNR.
const MAX_PILOT_FREQ_ERROR: f32 = 0.006;

/// After this long without a lock (seconds) the next broadcast may be another station's.
const NEW_BROADCAST_AFTER: f64 = 1.0;
/// While there is no lock the symbol timing starts again from the nominal rate every so many symbols:
/// on noise it drifts away by a few percent within seconds and does not come back by itself.
const TIMING_RETRY: usize = 160_000;
/// A header this far off the known frequency (radians/symbol) belongs to another transmitter; its
/// own estimate is several times closer than that even at 1 dB SNR.
const OTHER_CARRIER: f32 = 0.02;

pub struct ReceiverConfig {
    pub sample_rate: f64,
    /// Offset of the signal's centre from the centre of the received band (Hz).
    pub offset_hz: f64,
    pub symbol_rate: f64,
    pub rolloff: f64,
}

#[derive(Default, Clone)]
pub struct ReceiverStats {
    /// Frame headers are found where expected (frame sync).
    pub locked: bool,
    /// At least one of the last `RECENT_FRAMES` frames decoded. Locked but not decoding means
    /// the signal is too weak for its MODCOD.
    pub decoding: bool,
    pub pls: Option<Pls>,
    pub frames_ok: u64,
    /// Frames on which LDPC did not converge.
    pub frames_failed: u64,
    pub bch_errors: u64,
    /// Frames in a modulation that is not supported yet.
    pub frames_unsupported: u64,
    /// SNR of the last frame body (dB).
    pub snr_db: f32,
    /// Remaining carrier offset relative to the tuned frequency (Hz).
    pub carrier_offset_hz: f64,
    pub ts_packets: u64,
    pub ts_crc_errors: u64,
    /// Iterations LDPC spent on the last frame.
    pub ldpc_iterations: usize,
    /// TS continuity counter discontinuities (packets missing from the broadcast).
    pub ts_cc_errors: u64,
    /// How long there has been no lock (seconds of signal), also before the first one.
    pub unlocked_s: f32,
    /// Locks after a longer time without one; what follows may be another station.
    pub broadcasts: u32,
    /// Service name, provider and streams read from the DVB tables.
    pub service: ServiceInfo,
    /// Phase-corrected data symbols of the last frame on the unit constellation, for display.
    pub constellation: Vec<Complex<f32>>,
}

struct FecState {
    pls: Pls,
    params: FecParams,
    ldpc: LdpcCode,
    bch: Bch,
}

/// A frame sent to the LDPC threads.
struct Job {
    seq: u64,
    fec: Arc<FecState>,
    llr: Vec<f32>,
}

struct Outcome {
    seq: u64,
    fec: Arc<FecState>,
    decoded: Decoded,
}

/// Threads decoding frames in parallel; results come back with a sequence number.
fn spawn_ldpc_workers(workers: usize) -> (Sender<Job>, ChannelReceiver<Outcome>) {
    let (job_tx, job_rx) = mpsc::channel::<Job>();
    let (out_tx, out_rx) = mpsc::channel();
    let job_rx = Arc::new(Mutex::new(job_rx));
    for _ in 0..workers {
        let job_rx = Arc::clone(&job_rx);
        let out_tx = out_tx.clone();
        thread::spawn(move || {
            loop {
                let job = match job_rx.lock().unwrap().recv() {
                    Ok(job) => job,
                    Err(_) => return,
                };
                let decoded = job.fec.ldpc.decode(&job.llr, LDPC_MAX_ITERATIONS);
                let outcome = Outcome { seq: job.seq, fec: job.fec, decoded };
                if out_tx.send(outcome).is_err() {
                    return;
                }
            }
        });
    }
    (job_tx, out_rx)
}

pub struct Receiver {
    cfg: ReceiverConfig,
    /// Tracked value of the DC component at the input.
    dc: Complex<f32>,
    /// Frequency shift oscillator: rotates by `osc_step` every sample.
    osc: Complex<f32>,
    osc_step: Complex<f32>,
    /// Filter bringing the signal down to a rate near the symbol rate when the input rate is high.
    decimator: Option<filters::StreamingFir>,
    rrc: filters::StreamingFir,
    agc_power: Option<f32>,
    timing: TimingRecovery,
    symbols: Vec<Complex<f32>>,
    search: HeaderSearch,
    /// Expected position of the next header within `symbols` while locked.
    expected: Option<usize>,
    last_frame_len: usize,
    misses: u32,
    /// Symbols received since the lock was lost.
    unlocked: usize,
    /// Common frequency offset (radians/symbol). Set from the header at first lock, then
    /// updated from the PLL frequency at the end of every frame.
    freq: Option<f32>,
    /// LDPC results of the last frames as bits (1 = decoded), newest lowest.
    recent: u32,
    fec: Option<Arc<FecState>>,
    jobs: Sender<Job>,
    outcomes: ChannelReceiver<Outcome>,
    /// Number of frames sent and processed in order; those in between wait in `pending`.
    submitted: u64,
    emitted: u64,
    pending: BTreeMap<u64, Outcome>,
    scrambling: Vec<u8>,
    depacketizer: TsDepacketizer,
    last_cc: HashMap<u16, u8>,
    ts_info: TsInfo,
    pub stats: ReceiverStats,
}

impl Receiver {
    pub fn new(cfg: ReceiverConfig) -> Self {
        let threads = thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2));
        Self::with_ldpc_workers(cfg, threads.clamp(1, MAX_LDPC_WORKERS))
    }

    /// A receiver decoding LDPC on `workers` threads, for several receivers side by side.
    pub fn with_ldpc_workers(cfg: ReceiverConfig, workers: usize) -> Self {
        let decimation = ((cfg.sample_rate / (MIN_SAMPLES_PER_SYMBOL * cfg.symbol_rate)) as usize).max(1);
        let sps = cfg.sample_rate / decimation as f64 / cfg.symbol_rate;
        let decimator = (decimation > 1)
            .then(|| filters::StreamingFir::new(filters::decimation_taps(decimation), decimation));
        let rrc = filters::StreamingFir::new(filters::rrc_taps(sps, cfg.rolloff, 8), 1);
        let (jobs, outcomes) = spawn_ldpc_workers(workers.max(1));
        Self {
            dc: Complex::default(),
            osc: Complex::new(1.0, 0.0),
            osc_step: Complex::from_polar(1.0, (-TAU * cfg.offset_hz / cfg.sample_rate) as f32),
            decimator,
            rrc,
            agc_power: None,
            timing: TimingRecovery::new(sps, TIMING_BANDWIDTH),
            symbols: Vec::new(),
            search: HeaderSearch::new(),
            expected: None,
            last_frame_len: 0,
            misses: 0,
            unlocked: 0,
            freq: None,
            recent: 0,
            fec: None,
            jobs,
            outcomes,
            submitted: 0,
            emitted: 0,
            pending: BTreeMap::new(),
            scrambling: Vec::new(),
            depacketizer: TsDepacketizer::default(),
            last_cc: Default::default(),
            ts_info: TsInfo::default(),
            stats: ReceiverStats::default(),
            cfg,
        }
    }

    /// Processes IQ samples; appends decoded TS packets to `ts`.
    pub fn process(&mut self, iq: &[Complex<f32>], ts: &mut Vec<u8>) {
        let filtered = self.front_end(iq);
        let mut symbols = Vec::with_capacity(filtered.len());
        self.timing.process(&filtered, &mut symbols);
        self.symbols.extend_from_slice(&symbols);
        if self.expected.is_none() {
            let before = self.unlocked / TIMING_RETRY;
            self.unlocked += symbols.len();
            if self.unlocked / TIMING_RETRY != before {
                self.timing.restart();
            }
        }
        self.frame_sync();
        self.stats.unlocked_s = if self.stats.locked { 0.0 } else { (self.unlocked as f64 / self.cfg.symbol_rate) as f32 };
        self.collect(ts, self.submitted - self.emitted > MAX_LDPC_BACKLOG);
    }

    /// Waits for and processes all pending LDPC results (at the end of a recording).
    pub fn finish(&mut self, ts: &mut Vec<u8>) {
        self.collect(ts, true);
    }

    /// Collects LDPC results and processes them in frame order.
    fn collect(&mut self, ts: &mut Vec<u8>, wait: bool) {
        while self.emitted < self.submitted {
            let next = if wait { self.outcomes.recv().ok() } else { self.outcomes.try_recv().ok() };
            let got = next.is_some();
            if let Some(o) = next {
                self.pending.insert(o.seq, o);
            }
            while let Some(o) = self.pending.remove(&self.emitted) {
                self.emitted += 1;
                self.finish_frame(o, ts);
            }
            if !got {
                return;
            }
        }
    }

    /// DC blocking, frequency shift, decimation, RRC filter and AGC.
    fn front_end(&mut self, iq: &[Complex<f32>]) -> Vec<Complex<f32>> {
        let mixed: Vec<Complex<f32>> = iq
            .iter()
            .map(|s| {
                self.dc += (s - self.dc) * DC_ALPHA;
                let v = (s - self.dc) * self.osc;
                self.osc *= self.osc_step;
                v
            })
            .collect();
        // Keep the oscillator's amplitude from drifting with rounding errors.
        self.osc /= self.osc.norm();
        let narrowed = match &mut self.decimator {
            Some(d) => {
                let mut out = Vec::with_capacity(mixed.len());
                d.process(&mixed, &mut out);
                out
            }
            None => mixed,
        };
        let mut out = Vec::with_capacity(narrowed.len());
        self.rrc.process(&narrowed, &mut out);

        if !out.is_empty() {
            let p = out.iter().map(|z| z.norm_sqr()).sum::<f32>() / out.len() as f32;
            let avg = match self.agc_power {
                Some(a) => 0.9 * a + 0.1 * p,
                None => p,
            };
            self.agc_power = Some(avg);
            if avg > 0.0 {
                let k = 1.0 / avg.sqrt();
                out.iter_mut().for_each(|z| *z *= k);
            }
        }
        out
    }

    fn frame_sync(&mut self) {
        loop {
            let Some(expected) = self.expected else {
                if self.symbols.len() < SEARCH_WINDOW {
                    return;
                }
                let found = self
                    .search
                    .find_all(&self.symbols, ACQUIRE_SOF)
                    .into_iter()
                    .find(|h| h.pls_margin >= ACQUIRE_PLS_MARGIN && h.pls.frame_len().is_some());
                match found {
                    Some(h) => {
                        // Decode this header as found: searching for it again in a window at low
                        // SNR may land on noise, which dropped the lock and lost frames.
                        let len = h.pls.frame_len().unwrap();
                        if self.symbols.len() < h.position + len {
                            return;
                        }
                        self.start_lock(&h);
                        self.decode_frame(&h);
                        self.misses = 0;
                        self.last_frame_len = len;
                        self.stats.locked = true;
                        self.stats.pls = Some(h.pls);
                        self.advance(h.position + len);
                    }
                    None => {
                        let cut = self.symbols.len() - HEADER_LEN;
                        self.symbols.drain(..cut);
                        return;
                    }
                }
                continue;
            };

            if self.symbols.len() < expected + HEADER_LEN + VERIFY_SLACK {
                return;
            }
            let lo = expected.saturating_sub(VERIFY_SLACK);
            let window = &self.symbols[lo..expected + HEADER_LEN + VERIFY_SLACK];
            // While locked, if the SOF is in place the frame is accepted even with low PLS confidence:
            // as is if the same signalling came, with the previous signalling if it is ambiguous.
            let last = self.stats.pls;
            // If the frequency is known it is not re-estimated from the header: a single header's
            // estimate is much noisier at low SNR than the value the PLL tracks.
            let hit = self.search.best(window, self.freq).and_then(|mut h| {
                let confident = h.pls_margin >= MIN_PLS_MARGIN && h.pls.frame_len().is_some();
                if confident || Some(h.pls) == last {
                    Some(h)
                } else if h.sof_metric >= MIN_LOCKED_SOF {
                    h.pls = last?;
                    Some(h)
                } else {
                    None
                }
            });

            let Some(mut hit) = hit else {
                if std::env::var_os("QODA_DEBUG").is_some() {
                    let b = self.search.best(window, self.freq);
                    eprintln!(
                        "header not verified: frame {} best {:?}",
                        self.stats.frames_ok + self.stats.frames_failed,
                        b.map(|h| (h.position, h.sof_metric, h.pls_margin, h.pls))
                    );
                }
                self.misses += 1;
                if self.misses >= MAX_MISSES || self.last_frame_len == 0 {
                    self.expected = None;
                    self.stats.locked = false;
                    self.stats.decoding = false;
                    self.recent = 0;
                } else {
                    // The header could not be read this time; assume the frame length has not changed.
                    self.advance(expected + self.last_frame_len);
                }
                continue;
            };
            hit.position += lo;
            let len = hit.pls.frame_len().unwrap();
            if self.symbols.len() < hit.position + len {
                return;
            }
            self.decode_frame(&hit);
            self.misses = 0;
            self.last_frame_len = len;
            self.stats.locked = true;
            self.stats.pls = Some(hit.pls);
            self.advance(hit.position + len);
        }
    }

    /// Forgets what was known about the last broadcast if this one may come from another station.
    fn start_lock(&mut self, h: &HeaderHit) {
        let long = self.unlocked as f64 > NEW_BROADCAST_AFTER * self.cfg.symbol_rate;
        self.unlocked = 0;
        if long || self.freq.is_some_and(|f| (f - h.freq_rad_per_symbol).abs() > OTHER_CARRIER) {
            self.freq = None;
        }
        if long && self.stats.frames_ok > 0 {
            self.stats.broadcasts += 1;
            self.ts_info = TsInfo::default();
            self.stats.service = ServiceInfo::default();
            self.last_cc.clear();
        }
    }

    /// Waits for the next header at position `next` and drops the symbols before it.
    fn advance(&mut self, next: usize) {
        let cut = next.saturating_sub(VERIFY_SLACK).min(self.symbols.len());
        self.symbols.drain(..cut);
        self.expected = Some(next - cut);
    }

    /// Checks the continuity counter per PID in new TS packets.
    fn count_cc_errors(&mut self, packets: &[u8]) {
        for p in packets.chunks_exact(188) {
            let pid = (((p[1] & 0x1F) as u16) << 8) | p[2] as u16;
            if pid == 0x1FFF || p[3] & 0x10 == 0 {
                continue;
            }
            let cc = p[3] & 0x0F;
            if let Some(prev) = self.last_cc.insert(pid, cc) {
                if cc != (prev + 1) % 16 && cc != prev {
                    self.stats.ts_cc_errors += 1;
                }
            }
        }
    }

    /// Demaps the frame body and sends it to the threads for LDPC decoding.
    fn decode_frame(&mut self, hit: &HeaderHit) {
        let pls = hit.pls;
        if pls.modcod == 0 {
            return; // dummy frame
        }
        let Some((modulation, rate)) = pls.modulation_and_rate() else { return };

        let w = hit.freq_rad_per_symbol;
        let freq = *self.freq.get_or_insert(w);
        self.stats.carrier_offset_hz = freq as f64 * self.cfg.symbol_rate / TAU;

        // 32APSK is not supported yet.
        let mapping = match modulation {
            Modulation::Qpsk => None,
            m => match Mapping::new(m, rate) {
                Some(map) => Some(map),
                None => {
                    self.stats.frames_unsupported += 1;
                    return;
                }
            },
        };
        if self.fec.as_ref().is_none_or(|f| f.pls != pls) {
            let Some(params) = FecParams::new(rate, pls.short_frame) else { return };
            self.fec = Some(Arc::new(FecState { pls, ldpc: params.ldpc(), bch: params.bch(), params }));
        }

        let start = hit.position + HEADER_LEN;
        let body_len = pls.frame_len().unwrap() - HEADER_LEN;
        if self.scrambling.len() < body_len {
            self.scrambling = plframe::scrambling_sequence(0, body_len);
        }
        // The phase in the middle of the header is the most reliable point for the header's own
        // frequency estimate; from there advance to the start of the body with the common frequency.
        let mid = HEADER_LEN as f32 / 2.0;
        let carrier = CarrierState {
            phase: hit.phase + hit.freq_rad_per_symbol * mid + freq * mid,
            freq,
        };
        let body = &self.symbols[start..start + body_len];
        let scrambling = &self.scrambling[..body_len];
        let demapped = match &mapping {
            None => plframe::demap_qpsk(body, scrambling, pls.pilot_blocks(), carrier, CARRIER_BANDWIDTH),
            Some(map) => plframe::demap(body, scrambling, pls.pilot_blocks(), carrier, CARRIER_BANDWIDTH, map),
        };
        self.stats.snr_db = demapped.snr_db;
        self.stats.constellation = demapped.constellation;
        // The PLL's frequency at the end of the body is much better than a single header's estimate.
        // It is used without waiting for the LDPC result; otherwise, while the first estimate is wrong,
        // the following headers are decoded with the same error.
        if let Some(f) = &mut self.freq {
            if demapped.pilot_aided {
                // Weak signal: the loop did not run; the pilots measure the error of the current
                // estimate. Only the error is unambiguous within ±π/PILOT_FREQ_LAG rad/symbol
                // (±2.6 kHz at 125 kS/s); taken as an absolute frequency it aliased whenever the
                // tuning was a few kHz off, and the headers were then read with a wrong MODCOD.
                let lag = plframe::PILOT_FREQ_LAG as f32;
                let error = (demapped.pilot_corr * Complex::from_polar(1.0, -*f * lag)).arg() / lag;
                // A single bad measurement (ten times the usual spread was seen on air) must not
                // throw the estimate out of the narrow range the pilot interpolation needs.
                if demapped.pilot_corr.norm_sqr() > 0.0 {
                    *f += PILOT_FREQ_GAIN * error.clamp(-MAX_PILOT_FREQ_ERROR, MAX_PILOT_FREQ_ERROR);
                }
            } else {
                *f += FREQ_TRACKING * (demapped.final_freq - *f);
            }
        }

        let job = Job {
            seq: self.submitted,
            fec: Arc::clone(self.fec.as_ref().unwrap()),
            llr: demapped.llr,
        };
        if self.jobs.send(job).is_ok() {
            self.submitted += 1;
        }
    }

    /// Finishes frames in order as their LDPC results arrive: BCH, BBFRAME, TS.
    fn finish_frame(&mut self, o: Outcome, ts: &mut Vec<u8>) {
        let Outcome { fec, decoded, .. } = o;
        self.stats.ldpc_iterations = decoded.iterations;
        self.recent = ((self.recent << 1) | decoded.converged as u32) & ((1 << RECENT_FRAMES) - 1);
        self.stats.decoding = self.recent != 0;
        if !decoded.converged {
            if std::env::var_os("QODA_DEBUG").is_some() {
                eprintln!("LDPC failed: frame {} after {} iterations", self.emitted - 1, decoded.iterations);
            }
            self.stats.frames_failed += 1;
            return;
        }
        self.stats.frames_ok += 1;
        if !fec.bch.is_codeword(&decoded.bits[..fec.params.k_ldpc]) {
            self.stats.bch_errors += 1;
        }
        let mut bytes: Vec<u8> = decoded.bits[..fec.params.k_bch]
            .chunks(8)
            .map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b))
            .collect();
        bbframe::bb_descramble(&mut bytes);
        let before = ts.len();
        self.depacketizer.push(&bytes, ts);
        self.count_cc_errors(&ts[before..]);
        self.ts_info.push(&ts[before..]);
        if self.ts_info.info() != &self.stats.service {
            self.stats.service = self.ts_info.info().clone();
        }
        self.stats.ts_packets = self.depacketizer.packets as u64;
        self.stats.ts_crc_errors = self.depacketizer.crc_errors as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvbs2::plframe::{is_pilot, scrambling_sequence};
    use crate::dvbs2::plheader::header_symbols;
    use crate::dvbs2::timing::tests::{Lcg, shape};

    const SPS: f64 = 2.5;
    const ROLLOFF: f64 = 0.2;

    /// Complete scrambled PLFRAMEs with pilots and LDPC-encoded random data (symbols).
    fn synthetic_frames(code: u8, frames: usize) -> Vec<Complex<f32>> {
        let pls = Pls::from_code(code);
        let (modulation, rate) = pls.modulation_and_rate().unwrap();
        let params = FecParams::new(rate, pls.short_frame).unwrap();
        let ldpc = params.ldpc();
        let map = Mapping::new(modulation, rate).unwrap();
        let bits = map.bits_per_symbol;
        let body_len = pls.frame_len().unwrap() - HEADER_LEN;
        let scrambling = scrambling_sequence(0, body_len);
        let pilot = Complex::new(std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
        let mut rng = Lcg(code as u64 + 1);
        let mut out = Vec::new();
        for _ in 0..frames {
            let info: Vec<u8> = (0..ldpc.k).map(|_| rng.next_bit()).collect();
            let word = ldpc.encode(&info);
            let n = word.len();
            let mut data = (0..n / bits).map(|i| {
                let index = (0..bits).fold(0, |acc, b| (acc << 1) | word[map.codeword_position(n, i, b)] as usize);
                map.points[index]
            });
            out.extend_from_slice(&header_symbols(code));
            for (pos, &k) in scrambling.iter().enumerate() {
                let z = if is_pilot(pos, pls.pilot_blocks()) { pilot } else { data.next().unwrap() };
                out.push(z * Complex::new(0.0, 1.0f32).powu(k as u32));
            }
            assert!(data.next().is_none());
        }
        out
    }

    /// Shapes the symbols with RRC and passes them through the receiver with `snr_db` noise.
    fn decode(symbols: &[Complex<f32>], snr_db: f64) -> ReceiverStats {
        let mut x = shape(symbols, SPS, ROLLOFF, 0.3);
        let sigma = (10f64.powf(-snr_db / 10.0) / SPS / 2.0).sqrt() as f32;
        let mut rng = Lcg(99);
        let mut uniform = || {
            let bits: u32 = (0..24).fold(0, |a, _| (a << 1) | rng.next_bit() as u32);
            (bits as f32 + 0.5) / (1u32 << 24) as f32
        };
        for z in &mut x {
            let (u1, u2) = (uniform(), uniform());
            let r = (-2.0 * u1.ln()).sqrt() * sigma;
            *z += Complex::from_polar(r, std::f32::consts::TAU * u2);
        }
        let mut rx = Receiver::new(ReceiverConfig { sample_rate: SPS * 1e6, offset_hz: 0.0, symbol_rate: 1e6, rolloff: ROLLOFF });
        let mut ts = Vec::new();
        for chunk in x.chunks(50_000) {
            rx.process(chunk, &mut ts);
        }
        rx.finish(&mut ts);
        println!(
            "{} frames decoded, {} failed, SNR {:.1} dB, read {:?}",
            rx.stats.frames_ok,
            rx.stats.frames_failed,
            rx.stats.snr_db,
            rx.stats.pls.map(|p| p.describe())
        );
        rx.stats.clone()
    }

    #[test]
    fn decodes_synthetic_8psk_with_pilots() {
        // 8PSK 2/3, normal frame, with pilots.
        let s = decode(&synthetic_frames((13 << 2) | 1, 4), 2.0);
        assert!(s.frames_ok >= 2 && s.frames_failed == 0, "{} ✓ {} ✗", s.frames_ok, s.frames_failed);
    }

    #[test]
    fn decodes_synthetic_8psk_rate_3_5() {
        // 8PSK 3/5: the bit interleaver columns are read in reverse order.
        let s = decode(&synthetic_frames(12 << 2, 4), 1.0);
        assert!(s.frames_ok >= 2 && s.frames_failed == 0, "{} ✓ {} ✗", s.frames_ok, s.frames_failed);
    }

    /// One station ends and another one starts on nearly the same frequency (seen on air: 16 kHz
    /// apart at 333 kS/s, which is 0.3 radians/symbol).
    #[test]
    fn locks_on_the_next_station() {
        // The longer breaks let the timing loop drift on noise.
        let cases = [(0.3f32, 150_000), (-0.3, 150_000), (0.03, 150_000), (0.008, 150_000), (0.0, 700_000), (0.3, 1_500_000)];
        for (shift, gap) in cases {
            let code = 7 << 2;
            let mut symbols = synthetic_frames(code, 5);
            symbols.extend(std::iter::repeat_n(Complex::default(), gap));
            let start = symbols.len();
            symbols.extend(synthetic_frames(code, 14));
            for (n, z) in symbols[start..].iter_mut().enumerate() {
                *z *= Complex::from_polar(1.0, (shift as f64 * n as f64 % TAU) as f32);
            }
            let (end, first) = decode_esn0(&symbols, 11.0, 5, start - 10_000);
            assert!(first.frames_ok >= 4 && !first.locked, "{shift}: {} at first", first.frames_ok);
            assert!(first.unlocked_s > 0.0 && end.unlocked_s < 0.1, "{shift}: {} and {} s", first.unlocked_s, end.unlocked_s);
            let second = end.frames_ok - first.frames_ok;
            assert!(second >= 6, "{shift} after {gap}: {second} of the next station, {} failed", end.frames_failed);
        }
    }

    /// Writes the synthetic signal as SigMF (for inspection with qoda-analyze):
    /// `QODA_SYNTH_OUT=path QODA_SYNTH_CODE=17 QODA_SYNTH_SNR=-1 cargo test --lib write_synthetic -- --ignored`
    #[test]
    #[ignore]
    fn write_synthetic_sigmf() {
        let Some(out) = std::env::var_os("QODA_SYNTH_OUT") else { return };
        let code: u8 = std::env::var("QODA_SYNTH_CODE").ok().and_then(|v| v.parse().ok()).unwrap_or((4 << 2) | 1);
        let snr: f64 = std::env::var("QODA_SYNTH_SNR").ok().and_then(|v| v.parse().ok()).unwrap_or(-1.0);
        let mut x = shape(&synthetic_frames(code, 8), SPS, ROLLOFF, 0.3);
        let sigma = (10f64.powf(-snr / 10.0) / SPS / 2.0).sqrt() as f32;
        let mut rng = Lcg(99);
        let mut uniform = || {
            let bits: u32 = (0..24).fold(0, |a, _| (a << 1) | rng.next_bit() as u32);
            (bits as f32 + 0.5) / (1u32 << 24) as f32
        };
        for z in &mut x {
            let (u1, u2) = (uniform(), uniform());
            *z += Complex::from_polar((-2.0 * u1.ln()).sqrt() * sigma, std::f32::consts::TAU * u2);
        }
        let path = std::path::PathBuf::from(out);
        let bytes: Vec<u8> = x.iter().flat_map(|z| [z.re.to_le_bytes(), z.im.to_le_bytes()].concat()).collect();
        std::fs::write(path.with_extension("sigmf-data"), bytes).unwrap();
        std::fs::write(
            path.with_extension("sigmf-meta"),
            format!(r#"{{"global":{{"core:datatype":"cf32_le","core:sample_rate":{}}},"captures":[{{"core:frequency":0}}]}}"#, SPS * 1e6),
        )
        .unwrap();
    }

    /// Shapes the symbols with RRC, adds white noise at exactly `esn0_db` Es/N0 (measured from the
    /// shaped signal, so it does not depend on the pulse scaling) and decodes them.
    /// Returns the stats at the end and as they were after the first `warmup` symbols.
    fn decode_esn0(symbols: &[Complex<f32>], esn0_db: f64, seed: u64, warmup: usize) -> (ReceiverStats, ReceiverStats) {
        let mut x = shape(symbols, SPS, ROLLOFF, 0.3);
        let power = x.iter().map(|z| z.norm_sqr() as f64).sum::<f64>() / x.len() as f64;
        // Es = power * SPS (energy per symbol); N0 = noise variance per sample.
        let sigma = (power * SPS / 10f64.powf(esn0_db / 10.0) / 2.0).sqrt() as f32;
        let mut rng = Lcg(seed);
        let mut uniform = || {
            let bits: u32 = (0..24).fold(0, |a, _| (a << 1) | rng.next_bit() as u32);
            (bits as f32 + 0.5) / (1u32 << 24) as f32
        };
        for z in &mut x {
            let (u1, u2) = (uniform(), uniform());
            *z += Complex::from_polar((-2.0 * u1.ln()).sqrt() * sigma, std::f32::consts::TAU * u2);
        }
        let mut rx = Receiver::new(ReceiverConfig { sample_rate: SPS * 1e6, offset_hz: 0.0, symbol_rate: 1e6, rolloff: ROLLOFF });
        let mut ts = Vec::new();
        let mut early = None;
        let warmup_samples = (warmup as f64 * SPS) as usize;
        for (i, chunk) in x.chunks(50_000).enumerate() {
            rx.process(chunk, &mut ts);
            if early.is_none() && (i + 1) * 50_000 >= warmup_samples {
                rx.finish(&mut ts);
                early = Some(rx.stats.clone());
            }
        }
        rx.finish(&mut ts);
        (rx.stats.clone(), early.unwrap_or_default())
    }

    /// Sensitivity sweep: frame success rate against Es/N0 for each MODCOD, next to the
    /// quasi-error-free threshold of EN 302 307-1 Table 13 (normal frames, ideal receiver).
    /// `cargo test --release --lib sensitivity_sweep -- --ignored --nocapture`
    /// QODA_SWEEP_CODES=4,9 limits the MODCODs; QODA_SWEEP_FRAMES sets frames per point.
    #[test]
    #[ignore]
    fn sensitivity_sweep() {
        const SPEC: [(u8, &str, f64); 17] = [
            (1, "QPSK 1/4", -2.35), (2, "QPSK 1/3", -1.24), (3, "QPSK 2/5", -0.30), (4, "QPSK 1/2", 1.00),
            (5, "QPSK 3/5", 2.23), (6, "QPSK 2/3", 3.10), (7, "QPSK 3/4", 4.03), (8, "QPSK 4/5", 4.68),
            (9, "QPSK 5/6", 5.18), (10, "QPSK 8/9", 6.20), (11, "QPSK 9/10", 6.42), (12, "8PSK 3/5", 5.50),
            (13, "8PSK 2/3", 6.62), (14, "8PSK 3/4", 7.91), (15, "8PSK 5/6", 9.35), (16, "8PSK 8/9", 10.69),
            (17, "8PSK 9/10", 10.98),
        ];
        let only: Option<Vec<u8>> = std::env::var("QODA_SWEEP_CODES").ok().map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect());
        let measured: usize = std::env::var("QODA_SWEEP_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
        // Frames for acquisition and for the frequency estimates to settle; counted separately.
        const WARMUP: usize = 8;
        println!(
            "{:<10} {:>6} {:>8}  offset from spec (dB): ok/LDPC failed of {measured} frames after {WARMUP} warm-up frames [ok during warm-up]",
            "MODCOD", "spec", "QODA"
        );
        for &(modcod, name, spec) in &SPEC {
            if only.as_ref().is_some_and(|o| !o.contains(&modcod)) {
                continue;
            }
            // QODA_SWEEP_NOPILOTS=1 for frames without pilots; QODA_SWEEP_W=0.01 adds a carrier
            // offset (radians/symbol; 0.01 is 530 Hz at 333 kS/s).
            let pilots = std::env::var_os("QODA_SWEEP_NOPILOTS").is_none();
            let w: f32 = std::env::var("QODA_SWEEP_W").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let code = (modcod << 2) | pilots as u8;
            let frame_len = Pls::from_code(code).frame_len().unwrap();
            // Two more frames at the end: the last frames of a recording are not decoded (the next
            // header is needed to verify each one).
            let mut symbols = synthetic_frames(code, WARMUP + measured + 2);
            for (n, z) in symbols.iter_mut().enumerate() {
                *z *= Complex::from_polar(1.0, (w as f64 * n as f64 % TAU) as f32);
            }
            let mut row = String::new();
            let mut threshold = None;
            let mut offset = -1.0;
            while offset <= 4.0 {
                // The boundary falls in the middle of the first measured frame, which is decoded after it.
                let (s, early) = decode_esn0(&symbols, spec + offset, 7 + modcod as u64, WARMUP * frame_len + frame_len / 2);
                let ok = (s.frames_ok - early.frames_ok).min(measured as u64);
                // ok/failed: frames missing from both were lost before LDPC (sync).
                row += &format!(" {offset:+.1}:{ok}/{}[{}]", s.frames_failed - early.frames_failed, early.frames_ok);
                if std::env::var_os("QODA_SWEEP_SNR").is_some() {
                    row += &format!("({:.1})", s.snr_db - (spec + offset) as f32);
                }
                if ok >= measured as u64 {
                    threshold = Some(spec + offset);
                    break;
                }
                offset += 0.5;
            }
            let t = threshold.map_or("  >+4".to_string(), |t| format!("{t:>6.2}"));
            println!("{name:<10} {spec:>6.2} {t:>8} {row}");
        }
    }

    /// LDPC alone on ideal QPSK soft bits (no sync or carrier tracking): frames decoded out of
    /// `QODA_SWEEP_FRAMES` per Es/N0 offset from the spec threshold.
    /// `cargo test --release --lib ldpc_sweep -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn ldpc_sweep() {
        let frames: usize = std::env::var("QODA_SWEEP_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
        for (modcod, name, spec) in [(1u8, "QPSK 1/4", -2.35), (2, "QPSK 1/3", -1.24), (4, "QPSK 1/2", 1.00), (7, "QPSK 3/4", 4.03)] {
            let (_, rate) = Pls::from_code(modcod << 2).modulation_and_rate().unwrap();
            let ldpc = FecParams::new(rate, false).unwrap().ldpc();
            let mut rng = Lcg(modcod as u64);
            let mut row = String::new();
            let t0 = std::time::Instant::now();
            for step in -2..=6 {
                let offset = step as f64 * 0.5;
                let n0 = 10f64.powf(-(spec + offset) / 10.0);
                let sigma = (n0 / 2.0).sqrt() as f32;
                let a = std::f32::consts::FRAC_1_SQRT_2;
                let mut ok = 0;
                for _ in 0..frames {
                    let info: Vec<u8> = (0..ldpc.k).map(|_| rng.next_bit()).collect();
                    let word = ldpc.encode(&info);
                    let llr: Vec<f32> = word
                        .iter()
                        .map(|&b| {
                            let u1 = ((0..24).fold(0u32, |x, _| (x << 1) | rng.next_bit() as u32) as f32 + 0.5) / (1u32 << 24) as f32;
                            let u2 = ((0..24).fold(0u32, |x, _| (x << 1) | rng.next_bit() as u32) as f32 + 0.5) / (1u32 << 24) as f32;
                            let noise = (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos() * sigma;
                            let y = if b == 0 { a } else { -a } + noise;
                            2.0 * a * y / (sigma * sigma)
                        })
                        .collect();
                    if ldpc.decode(&llr, LDPC_MAX_ITERATIONS).converged {
                        ok += 1;
                    }
                }
                row += &format!(" {offset:+.1}:{ok}");
            }
            println!("{name:<10} {spec:>6.2} {row}  ({:.1} ms/frame)", t0.elapsed().as_secs_f64() * 1e3 / (9 * frames) as f64);
        }
    }

    #[test]
    fn decodes_synthetic_16apsk() {
        // 16APSK 3/4, short frame, with pilots.
        let s = decode(&synthetic_frames((19 << 2) | 3, 14), 5.5);
        assert!(s.frames_ok >= 4 && s.frames_failed == 0, "{} ✓ {} ✗", s.frames_ok, s.frames_failed);
    }
}
