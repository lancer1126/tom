//! Shake detection and cursor zoom animation state machine.
//!
//! Pure Rust, zero OS dependencies, designed for raw mouse deltas (`WM_INPUT`).

const MAX_STROKES: usize = 32;

/// Shorter window used to detect continued shaking while already enlarged.
const CONTINUE_WINDOW_SECS: f64 = 0.30;

/// Animation timings (seconds).
pub const GROW_DURATION_SECS: f64 = 0.14;
pub const SHRINK_DURATION_SECS: f64 = 0.22;

pub const DEFAULT_SENSITIVITY: u32 = 35; // 1..=100 (lower = calmer / harder to trigger)
pub const MIN_SENSITIVITY: u32 = 1;
pub const MAX_SENSITIVITY: u32 = 100;

pub const DEFAULT_SCALE_PERCENT: u32 = 400; // 200..=600 (2.0x .. 6.0x)
pub const MIN_SCALE_PERCENT: u32 = 200;
pub const MAX_SCALE_PERCENT: u32 = 600;

pub const DEFAULT_HOLD_DURATION_MS: u32 = 500; // 200..=3000 (0.2s .. 3.0s)
pub const MIN_HOLD_DURATION_MS: u32 = 200;
pub const MAX_HOLD_DURATION_MS: u32 = 3000;

#[derive(Clone, Copy, Debug)]
struct Thresholds {
    window_secs: f64,
    min_stroke: f64,
    reversal_noise: f64,
    min_strokes: usize,
    min_total_dist: f64,
    min_each_dir_dist: f64,
    continue_strokes: usize,
    continue_dist: f64,
}

/// Map user sensitivity `1..=100` onto a wide logarithmic threshold curve.
/// - `100` -> gentle wiggle (touchpads / 400 DPI mice)
/// - `35`  -> calm default (800–2400 DPI mice, resistant to casual motion)
/// - `1`   -> very strict (3200–6400+ DPI gaming mice)
fn thresholds_for_sensitivity(sensitivity: u32) -> Thresholds {
    let s = sensitivity.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY);
    // u = 0.0 at s=100 (most sensitive), u = 1.0 at s=1 (least sensitive)
    let u = (MAX_SENSITIVITY - s) as f64 / (MAX_SENSITIVITY - MIN_SENSITIVITY) as f64;

    let window_secs = 0.42 - 0.10 * u; // 0.42s .. 0.32s
    let min_stroke = 40.0 * 8.0_f64.powf(u); // 40 .. 320 raw counts
    let reversal_noise = (min_stroke * 0.28).max(10.0); // 11 .. 90 raw counts
    let min_total_dist = 320.0 * 18.0_f64.powf(u); // 320 .. 5760 raw counts
    let min_each_dir_dist = min_total_dist * 0.38;

    let min_strokes = if s >= 80 {
        4
    } else if s >= 25 {
        5
    } else {
        6
    };

    let continue_strokes = if s >= 70 { 2 } else { 3 };
    let continue_dist = min_total_dist * 0.36;

    Thresholds {
        window_secs,
        min_stroke,
        reversal_noise,
        min_strokes,
        min_total_dist,
        min_each_dir_dist,
        continue_strokes,
        continue_dist,
    }
}

#[derive(Clone, Copy, Debug)]
struct Stroke {
    time: f64,
    dist: f64,
    dir: i8, // -1 or +1
}

#[derive(Clone, Copy, Debug)]
struct AxisStats {
    alternating_count: usize,
    total_dist: f64,
    pos_dist: f64,
    neg_dist: f64,
}

#[derive(Clone, Copy, Debug)]
struct AxisTracker {
    strokes: [Stroke; MAX_STROKES],
    len: usize,
    cur_dir: i8,
    cur_dist: f64,
    pending_opp: f64,
    last_time: f64,
}

impl AxisTracker {
    const fn new() -> Self {
        Self {
            strokes: [Stroke {
                time: 0.0,
                dist: 0.0,
                dir: 0,
            }; MAX_STROKES],
            len: 0,
            cur_dir: 0,
            cur_dist: 0.0,
            pending_opp: 0.0,
            last_time: 0.0,
        }
    }

    fn reset(&mut self) {
        self.len = 0;
        self.cur_dir = 0;
        self.cur_dist = 0.0;
        self.pending_opp = 0.0;
    }

    fn push_stroke(&mut self, stroke: Stroke) {
        if self.len < MAX_STROKES {
            self.strokes[self.len] = stroke;
            self.len += 1;
        } else {
            self.strokes.copy_within(1..MAX_STROKES, 0);
            self.strokes[MAX_STROKES - 1] = stroke;
        }
    }

    fn prune(&mut self, now: f64, window: f64) {
        let cutoff = now - window;
        let mut first_valid = 0;
        while first_valid < self.len && self.strokes[first_valid].time < cutoff {
            first_valid += 1;
        }
        if first_valid > 0 {
            self.strokes.copy_within(first_valid..self.len, 0);
            self.len -= first_valid;
        }
        if now - self.last_time > window {
            self.cur_dir = 0;
            self.cur_dist = 0.0;
            self.pending_opp = 0.0;
        }
    }

    fn feed(&mut self, now: f64, delta: f64, th: Thresholds) {
        if delta == 0.0 {
            return;
        }
        // Reset stale in-progress stroke after a short pause so stop-and-go motion never chains.
        if now - self.last_time > 0.15 {
            self.cur_dir = 0;
            self.cur_dist = 0.0;
            self.pending_opp = 0.0;
        }
        self.last_time = now;

        let dir: i8 = if delta > 0.0 { 1 } else { -1 };
        let mag = delta.abs();

        if self.cur_dir == 0 {
            self.cur_dir = dir;
            self.cur_dist = mag;
            self.pending_opp = 0.0;
        } else if self.cur_dir == dir {
            self.cur_dist += mag;
            self.pending_opp = 0.0;
        } else {
            // Opposite direction: ignore minor hand curves before committing reversal.
            self.pending_opp += mag;
            if self.pending_opp >= th.reversal_noise {
                if self.cur_dist >= th.min_stroke {
                    self.push_stroke(Stroke {
                        time: now,
                        dist: self.cur_dist,
                        dir: self.cur_dir,
                    });
                }
                self.cur_dir = dir;
                self.cur_dist = self.pending_opp;
                self.pending_opp = 0.0;
            }
        }
    }

    fn stats(&self, now: f64, window: f64, min_stroke: f64) -> AxisStats {
        let cutoff = now - window;
        let mut alternating_count = 0usize;
        let mut total_dist = 0.0f64;
        let mut pos_dist = 0.0f64;
        let mut neg_dist = 0.0f64;
        let mut last_dir: i8 = 0;

        for i in 0..self.len {
            let s = self.strokes[i];
            if s.time < cutoff {
                continue;
            }
            if last_dir == 0 || s.dir != last_dir {
                alternating_count += 1;
                last_dir = s.dir;
            }
            total_dist += s.dist;
            if s.dir > 0 {
                pos_dist += s.dist;
            } else {
                neg_dist += s.dist;
            }
        }

        if self.cur_dir != 0 && self.cur_dist >= min_stroke && now - self.last_time <= window {
            if last_dir == 0 || self.cur_dir != last_dir {
                alternating_count += 1;
            }
            total_dist += self.cur_dist;
            if self.cur_dir > 0 {
                pos_dist += self.cur_dist;
            } else {
                neg_dist += self.cur_dist;
            }
        }

        AxisStats {
            alternating_count,
            total_dist,
            pos_dist,
            neg_dist,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AnimPhase {
    Idle,
    Growing { start_time: f64, from_scale: f32 },
    Holding { hold_until: f64 },
    Shrinking { start_time: f64, from_scale: f32 },
}

pub struct ShakeController {
    axis_x: AxisTracker,
    axis_y: AxisTracker,
    sensitivity: u32,
    max_scale: f32,
    hold_duration_secs: f64,
    phase: AnimPhase,
    current_scale: f32,
}

impl ShakeController {
    pub fn new(sensitivity: u32, scale_percent: u32, hold_duration_ms: u32) -> Self {
        Self {
            axis_x: AxisTracker::new(),
            axis_y: AxisTracker::new(),
            sensitivity: sensitivity.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY),
            max_scale: scale_percent.clamp(MIN_SCALE_PERCENT, MAX_SCALE_PERCENT) as f32 / 100.0,
            hold_duration_secs: hold_duration_ms
                .clamp(MIN_HOLD_DURATION_MS, MAX_HOLD_DURATION_MS) as f64
                / 1000.0,
            phase: AnimPhase::Idle,
            current_scale: 1.0,
        }
    }

    pub fn set_sensitivity(&mut self, sensitivity: u32) {
        self.sensitivity = sensitivity.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY);
        self.axis_x.reset();
        self.axis_y.reset();
    }

    pub fn set_scale_percent(&mut self, scale_percent: u32) {
        self.max_scale = scale_percent.clamp(MIN_SCALE_PERCENT, MAX_SCALE_PERCENT) as f32 / 100.0;
    }

    pub fn set_hold_duration_ms(&mut self, hold_duration_ms: u32) {
        self.hold_duration_secs = hold_duration_ms
            .clamp(MIN_HOLD_DURATION_MS, MAX_HOLD_DURATION_MS) as f64
            / 1000.0;
    }

    /// Reset all state.
    pub fn reset(&mut self) {
        self.axis_x.reset();
        self.axis_y.reset();
        self.phase = AnimPhase::Idle;
        self.current_scale = 1.0;
    }

    /// Feed a raw mouse delta event. Returns `true` if the overlay is now active.
    pub fn on_raw_delta(&mut self, now: f64, dx: i32, dy: i32) -> bool {
        let th = thresholds_for_sensitivity(self.sensitivity);
        self.axis_x.prune(now, th.window_secs);
        self.axis_y.prune(now, th.window_secs);

        if dx != 0 {
            self.axis_x.feed(now, dx as f64, th);
        }
        if dy != 0 {
            self.axis_y.feed(now, dy as f64, th);
        }

        let is_active = self.phase != AnimPhase::Idle;

        if !is_active {
            if self.check_trigger(now, th) {
                self.phase = AnimPhase::Growing {
                    start_time: now,
                    from_scale: 1.0,
                };
                self.current_scale = 1.0;
                return true;
            }
            false
        } else {
            if self.check_continue(now, th) {
                match self.phase {
                    AnimPhase::Holding { .. } => {
                        self.phase = AnimPhase::Holding {
                            hold_until: now + self.hold_duration_secs,
                        };
                    }
                    AnimPhase::Shrinking { .. } => {
                        let cur = self.current_scale;
                        self.phase = AnimPhase::Growing {
                            start_time: now,
                            from_scale: cur,
                        };
                    }
                    AnimPhase::Growing { .. } | AnimPhase::Idle => {}
                }
            }
            true
        }
    }

    /// Advance animation to `now`. Returns `Some(scale)` while visible, or `None` once idle.
    pub fn tick(&mut self, now: f64) -> Option<f32> {
        let target_max = self.max_scale;
        match self.phase {
            AnimPhase::Idle => {
                self.current_scale = 1.0;
                None
            }
            AnimPhase::Growing {
                start_time,
                from_scale,
            } => {
                let t = ((now - start_time) / GROW_DURATION_SECS).clamp(0.0, 1.0) as f32;
                let eased = ease_out_cubic(t);
                self.current_scale = from_scale + (target_max - from_scale) * eased;
                if t >= 1.0 {
                    self.current_scale = target_max;
                    self.phase = AnimPhase::Holding {
                        hold_until: now + self.hold_duration_secs,
                    };
                }
                Some(self.current_scale)
            }
            AnimPhase::Holding { hold_until } => {
                self.current_scale = target_max;
                if now >= hold_until {
                    self.phase = AnimPhase::Shrinking {
                        start_time: now,
                        from_scale: target_max,
                    };
                }
                Some(self.current_scale)
            }
            AnimPhase::Shrinking {
                start_time,
                from_scale,
            } => {
                let t = ((now - start_time) / SHRINK_DURATION_SECS).clamp(0.0, 1.0) as f32;
                let eased = ease_in_out_quad(t);
                self.current_scale = from_scale + (1.0 - from_scale) * eased;
                // Hand back to the native system cursor as soon as the rendered cursor
                // is visually at 1.0x instead of stalling on near-zero delta tail frames.
                if t >= 1.0 || self.current_scale <= 1.03 {
                    self.current_scale = 1.0;
                    self.phase = AnimPhase::Idle;
                    self.axis_x.reset();
                    self.axis_y.reset();
                    None
                } else {
                    Some(self.current_scale)
                }
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.phase != AnimPhase::Idle
    }

    fn check_trigger(&self, now: f64, th: Thresholds) -> bool {
        let sx = self.axis_x.stats(now, th.window_secs, th.min_stroke);
        let sy = self.axis_y.stats(now, th.window_secs, th.min_stroke);
        let combined = (sx.total_dist + sy.total_dist).max(1.0);

        let axis_ok = |s: AxisStats| -> bool {
            if s.total_dist < 0.42 * combined {
                return false;
            }
            if s.pos_dist < th.min_each_dir_dist || s.neg_dist < th.min_each_dir_dist {
                return false;
            }
            s.alternating_count >= th.min_strokes && s.total_dist >= th.min_total_dist
        };

        axis_ok(sx) || axis_ok(sy)
    }

    fn check_continue(&self, now: f64, th: Thresholds) -> bool {
        let sx = self.axis_x.stats(now, CONTINUE_WINDOW_SECS, th.min_stroke);
        let sy = self.axis_y.stats(now, CONTINUE_WINDOW_SECS, th.min_stroke);

        (sx.alternating_count >= th.continue_strokes && sx.total_dist >= th.continue_dist)
            || (sy.alternating_count >= th.continue_strokes && sy.total_dist >= th.continue_dist)
    }
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

#[inline]
fn ease_in_out_quad(t: f32) -> f32 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        let f = 1.0 - t;
        1.0 - 2.0 * f * f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_fast_flick_does_not_trigger() {
        let mut ctrl = ShakeController::new(
            DEFAULT_SENSITIVITY,
            DEFAULT_SCALE_PERCENT,
            DEFAULT_HOLD_DURATION_MS,
        );
        for i in 0..30 {
            let active = ctrl.on_raw_delta(i as f64 * 0.01, 220, 6);
            assert!(!active, "straight flick should never trigger shake");
        }
    }

    #[test]
    fn curved_horizontal_drag_with_vertical_wobble_does_not_trigger() {
        let mut ctrl = ShakeController::new(
            DEFAULT_SENSITIVITY,
            DEFAULT_SCALE_PERCENT,
            DEFAULT_HOLD_DURATION_MS,
        );
        let ys = [180, -180, 180, -180, 180, -180];
        for (i, &dy) in ys.iter().enumerate() {
            let active = ctrl.on_raw_delta(i as f64 * 0.04, 700, dy);
            assert!(!active, "perpendicular wobble must not trigger");
        }
    }

    #[test]
    fn casual_medium_back_and_forth_does_not_trigger_at_default() {
        let mut ctrl = ShakeController::new(
            DEFAULT_SENSITIVITY,
            DEFAULT_SCALE_PERCENT,
            DEFAULT_HOLD_DURATION_MS,
        );
        // Even ~1100 raw counts of casual browsing movement must stay calm at default sensitivity.
        let deltas = [220, -220, 220, -220, 220];
        for (i, &dx) in deltas.iter().enumerate() {
            let active = ctrl.on_raw_delta(i as f64 * 0.05, dx, 0);
            assert!(!active, "casual browsing motion should not trigger at default");
        }
    }

    #[test]
    fn vigorous_horizontal_shake_triggers_and_returns_to_idle() {
        let mut ctrl = ShakeController::new(DEFAULT_SENSITIVITY, 450, 1000);
        // Vigorous intentional shake: 5 alternating strokes (~2500 counts total in 250ms)
        let deltas = [260, 260, -280, -280, 280, 280, -280, -280, 260, 260];
        let mut t = 0.0;
        let mut triggered = false;
        for &dx in &deltas {
            t += 0.025;
            if ctrl.on_raw_delta(t, dx, 0) {
                triggered = true;
            }
        }
        assert!(triggered, "vigorous back-and-forth shake must trigger");

        let s_peak = ctrl.tick(t + GROW_DURATION_SECS + 0.01).unwrap();
        assert!((s_peak - 4.5).abs() < 1e-4, "should honor custom max_scale");

        // Still holding at 0.5s when hold_duration is 1.0s
        let s_still_hold = ctrl.tick(t + GROW_DURATION_SECS + 0.50).unwrap();
        assert!((s_still_hold - 4.5).abs() < 1e-4, "should honor custom hold_duration");

        let shrink_start = t + GROW_DURATION_SECS + 1.02;
        let _ = ctrl.tick(shrink_start);
        let done = ctrl.tick(shrink_start + SHRINK_DURATION_SECS + 0.05);
        assert!(done.is_none());
        assert!(!ctrl.is_active());
    }

    #[test]
    fn shrinking_makes_steady_progress_without_tail_plateau() {
        let mut ctrl = ShakeController::new(DEFAULT_SENSITIVITY, 400, 200);
        let deltas = [260, 260, -280, -280, 280, 280, -280, -280, 260, 260];
        let mut t = 0.0;
        for &dx in &deltas {
            t += 0.025;
            ctrl.on_raw_delta(t, dx, 0);
        }
        // Enter Holding then transition into Shrinking
        let hold_t = t + GROW_DURATION_SECS + 0.01;
        assert!((ctrl.tick(hold_t).unwrap() - 4.0).abs() < 1e-4);
        let shrink_t = hold_t + 0.25;
        let _ = ctrl.tick(shrink_t);

        let mut scales = Vec::new();
        let mut cur_t = shrink_t;
        for _ in 0..20 {
            cur_t += 0.016;
            match ctrl.tick(cur_t) {
                Some(s) => scales.push(s),
                None => break,
            }
        }
        assert!(!ctrl.is_active(), "shrink should finish within 20 frames");
        assert!(scales.len() >= 10, "shrink should span smooth frames");
        // Final frame before native-cursor handoff must never stall at near-1.0x for multiple frames.
        let near_one_count = scales.iter().filter(|&&s| s < 1.06).count();
        assert!(
            near_one_count <= 1,
            "expected at most 1 frame below 1.06x before handoff, got {scales:?}"
        );
    }

    #[test]
    fn sensitivity_curve_is_monotonic() {
        let low = thresholds_for_sensitivity(1);
        let mid = thresholds_for_sensitivity(50);
        let high = thresholds_for_sensitivity(100);
        assert!(low.min_total_dist > mid.min_total_dist);
        assert!(mid.min_total_dist > high.min_total_dist);
        assert!(low.min_stroke > mid.min_stroke);
        assert!(mid.min_stroke > high.min_stroke);
    }
}
