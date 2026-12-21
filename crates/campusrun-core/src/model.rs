//! 运动模型：平滑配速、横向偏移/抖动、停留漂移（移植自 ios_campusrun.py）。
//!
//! 三个模型共用同一个 `random.Random`，调用顺序与旧版一致，因此同一种子产生同一条轨迹。

use crate::py::{self, Random};

/// 按距离在随机目标之间余弦过渡，输出 [-1, 1]。
#[derive(Debug, Clone)]
pub struct SmoothNoise {
    spacing: f64,
    left: f64,
    right: f64,
    start: f64,
}

impl SmoothNoise {
    pub fn new(spacing_m: f64, rng: &mut Random) -> Self {
        let spacing = 1.0f64.max(spacing_m);
        let left = rng.uniform(-1.0, 1.0);
        let right = rng.uniform(-1.0, 1.0);
        SmoothNoise { spacing, left, right, start: 0.0 }
    }

    pub fn value(&mut self, distance: f64, rng: &mut Random) -> f64 {
        while distance >= self.start + self.spacing {
            self.start += self.spacing;
            self.left = self.right;
            self.right = rng.uniform(-1.0, 1.0);
        }
        let f = (distance - self.start) / self.spacing;
        let blend = (1.0 - (std::f64::consts::PI * f).cos()) / 2.0;
        self.left + (self.right - self.left) * blend
    }
}

/// 停留时的有界随机漂移：向随机目标点平滑靠近，幅度不超过 radius_m。
#[derive(Debug, Clone)]
pub struct HoldDrift {
    radius: f64,
    north: f64,
    east: f64,
    tn: f64,
    te: f64,
}

impl HoldDrift {
    pub fn new(radius_m: f64) -> Self {
        HoldDrift { radius: 0.0f64.max(radius_m), north: 0.0, east: 0.0, tn: 0.0, te: 0.0 }
    }

    pub fn next(&mut self, rng: &mut Random) -> (f64, f64) {
        if self.radius <= 0.0 {
            return (0.0, 0.0);
        }
        if py::hypot(self.north - self.tn, self.east - self.te) < 0.05 {
            let angle = rng.uniform(0.0, std::f64::consts::TAU);
            let dist = self.radius * rng.random().sqrt();
            self.tn = dist * angle.cos();
            self.te = dist * angle.sin();
        }
        self.north += (self.tn - self.north) * 0.35;
        self.east += (self.te - self.east) * 0.35;
        (self.north, self.east)
    }
}

/// 平滑配速：每隔一段时间随机取目标配速，速度指数过渡到目标。
#[derive(Debug, Clone)]
pub struct PaceModel {
    pub base: f64,
    pub var: f64,
    pub period: f64,
    pub lo_pace: f64,
    pub hi_pace: f64,
    pub cur: f64,
    pub target: f64,
    pub t: f64,
    pub next_roll: f64,
}

impl PaceModel {
    pub fn new(base_pace: f64, variability: f64, period_s: f64, rng: &mut Random) -> Self {
        let base = base_pace;
        let var = 0.0f64.max(variability);
        let period = 5.0f64.max(period_s);
        let lo_pace = 0.5f64.max(base - var);
        let hi_pace = base + var;
        let cur = 1000.0 / (60.0 * base);
        let mut m = PaceModel { base, var, period, lo_pace, hi_pace, cur, target: 0.0, t: 0.0, next_roll: period };
        m.target = m.roll(rng);
        m
    }

    fn roll(&self, rng: &mut Random) -> f64 {
        1000.0 / (60.0 * rng.uniform(self.lo_pace, self.hi_pace))
    }

    /// 运行中改配速：参数变了就立即换目标，速度仍平滑过渡过去。
    pub fn retarget(&mut self, base_pace: f64, variability: f64, period_s: Option<f64>, rng: &mut Random) {
        let base = base_pace;
        let var = 0.0f64.max(variability);
        let period = match period_s {
            None => self.period,
            Some(p) => 5.0f64.max(p),
        };
        if (base, var, period) == (self.base, self.var, self.period) {
            return;
        }
        self.base = base;
        self.var = var;
        self.period = period;
        self.lo_pace = 0.5f64.max(base - var);
        self.hi_pace = base + var;
        self.target = self.roll(rng);
        self.next_roll = self.t + self.period;
    }

    pub fn step(&mut self, dt: f64, rng: &mut Random) -> f64 {
        self.t += dt;
        if self.t >= self.next_roll {
            self.next_roll += self.period;
            self.target = self.roll(rng);
        }
        let alpha = 1.0 - (-dt / 1.0f64.max(self.period / 3.0)).exp();
        self.cur += (self.target - self.cur) * alpha;
        self.cur = self
            .cur
            .max(1000.0 / (60.0 * self.hi_pace))
            .min(1000.0 / (60.0 * self.lo_pace));
        self.cur
    }
}
