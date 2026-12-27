//! Settings of the SDRplay RSP receivers, which SoapySDR's sdrplay module leaves to the program.
//!
//! The module has no gain but two gain *reductions*: `IFGR` (20–59 dB) and `RFGR`, a step
//! number whose decibels depend on the model and the frequency. QODA shows one gain value,
//! where more is more, and splits it between the two.

/// Largest reduction used (dB): the smallest RF steps plus the whole IF range.
pub const MAX_GAIN: f64 = 65.0;
const IF_MIN: f64 = 20.0;
const IF_MAX: f64 = 59.0;
/// RF step used with automatic gain, which adjusts only the IF part: one step down from
/// full gain, as an LNB is a strong source.
const AUTO_RF_STEP: usize = 1;

/// Sample rates (MS/s). Below 5 MS/s the tuner's filter is either narrower than the beacon
/// (1.5 MHz) or wider than the sampled band (5 MHz); above 10 the USB 2.0 link is at its limit.
pub const SAMPLE_RATES: &[f64] = &[5.0, 6.0, 7.0, 8.0, 9.0, 10.0];

/// Reduction (dB) of the first RF steps below 420 MHz, below 1 GHz and above, from section 5
/// of the SDRplay API specification 3.15. Further steps are not needed at an LNB's output.
type RfSteps = [[f64; 4]; 3];
const RSP1: RfSteps = [[0.0, 24.0, 19.0, 43.0], [0.0, 7.0, 19.0, 26.0], [0.0, 5.0, 19.0, 24.0]];
/// RSP1A, RSP1B and RSPduo.
const RSP1A: RfSteps = [[0.0, 6.0, 12.0, 18.0], [0.0, 7.0, 13.0, 19.0], [0.0, 6.0, 12.0, 20.0]];
const RSP2: RfSteps = [[0.0, 10.0, 15.0, 21.0], [0.0, 7.0, 10.0, 17.0], [0.0, 5.0, 21.0, 15.0]];
const RSPDX: RfSteps = [[0.0, 3.0, 6.0, 9.0], [0.0, 7.0, 10.0, 13.0], [0.0, 5.0, 8.0, 11.0]];

/// Gain settings of one RSP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rsp {
    steps: &'static RfSteps,
}

impl Rsp {
    /// `hardware_key` is the model name the module reports, e.g. "RSP1".
    pub fn new(hardware_key: &str) -> Self {
        let steps = match hardware_key {
            "RSP1" => &RSP1,
            "RSP2" => &RSP2,
            k if k.starts_with("RSPdx") => &RSPDX,
            _ => &RSP1A,
        };
        Self { steps }
    }

    fn band(hz: f64) -> usize {
        match hz {
            hz if hz < 420e6 => 0,
            hz if hz < 1000e6 => 1,
            _ => 2,
        }
    }

    /// Whether the same gain needs other steps at the new frequency.
    pub fn band_changes(from_hz: f64, to_hz: f64) -> bool {
        Self::band(from_hz) != Self::band(to_hz)
    }

    /// The `(RFGR, IFGR)` values for a gain (dB), or for automatic gain, where IFGR is not used.
    pub fn reduction(self, gain: Option<f64>, hz: f64) -> (f64, Option<f64>) {
        let Some(gain) = gain else { return (AUTO_RF_STEP as f64, None) };
        let steps = &self.steps[Self::band(hz)];
        let total = MAX_GAIN - gain.clamp(0.0, MAX_GAIN);
        // About half of the reduction comes before the mixer, more if the IF range runs out.
        let fits = |rf: f64| rf <= total && total - rf <= IF_MAX - IF_MIN;
        let (step, &rf) = steps
            .iter()
            .enumerate()
            .filter(|&(_, &rf)| fits(rf))
            .min_by(|a, b| (a.1 - total / 2.0).abs().total_cmp(&(b.1 - total / 2.0).abs()))
            // Models with small steps cannot reduce this much with four of them.
            .unwrap_or_else(|| steps.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap());
        (step as f64, Some((IF_MIN + total - rf).clamp(IF_MIN, IF_MAX).round()))
    }
}

/// Filter bandwidth (Hz) for a sample rate: the widest that fits in it.
pub fn bandwidth(sample_rate: f64) -> f64 {
    [8e6, 7e6, 6e6].into_iter().find(|&b| b <= sample_rate).unwrap_or(5e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reduction_db(rsp: Rsp, gain: f64, hz: f64) -> f64 {
        let (step, if_db) = rsp.reduction(Some(gain), hz);
        rsp.steps[Rsp::band(hz)][step as usize] + if_db.unwrap() - IF_MIN
    }

    #[test]
    fn more_gain_is_less_reduction() {
        for model in ["RSP1", "RSP1A", "RSP1B", "RSP2", "RSPduo", "RSPdx", "RSPdx-R2"] {
            let rsp = Rsp::new(model);
            for hz in [300e6, 741e6, 1290e6] {
                let mut last = f64::INFINITY;
                for gain in 0..=MAX_GAIN as i32 {
                    let (step, if_db) = rsp.reduction(Some(gain as f64), hz);
                    assert!((0.0..=3.0).contains(&step) && (IF_MIN..=IF_MAX).contains(&if_db.unwrap()));
                    let db = reduction_db(rsp, gain as f64, hz);
                    assert!(db <= last, "{model} {hz} {gain} dB: {db} after {last}");
                    last = db;
                }
                assert_eq!(last, 0.0);
            }
        }
    }

    /// At the first IF of a QO-100 LNB every value on the slider is reached exactly.
    #[test]
    fn rsp1_reaches_every_gain() {
        let rsp = Rsp::new("RSP1");
        for gain in 0..=65 {
            assert_eq!(reduction_db(rsp, gain as f64, 741e6), 65.0 - gain as f64);
        }
        assert_eq!(rsp.reduction(Some(65.0), 741e6), (0.0, Some(20.0)));
        assert_eq!(rsp.reduction(Some(0.0), 741e6), (3.0, Some(59.0)));
        assert_eq!(rsp.reduction(None, 741e6), (1.0, None));
    }

    #[test]
    fn filter_fits_the_rate() {
        for &r in SAMPLE_RATES {
            assert!(bandwidth(r * 1e6) <= r * 1e6);
        }
        assert_eq!(bandwidth(10e6), 8e6);
    }
}
