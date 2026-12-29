//! Persistent user settings: a file of simple `key=value` lines.
//!
//! `%APPDATA%\QODA\settings.txt` on Windows, on other systems
//! `$XDG_CONFIG_HOME/qoda/settings.txt` or `~/.config/qoda/settings.txt`.

use std::path::PathBuf;

use crate::i18n::Lang;
use qoda::iio;
use qoda::ui::Design;

pub struct UserSettings {
    pub lang: Lang,
    pub design: Design,
    pub lnb_lo_mhz: f64,
    /// LO to return to after it was set to zero.
    pub saved_lo_mhz: f64,
    /// Audio volume, 1.0 = unchanged.
    pub volume: f32,
    pub auto_level: bool,
    pub muted: bool,
    /// What was used last, to continue there: device arguments, sample rate (MS/s), gain (dB, or
    /// None for automatic), centre and selected frequency (MHz), symbol rate (kS/s), roll-off.
    pub device: Option<String>,
    pub sample_rate_ms: f64,
    pub gain_db: Option<f64>,
    pub center_mhz: f64,
    pub selected_mhz: f64,
    pub symbol_rate_ks: f32,
    pub rolloff: f32,
    /// libiio URIs of added network receivers.
    pub network_devices: Vec<String>,
    /// Send the TS and telemetry over UDP while watching (see `monitor.rs`).
    pub monitor: bool,
    pub monitor_host: String,
    pub monitor_ts_port: u16,
    pub monitor_telemetry_port: u16,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            lang: Lang::En,
            design: Design::default(),
            lnb_lo_mhz: 9750.0,
            saved_lo_mhz: 9750.0,
            volume: 1.0,
            auto_level: false,
            muted: false,
            device: None,
            sample_rate_ms: 2.4,
            gain_db: Some(30.0),
            center_mhz: 10491.5,
            selected_mhz: 10491.5,
            symbol_rate_ks: 1500.0,
            rolloff: 0.25,
            network_devices: Vec::new(),
            monitor: false,
            monitor_host: qoda::monitor::DEFAULT_HOST.to_string(),
            monitor_ts_port: qoda::monitor::DEFAULT_TS_PORT,
            monitor_telemetry_port: qoda::monitor::DEFAULT_TELEMETRY_PORT,
        }
    }
}

/// Folder of the settings and the station log.
pub fn folder() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("QODA"));
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("qoda"))
}

fn path() -> Option<PathBuf> {
    Some(folder()?.join("settings.txt"))
}

impl UserSettings {
    /// Defaults are used if the file is missing or unreadable.
    pub fn load() -> Self {
        let mut s = Self::default();
        let Some(text) = path().and_then(|p| std::fs::read_to_string(p).ok()) else {
            return s;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            match key.trim() {
                "lang" => s.lang = Lang::from_code(value.trim()).unwrap_or(s.lang),
                "design" => s.design = Design::from_code(value.trim()).unwrap_or(s.design),
                "lnb_lo_mhz" => s.lnb_lo_mhz = value.trim().parse().unwrap_or(s.lnb_lo_mhz),
                "saved_lo_mhz" => s.saved_lo_mhz = value.trim().parse().unwrap_or(s.saved_lo_mhz),
                "volume" => s.volume = value.trim().parse().unwrap_or(s.volume),
                "auto_level" => s.auto_level = value.trim() == "1",
                "muted" => s.muted = value.trim() == "1",
                "device" if value.trim().starts_with("http") => s.device = Some(iio::uri(value)),
                "device" => s.device = Some(value.trim().to_string()),
                "sample_rate_ms" => s.sample_rate_ms = value.trim().parse().unwrap_or(s.sample_rate_ms),
                "gain_db" => s.gain_db = value.trim().parse().ok(),
                "center_mhz" => s.center_mhz = value.trim().parse().unwrap_or(s.center_mhz),
                "selected_mhz" => s.selected_mhz = value.trim().parse().unwrap_or(s.selected_mhz),
                "symbol_rate_ks" => s.symbol_rate_ks = value.trim().parse().unwrap_or(s.symbol_rate_ks),
                "rolloff" => s.rolloff = value.trim().parse().unwrap_or(s.rolloff),
                "network_device" => {
                    // Up to 0.3.0 an address typed as a web page was stored as it was.
                    let uri = iio::uri(value);
                    if !s.network_devices.contains(&uri) {
                        s.network_devices.push(uri);
                    }
                }
                "monitor" => s.monitor = value.trim() == "1",
                "monitor_host" if !value.trim().is_empty() => s.monitor_host = value.trim().to_string(),
                "monitor_ts_port" => s.monitor_ts_port = value.trim().parse().unwrap_or(s.monitor_ts_port),
                "monitor_telemetry_port" => {
                    s.monitor_telemetry_port = value.trim().parse().unwrap_or(s.monitor_telemetry_port)
                }
                _ => {}
            }
        }
        s
    }

    /// A save error must not affect the UI; it is silently ignored.
    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut text = format!(
            "lang={}\ndesign={}\nlnb_lo_mhz={}\nsaved_lo_mhz={}\nvolume={}\nauto_level={}\n",
            self.lang.code(),
            self.design.code(),
            self.lnb_lo_mhz,
            self.saved_lo_mhz,
            self.volume,
            u8::from(self.auto_level)
        );
        text += &format!(
            "monitor={}\nmonitor_host={}\nmonitor_ts_port={}\nmonitor_telemetry_port={}\n",
            u8::from(self.monitor),
            self.monitor_host,
            self.monitor_ts_port,
            self.monitor_telemetry_port
        );
        text += &format!(
            "muted={}\nsample_rate_ms={}\ngain_db={}\ncenter_mhz={:.6}\nselected_mhz={:.6}\nsymbol_rate_ks={}\nrolloff={}\n",
            u8::from(self.muted),
            self.sample_rate_ms,
            self.gain_db.map_or("auto".to_string(), |g| g.to_string()),
            self.center_mhz,
            self.selected_mhz,
            self.symbol_rate_ks,
            self.rolloff
        );
        if let Some(device) = &self.device {
            text += &format!("device={device}\n");
        }
        for uri in &self.network_devices {
            text += &format!("network_device={uri}\n");
        }
        let _ = std::fs::write(p, text);
    }
}
