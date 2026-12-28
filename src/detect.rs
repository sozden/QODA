//! Estimating signal parameters from the spectrum.
//!
//! DVB-S2 signals are shaped with a root raised cosine (RRC). The power spectrum
//! of such a signal has a raised cosine shape and falls to half of its peak
//! (-3 dB) at ±Rs/2. So the -3 dB bandwidth gives the symbol rate (Rs) directly,
//! independent of the roll-off. The total width down to the floor is
//! (1 + roll-off) × Rs.

/// Common symbol rates of QO-100 DATV signals (S/s).
const COMMON_SYMBOL_RATES: [f64; 9] = [
    33_000.0, 66_000.0, 125_000.0, 250_000.0, 333_000.0, 500_000.0, 1_000_000.0, 1_500_000.0, 2_000_000.0,
];
/// Relative difference allowed for rounding a measured rate to a common value.
const SNAP_TOLERANCE: f64 = 0.07;
/// Minimum level above the floor for something to count as a signal (dB). QPSK 1/2 decodes
/// about 1 dB above the floor, and a 60 cm dish shows the QO-100 beacon only ~4 dB above it.
const MIN_SNR_DB: f32 = 3.0;
/// The spectrum is smoothed over this width (Hz).
const SMOOTH_HZ: f64 = 10e3;
/// Regions wider than this are not signals (e.g. the transponder's noise hump).
const MAX_SYMBOL_RATE: f64 = 5e6;
/// Peaks narrower than this are not signals (e.g. the DC spike at the receiver's centre, or a
/// transmitter's LO leakage, which smoothing widens to about 20 kHz). QO-100's lowest common rate is 33 kS/s.
const MIN_SYMBOL_RATE: f64 = 25e3;
/// While searching for the floor, a valley is reached if the spectrum does not fall over this width (Hz).
const VALLEY_PATIENCE_HZ: f64 = 30e3;
/// The same on the signal's shoulder, as a share of its width: the receiver's filter can tilt a
/// wide signal at the edge of the band, and its shoulder then falls slowly.
const SHOULDER_PATIENCE_SHARE: f64 = 0.1;
/// A plateau centred in the spectrum and wider than this share of the sample rate is the
/// receiver's passband over the transponder noise, not a signal.
const PASSBAND_SHARE: f64 = 0.72;
/// The receiver's filter tilts a signal at the edge of the band by up to this much over its width (dB).
const MAX_TILT_DB: f64 = 5.0;
/// Next to the receiver's filter skirts a signal is whole if it ends within this share of the way
/// from the centre to the end of the spectrum.
const WHOLE_SHARE: f64 = 0.85;
/// Maximum number of signals searched for in a scan.
const MAX_SIGNALS: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    /// Offset of the signal's centre from the spectrum centre (Hz).
    pub center_offset_hz: f64,
    /// Symbol rate measured from the -3 dB width (S/s).
    pub measured_symbol_rate: f64,
    /// Common symbol rate, if close enough to the measured one.
    pub common_symbol_rate: Option<f64>,
    /// Rough roll-off estimate from the width down to the floor.
    pub rolloff: f32,
    /// Height of the flat top above the noise floor (dB).
    pub snr_db: f32,
    /// The signal reaches into the edge of the spectrum; the measurement may be incomplete.
    pub truncated: bool,
    /// The noise next to the signal is in the spectrum on at least one side. Without it `snr_db`
    /// is the height above the receiver's filter skirts.
    pub floor_seen: bool,
}

impl Detection {
    /// Returns the rounded common value if there is one, otherwise the measured value.
    pub fn symbol_rate(&self) -> f64 {
        self.common_symbol_rate.unwrap_or(self.measured_symbol_rate)
    }
}

/// The common symbol rate closest to a measured one, if it is anywhere near. Used when a decoder
/// does not lock at the measured rate.
pub fn nearest_common_rate(measured: f64) -> Option<f64> {
    let off = |r: &f64| (measured - r).abs() / r;
    COMMON_SYMBOL_RATES.iter().copied().min_by(|a, b| off(a).total_cmp(&off(b))).filter(|r| off(r) <= 0.2)
}

/// Searches a centred dB spectrum for the signal containing bin `guess`.
///
/// The measurement is local: the signal's flat top and −3 dB edges are found, and
/// the floor is taken from the valleys where the spectrum stops falling when walking
/// outwards from the edges (the higher of the two sides). This way, in wideband, the
/// difference between the transponder's noise hump and out-of-band does not skew the measurement.
pub fn detect(db: &[f32], sample_rate: f64, guess: usize) -> Option<Detection> {
    let n = db.len();
    if n < 16 || guess >= n {
        return None;
    }
    let bin_hz = sample_rate / n as f64;
    let s = smooth(db, bin_hz);
    detect_smoothed(&s, bin_hz, guess).map(|(d, _)| d)
}

/// Finds every signal in the spectrum: starting from the strongest point, marks the
/// band of each signal found and keeps searching in the remaining region. Results
/// are sorted by frequency.
pub fn scan(db: &[f32], sample_rate: f64) -> Vec<Detection> {
    let n = db.len();
    if n < 16 {
        return Vec::new();
    }
    let bin_hz = sample_rate / n as f64;
    let s = smooth(db, bin_hz);
    let mut sorted = s.clone();
    sorted.sort_by(f32::total_cmp);
    // Points not even 6 dB above the overall floor are not candidates.
    let min_level = sorted[n / 10] + MIN_SNR_DB;
    let patience = valley_patience(bin_hz);

    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| s[b].total_cmp(&s[a]));
    let mut covered = vec![false; n];
    let mut found = Vec::new();
    for i in order {
        if s[i] < min_level || found.len() >= MAX_SIGNALS {
            break;
        }
        if covered[i] {
            continue;
        }
        let span = match detect_smoothed(&s, bin_hz, i) {
            Some((d, span)) => {
                // Do not count a signal found again from its skirt a second time.
                let duplicate = found.iter().any(|f: &Detection| {
                    (f.center_offset_hz - d.center_offset_hz).abs() < f.measured_symbol_rate / 2.0
                });
                if !duplicate {
                    found.push(d);
                }
                span
            }
            None => (i.saturating_sub(patience), (i + patience).min(n - 1)),
        };
        covered[span.0..=span.1].fill(true);
    }
    found.sort_by(|a, b| a.center_offset_hz.total_cmp(&b.center_offset_hz));
    found
}

fn smooth(db: &[f32], bin_hz: f64) -> Vec<f32> {
    moving_average(db, ((SMOOTH_HZ / bin_hz).round() as usize).max(2))
}

fn valley_patience(bin_hz: f64) -> usize {
    ((VALLEY_PATIENCE_HZ / bin_hz).ceil() as usize).max(3)
}

/// Detection on the smoothed spectrum, together with the bins the signal occupies down to the floor.
fn detect_smoothed(s: &[f32], bin_hz: f64, guess: usize) -> Option<(Detection, (usize, usize))> {
    let n = s.len();
    // Peak level: first the clicked point, then the upper quarter between the −3 dB edges.
    let mut plateau = s[guess];
    let (mut left, mut right) = (0.0, 0.0);
    for _ in 0..3 {
        (left, right) = edges(s, guess, plateau - 3.0);
        let (a, b) = (left as usize, (right.ceil() as usize).clamp(left as usize + 1, n));
        let mut core = s[a..b].to_vec();
        core.sort_by(f32::total_cmp);
        plateau = core[core.len() * 3 / 4];
    }
    let measured = (right - left) * bin_hz;
    if !(MIN_SYMBOL_RATE..=MAX_SYMBOL_RATE).contains(&measured) || right - left < 3.0 {
        return None;
    }

    let patience = valley_patience(bin_hz);
    let shoulder = patience.max(((right - left) * SHOULDER_PATIENCE_SHARE) as usize);
    let (floor_left, end_left, valley_left) = valley(s, (left as usize).min(n - 1), -1, shoulder, patience);
    let (floor_right, end_right, valley_right) = valley(s, (right as usize).min(n - 1), 1, shoulder, patience);
    let floor = floor_left.max(floor_right);
    let snr = plateau - floor;
    if snr < MIN_SNR_DB {
        return None;
    }
    // Measure the width where the signal alone is at half its power. Plateau − 3 dB is that
    // point only if the noise is negligible; on a signal a few dB above the floor it lands near
    // the floor and takes in the skirts too, so subtract the noise power first.
    // The noise under the signal is taken as the mean of the two sides: on a transponder edge or
    // next to the receiver's filter slope the two differ, and the higher one makes the width too narrow.
    // Near the band's edge the filter also tilts the signal itself, which moves both edges the
    // same way and makes it look narrower; level it first.
    let (s, plateau) = level(s, left, right);
    let (floor_left, floor_right) = (s[valley_left], s[valley_right]);
    let lin = |db: f32| 10f64.powf(db as f64 / 10.0);
    let noise = (lin(floor_left) + lin(floor_right)) / 2.0;
    let half = (10.0 * ((lin(plateau) + noise) / 2.0).log10()) as f32;
    (left, right) = edges(&s, guess, half);
    let measured = (right - left) * bin_hz;
    if !(MIN_SYMBOL_RATE..=MAX_SYMBOL_RATE).contains(&measured) || right - left < 3.0 {
        return None;
    }
    // The receiver's own passband over the transponder's noise: inside the transponder the noise
    // stands above the receiver's filter skirts as a sharp-edged plateau in the middle of the
    // spectrum, about 0.77 of the sample rate wide (seen 3–4 dB high with 2.4 MS/s). No signal
    // one would watch fills that much of the window.
    let centre = (left + right) / 2.0 - n as f64 / 2.0;
    if (right - left) > PASSBAND_SHARE * n as f64 && centre.abs() < 0.05 * n as f64 {
        return None;
    }
    let (fl, fr) = edges(&s, guess, floor_left.max(floor_right) + 3.0_f32.min(snr / 2.0));
    let rolloff = (((fr - fl) / (right - left)) as f32 - 1.0).clamp(0.0, 0.5);
    let common = COMMON_SYMBOL_RATES
        .iter()
        .copied()
        .find(|r| ((measured - r) / r).abs() <= SNAP_TOLERANCE);

    // Where no floor was found on a side, the signal runs into the receiver's filter skirt. With
    // 2.4 MS/s that happens to every wide signal, wherever it is. One cut by the skirt measures
    // too narrow, and rarely a common rate.
    let reach = centre.abs() + common.unwrap_or(measured) * (1.0 + rolloff as f64) / 2.0 / bin_hz;
    let whole = !(end_left || end_right) || common.is_some() && reach <= WHOLE_SHARE * n as f64 / 2.0;

    let detection = Detection {
        center_offset_hz: ((left + right) / 2.0 - n as f64 / 2.0) * bin_hz,
        measured_symbol_rate: measured,
        common_symbol_rate: common,
        rolloff,
        snr_db: snr,
        truncated: !whole || fl <= 0.5 || fr >= n as f64 - 1.5,
        floor_seen: !(end_left && end_right),
    };
    // The signal's area extends to the valleys so the scan does not restart from the skirts.
    Some((detection, (valley_left, valley_right)))
}

/// The spectrum with the slope of a signal's flat top taken out around it, and the top's level then.
fn level(s: &[f32], left: f64, right: f64) -> (Vec<f32>, f32) {
    let (centre, width) = ((left + right) / 2.0, right - left);
    let median = |from: f64, to: f64| {
        let a = (from.round() as usize).min(s.len() - 1);
        let mut part = s[a..(to.round() as usize).clamp(a + 1, s.len())].to_vec();
        part.sort_by(f32::total_cmp);
        part[part.len() / 2]
    };
    // The inner 60 % is flat with every roll-off; its halves are 30 % of the width apart. Medians
    // are not misled by a carrier leaking through in the signal.
    let slope = (median(centre, centre + 0.3 * width) - median(centre - 0.3 * width, centre)) as f64 / (0.3 * width);
    // Steeper than the filter gets: this is the flank of something else, not a flat top.
    let slope = if (slope * width).abs() > MAX_TILT_DB { 0.0 } else { slope };
    let levelled = (0..s.len())
        .map(|i| s[i] - (slope * (i as f64 + 0.5 - centre).clamp(-0.6 * width, 0.6 * width)) as f32)
        .collect::<Vec<f32>>();
    let (a, b) = (left as usize, (right.ceil() as usize).clamp(left as usize + 1, s.len()));
    let mut core = levelled[a..b].to_vec();
    core.sort_by(f32::total_cmp);
    (levelled, core[core.len() * 3 / 4])
}

/// Walks from `start` in direction `dir` while the spectrum falls; stops when no new
/// minimum is found for `patience` bins, or `shoulder` bins in the first 3 dB. (minimum level, reached the end of the array, position of the minimum)
fn valley(s: &[f32], start: usize, dir: isize, shoulder: usize, patience: usize) -> (f32, bool, usize) {
    let mut i = start as isize;
    let (mut low, mut at) = (s[start], start);
    let mut since = 0;
    loop {
        i += dir;
        if i < 0 || i as usize >= s.len() {
            return (low, true, at);
        }
        let v = s[i as usize];
        if v < low - 0.3 {
            (low, at) = (v, i as usize);
            since = 0;
        } else {
            since += 1;
            if since >= if low > s[start] - 3.0 { shoulder } else { patience } {
                return (low, false, at);
            }
        }
    }
}

/// Left and right crossing points relative to the bin centres (fractional).
fn edges(s: &[f32], guess: usize, level: f32) -> (f64, f64) {
    let (l, r) = walk(s, guess, |v| v > level);
    let cross = |inside: usize, outside: Option<usize>| match outside {
        Some(o) => {
            let (a, b) = (s[inside], s[o]);
            let t = ((a - level) / (a - b)).clamp(0.0, 1.0) as f64;
            inside as f64 + t * (o as f64 - inside as f64)
        }
        None => inside as f64,
    };
    let left = cross(l, l.checked_sub(1));
    let right = cross(r, (r + 1 < s.len()).then_some(r + 1));
    // The distance between bin centres gives the width; add half a bin at each end.
    (left + 0.5, right + 0.5)
}

/// Walks from `start` in both directions while `inside` holds, returns the last bins where it held.
fn walk(s: &[f32], start: usize, inside: impl Fn(f32) -> bool) -> (usize, usize) {
    let mut l = start;
    while l > 0 && inside(s[l - 1]) {
        l -= 1;
    }
    let mut r = start;
    while r + 1 < s.len() && inside(s[r + 1]) {
        r += 1;
    }
    (l, r)
}

/// Moving average of a dB spectrum, taken over linear power. Averaging the dB values themselves
/// lets the deep floor pull a narrow signal's edges inwards (a 66 kS/s signal measured 58 kS/s).
fn moving_average(v: &[f32], half_width: usize) -> Vec<f32> {
    let lin: Vec<f64> = v.iter().map(|&db| 10f64.powf(db as f64 / 10.0)).collect();
    (0..v.len())
        .map(|i| {
            let a = i.saturating_sub(half_width);
            let b = (i + half_width + 1).min(v.len());
            (10.0 * (lin[a..b].iter().sum::<f64>() / (b - a) as f64).log10()) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Raised cosine power spectrum plus noise floor, in dB.
    fn rc_spectrum(n: usize, fs: f64, center: f64, rs: f64, alpha: f64, snr_db: f64) -> Vec<f32> {
        let peak = 10f64.powf(snr_db / 10.0);
        (0..n)
            .map(|i| {
                let f = ((i as f64 + 0.5) / n as f64 - 0.5) * fs - center;
                let a = f.abs();
                let lo = (1.0 - alpha) * rs / 2.0;
                let hi = (1.0 + alpha) * rs / 2.0;
                let h = if a <= lo {
                    1.0
                } else if a <= hi {
                    0.5 * (1.0 + (std::f64::consts::PI / (alpha * rs) * (a - lo)).cos())
                } else {
                    0.0
                };
                (10.0 * (1.0 + peak * h).log10()) as f32
            })
            .collect()
    }

    #[test]
    fn measures_symbol_rate_and_center() {
        let (n, fs) = (2048, 2.048e6);
        let db = rc_spectrum(n, fs, 100e3, 1.0e6, 0.35, 20.0);
        let d = detect(&db, fs, n / 2 + 100).expect("signal should be found");
        assert!((d.measured_symbol_rate - 1.0e6).abs() < 20e3, "{d:?}");
        assert!((d.center_offset_hz - 100e3).abs() < 5e3, "{d:?}");
        assert_eq!(d.common_symbol_rate, Some(1.0e6));
        assert!(!d.truncated);
    }

    #[test]
    fn narrow_signal_snaps_to_common_rate() {
        let (n, fs) = (2048, 2.048e6);
        let db = rc_spectrum(n, fs, -400e3, 333e3, 0.25, 15.0);
        let guess = n / 2 - 400;
        let d = detect(&db, fs, guess).expect("signal should be found");
        assert_eq!(d.common_symbol_rate, Some(333e3), "{d:?}");
    }

    /// The beacon as a 60 cm dish shows it: about 4 dB above the floor.
    #[test]
    fn finds_weak_signal() {
        let (n, fs) = (4096, 4e6);
        let db = rc_spectrum(n, fs, -50e3, 1.5e6, 0.2, 4.0);
        let d = detect(&db, fs, n / 2).expect("weak signal should be found");
        assert_eq!(d.common_symbol_rate, Some(1.5e6), "{d:?}");
    }

    /// 3 dB above the floor, plateau − 3 dB is at the floor: the width must still be Rs, not (1 + α)·Rs.
    #[test]
    fn measures_symbol_rate_of_signal_near_floor() {
        let (n, fs) = (4096, 4e6);
        let db = rc_spectrum(n, fs, 300e3, 500e3, 0.2, 3.0);
        let d = detect(&db, fs, n / 2 + 307).expect("signal should be found");
        assert!((d.measured_symbol_rate - 500e3).abs() < 15e3, "{d:?}");
        assert_eq!(d.common_symbol_rate, Some(500e3), "{d:?}");
    }

    /// The transponder noise through a 2.4 MS/s receiver: a 3.5 dB plateau 0.78 of the window wide.
    #[test]
    fn ignores_receiver_passband_over_transponder_noise() {
        let (n, fs) = (4096, 2.4e6);
        let db: Vec<f32> = (0..n)
            .map(|i| {
                let f = ((i as f64 + 0.5) / n as f64 - 0.5) * fs;
                if f.abs() < 0.39 * fs { -60.0 + 3.5 } else { -60.0 }
            })
            .collect();
        assert_eq!(detect(&db, fs, n / 2), None);
        assert!(scan(&db, fs).is_empty());
    }

    #[test]
    fn noise_only_finds_nothing() {
        let db = vec![-60.0; 1024];
        assert_eq!(detect(&db, 2.048e6, 512), None);
        assert!(scan(&db, 2.048e6).is_empty());
    }

    /// Wideband: out-of-band floor, an 8 MHz transponder hump and two signals inside it.
    #[test]
    fn scan_finds_signals_inside_transponder_hump() {
        let (n, fs) = (2048, 10e6);
        let a = rc_spectrum(n, fs, -3.25e6, 1.5e6, 0.2, 18.0);
        let b = rc_spectrum(n, fs, 1.0e6, 500e3, 0.2, 15.0);
        let db: Vec<f32> = (0..n)
            .map(|i| {
                let f = ((i as f64 + 0.5) / n as f64 - 0.5) * fs;
                let hump = if f.abs() < 4.0e6 { 7.0 } else { 0.0 };
                // Add linear powers: floor 1, hump and signals on top of it.
                let lin = 10f64.powf(hump / 10.0) + 10f64.powf(a[i] as f64 / 10.0) - 1.0 + 10f64.powf(b[i] as f64 / 10.0) - 1.0;
                (10.0 * lin.log10() - 60.0) as f32
            })
            .collect();
        let found = scan(&db, fs);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!((found[0].center_offset_hz + 3.25e6).abs() < 30e3, "{found:?}");
        assert_eq!(found[0].common_symbol_rate, Some(1.5e6), "{found:?}");
        assert!((found[1].center_offset_hz - 1.0e6).abs() < 30e3, "{found:?}");
        assert_eq!(found[1].common_symbol_rate, Some(500e3), "{found:?}");
    }

    /// Gain (dB) of a filter given by points at offsets (MHz) from the band's centre.
    fn filter_gain(points: &[(f64, f64)], f: f64) -> f64 {
        let (first, last) = (points[0], points[points.len() - 1]);
        if f <= first.0 || f >= last.0 {
            return if f <= first.0 { first.1 } else { last.1 };
        }
        let w = points.windows(2).find(|w| f < w[1].0).unwrap();
        w[0].1 + (w[1].1 - w[0].1) * (f - w[0].0) / (w[1].0 - w[0].0)
    }

    /// A station at the upper edge of a 10 MS/s band, 4 MHz off the centre: the receiver's filter
    /// lowers its right side by 2 dB, and at −3 dB it looks only 305 kHz wide.
    #[test]
    fn measures_symbol_rate_of_a_signal_tilted_by_the_receivers_filter() {
        // As seen with a LibreSDR on DH1RK's broadcast.
        const FILTER: [(f64, f64); 10] = [
            (3.75, 0.0), (3.85, -0.1), (3.95, -0.4), (4.0, -0.8), (4.05, -1.4), (4.1, -2.0),
            (4.15, -2.9), (4.2, -4.0), (4.3, -5.5), (4.4, -7.0),
        ];
        let (n, fs) = (4096, 10e6);
        let mut seed = 1u32;
        for mirrored in [1.0, -1.0] {
            let signal = rc_spectrum(n, fs, mirrored * 4.0e6, 333e3, 0.2, 8.0);
            for round in 0..500 {
                let db: Vec<f32> = (0..n)
                    .map(|i| {
                        let f = ((i as f64 + 0.5) / n as f64 - 0.5) * 10.0;
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let ripple = ((seed >> 16) as f64 / 32_768.0 - 1.0) * 0.5;
                        signal[i] + (filter_gain(&FILTER, f * mirrored) + ripple) as f32
                    })
                    .collect();
                let found = scan(&db, fs);
                assert_eq!(found.len(), 1, "round {round}: {found:?}");
                assert_eq!(found[0].common_symbol_rate, Some(333e3), "round {round}: {found:?}");
                assert!((found[0].center_offset_hz.abs() - 4.0e6).abs() < 12e3, "round {round}: {found:?}");
            }
        }
    }

    /// With 2.4 MS/s the receiver's filter skirts are close to every wide signal.
    #[test]
    fn a_whole_signal_next_to_the_filter_skirts_is_not_truncated() {
        // As seen with an RTL-SDR (R820T).
        const FILTER: [(f64, f64); 8] =
            [(-1.2, -30.0), (-1.09, -8.0), (-1.01, -2.0), (-0.94, 0.0), (0.94, 0.0), (1.01, -2.0), (1.09, -8.0), (1.2, -30.0)];
        let (n, fs) = (4096, 2.4e6);
        let found = |offset: f64, rs: f64| {
            let signal = rc_spectrum(n, fs, offset, rs, 0.2, 10.0);
            let db: Vec<f32> =
                (0..n).map(|i| signal[i] + filter_gain(&FILTER, ((i as f64 + 0.5) / n as f64 - 0.5) * 2.4) as f32).collect();
            scan(&db, fs).into_iter().max_by(|a, b| a.measured_symbol_rate.total_cmp(&b.measured_symbol_rate)).expect("a signal")
        };
        for (offset, rs) in [(0.0, 1.5e6), (0.05e6, 1.5e6), (-0.05e6, 1.5e6), (0.6e6, 500e3), (-0.6e6, 500e3), (0.0, 500e3)] {
            let d = found(offset, rs);
            assert!(!d.truncated && d.common_symbol_rate == Some(rs), "{offset}: {d:?}");
            assert!((d.center_offset_hz - offset).abs() < 20e3, "{offset}: {d:?}");
        }
        // Half of it is outside.
        for offset in [1.1e6, -1.1e6] {
            assert!(found(offset, 500e3).truncated, "{offset}: {:?}", found(offset, 500e3));
        }
    }

    /// The QO-100 beacon at the lower edge of a 10 MS/s band: the receiver's filter tilts its left
    /// shoulder so gently that the search for the floor must not stop there.
    #[test]
    fn measures_level_of_a_beacon_tilted_by_the_receivers_filter() {
        // Offset from the band's centre (MHz) and the filter's gain (dB), as seen with a LibreSDR.
        const FILTER: [(f64, f64); 11] = [
            (-5.0, -9.2), (-4.81, -8.3), (-4.64, -6.1), (-4.47, -5.0), (-4.3, -3.3), (-4.13, -2.0),
            (-3.96, -1.3), (-3.79, -0.9), (-3.62, -0.5), (-3.45, -0.2), (-3.28, 0.0),
        ];
        let (n, fs) = (4096, 10e6);
        let beacon = rc_spectrum(n, fs, -3.75e6, 1.5e6, 0.2, 9.5);
        let mut seed = 1u32;
        for round in 0..1000 {
            let db: Vec<f32> = (0..n)
                .map(|i| {
                    let f = ((i as f64 + 0.5) / n as f64 - 0.5) * 10.0;
                    let gain = filter_gain(&FILTER, f);
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let ripple = ((seed >> 16) as f64 / 32_768.0 - 1.0) * 0.5;
                    beacon[i] + (gain + ripple) as f32
                })
                .collect();
            let found = scan(&db, fs);
            assert_eq!(found.len(), 1, "round {round}: {found:?}");
            assert!((9.0..10.5).contains(&found[0].snr_db) && !found[0].truncated, "round {round}: {found:?}");
        }
    }
}
