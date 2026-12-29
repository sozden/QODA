//! UI languages. Each language is a [`Strings`] table holding every UI text;
//! to add a language, translate a copy of the `EN` table and add a value to
//! [`Lang`] plus its `strings`/`code`/`native_name` mappings.
//!
//! Texts containing `{}` are templates filled in order with [`fill`].

use std::fmt::Display;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Tr,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Tr];

    pub fn strings(self) -> &'static Strings {
        match self {
            Lang::En => &EN,
            Lang::Tr => &TR,
        }
    }

    /// Code used in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Tr => "tr",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The language's name in that language (shown in the selector).
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Tr => "Türkçe",
        }
    }
}

/// Fills the `{}` places of the template with `args` in order.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut args = args.iter();
    let mut rest = template;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = args.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

pub struct Strings {
    pub language: &'static str,
    pub design: &'static str,
    pub design_graphite: &'static str,
    pub design_studio: &'static str,
    pub design_light: &'static str,
    pub app_subtitle: &'static str,
    pub yatolye_tooltip: &'static str,

    // Header
    pub tuner_tooltip: &'static str,
    pub watch: &'static str,
    pub stop_watching: &'static str,
    pub watch_tooltip: &'static str,
    pub start_receiver: &'static str,
    pub mosaic_on: &'static str,
    pub mosaic_off: &'static str,
    pub mosaic_tooltip: &'static str,
    pub mosaic_picture: &'static str,
    pub mosaic_picture_main: &'static str,
    pub mosaic_waiting: &'static str,
    pub stop_receiver: &'static str,

    // Card titles
    pub card_service: &'static str,
    pub card_receiver: &'static str,
    pub card_frequency: &'static str,
    pub card_broadcast: &'static str,
    pub card_watch: &'static str,
    pub card_recording: &'static str,
    pub card_monitor: &'static str,
    pub card_snr: &'static str,
    pub card_constellation: &'static str,
    pub card_details: &'static str,
    pub card_warnings: &'static str,
    pub tab_signal: &'static str,
    pub tab_stations: &'static str,

    // Receiver and frequency
    pub network_hint: &'static str,
    pub network_tooltip: &'static str,
    pub add: &'static str,
    pub no_receiver: &'static str,
    pub find_receivers: &'static str,
    pub find_receivers_tooltip: &'static str,
    pub add_address: &'static str,
    /// {} = sample rate (MS/s)
    pub playing_recording: &'static str,
    pub sample_rate: &'static str,
    pub gain: &'static str,
    pub auto_gain: &'static str,
    pub lnb_lo: &'static str,
    pub lo_none: &'static str,
    pub lo_presets_tooltip: &'static str,
    pub lo_zero_tooltip: &'static str,
    pub lo_restore_tooltip: &'static str,
    pub volume: &'static str,
    pub auto_level: &'static str,
    pub auto_level_tooltip: &'static str,
    pub center_rf: &'static str,
    pub intermediate_frequency: &'static str,
    pub wideband: &'static str,
    pub wideband_tooltip: &'static str,
    pub wideband_unavailable: &'static str,
    pub narrowband: &'static str,
    pub narrowband_tooltip: &'static str,

    // Signal
    pub uplink: &'static str,
    pub uplink_tooltip: &'static str,
    pub symbol_rate: &'static str,
    pub rolloff: &'static str,
    pub bandwidth: &'static str,
    pub auto_detect: &'static str,
    pub auto_detect_tooltip: &'static str,
    pub center: &'static str,
    pub center_tooltip: &'static str,
    pub broadcast_hint: &'static str,
    /// {} = measured symbol rate (kS/s)
    pub measured: &'static str,
    pub near_edge: &'static str,

    // Watching
    pub monitor_output: &'static str,
    pub how_to_start: &'static str,
    pub how_to_watch: &'static str,
    /// {} = host, {} = TS port, {} = telemetry port
    pub monitor_tooltip: &'static str,
    pub locked: &'static str,
    pub too_weak: &'static str,
    pub too_weak_tooltip: &'static str,
    pub searching: &'static str,
    pub margin: &'static str,
    /// {} = required SNR (dB)
    pub margin_tooltip: &'static str,
    pub last_two_minutes: &'static str,
    pub metric_carrier: &'static str,
    pub metric_frames_ok: &'static str,
    pub metric_frames_failed: &'static str,
    pub metric_ts_packets: &'static str,
    pub metric_ldpc: &'static str,
    pub metric_cc: &'static str,
    pub warn_link: &'static str,
    /// {} = count
    pub warn_source: &'static str,
    pub narrow_now: &'static str,
    /// Sample rate in MS/s.
    pub lower_rate: &'static str,
    pub link_losing: &'static str,
    pub link_tooltip: &'static str,
    pub warn_unsupported: &'static str,
    pub warn_iq_dropped: &'static str,
    pub warn_ts_dropped: &'static str,
    pub ffmpeg_missing: &'static str,
    pub ffplay_missing: &'static str,
    /// {} = program name, {} = error
    pub player_start_failed: &'static str,
    pub player_closed: &'static str,

    // Recording
    pub record: &'static str,
    pub stop_recording: &'static str,
    pub record_tooltip: &'static str,
    pub open_folder: &'static str,
    pub play_recording: &'static str,
    pub play_recording_tooltip: &'static str,
    pub no_recordings: &'static str,
    pub no_stations: &'static str,
    /// {} = provider, {} = first seen, {} = last seen
    pub station_tooltip: &'static str,
    pub stations_note: &'static str,
    pub remove_station: &'static str,
    pub open_log: &'static str,

    // Video and spectrum
    pub video_waiting: &'static str,
    pub video_unknown: &'static str,
    pub video_searching: &'static str,
    pub fullscreen_tooltip: &'static str,
    pub mute_tooltip: &'static str,
    pub snapshot_tooltip: &'static str,
    pub record_ts_tooltip: &'static str,
    pub stop_ts_tooltip: &'static str,
    pub signals_none: &'static str,
    pub signal_tooltip: &'static str,
    pub signals_off: &'static str,
    /// {} = MHz
    pub signal_tooltip_beacon: &'static str,
    /// {} = MHz
    pub signal_too_strong: &'static str,

    // Frame and stream descriptions
    pub frame_normal: &'static str,
    pub frame_short: &'static str,
    pub pilots_on: &'static str,
    pub pilots_off: &'static str,
    pub frame_dummy: &'static str,
    /// {} = MODCOD number
    pub modcod_reserved: &'static str,
    pub stream_video: &'static str,
    pub stream_audio: &'static str,
    pub stream_data: &'static str,

    // Status bar
    pub status_no_device: &'static str,
    /// {} = number of devices
    pub status_devices: &'static str,
    /// {} = device name
    pub status_connecting: &'static str,
    pub status_opened: &'static str,
    pub status_stopped: &'static str,
    pub status_searching: &'static str,
    /// {} = address
    pub status_no_answer: &'static str,
    /// {} = file path
    pub status_saved: &'static str,
    pub status_saved_in_part: &'static str,
    /// {} = error
    pub status_error: &'static str,
    pub status_recording_open: &'static str,
    pub status_recording_write: &'static str,
    /// {} = MHz
    pub status_no_signal: &'static str,
}

pub static EN: Strings = Strings {
    language: "Language",
    design: "Design",
    design_graphite: "Graphite",
    design_studio: "Studio",
    design_light: "Light",
    app_subtitle: "QO-100 DATV Receiver",
    yatolye_tooltip: "yeniden atölye working group",

    tuner_tooltip: "Scroll over a digit, or click its upper or lower half, to change it",
    watch: "▶  Watch",
    stop_watching: "■  Stop",
    watch_tooltip: "Decode the selected broadcast as DVB-S2 and show the video",
    start_receiver: "Start receiver",
    mosaic_on: "Show all",
    mosaic_off: "Show one",
    mosaic_tooltip: "Show all broadcasts in the spectrum at once, or only the watched one",
    mosaic_picture: "Click to hear this broadcast, double-click to watch it alone",
    mosaic_picture_main: "The sound comes from this broadcast; double-click to watch it alone",
    mosaic_waiting: "Looking for broadcasts…",
    stop_receiver: "Stop receiver",

    card_service: "Service",
    card_receiver: "Receiver",
    card_frequency: "Frequency",
    card_broadcast: "Broadcast",
    card_watch: "Watch",
    card_recording: "Recordings",
    card_monitor: "Monitor output",
    card_snr: "SNR",
    card_constellation: "Constellation",
    card_details: "Details",
    card_warnings: "Attention",
    tab_signal: "Signal",
    tab_stations: "Stations",

    network_hint: "Pluto/LibreSDR IP, e.g. 192.168.2.1",
    network_tooltip: "Add a Pluto or LibreSDR on the network by its IP address (or a libiio URI)",
    add: "Add",
    no_receiver: "No receiver",
    find_receivers: "Find receivers",
    find_receivers_tooltip: "Look for RTL-SDR and other SoapySDR receivers, and for Pluto and LibreSDR on USB and the local network",
    add_address: "Add by address…",
    playing_recording: "Recording, {} MS/s",
    sample_rate: "Sample rate",
    gain: "Gain",
    auto_gain: "Auto",
    lnb_lo: "LNB LO",
    lo_none: "0 MHz · no LNB (RF straight into the receiver)",
    lo_presets_tooltip: "Common LNB LO frequencies",
    lo_zero_tooltip: "Set the LO to 0 (frequencies are then the receiver's own)",
    lo_restore_tooltip: "Back to the previous LO",
    volume: "Volume",
    auto_level: "Automatic level",
    auto_level_tooltip: "Keeps the loudness about the same from broadcast to broadcast",
    center_rf: "Center RF",
    intermediate_frequency: "IF",
    wideband: "Whole wideband transponder",
    wideband_tooltip: "Switch to the highest sample rate and center on the QO-100 wideband transponder (10491–10499.5 MHz) to see all of it",
    wideband_unavailable: "Needs a receiver that can sample at 10 MS/s or more (Pluto/LibreSDR over gigabit Ethernet)",
    narrowband: "Back to the previous view",
    narrowband_tooltip: "Return to the sample rate and frequency used before the wideband view",
    uplink: "Uplink (TX)",
    uplink_tooltip: "Frequency a station transmits on (2.4 GHz) to appear at this downlink frequency: downlink − 8089.5 MHz. For information only; QODA does not transmit.",

    symbol_rate: "Symbol rate",
    rolloff: "Roll-off",
    bandwidth: "Bandwidth",
    auto_detect: "Auto detect",
    auto_detect_tooltip: "Detect the parameters of the broadcast at the selected frequency from the spectrum",
    center: "Center",
    center_tooltip: "Tune the receiver to the selected broadcast",
    broadcast_hint: "Click a broadcast in the spectrum; double-click centers it, the wheel moves the selection, dragging moves the receiver.",
    measured: "Measured {} kS/s",
    near_edge: " · at the edge of the band, center it",

    monitor_output: "Monitor output (UDP)",
    how_to_start: "Choose your receiver on the left and press Start receiver.",
    how_to_watch: "Click a broadcast in the spectrum and press Watch.",
    monitor_tooltip: "Sends the decoded TS to {}:{} (VLC: udp://@:port) and the telemetry to port {}, for an external monitor such as DATV-Monitor on an M5Stack Core2",
    locked: "Locked",
    too_weak: "Signal too weak",
    too_weak_tooltip: "Frames are found but none decode: the SNR is below what this modulation and code rate need. A larger dish or a broadcast with a lower code rate or symbol rate helps.",
    searching: "Searching for sync",
    margin: "margin",
    margin_tooltip: "How far the SNR is above what this modulation and code rate need at least ({} dB)",
    last_two_minutes: "last 2 minutes",
    metric_carrier: "Carrier",
    metric_frames_ok: "Frames OK",
    metric_frames_failed: "Frames lost",
    metric_ts_packets: "TS packets",
    metric_ldpc: "LDPC iterations",
    metric_cc: "Continuity errors",
    warn_link: "The receiver is losing samples on its way to the computer, which breaks the picture. Lower the sample rate.",
    warn_source: "The broadcast itself is missing packets ({} so far): the picture may stay broken although your reception is good.",
    narrow_now: "Narrow to this broadcast",
    lower_rate: "Lower to {} MS/s",
    link_losing: "losing samples",
    link_tooltip: "Samples arriving from the receiver per second",
    warn_unsupported: "{} frames in an unsupported modulation",
    warn_iq_dropped: "{} IQ blocks dropped",
    warn_ts_dropped: "{} TS chunks dropped",
    ffmpeg_missing: if cfg!(windows) {
        "FFmpeg not found. Install it with \"winget install Gyan.FFmpeg\" or put ffmpeg.exe and ffplay.exe next to qoda.exe"
    } else {
        "FFmpeg not found. Install it with your package manager, e.g. \"sudo apt install ffmpeg\""
    },
    ffplay_missing: "ffplay not found, audio is off",
    player_start_failed: "Could not start {}: {}",
    player_closed: "Player closed",

    record: "Record IQ",
    stop_recording: "■  Stop recording",
    record_tooltip: "Save raw IQ samples as SigMF in the recordings folder. Changing the frequency or sample rate ends the recording.",
    open_folder: "Open the recordings folder",
    play_recording: "Play an IQ recording…",
    play_recording_tooltip: "Plays a SigMF recording as if it were being received. You can also drop a file on the window.",
    no_recordings: "No recordings yet",
    no_stations: "Stations you receive are listed here with their frequency, mode and best SNR.",
    station_tooltip: "{}\nFirst seen {} UTC\nLast seen {} UTC",
    stations_note: "Best SNR, last seen (UTC)",
    remove_station: "Remove from the list",
    open_log: "Open the log folder (CSV)",

    video_waiting: "Waiting for video…",
    video_unknown: "Received, but its video cannot be shown",
    video_searching: "Searching for DVB-S2 sync…",
    fullscreen_tooltip: "Full screen (double-click the picture, F or F11; Esc to leave)",
    mute_tooltip: "Mute (M)",
    snapshot_tooltip: "Save the picture (PNG)",
    record_ts_tooltip: "Record the broadcast (.ts)",
    stop_ts_tooltip: "Stop recording",
    signals_none: "No signals in this band",
    signal_tooltip: "{} MHz: select this signal",
    signals_off: "The receiver is off",
    signal_tooltip_beacon: "{} MHz: select this signal. dBb is its level relative to the beacon.",
    signal_too_strong: "{} MHz: stronger than the beacon. QO-100 stations should stay below it.",

    frame_normal: "normal frame",
    frame_short: "short frame",
    pilots_on: "pilots",
    pilots_off: "no pilots",
    frame_dummy: "dummy frame",
    modcod_reserved: "reserved MODCOD {}",
    stream_video: "video",
    stream_audio: "audio",
    stream_data: "private data",

    status_no_device: "No SDR device found",
    status_devices: "{} device(s) found",
    status_connecting: "Connecting to {}…",
    status_opened: "{} opened",
    status_stopped: "Stopped",
    status_searching: "Looking for receivers…",
    status_no_answer: "No receiver answers at {}, and none was found in the network. Check its power and cable.",
    status_saved: "Recording saved: {}",
    status_saved_in_part: "The disk is too slow for this sample rate, so the recording was ended early: {}",
    status_error: "Error: {}",
    status_recording_open: "Could not open the recording: {}",
    status_recording_write: "Could not write the recording: {}",
    status_no_signal: "No broadcast found near {} MHz",
};

pub static TR: Strings = Strings {
    language: "Dil",
    design: "Tasarım",
    design_graphite: "Grafit",
    design_studio: "Stüdyo",
    design_light: "Aydınlık",
    app_subtitle: "QO-100 DATV Alıcı",
    yatolye_tooltip: "yeniden atölye çalışma grubu",

    tuner_tooltip: "Bir rakamı değiştirmek için üzerinde tekerleği çevirin ya da üst veya alt yarısına tıklayın",
    watch: "▶  İzle",
    stop_watching: "■  Durdur",
    watch_tooltip: "Seçili yayını DVB-S2 olarak çöz ve videoyu göster",
    start_receiver: "Alıcıyı başlat",
    mosaic_on: "Tümünü göster",
    mosaic_off: "Tekini göster",
    mosaic_tooltip: "Spektrumdaki bütün yayınları aynı anda ya da yalnızca izleneni göster",
    mosaic_picture: "Bu yayını duymak için tıklayın, tek başına izlemek için çift tıklayın",
    mosaic_picture_main: "Ses bu yayından geliyor; tek başına izlemek için çift tıklayın",
    mosaic_waiting: "Yayın aranıyor…",
    stop_receiver: "Alıcıyı durdur",

    card_service: "Servis",
    card_receiver: "Alıcı",
    card_frequency: "Frekans",
    card_broadcast: "Yayın",
    card_watch: "İzleme",
    card_recording: "Kayıtlar",
    card_monitor: "Monitör çıkışı",
    card_snr: "SNR",
    card_constellation: "Takımyıldız",
    card_details: "Ayrıntılar",
    card_warnings: "Dikkat",
    tab_signal: "Sinyal",
    tab_stations: "İstasyonlar",

    network_hint: "Pluto/LibreSDR IP, ör. 192.168.2.1",
    network_tooltip: "Ağdaki Pluto veya LibreSDR'ı IP adresiyle (ya da libiio URI'siyle) ekle",
    add: "Ekle",
    no_receiver: "Alıcı yok",
    find_receivers: "Alıcı bul",
    find_receivers_tooltip: "RTL-SDR ve diğer SoapySDR alıcılarını, ayrıca USB'de ve yerel ağda Pluto ile LibreSDR'ı ara",
    add_address: "Adresle ekle…",
    playing_recording: "Kayıt, {} MS/s",
    sample_rate: "Örnekleme",
    gain: "Kazanç",
    auto_gain: "Otomatik",
    lnb_lo: "LNB LO",
    lo_none: "0 MHz · LNB yok (RF doğrudan alıcıya)",
    lo_presets_tooltip: "Yaygın LNB LO frekansları",
    lo_zero_tooltip: "LO'yu 0 yap (frekanslar alıcının kendi frekansı olur)",
    lo_restore_tooltip: "Önceki LO'ya dön",
    volume: "Ses",
    auto_level: "Otomatik seviye",
    auto_level_tooltip: "Ses yüksekliğini yayından yayına yaklaşık aynı tutar",
    center_rf: "Merkez RF",
    intermediate_frequency: "Ara frekans",
    wideband: "Tüm geniş bant transponderi",
    wideband_tooltip: "En yüksek örnekleme hızına geçip QO-100 geniş bant transponderinin (10491–10499.5 MHz) ortasına ayarla; transponderin tamamı görünür",
    wideband_unavailable: "10 MS/s ve üstünde örnekleyebilen bir alıcı gerekir (gigabit Ethernet'te Pluto/LibreSDR)",
    narrowband: "Önceki görünüme dön",
    narrowband_tooltip: "Geniş bant görünümünden önceki örnekleme hızına ve frekansa dön",
    uplink: "Uplink (TX)",
    uplink_tooltip: "Bu downlink frekansında görünmek için istasyonun yayın yaptığı frekans (2,4 GHz): downlink − 8089,5 MHz. Yalnızca bilgi amaçlıdır; QODA yayın yapmaz.",

    symbol_rate: "Sembol hızı",
    rolloff: "Roll-off",
    bandwidth: "Bant genişliği",
    auto_detect: "Otomatik bul",
    auto_detect_tooltip: "Seçili frekanstaki yayının parametrelerini spektrumdan bul",
    center: "Ortala",
    center_tooltip: "Alıcıyı seçili yayına ayarla",
    broadcast_hint: "Spektrumda yayına tıklayın; çift tıklama ortalar, tekerlek kaydırır, sürükleme alıcıyı kaydırır.",
    measured: "Ölçülen {} kS/s",
    near_edge: " · kenara taşıyor, ortalayın",

    monitor_output: "Monitör çıkışı (UDP)",
    how_to_start: "Soldan alıcınızı seçip Alıcıyı başlat düğmesine basın.",
    how_to_watch: "Spektrumda bir yayına tıklayıp İzle düğmesine basın.",
    monitor_tooltip: "Çözülen TS'yi {}:{} adresine (VLC: udp://@:port), telemetriyi {} portuna gönderir; M5Stack Core2'deki DATV-Monitor gibi harici bir ekran için",
    locked: "Kilitli",
    too_weak: "Sinyal çok zayıf",
    too_weak_tooltip: "Çerçeveler bulunuyor ama hiçbiri çözülemiyor: SNR bu modülasyon ve kod oranının gerektirdiğinin altında. Daha büyük bir çanak ya da daha düşük kod oranlı veya sembol hızlı bir yayın işe yarar.",
    searching: "Senkron aranıyor",
    margin: "pay",
    margin_tooltip: "SNR'nin bu modülasyon ve kod oranının en az gerektirdiği değerin ({} dB) ne kadar üstünde olduğu",
    last_two_minutes: "son 2 dakika",
    metric_carrier: "Taşıyıcı",
    metric_frames_ok: "Çerçeve iyi",
    metric_frames_failed: "Çerçeve kayıp",
    metric_ts_packets: "TS paket",
    metric_ldpc: "LDPC tekrarı",
    metric_cc: "Süreklilik hatası",
    warn_link: "Alıcıdan bilgisayara gelirken örnekler kayboluyor ve görüntüyü bozuyor. Örnekleme hızını düşürün.",
    warn_source: "Yayının kendisinde eksik paketler var (şu ana dek {}): alışınız iyi olsa da görüntü bozuk kalabilir.",
    narrow_now: "Bu yayına daralt",
    lower_rate: "{} MS/s'ye düşür",
    link_losing: "örnek kaybı var",
    link_tooltip: "Alıcıdan saniyede gelen örnek sayısı",
    warn_unsupported: "{} çerçeve desteklenmeyen modülasyonda",
    warn_iq_dropped: "{} IQ bloğu atlandı",
    warn_ts_dropped: "{} TS parçası atlandı",
    ffmpeg_missing: if cfg!(windows) {
        "FFmpeg bulunamadı. \"winget install Gyan.FFmpeg\" ile kurun ya da ffmpeg.exe ve ffplay.exe'yi qoda.exe'nin yanına koyun"
    } else {
        "FFmpeg bulunamadı. Paket yöneticinizle kurun, ör. \"sudo apt install ffmpeg\""
    },
    ffplay_missing: "ffplay bulunamadı, ses kapalı",
    player_start_failed: "{} başlatılamadı: {}",
    player_closed: "Oynatıcı kapandı",

    record: "IQ kaydet",
    stop_recording: "■  Kaydı bitir",
    record_tooltip: "Ham IQ örneklerini SigMF olarak recordings klasörüne kaydet. Frekans veya örnekleme hızı değişince kayıt kapanır.",
    open_folder: "Kayıt klasörünü aç",
    play_recording: "IQ kaydı oynat…",
    play_recording_tooltip: "SigMF kaydını o anda alınıyormuş gibi oynatır. Dosyayı pencereye de bırakabilirsiniz.",
    no_recordings: "Henüz kayıt yok",
    no_stations: "Aldığınız istasyonlar frekansı, kipi ve en iyi SNR değeriyle burada listelenir.",
    station_tooltip: "{}\nİlk alınış {} UTC\nSon alınış {} UTC",
    stations_note: "En iyi SNR, son alınış (UTC)",
    remove_station: "Listeden çıkar",
    open_log: "Günlük klasörünü aç (CSV)",

    video_waiting: "Video bekleniyor…",
    video_unknown: "Alınıyor, ama videosu gösterilemiyor",
    video_searching: "DVB-S2 senkronu aranıyor…",
    fullscreen_tooltip: "Tam ekran (görüntüye çift tıklayın, F ya da F11; çıkmak için Esc)",
    mute_tooltip: "Sesi kapat (M)",
    snapshot_tooltip: "Görüntüyü kaydet (PNG)",
    record_ts_tooltip: "Yayını kaydet (.ts)",
    stop_ts_tooltip: "Kaydı bitir",
    signals_none: "Bu bantta yayın görünmüyor",
    signal_tooltip: "{} MHz: bu yayını seç",
    signals_off: "Alıcı kapalı",
    signal_tooltip_beacon: "{} MHz: bu yayını seç. dBb, beacona göre seviyesidir.",
    signal_too_strong: "{} MHz: beacondan güçlü. QO-100 istasyonları beaconun altında kalmalıdır.",

    frame_normal: "normal çerçeve",
    frame_short: "kısa çerçeve",
    pilots_on: "pilotlu",
    pilots_off: "pilotsuz",
    frame_dummy: "dummy çerçeve",
    modcod_reserved: "ayrılmış MODCOD {}",
    stream_video: "video",
    stream_audio: "ses",
    stream_data: "özel veri",

    status_no_device: "SDR cihazı bulunamadı",
    status_devices: "{} cihaz bulundu",
    status_connecting: "{} bağlanıyor…",
    status_opened: "{} açıldı",
    status_stopped: "Durduruldu",
    status_searching: "Alıcılar aranıyor…",
    status_no_answer: "{} adresinde yanıt veren alıcı yok, ağda da bulunamadı. Alıcının beslemesini ve kablosunu kontrol edin.",
    status_saved: "Kayıt kaydedildi: {}",
    status_saved_in_part: "Disk bu örnekleme hızına yetişemediği için kayıt erken bitirildi: {}",
    status_error: "Hata: {}",
    status_recording_open: "Kayıt açılamadı: {}",
    status_recording_write: "Kayıt yazılamadı: {}",
    status_no_signal: "{} MHz civarında yayın bulunamadı",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_replaces_placeholders_in_order() {
        assert_eq!(fill("{} of {}", &[&1, &"two"]), "1 of two");
        assert_eq!(fill("none", &[]), "none");
    }

    #[test]
    fn codes_round_trip() {
        for l in Lang::ALL {
            assert_eq!(Lang::from_code(l.code()), Some(l));
        }
    }
}
