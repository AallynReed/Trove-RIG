//! What time it is in something that plays, and how much it counts.

const FOREVER: f32 = f32::from_bits(0x7f0f_ffff);

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub active: bool,
    pub weight: f32,
    /// How often it plays. 0 is forever.
    pub loops: i32,
    /// Which round it is in.
    pub round: i32,
    /// Every round starts and ends by itself, not coming from or going on to another one.
    pub clamped: bool,
    /// When it is over.
    pub end: Option<f32>,
    /// A new speed also moves the end.
    pub end_follows_speed: bool,
    pub ease_in: Option<Ease>,
    pub ease_out: Option<Ease>,
    /// A new speed also stretches the easing.
    pub ease_follows_speed: bool,
    clock: f32,
    time: f32,
    duration: f32,
    speed: f32,
}

/// Lets the weight change over time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ease {
    pub start: f32,
    pub end: f32,
    /// At the start, at the end, and two in between that bend the way there. 255 is all of the weight.
    pub values: [u8; 4],
}

impl Ease {
    pub fn new(start: f32, end: f32, values: [f32; 4]) -> Self {
        Self {
            start,
            end,
            values: values.map(byte),
        }
    }

    fn value(&self, index: usize) -> f32 {
        f32::from(self.values[index]) * 0.003_921_569
    }

    fn at(&self, clock: f32) -> f32 {
        let length = self.end - self.start;
        let t = if length == 0.0 {
            if clock < self.start { 0.0 } else { 1.0 }
        } else {
            ((clock - self.start) / length).clamp(0.0, 1.0)
        };
        let s = 1.0 - t;
        s * 3.0 * s * t * self.value(1)
            + s * s * s * self.value(0)
            + s * 3.0 * t * t * self.value(2)
            + t * t * t * self.value(3)
    }

    fn change(&mut self, change: impl Fn(f32) -> f32) {
        self.start = change(self.start);
        self.end = change(self.end);
    }
}

impl Control {
    /// Starts at the time `clock` with something that takes `duration`.
    pub fn new(clock: f32, duration: f32) -> Self {
        Self {
            active: true,
            weight: 1.0,
            loops: 1,
            round: 0,
            clamped: false,
            end: None,
            end_follows_speed: false,
            ease_in: None,
            ease_out: None,
            ease_follows_speed: false,
            clock,
            time: 0.0,
            duration,
            speed: 1.0,
        }
    }

    pub fn clock(&self) -> f32 {
        self.clock
    }

    pub fn set_clock(&mut self, clock: f32) {
        let passed = clock - self.clock;
        self.clock = clock;
        if passed == 0.0 {
            return;
        }
        self.time += passed * self.speed;
        let outside = if self.time < 0.0 {
            self.loops == 0 || self.round >= 1
        } else {
            self.time >= self.duration && (self.loops == 0 || self.round < self.loops - 1)
        };
        if outside {
            self.wrap();
        }
    }

    /// Makes all clocks later without anything having happened.
    pub fn shift_clock(&mut self, by: f32) {
        self.clock += by;
        self.end = self.end.map(|end| by + end);
        for ease in [&mut self.ease_in, &mut self.ease_out]
            .into_iter()
            .flatten()
        {
            ease.change(|time| by + time);
        }
    }

    /// At the time `clock`, `time` and `round` are to be what is given. It is `now` until then.
    pub fn aim(&mut self, now: f32, clock: f32, time: f32, round: i32) {
        self.clock = now;
        self.round = round;
        self.time = time - (clock - now) * self.speed;
        self.wrap();
    }

    fn wrap(&mut self) {
        if self.duration <= 0.0 {
            return;
        }
        let mut round = (self.time / self.duration) as i32 + self.round;
        if self.time < 0.0 {
            round -= 1;
        }
        if self.loops != 0 {
            round = round.min(self.loops - 1).max(0);
        }
        let more = round - self.round;
        if more != 0 {
            self.round = round;
            self.time -= more as f32 * self.duration;
        }
    }

    /// How far it is in this round. Can be before the start of the first or after the end of the last one.
    pub fn time(&self) -> f32 {
        self.time
    }

    pub fn set_time(&mut self, time: f32) {
        self.time = time;
    }

    pub fn clamped_time(&self) -> f32 {
        if self.time < 0.0 {
            0.0
        } else if self.duration < self.time {
            self.duration
        } else {
            self.time
        }
    }

    /// Of one round at normal speed.
    pub fn duration(&self) -> f32 {
        self.duration
    }

    /// Of one round at this speed.
    pub fn round_duration(&self) -> f32 {
        match self.speed {
            0.0 => FOREVER,
            speed => self.duration / speed.abs(),
        }
    }

    pub fn whole_duration(&self) -> f32 {
        match self.speed {
            _ if self.loops == 0 => FOREVER,
            speed if speed > 0.0 => self.duration / speed * self.loops as f32,
            speed if speed < 0.0 => -(self.duration / speed) * self.loops as f32,
            _ => FOREVER,
        }
    }

    pub fn duration_left(&self) -> f32 {
        let slowness = 1.0 / self.speed;
        if self.loops == 0 {
            FOREVER
        } else if self.speed > 0.0 {
            match self.loops - self.round {
                left if left > 0 => {
                    (left - 1) as f32 * (slowness * self.duration)
                        + (self.duration - self.time) * slowness
                }
                _ => 0.0,
            }
        } else if self.speed < 0.0 {
            match self.round {
                round if round >= 0 => {
                    -(slowness * self.duration) * round as f32 + -(slowness * self.time)
                }
                _ => 0.0,
            }
        } else {
            FOREVER
        }
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// With a speed of 0, an end or easing that follows it stays as it is.
    pub fn set_speed(&mut self, speed: f32) {
        let (clock, old) = (self.clock, self.speed);
        let change = |time: f32| match speed {
            0.0 => time,
            _ => (time - clock) * old / speed + clock,
        };
        if self.end_follows_speed {
            self.end = self.end.map(change);
        }
        if self.ease_follows_speed {
            for ease in [&mut self.ease_in, &mut self.ease_out]
                .into_iter()
                .flatten()
            {
                ease.change(change);
            }
        }
        self.speed = speed;
    }

    /// Whether curves go on before the start and after the end of this round.
    pub fn goes_on(&self) -> [bool; 2] {
        if self.clamped {
            [false; 2]
        } else if self.loops == 0 {
            [true; 2]
        } else {
            [self.round > 0, self.round < self.loops - 1]
        }
    }

    pub fn complete_at(&mut self, clock: f32) {
        self.end = Some(clock);
        self.end_follows_speed = false;
    }

    pub fn is_complete(&self) -> bool {
        self.end.is_some_and(|end| end <= self.clock)
    }

    /// Lets the weight grow for some time, from nothing or from what it is, and returns when that is done.
    pub fn fade_in(&mut self, duration: f32, from_now: bool) -> f32 {
        let value = byte(if from_now { self.ease() } else { 0.0 });
        let end = self.clock + duration;
        self.ease_in = Some(Ease {
            start: self.clock,
            end,
            values: [value, value, 255, 255],
        });
        self.ease_out = None;
        end
    }

    pub fn fade_out(&mut self, duration: f32) -> f32 {
        let value = byte(self.ease());
        let end = self.clock + duration;
        self.ease_out = Some(Ease {
            start: self.clock,
            end,
            values: [value, value, 0, 0],
        });
        self.ease_in = None;
        end
    }

    /// How much of the weight counts right now.
    pub fn ease(&self) -> f32 {
        let clock = self.clock;
        if let (Some(ease_in), Some(ease_out)) = (&self.ease_in, &self.ease_out)
            && ease_out.start <= ease_in.start
        {
            if clock <= ease_out.end {
                return ease_out.at(clock);
            }
            if clock > ease_in.start {
                return if clock > ease_in.end {
                    1.0
                } else {
                    ease_in.at(clock)
                };
            }
            let t = (clock - ease_out.end) / (ease_in.start - ease_out.end);
            return (1.0 - t) * ease_out.value(3) + ease_in.value(0) * t;
        }
        match (&self.ease_in, &self.ease_out) {
            (Some(ease), _) if clock <= ease.end => ease.at(clock),
            (_, Some(ease)) if clock >= ease.start => ease.at(clock),
            _ => 1.0,
        }
    }

    pub fn effective_weight(&self) -> f32 {
        if self.active {
            self.ease() * self.weight
        } else {
            0.0
        }
    }

    pub fn has_effect(&self) -> bool {
        self.active && self.weight != 0.0
    }
}

fn byte(value: f32) -> u8 {
    (value * 255.0 + 0.5) as i32 as u8
}
