//! 桌面界面的后端逻辑（与窗口框架无关）：设置与场地库、设备运行状态机、USB 插拔自动就位、
//! 日志与进度推送。界面层（Tauri）只负责把命令转发到这里、把推送转成事件、处理对话框与窗口。
//!
//! 状态：idle | connecting | ready | running | holding | stopping | testing
//! 设备：unknown | plugged | ok | error | nodriver

use crate::config::{Config, LIVE_KEYS, RESTART_KEYS};
use crate::geo::LatLon;
use crate::py;
use crate::sim::{self, Control, Level, Live, RunOpts, Sink};
use crate::tracks::{self, Library, Track};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

const MAX_LOGS: usize = 400;

struct Run {
    ctl: Arc<Control>,
    done: watch::Receiver<bool>,
}

struct Inner {
    cfg: Config,
    lib: Library,
    logs: VecDeque<Value>,
    log_seq: u64,
    sent_seq: u64,
    progress: Option<Value>,
    /// 正在下载（开发者镜像 / 驱动）：{file, source, bytes, total, speed, pct}
    download: Option<Value>,
    last_download_at: Option<Instant>,
    state: &'static str,
    device: &'static str,
    error: Option<String>,
    run: Option<Run>,
    /// 插上 iPhone 自动就位；用户手动开始/停止后要拔插一次才会再次自动
    auto_armed: bool,
    /// 最近一次 USB 状态：None = 还不知道；Some(None) = usbmuxd 不可用
    usb: Option<Option<Vec<String>>>,
    last_progress_at: Option<Instant>,
}

pub struct App {
    inner: Mutex<Inner>,
    dir: PathBuf,
    fake: bool,
    dirty: Notify,
    emit_lock: Mutex<()>,
    emit: Box<dyn Fn(Value) + Send + Sync>,
}

fn now_hms() -> String {
    crate::clock::local_hms()
}

impl App {
    /// `emit` 收到界面需要的增量更新（与 poll 的返回格式相同）。
    pub fn new(dir: PathBuf, emit: Box<dyn Fn(Value) + Send + Sync>) -> Arc<App> {
        let cfg = Config::load(&dir);
        let lib = Library::new(&dir);
        Arc::new(App {
            inner: Mutex::new(Inner {
                cfg,
                lib,
                logs: VecDeque::with_capacity(64),
                log_seq: 0,
                sent_seq: 0,
                progress: None,
                download: None,
                last_download_at: None,
                state: "idle",
                device: "unknown",
                error: None,
                run: None,
                auto_armed: true,
                usb: None,
                last_progress_at: None,
            }),
            dir,
            fake: sim::fake_device_enabled(),
            dirty: Notify::new(),
            emit_lock: Mutex::new(()),
            emit,
        })
    }

    /// 启动后台任务：推送合并器与 USB 插拔监听。需在 tokio 运行时里调用。
    pub fn spawn_background(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                me.dirty.notified().await;
                // 50 ms 内的连续变化合并成一次推送
                tokio::time::sleep(Duration::from_millis(50)).await;
                me.emit_now();
            }
        });
        let me = self.clone();
        if self.fake {
            // 假设备：当作一直插着一台 iPhone
            tokio::spawn(async move { me.on_usb(Some(vec!["FAKE-DEVICE".into()])) });
        } else {
            #[cfg(feature = "device")]
            tokio::spawn(async move { crate::device::watch_usb(move |v| me.on_usb(v)).await });
        }
    }

    /// 日志、进度：合并后推送
    fn changed(&self) {
        self.dirty.notify_one();
    }

    /// 状态变化：立即推送（不能被合并掉，界面要据此提示）
    fn emit_now(&self) {
        let _order = self.emit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let snap = self.snapshot(None);
        (self.emit)(snap);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log_locked(g: &mut Inner, text: &str, level: Level) {
        g.log_seq += 1;
        g.logs.push_back(json!({"id": g.log_seq, "t": now_hms(), "text": text, "level": level.as_str()}));
        while g.logs.len() > MAX_LOGS {
            g.logs.pop_front();
        }
        if text.contains("已连接 iPhone") || level == Level::Success {
            g.device = "ok";
        }
    }

    pub fn log(&self, text: &str, level: Level) {
        Self::log_locked(&mut self.lock(), text, level);
        self.changed();
    }

    /// 界面要的状态；since = None 时只给还没推送过的日志（推送用）
    fn snapshot(&self, since: Option<u64>) -> Value {
        let mut g = self.lock();
        let from = since.unwrap_or(g.sent_seq);
        let logs: Vec<Value> = g
            .logs
            .iter()
            .filter(|l| l["id"].as_u64().unwrap_or(0) > from)
            .cloned()
            .collect();
        if since.is_none() {
            g.sent_seq = g.log_seq;
        }
        json!({"state": g.state, "device": g.device, "error": g.error, "progress": g.progress, "download": g.download, "logs": logs})
    }

    fn busy(g: &Inner) -> bool {
        g.run.is_some()
    }

    pub fn is_busy(&self) -> bool {
        Self::busy(&self.lock())
    }

    // ---------- 场地 ----------
    fn brief(t: &Track) -> Value {
        json!({"id": t.id, "name": t.name, "campus": t.campus,
               "lap": py::round_to(tracks::lap_length(&t.geometry, 1), 1),
               "accuracy": t.accuracy, "geometry": t.geometry, "keywords": t.keywords, "letter": t.letter})
    }

    pub fn library(&self) -> Value {
        let mut g = self.lock();
        let cur = g.cfg.track.as_ref().map(|t| t.id.clone());
        let mine: Vec<Value> = g.lib.mine().iter().map(Self::brief).collect();
        let community: Vec<Value> = tracks::community().iter().map(Self::brief).collect();
        json!({"mine": mine, "community": community, "current": cur})
    }

    pub fn env_check(&self) -> Value {
        let mut items = Vec::new();
        // Windows：Apple 设备服务（iTunes / Apple Devices 自带的 usbmuxd，监听 27015）；
        // Linux：系统的 usbmuxd 守护进程。不同状态给不同提示，能一键处理的带按钮
        if let Some((ok, title, hint, action, label)) = crate::driver::env_item(self.fake) {
            items.push(json!({"key": "driver", "ok": ok, "title": title, "hint": hint,
                              "action": action, "action_label": label}));
        }
        items.push(json!({"key": "phone", "ok": null, "title": "iPhone 已解锁并信任此电脑",
                          "hint": "设置 → 隐私与安全性 → 开发者模式 需开启"}));
        Value::Array(items)
    }

    /// 一键安装 / 启动驱动（见 [`crate::driver`]），进度与日志照常推送。
    /// 返回 {ok, message | error, open: [需要打开的网页], env}
    pub async fn install_driver(self: &Arc<Self>) -> Value {
        use crate::sources::FetchEvent;
        let me = self.clone();
        let report = move |e: FetchEvent| match e {
            FetchEvent::Log(t) => me.log(&t, Level::Info),
            FetchEvent::Progress(p) => me.set_download(&p),
        };
        let r = crate::driver::install(&report).await;
        self.set_download(&crate::sources::DownloadProgress {
            file: String::new(), source: String::new(), bytes: 0, total: 0, speed: 0.0, done: true,
        });
        match r {
            Ok(msg) => {
                self.log(&msg, Level::Info);
                json!({"ok": true, "message": msg, "open": [], "env": self.env_check()})
            }
            Err(e) => {
                self.log(&e.msg, Level::Error);
                json!({"ok": false, "error": e.msg, "open": e.open, "env": self.env_check()})
            }
        }
    }

    pub fn bootstrap(&self) -> Value {
        let cfg = serde_json::to_value(&self.lock().cfg).unwrap();
        json!({"config": cfg, "library": self.library(), "env": self.env_check(), "version": crate::VERSION})
    }

    /// 当前场地的轨迹（相对场地中心的平面坐标，米），用于绘制。
    pub fn track(&self, direction: Option<String>, lane: Option<i64>) -> Value {
        let mut cfg = self.lock().cfg.clone();
        if let Some(d) = direction.filter(|d| !d.is_empty()) {
            cfg.direction = d;
        }
        if let Some(l) = lane.filter(|l| *l != 0) {
            cfg.lane = l;
        }
        let Some(t) = cfg.track.clone() else { return json!({"empty": true}) };
        let path = match cfg.build_track() {
            Ok(p) => p,
            Err(e) => return json!({"error": e}),
        };
        let pts: Vec<Value> = path
            .sample(360)
            .into_iter()
            .map(|(x, y)| json!([py::round_to(x, 2), py::round_to(y, 2)]))
            .collect();
        json!({"points": pts, "length": path.length, "name": t.name, "campus": t.campus, "id": t.id, "accuracy": t.accuracy})
    }

    pub fn get_track(&self, id: &str) -> Option<Track> {
        let mut g = self.lock();
        if let Some(t) = g.lib.get(id) {
            return Some(t);
        }
        g.cfg.track.as_ref().filter(|t| t.id == id).cloned()
    }

    /// 已在起点待命时允许换场地：先结束当前会话。返回 (可以继续, 需要在新设置下重新就位)
    async fn release_ready(self: &Arc<Self>) -> (bool, bool) {
        let done = {
            let g = self.lock();
            match &g.run {
                None => return (true, false),
                Some(_) if g.state != "ready" => return (false, false),
                Some(r) => r.done.clone(),
            }
        };
        self.stop();
        let mut done = done;
        let _ = tokio::time::timeout(Duration::from_secs(15), done.wait_for(|d| *d)).await;
        (!self.is_busy(), true)
    }

    pub async fn select_track(self: &Arc<Self>, id: &str) -> Value {
        let Some(mut t) = self.lock().lib.get(id) else {
            return json!({"ok": false, "error": "找不到这个场地"});
        };
        let (ok, again) = self.release_ready().await;
        if !ok {
            return json!({"ok": false, "error": "跑步中不能更换场地，请先停止"});
        }
        t.community = false;
        {
            let mut g = self.lock();
            g.cfg.track = Some(t);
            g.cfg.save(&self.dir);
        }
        if again {
            self.prepare(&Value::Null).await;
        } else {
            self.evaluate_auto();
        }
        json!({"ok": true})
    }

    pub async fn save_track(self: &Arc<Self>, track: Value, select: bool) -> Value {
        let t: Track = match serde_json::from_value(track) {
            Ok(t) => t,
            Err(e) => return json!({"ok": false, "error": format!("保存失败：{e}")}),
        };
        let t = match self.lock().lib.upsert(t) {
            Ok(t) => t,
            Err(e) => return json!({"ok": false, "error": format!("保存失败：{e}")}),
        };
        if select {
            let (ok, again) = self.release_ready().await;
            if ok {
                {
                    let mut g = self.lock();
                    g.cfg.track = Some(t.clone());
                    g.cfg.save(&self.dir);
                }
                if again {
                    self.prepare(&Value::Null).await;
                } else {
                    self.evaluate_auto();
                }
            }
        } else {
            let mut g = self.lock();
            if g.cfg.track.as_ref().is_some_and(|c| c.id == t.id) && !Self::busy(&g) {
                g.cfg.track = Some(t.clone());
                g.cfg.save(&self.dir);
            }
        }
        json!({"ok": true, "id": t.id})
    }

    pub fn delete_track(&self, id: &str) -> Value {
        match self.lock().lib.delete(id) {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    pub fn share_code(&self, id: &str) -> Value {
        match self.get_track(id) {
            Some(t) => json!({"ok": true, "code": tracks::to_share_code(&t)}),
            None => json!({"ok": false, "error": "找不到这个场地"}),
        }
    }

    /// 「贡献新场地」issue 的预填链接
    pub fn contribute_url(&self, id: &str) -> Result<String, String> {
        let t = self.get_track(id).ok_or("找不到这个场地")?;
        let title = format!("新场地：{}{}", t.name, if t.campus.is_empty() { String::new() } else { format!(" {}", t.campus) });
        let q = py::urlencode(&[
            ("template", "new-track.yml".into()),
            ("title", title),
            ("school", t.name.clone()),
            ("campus", t.campus.clone()),
            ("code", tracks::to_share_code(&t)),
        ]);
        Ok(format!("{}/issues/new?{q}", crate::REPO_URL))
    }

    pub fn import_text(&self, text: &str) -> Value {
        let items = match tracks::parse_import(text) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e}),
        };
        let mut ids = Vec::new();
        let mut g = self.lock();
        for mut t in items {
            t.community = false;
            if Library::is_community(&t.id) {
                t.id = tracks::make_id();
            }
            match g.lib.upsert(t) {
                Ok(t) => ids.push(t.id),
                Err(e) => return json!({"ok": false, "error": e}),
            }
        }
        json!({"ok": true, "ids": ids})
    }

    // ---------- 设置 ----------
    pub async fn save(self: &Arc<Self>, incoming: &Value) -> Value {
        let new = match self.lock().cfg.merged(incoming) {
            Ok(c) => c,
            Err(e) => return json!({"ok": false, "error": e}),
        };
        let (busy, ready, restart) = {
            let g = self.lock();
            let restart = RESTART_KEYS.iter().any(|k| new.get(k) != g.cfg.get(k));
            (Self::busy(&g), g.state == "ready", restart)
        };
        if busy {
            if ready && restart {
                // 起点待命时改方向/跑道等：在新设置下重新就位
                let (ok, again) = self.release_ready().await;
                if !ok {
                    return json!({"ok": false, "error": "跑步中不能改这一项，请先停止"});
                }
                {
                    let mut g = self.lock();
                    g.cfg = new;
                    g.cfg.save(&self.dir);
                }
                if again {
                    self.prepare(&Value::Null).await;
                }
                return json!({"ok": true, "restarted": true});
            }
            // 其余设置下次开跑生效（实时参数走 update）
            {
                let mut g = self.lock();
                let keep = g.cfg.clone();
                let mut merged = new.clone();
                for k in LIVE_KEYS {
                    set_key(&mut merged, k, keep.get(k));
                }
                merged.track = keep.track;
                g.cfg = merged;
            }
            return self.update(incoming);
        }
        {
            let mut g = self.lock();
            g.cfg = new;
            g.cfg.save(&self.dir);
        }
        self.evaluate_auto();
        json!({"ok": true})
    }

    /// 运行中实时调整参数（距离、配速等），立即生效。
    pub fn update(&self, incoming: &Value) -> Value {
        let mut g = self.lock();
        let new = match g.cfg.merged(incoming) {
            Ok(c) => c,
            Err(e) => return json!({"ok": false, "error": e}),
        };
        for (v, name) in [(new.distance_m, "距离"), (new.base_pace, "配速"), (new.interval_s, "更新间隔")] {
            if v.is_nan() || v <= 0.0 {
                return json!({"ok": false, "error": format!("{name}必须大于 0")});
            }
        }
        // 实时参数与开关类设置都记下；路线相关（方向、跑道、UDID）运行中不改
        let mut cfg = new;
        for k in RESTART_KEYS {
            set_key(&mut cfg, k, g.cfg.get(k));
        }
        cfg.track = g.cfg.track.clone();
        g.cfg = cfg;
        g.cfg.save(&self.dir);
        if let Some(r) = &g.run {
            r.ctl.set_live(Live::from_cfg(&g.cfg));
        }
        json!({"ok": true})
    }

    // ---------- 运行 ----------
    /// 连接手机并一直停在起点，等「出发」。
    pub async fn prepare(self: &Arc<Self>, incoming: &Value) -> Value {
        let cfg = {
            let g = self.lock();
            if Self::busy(&g) {
                return json!({"ok": false, "error": "已在运行"});
            }
            let mut cfg = match g.cfg.merged(incoming) {
                Ok(c) => c,
                Err(e) => return json!({"ok": false, "error": e}),
            };
            cfg.hold_after_finish = true; // 跑完一直停在终点，直到用户手动停止
            if let Err(e) = cfg.validate() {
                return json!({"ok": false, "error": e});
            }
            if cfg.track.is_none() {
                return json!({"ok": false, "error": "请先选择场地"});
            }
            if let Err(e) = cfg.build_track() {
                return json!({"ok": false, "error": e});
            }
            cfg
        };
        {
            let mut g = self.lock();
            g.cfg = cfg.clone();
            g.cfg.save(&self.dir);
            g.auto_armed = false;
            g.state = "connecting";
            g.progress = None;
            g.error = None;
            g.last_progress_at = None;
            Self::log_locked(&mut g, "正在连接 iPhone 并定位到起点…", Level::Info);
        }
        self.spawn_run(cfg, false);
        json!({"ok": true})
    }

    fn spawn_run(self: &Arc<Self>, cfg: Config, test: bool) {
        let ctl = Arc::new(Control::new(&cfg));
        let (done_tx, done_rx) = watch::channel(false);
        self.lock().run = Some(Run { ctl: ctl.clone(), done: done_rx });
        self.emit_now();
        let me = self.clone();
        let inner = tokio::spawn({
            let me = me.clone();
            let ctl = ctl.clone();
            async move {
                let sink = AppSink(me.clone());
                let opts = RunOpts { wait_go: true, sink: &sink, ctl: &ctl };
                if me.fake {
                    if test {
                        sim::test_connection(&sim::FakeDevice, &cfg, &sink).await
                    } else {
                        sim::simulate(&sim::FakeDevice, &cfg, opts).await
                    }
                } else {
                    #[cfg(feature = "device")]
                    {
                        let dev = crate::device::RealDevice;
                        if test {
                            sim::test_connection(&dev, &cfg, &sink).await
                        } else {
                            sim::simulate(&dev, &cfg, opts).await
                        }
                    }
                    #[cfg(not(feature = "device"))]
                    Err(sim::Error::other("此版本未包含设备支持"))
                }
            }
        });
        tokio::spawn(async move {
            let res = inner.await;
            {
                let mut g = me.lock();
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        let msg = e.friendly();
                        Self::log_locked(&mut g, &msg, Level::Error);
                        g.error = Some(msg);
                        g.device = "error";
                    }
                    Err(_) => {
                        if g.state != "stopping" {
                            Self::log_locked(&mut g, "设备进程意外退出", Level::Error);
                        }
                    }
                }
                g.state = "idle";
                g.run = None;
                g.download = None;
            }
            let _ = done_tx.send(true);
            me.emit_now();
            me.evaluate_auto();
        });
    }

    pub fn go(&self) -> Value {
        let g = self.lock();
        match &g.run {
            Some(r) => {
                r.ctl.go();
                json!({"ok": true})
            }
            None => json!({"ok": false}),
        }
    }

    pub async fn start(self: &Arc<Self>, incoming: &Value) -> Value {
        let r = self.prepare(incoming).await;
        if r["ok"] == json!(true) {
            self.go();
        }
        r
    }

    pub fn stop(&self) -> Value {
        {
            let mut g = self.lock();
            if g.state != "idle" {
                g.state = "stopping";
            }
            if let Some(r) = &g.run {
                r.ctl.stop();
            }
        }
        self.emit_now();
        json!({"ok": true})
    }

    pub fn test(self: &Arc<Self>, incoming: &Value) -> Value {
        let cfg = {
            let mut g = self.lock();
            if Self::busy(&g) {
                return json!({"ok": false, "error": "正在运行"});
            }
            let cfg = match g.cfg.merged(incoming) {
                Ok(c) => c,
                Err(e) => return json!({"ok": false, "error": e}),
            };
            g.state = "testing";
            g.error = None;
            cfg
        };
        self.spawn_run(cfg, true);
        json!({"ok": true})
    }

    /// 首次加载与兜底：全部状态 + since 之后的日志
    pub fn poll(&self, since: u64) -> Value {
        self.snapshot(Some(since))
    }

    // ---------- USB 插拔 ----------
    fn on_usb(self: &Arc<Self>, v: Option<Vec<String>>) {
        self.lock().usb = Some(v);
        self.evaluate_auto();
    }

    /// 空闲时按 USB 状态更新设备标签；插上 iPhone 且已选场地时自动就位。
    pub fn evaluate_auto(self: &Arc<Self>) {
        let auto = {
            let mut g = self.lock();
            if g.state != "idle" || g.run.is_some() {
                return;
            }
            let Some(usb) = g.usb.clone() else { return };
            match &usb {
                None => g.device = "nodriver",
                Some(list) if !list.is_empty() => {
                    if g.device != "ok" {
                        g.device = "plugged";
                    }
                }
                Some(_) => {
                    g.device = "unknown";
                    g.auto_armed = true;
                }
            }
            usb.is_some_and(|l| !l.is_empty()) && g.auto_armed && g.cfg.auto_ready && g.cfg.track.is_some()
        };
        self.emit_now();
        if auto {
            self.log("检测到 iPhone，自动定位到起点", Level::Info);
            let me = self.clone();
            tokio::spawn(async move {
                me.prepare(&Value::Null).await;
            });
        }
    }

    // ---------- 退出 ----------
    /// 让设备会话走完清除模拟定位再返回；最多等 15 秒。
    pub async fn shutdown(&self) {
        let done = {
            let g = self.lock();
            g.run.as_ref().map(|r| r.done.clone())
        };
        if let Some(mut d) = done {
            self.stop();
            let _ = tokio::time::timeout(Duration::from_secs(15), d.wait_for(|x| *x)).await;
        }
        let g = self.lock();
        g.cfg.save(&self.dir);
    }

    pub fn config(&self) -> Config {
        self.lock().cfg.clone()
    }
}

fn set_key(cfg: &mut Config, key: &str, v: Value) {
    let mut m = serde_json::to_value(&*cfg).unwrap();
    m[key] = v;
    if let Ok(c) = serde_json::from_value(m) {
        *cfg = c;
    }
}

struct AppSink(Arc<App>);

impl App {
    /// 下载进度：最多每 200 ms 推送一次，结束时收起。
    pub fn set_download(&self, p: &crate::sources::DownloadProgress) {
        let mut g = self.lock();
        let now = Instant::now();
        if p.done {
            g.download = None;
            g.last_download_at = None;
        } else {
            g.download = Some(json!({"file": p.file, "source": p.source, "bytes": p.bytes, "total": p.total,
                                     "speed": p.speed, "pct": p.percent()}));
            if g.last_download_at.is_some_and(|t| now - t < Duration::from_millis(200)) {
                return;
            }
            g.last_download_at = Some(now);
        }
        drop(g);
        self.changed();
    }
}

impl Sink for AppSink {
    fn log(&self, text: &str, level: Level) {
        self.0.log(text, level);
    }
    fn phase(&self, name: &'static str) {
        {
            let mut g = self.0.lock();
            if g.state != "stopping" {
                g.state = name;
            }
            g.device = "ok";
        }
        self.0.emit_now();
    }
    fn download(&self, p: &crate::sources::DownloadProgress) {
        self.0.set_download(p);
    }
    fn progress(&self, dist: f64, elapsed: f64, pace: f64, _point: LatLon, xy: (f64, f64)) {
        let mut g = self.0.lock();
        let now = Instant::now();
        let due = g.last_progress_at.is_none_or(|t| now - t >= Duration::from_millis(200));
        g.progress = Some(json!({"dist": dist, "elapsed": elapsed, "pace": pace, "xy": [xy.0, xy.1]}));
        if due || dist >= g.cfg.distance_m {
            g.last_progress_at = Some(now);
            drop(g);
            self.0.changed();
        }
    }
}
