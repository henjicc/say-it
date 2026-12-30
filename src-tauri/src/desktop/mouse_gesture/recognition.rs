const SAMPLE_WINDOW: Duration = Duration::from_millis(650);
const STOP_DWELL: Duration = Duration::from_millis(140);
const COOLDOWN: Duration = Duration::from_millis(1500);
const MIN_SAMPLE_DISTANCE: f64 = 3.0;
const RAPID_CLICK_INTERVAL: Duration = Duration::from_millis(420);
const RAPID_CLICK_PRESS_MAX: Duration = Duration::from_millis(350);
const RAPID_CLICK_RADIUS: f64 = 12.0;

#[derive(Clone, Copy, Debug)]
struct PointerSample {
    x: f64,
    y: f64,
    at: Instant,
    button_down: bool,
    left_pressed: bool,
    left_released: bool,
    native_click_count: u8,
    cursor_is_ibeam: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RapidClickTrigger {
    position: (i32, i32),
    cursor_is_ibeam: bool,
}

#[derive(Clone, Copy, Debug)]
struct CompletedClick {
    x: f64,
    y: f64,
    at: Instant,
}

#[derive(Clone, Copy, Debug)]
struct GestureThresholds {
    min_path: f64,
    min_leg: f64,
    min_speed: f64,
    min_reversals: usize,
}

fn thresholds(sensitivity: u8) -> GestureThresholds {
    let amount = sensitivity.min(100) as f64 / 100.0;
    GestureThresholds {
        min_path: 420.0 - 200.0 * amount,
        min_leg: 44.0 - 22.0 * amount,
        min_speed: 900.0 - 350.0 * amount,
        min_reversals: if sensitivity <= 30 {
            5
        } else if sensitivity <= 70 {
            4
        } else {
            3
        },
    }
}

#[derive(Default)]
struct GestureRecognizer {
    samples: VecDeque<PointerSample>,
    last_motion_at: Option<Instant>,
    cooldown_until: Option<Instant>,
}

impl GestureRecognizer {
    fn next_tick(&self) -> Option<Instant> {
        if self.samples.len() < 3 {
            return None;
        }
        self.last_motion_at.map(|last| {
            let dwell = last + STOP_DWELL;
            self.cooldown_until
                .map_or(dwell, |cooldown| dwell.max(cooldown))
        })
    }

    fn reset(&mut self) {
        self.samples.clear();
        self.last_motion_at = None;
    }

    fn reset_all(&mut self) {
        self.reset();
        self.cooldown_until = None;
    }

    fn push(&mut self, sample: PointerSample) {
        if sample.button_down || sample.left_pressed || sample.left_released {
            self.reset();
            return;
        }
        if self
            .cooldown_until
            .is_some_and(|deadline| sample.at < deadline)
        {
            return;
        }
        while self
            .samples
            .front()
            .is_some_and(|value| sample.at.duration_since(value.at) > SAMPLE_WINDOW)
        {
            self.samples.pop_front();
        }
        if let Some(last) = self.samples.back() {
            if ((sample.x - last.x).powi(2) + (sample.y - last.y).powi(2)).sqrt()
                < MIN_SAMPLE_DISTANCE
            {
                return;
            }
        }
        self.samples.push_back(sample);
        self.last_motion_at = Some(sample.at);
    }

    fn tick(&mut self, now: Instant, sensitivity: u8) -> Option<(i32, i32)> {
        if self.cooldown_until.is_some_and(|deadline| now < deadline) {
            return None;
        }
        let last_motion = self.last_motion_at?;
        if now.duration_since(last_motion) < STOP_DWELL || self.samples.len() < 3 {
            return None;
        }
        while self
            .samples
            .front()
            .is_some_and(|value| now.duration_since(value.at) > SAMPLE_WINDOW + STOP_DWELL)
        {
            self.samples.pop_front();
        }
        let first = *self.samples.front()?;
        let last = *self.samples.back()?;
        let elapsed = last.at.duration_since(first.at).as_secs_f64().max(0.001);
        let mut path = 0.0;
        let mut x_travel = 0.0;
        let mut y_travel = 0.0;
        let mut deltas = Vec::with_capacity(self.samples.len().saturating_sub(1));
        let mut previous = first;
        for sample in self.samples.iter().skip(1).copied() {
            let dx = sample.x - previous.x;
            let dy = sample.y - previous.y;
            path += (dx * dx + dy * dy).sqrt();
            x_travel += dx.abs();
            y_travel += dy.abs();
            deltas.push((dx, dy));
            previous = sample;
        }
        let threshold = thresholds(sensitivity);
        let net = ((last.x - first.x).powi(2) + (last.y - first.y).powi(2)).sqrt();
        if path < threshold.min_path
            || path / elapsed < threshold.min_speed
            || net / path.max(1.0) > 0.35
        {
            self.reset();
            return None;
        }

        let use_x = x_travel >= y_travel;
        let mut reversals = 0usize;
        let mut direction = 0i8;
        let mut leg = 0.0;
        for (dx, dy) in deltas {
            let value = if use_x { dx } else { dy };
            if value.abs() < 0.5 {
                continue;
            }
            let next_direction = if value > 0.0 { 1 } else { -1 };
            if direction == 0 {
                direction = next_direction;
                leg = value.abs();
            } else if next_direction == direction {
                leg += value.abs();
            } else if leg >= threshold.min_leg {
                reversals += 1;
                direction = next_direction;
                leg = value.abs();
            }
        }
        if reversals < threshold.min_reversals {
            self.reset();
            return None;
        }
        self.reset();
        self.cooldown_until = Some(now + COOLDOWN);
        Some((last.x.round() as i32, last.y.round() as i32))
    }
}

#[derive(Default)]
struct RapidClickRecognizer {
    clicks: VecDeque<CompletedClick>,
    press: Option<PointerSample>,
    dragged: bool,
    cooldown_until: Option<Instant>,
    /// 重置后忽略系统仍在延续的旧 clickState 序列，直到新的单击序列（clickCount <= 1）开始。
    ignore_stale_native_clicks: bool,
}

impl RapidClickRecognizer {
    fn reset(&mut self) {
        self.clicks.clear();
        self.press = None;
        self.dragged = false;
    }

    fn reset_all(&mut self) {
        self.reset();
        self.cooldown_until = None;
        self.ignore_stale_native_clicks = true;
    }

    fn push(&mut self, sample: PointerSample, required_clicks: u8) -> Option<RapidClickTrigger> {
        if self
            .cooldown_until
            .is_some_and(|deadline| sample.at < deadline)
        {
            return None;
        }

        if sample.left_pressed {
            self.press = Some(sample);
            self.dragged = false;
            return None;
        }

        // macOS 的全局事件回调在 leftMouseUp 到达时，系统按钮状态仍可能短暂报告为按下。
        // 释放沿必须优先处理，否则整组连击永远无法形成一次完整点击。
        if sample.left_released {
            return self.finish_click(sample, required_clicks);
        }

        if sample.button_down {
            if let Some(press) = self.press {
                let distance = ((sample.x - press.x).powi(2) + (sample.y - press.y).powi(2)).sqrt();
                if distance > RAPID_CLICK_RADIUS {
                    self.dragged = true;
                    self.clicks.clear();
                }
            } else {
                self.reset();
            }
            return None;
        }

        None
    }

    fn finish_click(
        &mut self,
        sample: PointerSample,
        required_clicks: u8,
    ) -> Option<RapidClickTrigger> {
        let Some(press) = self.press.take() else {
            self.clicks.clear();
            return None;
        };
        let distance = ((sample.x - press.x).powi(2) + (sample.y - press.y).powi(2)).sqrt();
        if self.dragged
            || sample.at.duration_since(press.at) > RAPID_CLICK_PRESS_MAX
            || distance > RAPID_CLICK_RADIUS
        {
            self.reset();
            return None;
        }

        let trigger = RapidClickTrigger {
            position: (sample.x.round() as i32, sample.y.round() as i32),
            cursor_is_ibeam: press.cursor_is_ibeam || sample.cursor_is_ibeam,
        };
        let required_clicks =
            required_clicks.clamp(MIN_MOUSE_RAPID_CLICK_COUNT, MAX_MOUSE_RAPID_CLICK_COUNT);
        if sample.native_click_count <= 1 {
            self.ignore_stale_native_clicks = false;
        }
        if !self.ignore_stale_native_clicks && sample.native_click_count >= required_clicks {
            self.reset();
            self.cooldown_until = Some(sample.at + COOLDOWN);
            return Some(trigger);
        }

        if self.clicks.back().is_some_and(|last| {
            sample.at.duration_since(last.at) > RAPID_CLICK_INTERVAL
                || ((sample.x - last.x).powi(2) + (sample.y - last.y).powi(2)).sqrt()
                    > RAPID_CLICK_RADIUS
        }) {
            self.clicks.clear();
        }
        self.clicks.push_back(CompletedClick {
            x: sample.x,
            y: sample.y,
            at: sample.at,
        });
        if self.clicks.len() < required_clicks as usize {
            return None;
        }

        self.reset();
        self.cooldown_until = Some(sample.at + COOLDOWN);
        Some(trigger)
    }
}
