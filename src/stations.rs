//! Log of the stations received: one line per call sign in `stations.csv`, next to the settings.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const HEADER: &str = "call,provider,frequency_mhz,symbol_rate_ks,mode,best_snr_db,first_seen_utc,last_seen_utc";

#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    /// Service name of the broadcast, usually the call sign.
    pub call: String,
    pub provider: String,
    /// Where it was seen last.
    pub frequency_mhz: f64,
    pub symbol_rate_ks: f32,
    /// e.g. "QPSK 4/5"
    pub mode: String,
    pub best_snr_db: f32,
    /// "2026-12-27 14:05", UTC.
    pub first_seen: String,
    pub last_seen: String,
}

pub struct StationLog {
    /// Most recently seen first.
    pub stations: Vec<Station>,
    path: Option<PathBuf>,
}

impl StationLog {
    pub fn load(path: Option<PathBuf>) -> Self {
        let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let mut stations: Vec<Station> = text.lines().skip(1).filter_map(parse).collect();
        sort(&mut stations);
        Self { stations, path }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    /// Adds the station or updates its line, and saves when something other than the SNR changed.
    pub fn seen(&mut self, new: Station) {
        let save = match self.stations.iter_mut().find(|s| s.call == new.call) {
            Some(old) => {
                let updated = Station {
                    best_snr_db: old.best_snr_db.max(new.best_snr_db),
                    first_seen: old.first_seen.clone(),
                    ..new
                };
                let save = Station { best_snr_db: old.best_snr_db, ..updated.clone() } != *old;
                *old = updated;
                save
            }
            None => {
                self.stations.push(new);
                true
            }
        };
        if save {
            sort(&mut self.stations);
            self.save();
        }
    }

    pub fn remove(&mut self, call: &str) {
        self.stations.retain(|s| s.call != call);
        self.save();
    }

    /// A save error must not affect watching; it is silently ignored.
    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let lines: String = self.stations.iter().map(|s| format(s) + "\n").collect();
        let _ = std::fs::write(path, format!("{HEADER}\n{lines}"));
    }
}

fn sort(stations: &mut [Station]) {
    stations.sort_by(|a, b| b.last_seen.cmp(&a.last_seen).then_with(|| a.call.cmp(&b.call)));
}

fn format(s: &Station) -> String {
    // The names come off the air: commas, quotes and line breaks must not break the file.
    let clean = |t: &str| t.chars().map(|c| if matches!(c, ',' | '"') || c.is_control() { ' ' } else { c }).collect::<String>();
    format!(
        "{},{},{:.3},{:.0},{},{:.1},{},{}",
        clean(&s.call),
        clean(&s.provider),
        s.frequency_mhz,
        s.symbol_rate_ks,
        clean(&s.mode),
        s.best_snr_db,
        s.first_seen,
        s.last_seen
    )
}

fn parse(line: &str) -> Option<Station> {
    let f: Vec<&str> = line.split(',').collect();
    let [call, provider, mhz, rs, mode, snr, first, last] = f[..] else { return None };
    Some(Station {
        call: call.into(),
        provider: provider.into(),
        frequency_mhz: mhz.parse().ok()?,
        symbol_rate_ks: rs.parse().ok()?,
        mode: mode.into(),
        best_snr_db: snr.parse().ok()?,
        first_seen: first.into(),
        last_seen: last.into(),
    })
}

/// The current time as (year, month, day, hour, minute, second), UTC.
fn utc_now() -> (i64, u32, u32, u32, u32, u32) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (y, m, d) = civil_date(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400) as u32;
    (y, m, d, s / 3600, s / 60 % 60, s % 60)
}

/// "2026-12-27 14:05", UTC.
pub fn utc_minute() -> String {
    let (y, mo, d, h, mi, _) = utc_now();
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

/// "20261227-140509", UTC, for file names.
pub fn utc_stamp() -> String {
    let (y, mo, d, h, mi, s) = utc_now();
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// Gregorian date of a day counted from 1970-01-01.
fn civil_date(days: i64) -> (i64, u32, u32) {
    // Years counted from March, so the leap day comes last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station(call: &str, snr: f32, time: &str) -> Station {
        Station {
            call: call.into(),
            provider: "QARS".into(),
            frequency_mhz: 10491.525,
            symbol_rate_ks: 1500.0,
            mode: "QPSK 4/5".into(),
            best_snr_db: snr,
            first_seen: time.into(),
            last_seen: time.into(),
        }
    }

    #[test]
    fn dates() {
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(11_016), (2000, 2, 29));
        assert_eq!(civil_date(20_814), (2026, 12, 27));
    }

    #[test]
    fn seeing_a_station_again_keeps_the_first_time_and_the_best_snr() {
        let mut log = StationLog::load(None);
        log.seen(station("A71A", 10.0, "2026-12-27 10:00"));
        log.seen(station("TA4SO", 4.0, "2026-12-27 11:00"));
        log.seen(station("A71A", 8.0, "2026-12-27 12:00"));
        assert_eq!(log.stations.len(), 2);
        let a = &log.stations[0];
        assert_eq!((a.call.as_str(), a.best_snr_db), ("A71A", 10.0));
        assert_eq!((a.first_seen.as_str(), a.last_seen.as_str()), ("2026-12-27 10:00", "2026-12-27 12:00"));
    }

    #[test]
    fn lines_round_trip_and_names_cannot_break_them() {
        let s = station("A71A", 10.5, "2026-12-27 10:00");
        assert_eq!(parse(&format(&s)), Some(s.clone()));
        let odd = Station { provider: "a,\"b\"\nc".into(), ..s };
        assert_eq!(parse(&format(&odd)).unwrap().provider, "a  b  c");
    }
}
