//! All broadcasts at once: the watched one keeps its sound, recording and details; the others run
//! beside it as small silent pictures and come and go with the spectrum.

use std::time::Duration;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, TextureHandle, pos2, vec2};

use super::{
    AFC_SETTLE, Instant, LockState, QodaApp, RESTART_DELAY, Signal, frequency_error, lock_state, same_signal, show_video,
};
use crate::decoder::Decoder;
use qoda::detect;
use qoda::dvbs2::receiver::ReceiverStats;
use qoda::ui::{Icon, digits, draw_icon, strong, theme};

use super::video::{ASPECT, ON_BLACK, ON_BLACK_BAD, ON_BLACK_GOOD, ON_BLACK_MUTED};

/// Most pictures shown together; fewer on a processor with fewer threads.
const MAX_PICTURES: usize = 9;
/// Scans in a row a broadcast must be in before it gets a picture (each about half a second).
const SCANS_TO_APPEAR: u32 = 3;
/// A picture goes this long after its broadcast left the spectrum.
const GONE_AFTER: Duration = Duration::from_secs(8);
/// The watched one waits longer, for a broadcast that is about to start or comes back; then another
/// one that is being decoded takes its place.
const WATCHED_GONE_AFTER: Duration = Duration::from_secs(30);
/// Without a lock for this long (seconds), a new symbol rate or frequency measured on the spectrum is tried.
const NO_LOCK_AFTER: f32 = 6.0;
const GAP: f32 = 4.0;

/// A broadcast decoded beside the watched one.
pub(super) struct Tile {
    pub mhz: f64,
    pub symbol_rate_ks: f32,
    pub rolloff: f32,
    pub decoder: Decoder,
    pub tex: Option<TextureHandle>,
    pub seq: u64,
    pub started: Instant,
    /// Last time it was in the spectrum.
    pub seen: Instant,
    /// Centre (MHz) and sample rate (MS/s) of the receiver the decoder was started for.
    pub tuning: (f64, f64),
}

/// The symbol rate to try next at a signal whose decoder has been without a lock for long, or None
/// to go on with this one. A short loss of a good signal is no reason to change anything.
fn next_try(mhz: f64, symbol_rate_ks: f32, unlocked_s: f32, s: &Signal) -> Option<f32> {
    let rate = other_rate(symbol_rate_ks, s.symbol_rate_ks);
    let moved = (mhz - s.mhz).abs() * 1e3 > symbol_rate_ks as f64 * 0.1;
    (unlocked_s > NO_LOCK_AFTER && (rate != symbol_rate_ks || moved)).then_some(rate)
}

/// The common rate near the measured one and the measured one itself take turns: the width of a
/// signal at the edge of the band or between strong neighbours is not always measured right.
fn other_rate(tried_ks: f32, measured_ks: f32) -> f32 {
    let common = detect::nearest_common_rate(measured_ks as f64 * 1e3).map(|r| (r / 1e3) as f32);
    common.filter(|c| *c != tried_ks).unwrap_or(measured_ks)
}

/// The picture that takes over from a watched broadcast not seen for so long: the one received best.
/// `decoded` holds the SNR of each picture that is being decoded. With none of them on the air
/// either (rain, a loose cable), the selection stays where it is.
fn successor(unseen: Duration, decoded: &[Option<f32>]) -> Option<usize> {
    if unseen < WATCHED_GONE_AFTER {
        return None;
    }
    let received = decoded.iter().enumerate().filter_map(|(i, snr)| Some((i, (*snr)?)));
    received.max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

impl Tile {
    /// Looks at the decoder's figures without copying them (the constellation is large).
    pub fn read<R>(&self, f: impl FnOnce(&ReceiverStats) -> R) -> R {
        f(&self.decoder.status.lock().unwrap().stats)
    }

    /// The symbol rate to try next, if the decoder has not locked.
    fn next_try(&self, s: &Signal) -> Option<f32> {
        next_try(self.mhz, self.symbol_rate_ks, self.read(|s| s.unlocked_s), s)
    }

    fn is(&self, s: &Signal) -> bool {
        same_signal(self.mhz, self.symbol_rate_ks.max(s.symbol_rate_ks), s.mhz)
    }
}

/// State of the view of all broadcasts.
pub(super) struct Mosaic {
    pub on: bool,
    pub tiles: Vec<Tile>,
    /// Last time the watched broadcast was in the spectrum or being decoded.
    main_seen: Instant,
    /// Signals without a picture yet, and the number of scans in a row they were in.
    candidates: Vec<(Signal, u32)>,
    /// The scan the pictures were last matched with.
    scan: u64,
    /// The receiver's centre and rate, and since when.
    tuning: ((f64, f64), Instant),
    max_pictures: usize,
}

impl Mosaic {
    pub fn new() -> Self {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        Self {
            on: false,
            tiles: Vec::new(),
            main_seen: Instant::now(),
            candidates: Vec::new(),
            scan: 0,
            tuning: ((0.0, 0.0), Instant::now()),
            max_pictures: threads.clamp(2, MAX_PICTURES),
        }
    }

    pub fn clear(&mut self) {
        self.on = false;
        self.tiles.clear();
        self.candidates.clear();
    }
}

impl QodaApp {
    pub(super) fn toggle_mosaic(&mut self) {
        if self.mosaic.on {
            self.leave_mosaic();
        } else if self.handle.is_some() {
            self.mosaic.on = true;
            self.mosaic.main_seen = Instant::now();
            // What is in the spectrum now has been there for a while.
            self.mosaic.candidates = self.signals.iter().map(|s| (s.clone(), SCANS_TO_APPEAR)).collect();
            self.mosaic.scan = self.scans.wrapping_sub(1);
        }
    }

    /// Back to the watched broadcast alone.
    pub(super) fn leave_mosaic(&mut self) {
        self.mosaic.clear();
        self.update_taps();
        if let Some(d) = &self.decoder {
            d.enlarge();
        }
    }

    /// Follows the pictures beside the watched one: starts, moves and ends them.
    pub(super) fn poll_mosaic(&mut self, ctx: &egui::Context) {
        if !self.mosaic.on {
            return;
        }
        for tile in &mut self.mosaic.tiles {
            show_video(ctx, &tile.decoder, &mut tile.tex, &mut tile.seq);
        }
        let tuning = (self.center_mhz, self.sample_rate_ms);
        if self.mosaic.tuning.0 != tuning {
            self.mosaic.tuning = (tuning, Instant::now());
        }
        if self.mosaic.tuning.1.elapsed() < RESTART_DELAY || self.pending_restart.is_some() {
            return;
        }

        // A decoder is tied to the receiver's centre and rate, and to the frequency of its broadcast.
        let mut restart = Vec::new();
        for (i, tile) in self.mosaic.tiles.iter_mut().enumerate() {
            let settled = tile.started.elapsed() >= AFC_SETTLE;
            if let Some(error) = settled.then(|| tile.read(|s| frequency_error(s, tile.symbol_rate_ks))).flatten() {
                tile.mhz += error;
                restart.push(i);
            } else if tile.tuning != tuning {
                restart.push(i);
            }
        }
        let mut changed = !restart.is_empty();
        for i in restart {
            self.restart_tile(ctx, i);
        }

        if self.mosaic.scan != self.scans {
            self.mosaic.scan = self.scans;
            changed |= self.match_scan(ctx);
        }
        if changed {
            self.update_taps();
        }
    }

    /// Matches the pictures with the signals just found. True if any decoder came or went.
    fn match_scan(&mut self, ctx: &egui::Context) -> bool {
        let mut changed = false;
        let signals = self.signals.clone();
        let candidates = std::mem::take(&mut self.mosaic.candidates);
        let known = |s: &Signal| {
            let before = candidates.iter().find(|(c, _)| similar_rate(c.symbol_rate_ks, s.symbol_rate_ks) && same_signal(c.mhz, c.symbol_rate_ks, s.mhz));
            before.map_or(1, |(_, n)| n + 1)
        };

        // Nothing is watched yet: take the selected broadcast, else the strongest one.
        if self.decoder.is_none() {
            let selected = signals.iter().find(|s| same_signal(s.mhz, s.symbol_rate_ks, self.selected_mhz));
            let strongest = signals.iter().max_by(|a, b| a.level_db.total_cmp(&b.level_db));
            let Some(s) = selected.or(strongest) else { return false };
            (self.selected_mhz, self.symbol_rate_ks, self.rolloff) = (s.mhz, s.symbol_rate_ks, s.rolloff);
            self.start_watch(ctx);
        }

        // The watched broadcast follows the spectrum in the same way as the others, unless another
        // signal has been selected meanwhile.
        if let (Some(d), Some((mhz, rate)), None) = (&self.decoder, self.watched, self.pending_restart) {
            let unlocked_s = d.status.lock().unwrap().stats.unlocked_s;
            let now = signals.iter().find(|s| same_signal(mhz, rate.max(s.symbol_rate_ks), s.mhz));
            let selected = same_signal(mhz, rate, self.selected_mhz);
            let next = now.and_then(|s| Some((s, next_try(mhz, rate, unlocked_s, s)?)));
            if let Some((s, rate)) = next.filter(|_| selected) {
                let tab = self.tab;
                (self.selected_mhz, self.symbol_rate_ks, self.rolloff) = (s.mhz, rate, s.rolloff);
                self.start_watch(ctx);
                self.tab = tab;
                changed = true;
            }
        }

        changed |= self.leave_lost_broadcast(&signals);

        let main = self.watched;
        let is_main = |mhz: f64, rate: f32| main.is_some_and(|(m, r)| same_signal(m, r.max(rate), mhz));
        let mut again = Vec::new();
        for (i, tile) in self.mosaic.tiles.iter_mut().enumerate() {
            let Some(s) = signals.iter().find(|s| tile.is(s)) else { continue };
            tile.seen = Instant::now();
            if let Some(rate) = tile.next_try(s) {
                (tile.mhz, tile.symbol_rate_ks, tile.rolloff) = (s.mhz, rate, s.rolloff);
                again.push(i);
            }
        }
        for i in again {
            self.restart_tile(ctx, i);
            changed = true;
        }
        let before = self.mosaic.tiles.len();
        self.mosaic.tiles.retain(|t| {
            let on_air = t.seen.elapsed() < GONE_AFTER || t.read(lock_state) == LockState::Decoding;
            on_air && !is_main(t.mhz, t.symbol_rate_ks)
        });
        changed |= self.mosaic.tiles.len() != before;

        for s in &signals {
            if is_main(s.mhz, s.symbol_rate_ks) || self.mosaic.tiles.iter().any(|t| t.is(s)) {
                continue;
            }
            let scans = known(s);
            if scans >= SCANS_TO_APPEAR && self.mosaic.tiles.len() + 1 < self.mosaic.max_pictures {
                self.mosaic.tiles.push(Tile {
                    mhz: s.mhz,
                    symbol_rate_ks: s.symbol_rate_ks,
                    rolloff: s.rolloff,
                    decoder: self.spawn_decoder(ctx, s.mhz, s.symbol_rate_ks, s.rolloff, false),
                    tex: None,
                    seq: 0,
                    started: Instant::now(),
                    seen: Instant::now(),
                    tuning: (self.center_mhz, self.sample_rate_ms),
                });
                changed = true;
            } else {
                self.mosaic.candidates.push((s.clone(), scans));
            }
        }
        changed
    }

    /// Moves on from a watched broadcast that has left the spectrum, so that its picture does not go
    /// on searching for ever. True if another one is watched now.
    fn leave_lost_broadcast(&mut self, signals: &[Signal]) -> bool {
        let (Some(d), Some((mhz, rate))) = (&self.decoder, self.watched) else { return false };
        let on_air = signals.iter().any(|s| same_signal(mhz, rate.max(s.symbol_rate_ks), s.mhz));
        if on_air || lock_state(&d.status.lock().unwrap().stats) == LockState::Decoding {
            self.mosaic.main_seen = Instant::now();
            return false;
        }
        // A new selection is about to start, or a recording waits for the broadcast to come back.
        if self.pending_restart.is_some() || self.ts_recorder.progress().is_some() {
            return false;
        }
        let decoded: Vec<_> = self.mosaic.tiles.iter().map(|t| t.read(|s| (lock_state(s) == LockState::Decoding).then_some(s.snr_db))).collect();
        let next = successor(self.main_last_seen().elapsed(), &decoded);
        if let Some(i) = next {
            self.promote(i);
        }
        next.is_some()
    }

    /// A broadcast just selected counts as seen.
    fn main_last_seen(&self) -> Instant {
        self.mosaic.main_seen.max(self.watch_started)
    }

    /// Starts the decoder of a picture again; the last frame stays until a new one arrives.
    fn restart_tile(&mut self, ctx: &egui::Context, i: usize) {
        let (mhz, rate, rolloff) = {
            let t = &self.mosaic.tiles[i];
            (t.mhz, t.symbol_rate_ks, t.rolloff)
        };
        let decoder = self.spawn_decoder(ctx, mhz, rate, rolloff, false);
        let tile = &mut self.mosaic.tiles[i];
        tile.decoder = decoder;
        tile.seq = 0;
        tile.started = Instant::now();
        tile.tuning = (self.center_mhz, self.sample_rate_ms);
    }

    /// If the selected broadcast already has a picture, makes it the watched one.
    pub(super) fn adopt_tile(&mut self) -> bool {
        let tuning = (self.center_mhz, self.sample_rate_ms);
        let found = self.mosaic.tiles.iter().position(|t| {
            t.tuning == tuning && similar_rate(t.symbol_rate_ks, self.symbol_rate_ks) && same_signal(t.mhz, t.symbol_rate_ks, self.selected_mhz)
        });
        if let Some(i) = found {
            self.promote(i);
        }
        found.is_some()
    }

    /// The sound, the recording and the details go to this picture; no decoder is interrupted.
    fn promote(&mut self, i: usize) {
        let (Some(old), Some((mhz, symbol_rate_ks))) = (self.decoder.take(), self.watched) else { return };
        self.stop_ts_recording();
        self.pending_restart = None;
        let old_seen = self.main_last_seen();
        old.release();
        let new = self.mosaic.tiles.remove(i);
        self.mosaic.tiles.push(Tile {
            mhz,
            symbol_rate_ks,
            rolloff: self.watched_rolloff,
            decoder: old,
            tex: self.video_tex.take(),
            seq: self.video_seq,
            started: self.watch_started,
            seen: old_seen,
            tuning: new.tuning,
        });
        (self.selected_mhz, self.symbol_rate_ks, self.rolloff) = (new.mhz, new.symbol_rate_ks, new.rolloff);
        self.watched = Some((new.mhz, new.symbol_rate_ks));
        self.watched_rolloff = new.rolloff;
        new.decoder.make_main(self.monitor_config());
        self.decoder = Some(new.decoder);
        self.video_tex = new.tex;
        self.video_seq = new.seq;
        self.watch_started = new.started;
        self.mosaic.main_seen = new.seen;
        self.snr_history.clear();
        self.constellation.clear();
        self.constellation_frame = 0;
        self.detection = None;
    }

    /// The pictures side by side, in the order of their frequencies.
    pub(super) fn mosaic_view(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let t = self.t();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::BLACK);
        // None is the watched broadcast, Some the index of a tile.
        let mut order: Vec<(f64, Option<usize>)> = self.mosaic.tiles.iter().enumerate().map(|(i, t)| (t.mhz, Some(i))).collect();
        if let (Some(_), Some((mhz, _))) = (&self.decoder, self.watched) {
            order.push((mhz, None));
        }
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        if order.is_empty() {
            painter.text(rect.center(), Align2::CENTER_CENTER, t.mosaic_waiting, strong(18.0), ON_BLACK);
            return;
        }

        let cells = grid(rect, order.len());
        let mut picked = None;
        for (n, ((_, tile), cell)) in order.iter().zip(cells).enumerate() {
            let response = ui.interact(cell, ui.id().with(("picture", n)), Sense::click());
            if response.clicked() || response.double_clicked() {
                picked = Some((*tile, response.double_clicked()));
            }
            self.mosaic_picture(ui, cell, *tile, response.hovered());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{:.3} MHz", order[n].0)));
            response.on_hover_text(if tile.is_some() { t.mosaic_picture } else { t.mosaic_picture_main });
        }
        if let Some((tile, enlarge)) = picked {
            if let Some(i) = tile {
                self.promote(i);
            }
            if enlarge {
                self.leave_mosaic();
            }
        }
    }

    fn mosaic_picture(&self, ui: &egui::Ui, cell: Rect, tile: Option<usize>, hovered: bool) {
        let t = self.t();
        let (tex, decoder, mhz, rate) = match tile.map(|i| &self.mosaic.tiles[i]) {
            Some(tile) => (&tile.tex, &tile.decoder, tile.mhz, tile.symbol_rate_ks),
            None => {
                let (Some(d), Some((mhz, rate))) = (&self.decoder, self.watched) else { return };
                (&self.video_tex, d, mhz, rate)
            }
        };
        let (state, snr, service, player_failed) = {
            let status = decoder.status.lock().unwrap();
            let s = &status.stats;
            (lock_state(s), s.locked.then_some(s.snr_db), s.service.name.clone(), status.player.is_some())
        };
        let painter = ui.painter_at(cell);
        painter.rect_filled(cell, CornerRadius::ZERO, Color32::from_gray(18));
        match tex {
            Some(tex) => {
                painter.image(tex.id(), cell, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                let (text, color) = match state {
                    LockState::Decoding if player_failed => (t.video_unknown, ON_BLACK_MUTED),
                    LockState::Decoding => (t.video_waiting, ON_BLACK_MUTED),
                    LockState::TooWeak => (t.too_weak, ON_BLACK_BAD),
                    LockState::Searching => (t.video_searching, ON_BLACK_MUTED),
                };
                painter.text(cell.center(), Align2::CENTER_CENTER, text, FontId::proportional(theme().body), color);
            }
        }

        // Name, state and SNR on a dark strip along the lower edge.
        // Larger on a large picture, so that it can be read across the room in full screen.
        let k = (cell.width() / 560.0).clamp(1.0, 1.8);
        let strip = cell.with_min_y(cell.bottom() - 24.0 * k);
        painter.rect_filled(strip, CornerRadius::ZERO, Color32::from_black_alpha(185));
        let color = match state {
            LockState::Decoding => ON_BLACK_GOOD,
            LockState::TooWeak => ON_BLACK_BAD,
            LockState::Searching => ON_BLACK_MUTED,
        };
        let y = strip.center().y;
        painter.circle_filled(pos2(strip.left() + 11.0 * k, y), 3.5 * k, color);
        let snr = snr.map_or(format!("{rate:.0} kS/s"), |snr| format!("{snr:.1} dB"));
        let snr = painter.layout_no_wrap(snr, digits((theme().small + 0.5) * k), color);
        let mut right = strip.right() - 8.0 * k - snr.size().x;
        painter.galley(pos2(right, y - snr.size().y / 2.0), snr, ON_BLACK);
        if tile.is_none() {
            right -= 17.0;
            let icon = if self.audio_control.muted() { Icon::Muted } else { Icon::Volume };
            draw_icon(&painter, pos2(right, y), icon, ON_BLACK);
            right -= 10.0;
        }
        let name = service.or_else(|| self.station_at(mhz).map(str::to_string)).unwrap_or(format!("{mhz:.3}"));
        let clip = strip.with_max_x(right - 6.0);
        painter.with_clip_rect(clip).text(pos2(strip.left() + 21.0 * k, y), Align2::LEFT_CENTER, name, strong(theme().body * k), ON_BLACK);

        if tile.is_none() {
            painter.rect_stroke(cell, CornerRadius::ZERO, Stroke::new(2.0, theme().accent), StrokeKind::Inside);
        } else if hovered {
            painter.rect_stroke(cell, CornerRadius::ZERO, Stroke::new(1.0, ON_BLACK_MUTED), StrokeKind::Inside);
        }
    }
}

/// The rate measured on the spectrum wavers a little if it is not one of the usual ones.
fn similar_rate(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.1 * a.max(b)
}

/// Places `n` 16:9 pictures in the rectangle as large as they fit; a short last row is centred.
fn grid(rect: Rect, n: usize) -> Vec<Rect> {
    let width = |cols: usize| {
        let rows = n.div_ceil(cols);
        let w = (rect.width() - GAP * (cols - 1) as f32) / cols as f32;
        let h = (rect.height() - GAP * (rows - 1) as f32) / rows as f32;
        w.min(h * ASPECT)
    };
    let cols = (1..=n).max_by(|&a, &b| width(a).total_cmp(&width(b))).unwrap_or(1);
    let size = vec2(width(cols), width(cols) / ASPECT);
    let rows = n.div_ceil(cols);
    let height = rows as f32 * size.y + (rows - 1) as f32 * GAP;
    (0..n)
        .map(|i| {
            let row = i / cols;
            let in_row = if row == rows - 1 { n - row * cols } else { cols };
            let width = in_row as f32 * size.x + (in_row - 1) as f32 * GAP;
            let min = pos2(
                rect.center().x - width / 2.0 + (i % cols) as f32 * (size.x + GAP),
                rect.center().y - height / 2.0 + row as f32 * (size.y + GAP),
            );
            Rect::from_min_size(min, size)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measured_rate_and_the_common_one_take_turns() {
        assert_eq!(other_rate(305.0, 308.0), 333.0);
        assert_eq!(other_rate(333.0, 308.0), 308.0);
        assert_eq!(other_rate(333.0, 333.0), 333.0);
        assert_eq!(other_rate(305.0, 333.0), 333.0);
        // Measured 6 % off the rate it is decoded at, a signal that fades for a moment keeps it.
        let s = Signal { mhz: 10_496.72, symbol_rate_ks: 469.0, level_db: 0.0, level_known: true, rolloff: 0.2 };
        assert_eq!(next_try(10_496.72, 500.0, 1.0, &s), None);
        assert_eq!(next_try(10_496.72, 500.0, 7.0, &s), Some(469.0));
        // Nothing common near it.
        assert_eq!(other_rate(700.0, 710.0), 710.0);
    }

    #[test]
    fn a_lost_broadcast_gives_way_to_the_one_received_best() {
        let long = WATCHED_GONE_AFTER;
        assert_eq!(successor(long, &[Some(4.1), None, Some(10.2)]), Some(2));
        // A short fade, or a station about to start.
        assert_eq!(successor(long / 2, &[Some(4.1), None, Some(10.2)]), None);
        // Nothing else is received either.
        assert_eq!(successor(long, &[None, None]), None);
        assert_eq!(successor(long, &[]), None);
    }

    #[test]
    fn pictures_fit_and_do_not_overlap() {
        for size in [vec2(830.0, 466.0), vec2(1920.0, 1080.0), vec2(500.0, 900.0), vec2(1400.0, 300.0)] {
            let area = Rect::from_min_size(pos2(10.0, 20.0), size);
            for n in 1..=MAX_PICTURES {
                let cells = grid(area, n);
                assert_eq!(cells.len(), n);
                for (i, a) in cells.iter().enumerate() {
                    assert!(area.expand(0.5).contains_rect(*a), "{n} pictures in {size:?}: {a:?}");
                    assert!((a.width() / a.height() - ASPECT).abs() < 0.01);
                    assert!(cells[i + 1..].iter().all(|b| !a.shrink(0.5).intersects(*b)));
                }
            }
        }
    }

    #[test]
    fn four_pictures_make_two_rows() {
        let cells = grid(Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 900.0)), 4);
        assert_eq!(cells[0].top(), cells[1].top());
        assert!(cells[2].top() > cells[0].bottom());
    }
}
