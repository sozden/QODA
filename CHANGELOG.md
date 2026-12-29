# Changelog

All notable changes to QODA are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.1] - 2026-12-29

### Changed
- IQ recordings take half the space (48 instead of 96 MB per second at 12 MS/s): 16-bit integers
  instead of floating-point samples, which hold everything the receivers deliver. Older recordings
  play as before.

### Fixed
- **Add by address** closed as soon as its text box was clicked, so an address could hardly be typed.
  It stays open now, and is ready to type in when it opens.
- **Add by address** and QODA TX also take the address of the Pluto's web page (`http://192.168.2.1/`);
  so far no receiver answered there. Such an address saved earlier works now too.
- **Record IQ** on a slow disk made the broadcasts lose frames, because reading the samples waited for
  the disk. Recordings are now written beside the reception. If the disk still cannot keep up, the
  recording ends early and says so, instead of having gaps; reception goes on, also after a write error.
- **Show all**: the picture of the selected broadcast went on searching for ever after its signal had
  left the spectrum. After 30 seconds the selection, with the sound, now moves to the broadcast
  received best and the empty picture goes. It stays if nothing else is being received, or while the
  broadcast is being recorded.

## [0.3.0] - 2026-12-28

### Added
- New look in three designs, chosen beside the language and changed at once: **Graphite** (default),
  **Studio** and **Light**. Each has its own typeface, colours and waterfall; every control is in
  the same place in all of them. The transmitter window has them too.
- Larger readouts, folding sections, a media bar under the video and icons. QODA brings its own
  typefaces (IBM Plex Sans, Barlow, Source Sans 3), so it looks the same on Windows and Linux.
- **Show all** shows every broadcast in the spectrum at once, side by side: pictures come and go with
  the broadcasts, a click moves the sound, the recording and the details to another one, and a
  double click enlarges it. `--all` starts QODA this way.
- **Signal** tab: SNR with the margin above what the MODCOD needs and its last two minutes, and
  plain-language warnings: samples lost between the receiver and the computer, or packets already
  missing in the broadcast itself.
- **Stations** tab: a log of the stations received (call sign, frequency, symbol rate, MODCOD,
  best SNR, first and last time), saved as `stations.csv` next to the settings.
- Snapshots of the video (PNG) and recording of the broadcast as a transport stream (`.ts`).
- Plays IQ recordings in the window: from the menu, by dropping the file, or as an argument.
- **Find receivers** looks for Pluto/LibreSDR on USB, at 192.168.2.1 and in the local network.
- A Pluto/LibreSDR that got a new network address is looked for and started by itself; if no
  receiver answers, the window says so instead of only the status bar.
- AV1 video, which FFmpeg writes into a transport stream but does not find there again: QODA takes
  it out of the stream itself, as packed by FFmpeg (OBS...) and as in AOM's specification.
- SDRplay RSP receivers (RSP1 first of all), with their own gain steps, filters and sample rates.
  They need SDRplay's API from sdrplay.com. Tested only with a simulated RSP1 so far, not with a
  real one.
- Mute (button or M); Esc leaves the full screen.
- `--start` and `--watch <MHz>` start the receiver, and watch a broadcast, from the command line.
- The receiver, sample rate, gain, frequency and symbol rate used last are remembered.

### Changed
- Pressing Watch in the wideband view keeps the whole transponder on screen when the link to the
  receiver keeps up; it lowers the sample rate only when samples are being lost.
- The spectrum has twice the resolution.
- The first picture of a broadcast comes sooner: FFmpeg no longer throws away the first key frame.
- At 10 MS/s the beacon was sometimes measured at 3 dB or not found at all, which made weaker
  stations look stronger than it.
- Names of neighbouring stations above the spectrum move aside instead of being left out, and the
  watched station's name stands above "Locked".
- Stations at the edge of the band are found with their right symbol rate and place: the receiver's
  filter tilts them there, and QODA took them for narrower ones and never locked. If the measured
  symbol rate does not lead to a lock, the usual one next to it is tried in **Show all**.
- The beacon and other wide stations no longer stay out of the list of signals and **Show all** with
  an RTL-SDR: next to the receiver's filter QODA took them for cut off, even in the middle of the band.
- Strong signals no longer lose a frame now and then (a short break in the picture, seen about
  every half minute on the beacon with an RTL-SDR): the error correction got stuck on a few
  wrong bits next to each other, and now tries such a frame again more cautiously.
- Samples lost by an RTL-SDR, HackRF or RSP are reported like those of a Pluto.
- When another station takes over a frequency, QODA locks on it and shows its picture and name;
  the last picture of the station before used to stay there, frozen. After a break of a few
  seconds the same station is found again too.
- More room against short delays at high sample rates: the spectrum is computed in a thread of its
  own, and the Pluto keeps up to 0.4 s of samples at 10 MS/s instead of 0.03 s. A computer whose processor is fully loaded by other
  programs still loses samples at 12 MS/s; the status bar now says so.

### Fixed
- Clicking another broadcast in the spectrum while watching selected it but went on decoding the
  old one; now the decoder moves to it. A click beside the signals changes nothing while watching.
- A FIR filter left on in the Pluto by another program is switched off.
- Windows: with an installed PothosSDR, DLLs of the same name from other programs in `PATH`
  (SatDump, WSJT-X...) kept the RTL-SDR and other modules from loading, brought up error dialogs
  and could crash the program at the start.
- `ffplay` no longer stays behind when QODA is closed abruptly.

## [0.2.2] - 2026-11-07

### Added
- Monitor output (UDP): while watching, sends the decoded TS (7 packets per datagram, default
  127.0.0.1:1234, playable with VLC) and the telemetry with constellation points (default port
  5555) for an external monitor such as DATV-Monitor on an M5Stack Core2. Address and ports are
  in the settings file (`monitor_host`, `monitor_ts_port`, `monitor_telemetry_port`).
- `qoda-analyze --monitor`: plays a recording in a loop at real time to the monitor output.
- The monitor output also carries the spectrum (320 points, about eight times a second, with the
  scale and the selected signal) whenever the receiver runs, also while not watching.
- Monitor commands: while the monitor output is on, QODA listens on 127.0.0.1:5556 (this computer
  only) for `watch <MHz>`, which selects the signal there as a click on the spectrum does and
  watches it. DATV-Monitor sends it when its spectrum is tapped.
- The receiver keeps up to 256 phase-corrected symbols of each frame for the constellation shown
  by an external monitor.

See [DATV-Monitor](https://github.com/sozden/DATV-Monitor) for a monitor on an M5Stack Core2.

## [0.2.1] - 2026-11-02

### Added
- Volume control for the broadcast's audio (0–400%) and an optional automatic level that keeps
  the loudness about the same from broadcast to broadcast; both apply at once and are remembered.
  The audio is now decoded by ffmpeg and scaled by QODA before ffplay plays it.
- LNB LO: a menu of common LO frequencies (including 0 for no LNB) and a button that sets the LO
  to 0 and, pressed again, returns to the previous LO.
- Full screen with the keyboard: F11, or F while no text field is being edited.

### Fixed
- Watching a broadcast picked in the wideband view lost frames every second or so with a network
  receiver (LibreSDR): at 12 MS/s the link drops samples. Watch now first narrows to the lowest
  sample rate that holds the broadcast (at least twice its bandwidth), centred on it.

### Changed
- The yAtölye badge next to the QODA title is gone; the name stays in the status bar.

## [0.2.0] - 2026-11-01

### Added
- DVB-S2 transmitter, first step: `qoda-tx` modulates an MPEG-TS file into a SigMF IQ recording
  (QPSK, 8PSK and 16APSK, normal and short frames, with or without pilots), at an integer number
  of samples per symbol suitable for the ADALM-Pluto. Nothing is transmitted yet; the output is
  checked with QODA's own receiver, which a loopback test does automatically.
- Transmitting with an ADALM-Pluto (experimental): `qoda-tx --pluto <uri> --freq <downlink MHz>`
  sends the signal on the QO-100 wideband uplink. It refuses frequencies whose signal would leave
  the 2401.5–2409.5 MHz uplink band, starts at 30 dB attenuation, limits the time on air and
  switches the transmitter off on Ctrl+C. `--pattern CALLSIGN` makes a test broadcast with
  FFmpeg at the channel's exact bit rate. `qoda-tx` is included in the Windows and Linux packages.
  First air test on 2026-11-01: TA4SO's test broadcast at 125 kS/s QPSK 1/2 went through QO-100
  and was decoded by QODA (SNR 4.1 dB).
- `qoda-tx` moves the signal away from the Pluto's LO (`--shift`), so the LO leakage no longer sits
  in the middle of the signal; `--level` sets the digital drive; `--loopback` checks the link to
  the Pluto without transmitting, and the achieved sample rate is shown while sending.

- QODA TX (`qoda-tx-gui`), a window for the transmitter in the same look as QODA: downlink
  frequency tuner with uplink, Pluto LO, bandwidth and TS capacity; source (test broadcast with
  the call sign, or a TS file, also by drag and drop); symbol rate, MODCOD, frame and roll-off;
  level, attenuation, time limit and frequency correction; a TRANSMIT / STOP button, a link test
  through the digital loopback, an ON AIR banner with time and achieved sample rate, and a log.
  English and Turkish; settings are kept in `tx-settings.txt` next to QODA's settings. The
  transmit logic moved to `qoda::transmit`, shared with `qoda-tx`.
- QODA TX asks before the first transmission of a session for a confirmation (licensed, signal
  kept below the beacon) next to a short note on starting with high attenuation; TRANSMIT stays
  disabled until it is ticked. The link test needs no confirmation.
- A TS file's mux rate is measured from its PCRs and compared with the channel's capacity: QODA TX
  shows it and refuses a file more than 3% off, with the `-muxrate` to use; `qoda-tx` refuses it
  too unless `--ignore-rate` is given.
- README: "QODA TX: your first transmission" step by step, with screenshots, in English and Turkish.
- The transmitter plays its TS as one endless stream, modulated as it is sent: on every pass
  the continuity counters carry on and PCR/PTS/DTS move on by the length of the file, so the
  20 s test broadcast loops without the continuity errors and the picture hiccup at each restart.
  The test broadcast is muxed at the channel's rate to the bit. Transmitting starts sooner, as
  the signal is no longer modulated in advance. `qoda-tx --out … --loops N` writes N passes as
  sent on air; `qoda-analyze --stream` reports continuity errors.
- Automatic frequency correction while watching: when the decoder measures the carrier more than
  1.5% of the symbol rate (at least 1 kHz) off the selected frequency, QODA moves the selection
  onto it and restarts the decoder.

### Fixed
- Weak signals at low symbol rates were decoded with a wrong MODCOD (e.g. QPSK 2/5 instead of 1/2)
  and lost every frame when the tuning was a few kHz off (since 0.1.2). The pilot-based frequency
  estimate was taken as absolute although it is only unambiguous within ±π/24 rad/symbol (±2.6 kHz
  at 125 kS/s); it now corrects the current estimate, and single outlying measurements are limited.
  Found with an IQ recording of the first QODA-to-QODA transmission through QO-100.
- With the 3 dB detection limit, the transponder noise seen through the receiver's own passband
  (a plateau ~0.77 of the sample rate wide in the middle of the spectrum) showed up as a
  ~1800 kS/s "signal" in the signals strip. Such a plateau is now ignored.
- `qoda-analyze`: with both `--freq` and `--rs` given, the frequency is used as the exact centre.
- The symbol rate of narrow signals was measured too low (66 kS/s as 58 kS/s): the spectrum is
  now smoothed over linear power instead of dB.

## [0.1.4] - 2026-10-31

### Changed
- "Locked" now means frames are decoding. When frame headers are found but no frame decodes,
  QODA shows "Signal too weak" in red (watch card, video area and spectrum band) instead of a
  green "Locked" next to an empty picture.

### Fixed
- The symbol rate of a signal only a few dB above the noise floor was measured too high (e.g.
  662 instead of 500 kS/s): the half-power width is now taken with the noise power subtracted.
- Returning from the wideband view lost the broadcast if it had been picked in the wideband view
  and fell outside the previous band; QODA now centres on it. The switch also restarts the decoder
  once instead of twice.

## [0.1.3] - 2026-10-31

### Fixed
- Signals less than 6 dB above the noise floor were not detected, so with a small dish the
  QO-100 beacon (about 4 dB above the floor on 60 cm) was not found and its symbol rate not set.
  The limit is now 3 dB.

## [0.1.2] - 2026-10-31

### Added
- Linux release files: a `.deb` package for Ubuntu 24.04+ / Debian 13 (with menu entry and udev
  rules for USB receivers) and a `.tar.gz` for other distributions, built by `tools/linux/package.sh`
  and attached to tagged releases by CI. Also attached to the 0.1.1 release.

- Full screen video: a button on the picture or a double click; Esc leaves.
- The wideband view button returns to the previous sample rate and frequency when pressed again.
- The selected signal's band on the spectrum turns green and reads "LOCKED" while the decoder is
  locked on it.
- The uplink (TX) frequency for the selected signal, downlink − 8089.5 MHz, for information.

### Changed
- Better reception of weak signals, measured with a new sensitivity test against the thresholds
  of EN 302 307-1:
  - LDPC decoding uses belief propagation, with min-sum as a fallback. Min-sum alone lost up to
    2.5 dB on the low code rates.
  - Soft bits are scaled from an SNR estimate that stays correct on weak signals; the old one
    made weak signals look stronger. 8PSK now reaches the standard's thresholds, and QPSK 3/5 and
    above come within 0.5 dB of them.
  - On weak signals with pilots, the carrier phase is taken from the pilot blocks instead of a
    loop that slips when its decisions go wrong.
  - Fewer frames are lost while the receiver locks on a weak signal.

### Fixed
- Under WSL the program closed when the window was resized (WSLg's Wayland compositor drops the
  connection); QODA now uses X11 there.

## [0.1.1] - 2026-10-30

### Added
- Linux support: build instructions in the README and a CI job that builds and tests on Ubuntu 24.04.
  Tested live with a LibreSDR and an RTL-SDR (through WSL).
- macOS build instructions and a CI build on Apple Silicon (not yet tested with hardware).
- Screenshot in the README.

### Changed
- Code comments and test messages are in English.
- The "FFmpeg not found" hint suggests the system package manager on Linux and macOS.

### Fixed
- When a receiver rejects a frequency, gain or sample rate change while streaming, QODA reopens it
  with the new settings instead of stopping. This happens with an RTL-SDR passed to WSL through USB/IP.
- The frame counters showed empty boxes instead of ✓/✗, which the UI font cannot draw; they now read
  "Frames OK" and "Frames lost".

## [0.1.0] - 2026-10-30

First release.

### Added
- DVB-S2 receiver written from scratch from ETSI EN 302 307-1: Gardner timing recovery, PL header
  sync and PLS decoding, PL descrambling, decision-directed carrier tracking, soft demapping,
  layered min-sum LDPC decoding (all normal and short frame codes), BCH check, BBFRAME
  descrambling and MPEG-TS extraction.
- QPSK, 8PSK and 16APSK, with or without pilots, normal and short frames. 8PSK and 16APSK are
  verified with synthetic signals only.
- Live spectrum and waterfall; click a signal to select it, double-click to centre on it, drag
  to move the receiver, mouse wheel to step the selection.
- Automatic detection of centre frequency, symbol rate and roll-off from the spectrum, and a strip
  listing every signal in view.
- LNB LO and RF entry with the IF computed automatically; digit-by-digit frequency tuning.
- Embedded video (through FFmpeg) and audio (through ffplay), with service name, provider and
  stream types from the DVB tables.
- Receivers: RTL-SDR and HackRF through SoapySDR, ADALM-Pluto and LibreSDR through libiio
  (USB or network).
- Wideband view of the whole QO-100 wideband transponder at up to 12 MS/s.
- SigMF IQ recording and `qoda-analyze`, a command-line tool that scans and decodes recordings.
- English and Turkish user interface.
- Windows package with SoapySDR, the RTL-SDR and HackRF drivers and libiio, in two variants:
  with and without FFmpeg. `qoda --diagnose` reports what the program finds.

[Unreleased]: https://github.com/sozden/QODA/compare/v0.3.1...HEAD
[0.3.1]: https://github.com/sozden/QODA/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/sozden/QODA/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/sozden/QODA/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/sozden/QODA/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/sozden/QODA/compare/v0.1.4...v0.2.0
[0.1.4]: https://github.com/sozden/QODA/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/sozden/QODA/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/sozden/QODA/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/sozden/QODA/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/sozden/QODA/releases/tag/v0.1.0
