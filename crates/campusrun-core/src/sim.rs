//! 运行引擎：起点突发注入 → 起点待命（漂移）→ 跑步 → 终点常驻 → 清除定位。
//! 逻辑与 ios_campusrun.py 的 simulate() 一一对应；等待改为可被停止/出发/改参数立即唤醒。

use crate::config::Config;
use crate::geo::{self, LatLon};
use crate::model::{HoldDrift, PaceModel, SmoothNoise};
use crate::py::{self, Random};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

// ------------------------------------------------------------------
// 错误
// ------------------------------------------------------------------
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrKind {
    Other,
    NoDevice,
    DeveloperMode,
    Locked,
    PairingPending,
    PairingDenied,
    NoDriver,
}

#[derive(Debug, Clone)]
pub struct Error {
    pub kind: ErrKind,
    pub msg: String,
}

impl Error {
    pub fn new(kind: ErrKind, msg: impl Into<String>) -> Error {
        Error { kind, msg: msg.into() }
    }
    pub fn other(msg: impl Into<String>) -> Error {
        Error::new(ErrKind::Other, msg)
    }
    /// 把常见底层错误翻译成可操作的中文提示。
    pub fn friendly(&self) -> String {
        match self.kind {
            ErrKind::DeveloperMode => "手机未开启开发者模式：设置 → 隐私与安全性 → 开发者模式，打开后重启手机。".into(),
            ErrKind::NoDevice => "没有检测到 iPhone：请用数据线连接、解锁，并在手机上点“信任此电脑”。".into(),
            ErrKind::Locked => "手机处于锁定状态：请先解锁 iPhone。".into(),
            ErrKind::PairingPending => "请在 iPhone 上点“信任此电脑”。".into(),
            ErrKind::PairingDenied => "已拒绝信任此电脑：拔插数据线后重新点“信任”。".into(),
            ErrKind::NoDriver if cfg!(target_os = "linux") => "找不到 usbmuxd 服务：请安装 usbmuxd（如 sudo apt install usbmuxd）后重新插上 iPhone。".into(),
            ErrKind::NoDriver => "找不到 Apple 设备服务：Windows 需安装 Microsoft Store 里的 “Apple Devices” 或 iTunes。".into(),
            ErrKind::Other => self.msg.clone(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

impl From<String> for Error {
    fn from(s: String) -> Error {
        Error::other(s)
    }
}

// ------------------------------------------------------------------
// 输出与设备接口
// ------------------------------------------------------------------
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Debug,
    Phase,
    Success,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Phase => "phase",
            Level::Success => "success",
            Level::Error => "error",
        }
    }
}

pub trait Sink: Send + Sync {
    fn log(&self, text: &str, level: Level);
    fn phase(&self, _name: &'static str) {}
    /// point 为经纬度，xy 为相对场地中心的局部坐标（米，x 东 y 北）
    fn progress(&self, _dist: f64, _elapsed: f64, _pace: f64, _point: LatLon, _xy: (f64, f64)) {}
    /// 下载进度（开发者镜像、驱动安装包）；`done` 时界面收起进度条
    fn download(&self, _p: &crate::sources::DownloadProgress) {}
}

pub trait Session: Send {
    fn set_point(&mut self, lat: f64, lon: f64) -> impl Future<Output = Result<(), Error>> + Send;
    fn clear(&mut self) -> impl Future<Output = Result<(), Error>> + Send;
    fn close(&mut self) -> impl Future<Output = ()> + Send;
}

pub trait Device: Send + Sync {
    type S: Session;
    /// 连接 iPhone（必要时挂载开发者镜像），成功时已输出「已连接 iPhone」。
    fn open(&self, udid: &str, sink: &dyn Sink) -> impl Future<Output = Result<Self::S, Error>> + Send;
}

// ------------------------------------------------------------------
// 控制：停止 / 出发 / 实时参数
// ------------------------------------------------------------------
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Live {
    pub distance_m: f64,
    pub base_pace: f64,
    pub pace_variability: f64,
    pub pace_period_s: f64,
    pub lateral_m: f64,
    pub jitter_m: f64,
    pub hold_drift_m: f64,
    pub interval_s: f64,
}

impl Live {
    pub fn from_cfg(c: &Config) -> Live {
        Live {
            distance_m: c.distance_m,
            base_pace: c.base_pace,
            pace_variability: c.pace_variability,
            pace_period_s: c.pace_period_s,
            lateral_m: c.lateral_m,
            jitter_m: c.jitter_m,
            hold_drift_m: c.hold_drift_m,
            interval_s: c.interval_s,
        }
    }
}

pub struct Control {
    stop: AtomicBool,
    go: AtomicBool,
    live: Mutex<Live>,
    tick: watch::Sender<u64>,
}

impl Control {
    pub fn new(cfg: &Config) -> Control {
        Control {
            stop: AtomicBool::new(false),
            go: AtomicBool::new(false),
            live: Mutex::new(Live::from_cfg(cfg)),
            tick: watch::channel(0).0,
        }
    }
    fn bump(&self) {
        self.tick.send_modify(|v| *v = v.wrapping_add(1));
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.go.store(true, Ordering::SeqCst);
        self.bump();
    }
    pub fn go(&self) {
        self.go.store(true, Ordering::SeqCst);
        self.bump();
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    pub fn gone(&self) -> bool {
        self.go.load(Ordering::SeqCst)
    }
    pub fn live(&self) -> Live {
        *self.live.lock().unwrap()
    }
    pub fn set_live(&self, l: Live) {
        *self.live.lock().unwrap() = l;
        self.bump();
    }
    pub fn update_live(&self, f: impl FnOnce(&mut Live)) {
        f(&mut self.live.lock().unwrap());
        self.bump();
    }
    /// 等到 deadline，或者有停止/出发/改参数的信号（提前返回）。
    async fn wait_until(&self, deadline: Instant, rx: &mut watch::Receiver<u64>) {
        if self.stopped() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {}
            _ = rx.changed() => {}
        }
    }
    fn subscribe(&self) -> watch::Receiver<u64> {
        let mut rx = self.tick.subscribe();
        rx.mark_unchanged();
        rx
    }
}

// ------------------------------------------------------------------
// 运行
// ------------------------------------------------------------------
pub struct RunOpts<'a> {
    /// 连上后先停在起点（ready），等「出发」
    pub wait_go: bool,
    pub sink: &'a dyn Sink,
    pub ctl: &'a Control,
}

#[derive(Clone, Copy)]
enum Until {
    Never,
    Go,
    DistanceAbove(f64),
}

impl Until {
    fn met(self, c: &Control) -> bool {
        match self {
            Until::Never => false,
            Until::Go => c.gone(),
            Until::DistanceAbove(d) => c.live().distance_m > d,
        }
    }
}

struct Runner<'a, D: Device> {
    dev: &'a D,
    cfg: &'a Config,
    ctl: &'a Control,
    sink: &'a dyn Sink,
    sess: Option<D::S>,
    rng: Random,
    rx: watch::Receiver<u64>,
}

impl<'a, D: Device> Runner<'a, D> {
    fn stopped(&self) -> bool {
        self.ctl.stopped()
    }

    /// 发送失败后重连；每次失败都计数并退避等待，全部失败才报错。
    async fn reconnect(&mut self, first: &Error) -> Result<(), Error> {
        const MAX: u32 = 3;
        self.sink.log(&format!("发送失败（{first}），开始重连"), Level::Info);
        if let Some(mut s) = self.sess.take() {
            s.close().await;
        }
        let mut last = first.clone();
        for attempt in 1..=MAX {
            if self.stopped() {
                return Ok(());
            }
            let wait = (2.0 * attempt as f64).min(6.0);
            let until = Instant::now() + Duration::from_secs_f64(wait);
            while Instant::now() < until && !self.stopped() {
                self.ctl.wait_until(until, &mut self.rx).await;
            }
            if self.stopped() {
                return Ok(());
            }
            match self.dev.open(&self.cfg.udid, self.sink).await {
                Ok(s) => {
                    self.sink.log(&format!("重连成功（第 {attempt}/{MAX} 次）"), Level::Info);
                    self.sess = Some(s);
                    return Ok(());
                }
                Err(e) => {
                    self.sink.log(&format!("重连失败 {attempt}/{MAX}: {e}"), Level::Info);
                    last = e;
                }
            }
        }
        Err(Error::new(last.kind, format!("重连 {MAX} 次均失败: {}", last.msg)))
    }

    /// 发送一个点；断线时自动重连并重发。返回 false 表示发生过重连。
    async fn send(&mut self, p: LatLon) -> Result<bool, Error> {
        let r = match self.sess.as_mut() {
            Some(s) => s.set_point(p.0, p.1).await,
            None => Err(Error::other("会话已关闭")),
        };
        if let Err(e) = r {
            self.reconnect(&e).await?;
            if self.stopped() {
                return Ok(false);
            }
            if let Some(s) = self.sess.as_mut() {
                s.set_point(p.0, p.1).await?;
            }
            return Ok(false);
        }
        Ok(true)
    }

    /// 在 base 附近小幅漂移停留：seconds 秒，或直到 until() 为真 / 停止。
    async fn hold(&mut self, enu: geo::Enu, base: (f64, f64), seconds: Option<f64>, tick: f64, until: Until) -> Result<(), Error> {
        let mut drift = HoldDrift::new(self.ctl.live().hold_drift_m);
        let end_at = seconds.map(|s| Instant::now() + Duration::from_secs_f64(s.max(0.0)));
        while !self.stopped() {
            if end_at.is_some_and(|e| Instant::now() >= e) || until.met(self.ctl) {
                break;
            }
            let (n, e) = drift.next(&mut self.rng);
            self.send(enu.to_ll(base.0 + e, base.1 + n)).await?;
            let next = Instant::now() + Duration::from_secs_f64(tick);
            let deadline = match end_at {
                Some(e) if e < next => e,
                _ => next,
            };
            loop {
                self.ctl.wait_until(deadline, &mut self.rx).await;
                if self.stopped() || Instant::now() >= deadline || until.met(self.ctl) {
                    break;
                }
            }
        }
        Ok(())
    }

    async fn run(&mut self, wait_go: bool) -> Result<(), Error> {
        let track = self.cfg.build_track()?;
        let mut lateral = SmoothNoise::new(self.cfg.lateral_spacing_m, &mut self.rng);
        let mut jitter = SmoothNoise::new(self.cfg.jitter_spacing_m, &mut self.rng);
        let l0 = self.ctl.live();
        let mut pace = PaceModel::new(l0.base_pace, l0.pace_variability, l0.pace_period_s, &mut self.rng);
        let sink = self.sink;

        let base_start = track.at(0.0);
        let base_start = (base_start.x, base_start.y);
        let burst = 1.max(self.cfg.burst_samples);
        for _ in 0..burst {
            self.send(track.enu.to_ll(base_start.0, base_start.1)).await?;
            let until = Instant::now() + Duration::from_secs_f64(self.cfg.burst_interval_s.max(0.0));
            while Instant::now() < until && !self.stopped() {
                self.ctl.wait_until(until, &mut self.rx).await;
            }
        }
        let ll = track.enu.to_ll(base_start.0, base_start.1);
        sink.log(&format!("起点 {}, {}", py::fixed(ll.0, 6), py::fixed(ll.1, 6)), Level::Debug);
        if wait_go {
            sink.phase("ready");
            sink.log("已定位到起点，点「出发」开始", Level::Phase);
            self.hold(track.enu, base_start, None, 0.5, Until::Go).await?;
            if self.stopped() {
                return Ok(());
            }
        }
        sink.log("出发", Level::Phase);
        if !wait_go {
            self.hold(track.enu, base_start, Some(self.cfg.start_hold_s), 0.5, Until::Never).await?;
        }
        if self.stopped() {
            return Ok(());
        }

        // 距离、配速、波动、偏移/抖动、漂移、间隔可在运行中实时改写
        let mut dist = 0.0f64;
        let mut elapsed = 0.0f64;
        let mut interval = self.ctl.live().interval_s;
        while !self.stopped() {
            sink.phase("running");
            let mut last = Instant::now();
            let mut next_due = last + Duration::from_secs_f64(interval);
            while !self.stopped() {
                let live = self.ctl.live();
                if dist >= live.distance_m {
                    break;
                }
                pace.retarget(live.base_pace, live.pace_variability, Some(live.pace_period_s), &mut self.rng);
                interval = 0.2f64.max(live.interval_s);
                let now = Instant::now();
                let dt = (now - last).as_secs_f64().max(0.05).min(interval * 3.0);
                last = now;
                let speed = pace.step(dt, &mut self.rng);
                dist += speed * dt;
                elapsed += dt;
                let s = dist;
                let off = lateral.value(s, &mut self.rng) * live.lateral_m + jitter.value(s, &mut self.rng) * live.jitter_m;
                let (point, xy) = track.offset(s, off);
                if !self.send(point).await? {
                    if self.stopped() {
                        break;
                    }
                    // 断线期间的时间不计入运动，避免恢复后瞬移
                    last = Instant::now();
                    next_due = last + Duration::from_secs_f64(interval);
                }
                sink.progress(dist, elapsed, 1000.0 / (speed * 60.0), point, xy);
                loop {
                    if self.stopped() || Instant::now() >= next_due {
                        break;
                    }
                    self.ctl.wait_until(next_due, &mut self.rx).await;
                }
                next_due = (next_due + Duration::from_secs_f64(interval)).max(Instant::now());
            }
            if self.stopped() {
                return Ok(());
            }

            let avg_pace = if dist > 0.0 { (elapsed / 60.0) / (dist / 1000.0) } else { 0.0 };
            let secs = py::round_int(elapsed);
            let (m, sec) = (secs.div_euclid(60), secs.rem_euclid(60));
            let ps_all = py::round_int(avg_pace * 60.0);
            let (pm, ps) = (ps_all.div_euclid(60), ps_all.rem_euclid(60));
            sink.log(
                &format!("完成 {} km，用时 {m}:{sec:02}，平均配速 {pm}'{ps:02}\"", py::fixed(dist / 1000.0, 2)),
                Level::Success,
            );
            let base_end = track.at(dist);
            let base_end = (base_end.x, base_end.y);
            if !self.cfg.hold_after_finish {
                self.hold(track.enu, base_end, Some(self.cfg.end_hold_s), 0.5, Until::Never).await?;
                return Ok(());
            }
            sink.phase("holding");
            sink.log("已到终点，位置会一直停在这里", Level::Phase);
            // 停在终点；若中途把距离调大，就从这里接着跑
            let d = dist;
            self.hold(track.enu, base_end, None, 1.0, Until::DistanceAbove(d + 0.5)).await?;
            if !self.stopped() {
                sink.log(&format!("距离改为 {} m，继续跑", py::fixed(self.ctl.live().distance_m, 0)), Level::Phase);
            }
        }
        Ok(())
    }
}

/// 连接设备并运行一次；返回前一定会（按设置）清除模拟定位并断开。
pub async fn simulate<D: Device>(dev: &D, cfg: &Config, opts: RunOpts<'_>) -> Result<(), Error> {
    cfg.validate()?;
    let track = cfg.build_track()?;
    let target = opts.ctl.live().distance_m;
    opts.sink.log(
        &format!(
            "单圈 {} m，目标 {} m（约 {} 圈）",
            py::fixed(track.length, 1),
            py::fixed(target, 0),
            py::fixed(target / track.length, 1)
        ),
        Level::Info,
    );
    let sess = dev.open(&cfg.udid, opts.sink).await?;
    let mut r = Runner {
        dev,
        cfg,
        ctl: opts.ctl,
        sink: opts.sink,
        sess: Some(sess),
        rng: Random::new(cfg.seed.map(|s| s as i128)),
        rx: opts.ctl.subscribe(),
    };
    let res = r.run(opts.wait_go).await;
    if let Some(mut s) = r.sess.take() {
        if cfg.clear_on_finish {
            match s.clear().await {
                Ok(()) => opts.sink.log("已恢复手机真实定位", Level::Success),
                Err(e) => opts.sink.log(&format!("清除模拟定位失败: {e}"), Level::Info),
            }
        }
        s.close().await;
    }
    res
}

/// 只测试连接：连上再断开。
pub async fn test_connection<D: Device>(dev: &D, cfg: &Config, sink: &dyn Sink) -> Result<(), Error> {
    let mut s = dev.open(&cfg.udid, sink).await?;
    s.close().await;
    sink.log("连接正常", Level::Success);
    Ok(())
}

// ------------------------------------------------------------------
// 假设备（CAMPUSRUN_FAKE_DEVICE=1）：界面开发与端到端测试用，不碰真手机
// ------------------------------------------------------------------
pub struct FakeDevice;
pub struct FakeSession;

impl Session for FakeSession {
    async fn set_point(&mut self, _lat: f64, _lon: f64) -> Result<(), Error> {
        Ok(())
    }
    async fn clear(&mut self) -> Result<(), Error> {
        // 写到 stderr，便于端到端测试确认「关窗/停止时清除了模拟定位」
        eprintln!("[fake-device] clear");
        Ok(())
    }
    async fn close(&mut self) {}
}

impl Device for FakeDevice {
    type S = FakeSession;
    async fn open(&self, _udid: &str, sink: &dyn Sink) -> Result<FakeSession, Error> {
        tokio::time::sleep(Duration::from_millis(300)).await;
        sink.log("已连接 iPhone", Level::Info);
        Ok(FakeSession)
    }
}

pub fn fake_device_enabled() -> bool {
    std::env::var_os("CAMPUSRUN_FAKE_DEVICE").is_some_and(|v| !v.is_empty())
}
