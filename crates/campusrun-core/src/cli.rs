//! 命令行：`--dry-run` / `--export-gpx` / `--cli`（参数风格与 argparse 相同，支持唯一前缀缩写）。

use crate::config::{data_dir, Config};
use crate::py;
use crate::sim::{self, Control, Device, Level, RunOpts, Sink};
use crate::tracks::{self, Track};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Flag,
    Float,
    Int,
    Str,
    Choice(&'static [&'static str]),
}

struct Opt {
    name: &'static str,
    metavar: &'static str,
    kind: Kind,
    help: &'static str,
}

const OPTS: &[Opt] = &[
    Opt { name: "--cli", metavar: "", kind: Kind::Flag, help: "命令行模式（默认启动图形界面）" },
    Opt { name: "--dry-run", metavar: "", kind: Kind::Flag, help: "只计算轨迹，不连接设备" },
    Opt { name: "--export-gpx", metavar: "EXPORT_GPX", kind: Kind::Str, help: "导出 GPX 路线到指定文件" },
    Opt { name: "--distance", metavar: "DISTANCE", kind: Kind::Float, help: "总距离（米）" },
    Opt { name: "--pace", metavar: "PACE", kind: Kind::Float, help: "基准配速（分钟/公里）" },
    Opt { name: "--variability", metavar: "VARIABILITY", kind: Kind::Float, help: "配速变异（± 分钟/公里）" },
    Opt { name: "--period", metavar: "PERIOD", kind: Kind::Float, help: "配速变化周期（秒）" },
    Opt { name: "--lateral", metavar: "LATERAL", kind: Kind::Float, help: "横向偏移幅度（米）" },
    Opt { name: "--jitter", metavar: "JITTER", kind: Kind::Float, help: "短周期抖动幅度（米）" },
    Opt { name: "--interval", metavar: "INTERVAL", kind: Kind::Float, help: "定位更新间隔（秒）" },
    Opt { name: "--start-hold", metavar: "START_HOLD", kind: Kind::Float, help: "起跑前停留（秒）" },
    Opt { name: "--end-hold", metavar: "END_HOLD", kind: Kind::Float, help: "到终点后停留（秒）" },
    Opt { name: "--burst", metavar: "BURST", kind: Kind::Int, help: "起点突发注入次数" },
    Opt { name: "--burst-interval", metavar: "BURST_INTERVAL", kind: Kind::Float, help: "起点突发注入间隔（秒）" },
    Opt { name: "--hold-drift", metavar: "HOLD_DRIFT", kind: Kind::Float, help: "停留时漂移半径（米）" },
    Opt { name: "--lateral-spacing", metavar: "LATERAL_SPACING", kind: Kind::Float, help: "横向偏移变化间距（米）" },
    Opt { name: "--jitter-spacing", metavar: "JITTER_SPACING", kind: Kind::Float, help: "抖动变化间距（米）" },
    Opt { name: "--track", metavar: "TRACK", kind: Kind::Str, help: "场地：分享码（CR2: 开头）、场地 JSON 文件路径，或社区场地名称关键字" },
    Opt { name: "--lane", metavar: "LANE", kind: Kind::Int, help: "跑道编号 1–8" },
    Opt { name: "--direction", metavar: "", kind: Kind::Choice(&["forward", "reverse"]), help: "" },
    Opt { name: "--udid", metavar: "UDID", kind: Kind::Str, help: "" },
    Opt { name: "--seed", metavar: "SEED", kind: Kind::Int, help: "" },
    Opt { name: "--no-clear", metavar: "", kind: Kind::Flag, help: "结束后保留模拟定位" },
    Opt { name: "--hold", metavar: "", kind: Kind::Flag, help: "到达终点后保持定位，直到手动停止（默认）" },
    Opt { name: "--no-hold", metavar: "", kind: Kind::Flag, help: "到达终点停留 end-hold 秒后自动结束" },
];

#[derive(Debug, Default)]
pub struct Args {
    pub values: Vec<(&'static str, String)>,
}

impl Args {
    pub fn has(&self, name: &str) -> bool {
        self.values.iter().any(|(k, _)| *k == name)
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.iter().rev().find(|(k, _)| *k == name).map(|(_, v)| v.as_str())
    }
    fn f(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(|v| v.trim().parse().ok())
    }
    fn i(&self, name: &str) -> Option<i64> {
        self.get(name).and_then(|v| v.trim().parse().ok())
    }
    /// 是否走命令行（否则启动图形界面）
    pub fn is_cli(&self) -> bool {
        self.has("--cli") || self.has("--dry-run") || self.has("--export-gpx")
    }
}

fn opt_part(o: &Opt) -> String {
    match o.kind {
        Kind::Flag => format!("[{}]", o.name),
        Kind::Choice(c) => format!("[{} {{{}}}]", o.name, c.join(",")),
        _ => format!("[{} {}]", o.name, o.metavar),
    }
}

fn width() -> usize {
    std::env::var("COLUMNS").ok().and_then(|c| c.parse::<usize>().ok()).unwrap_or(80).saturating_sub(2).max(20)
}

/// argparse 风格的 usage（按终端宽度折行）
pub fn usage(prog: &str) -> String {
    let w = width();
    let prefix = "usage: ";
    let mut parts = vec!["[-h]".to_string()];
    parts.extend(OPTS.iter().map(opt_part));
    let one = format!("{prefix}{prog} {}", parts.join(" "));
    if one.chars().count() <= w {
        return one;
    }
    let indent = " ".repeat(prefix.len() + prog.chars().count() + 1);
    let mut lines: Vec<String> = Vec::new();
    let mut line = format!("{prefix}{prog}");
    for p in parts {
        if line.chars().count() + 1 + p.chars().count() > w && line.trim() != format!("{prefix}{prog}").trim() && !line.trim().is_empty() {
            lines.push(line);
            line = indent[1..].to_string();
        }
        line.push(' ');
        line.push_str(&p);
    }
    lines.push(line);
    lines.join("\n")
}

pub fn help(prog: &str) -> String {
    let mut out = format!("{}\n\niOS 校园跑虚拟定位\n\noptions:\n", usage(prog));
    let pos = 24usize;
    let mut rows: Vec<(String, &str)> = vec![("-h, --help".into(), "show this help message and exit")];
    for o in OPTS {
        let inv = match o.kind {
            Kind::Flag => o.name.to_string(),
            Kind::Choice(c) => format!("{} {{{}}}", o.name, c.join(",")),
            _ => format!("{} {}", o.name, o.metavar),
        };
        rows.push((inv, o.help));
    }
    for (inv, h) in rows {
        let head = format!("  {inv}");
        if h.is_empty() {
            out.push_str(&head);
        } else if head.chars().count() + 2 <= pos {
            out.push_str(&format!("{:<w$}{h}", head, w = pos));
        } else {
            out.push_str(&format!("{head}\n{:w$}{h}", "", w = pos));
        }
        out.push('\n');
    }
    out
}

/// 解析参数。Err((退出码, 输出到 stderr 的内容)) / Ok 里的 help 文本输出到 stdout。
pub fn parse(prog: &str, argv: &[String]) -> Result<Args, (i32, String)> {
    let fail = |msg: String| Err((2, format!("{}\n{prog}: error: {msg}\n", usage(prog))));
    let mut a = Args::default();
    let mut unknown: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if arg == "-h" || arg == "--help" {
            return Err((0, help(prog)));
        }
        if !arg.starts_with("--") || arg == "--" {
            unknown.push(arg.clone());
            continue;
        }
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let exact: Vec<&Opt> = OPTS.iter().filter(|o| o.name == key).collect();
        let cands: Vec<&Opt> = if !exact.is_empty() { exact } else { OPTS.iter().filter(|o| o.name.starts_with(key)).collect() };
        if cands.len() > 1 {
            let names: Vec<&str> = cands.iter().map(|o| o.name).collect();
            return fail(format!("ambiguous option: {key} could match {}", names.join(", ")));
        }
        let Some(o) = cands.first() else {
            unknown.push(arg.clone());
            continue;
        };
        if o.kind == Kind::Flag {
            if let Some(v) = inline {
                return fail(format!("argument {}: ignored explicit argument '{}'", o.name, v));
            }
            a.values.push((o.name, String::new()));
            continue;
        }
        let val = match inline {
            Some(v) => v,
            None => {
                let next = argv.get(i);
                let is_value = next.is_some_and(|n| !n.starts_with('-') || n.trim().parse::<f64>().is_ok());
                if !is_value {
                    return fail(format!("argument {}: expected one argument", o.name));
                }
                i += 1;
                next.unwrap().clone()
            }
        };
        match o.kind {
            Kind::Float if val.trim().parse::<f64>().is_err() => {
                return fail(format!("argument {}: invalid float value: '{val}'", o.name))
            }
            Kind::Int if val.trim().parse::<i64>().is_err() => {
                return fail(format!("argument {}: invalid int value: '{val}'", o.name))
            }
            Kind::Choice(c) if !c.contains(&val.as_str()) => {
                return fail(format!("argument {}: invalid choice: '{val}' (choose from {})", o.name, c.join(", ")))
            }
            _ => {}
        }
        a.values.push((o.name, val));
    }
    if !unknown.is_empty() {
        return fail(format!("unrecognized arguments: {}", unknown.join(" ")));
    }
    Ok(a)
}

pub fn apply_overrides(cfg: &mut Config, a: &Args) {
    let fl: [(&str, &mut f64); 13] = [
        ("--distance", &mut cfg.distance_m),
        ("--pace", &mut cfg.base_pace),
        ("--variability", &mut cfg.pace_variability),
        ("--period", &mut cfg.pace_period_s),
        ("--lateral", &mut cfg.lateral_m),
        ("--jitter", &mut cfg.jitter_m),
        ("--interval", &mut cfg.interval_s),
        ("--start-hold", &mut cfg.start_hold_s),
        ("--end-hold", &mut cfg.end_hold_s),
        ("--burst-interval", &mut cfg.burst_interval_s),
        ("--hold-drift", &mut cfg.hold_drift_m),
        ("--lateral-spacing", &mut cfg.lateral_spacing_m),
        ("--jitter-spacing", &mut cfg.jitter_spacing_m),
    ];
    for (k, slot) in fl {
        if let Some(v) = a.f(k) {
            *slot = v;
        }
    }
    if let Some(v) = a.i("--burst") {
        cfg.burst_samples = v;
    }
    if let Some(v) = a.get("--direction") {
        cfg.direction = v.into();
    }
    if let Some(v) = a.get("--udid") {
        cfg.udid = v.into();
    }
    if let Some(v) = a.i("--seed") {
        cfg.seed = Some(v);
    }
    if a.has("--no-clear") {
        cfg.clear_on_finish = false;
    }
    if a.has("--hold") {
        cfg.hold_after_finish = true;
    }
    if a.has("--no-hold") {
        cfg.hold_after_finish = false;
    }
}

/// --track 支持分享码、JSON 文件或社区场地关键字。
pub fn resolve_track(spec: &str) -> Result<Track, String> {
    let spec = spec.trim();
    if spec.contains(tracks::SHARE_PREFIX) {
        return tracks::from_share_code(spec);
    }
    let p = Path::new(spec);
    if p.exists() {
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        return tracks::parse_import(&text).map(|mut v| v.remove(0));
    }
    let q = spec.to_lowercase().replace(' ', "");
    let hits: Vec<&Track> = tracks::community()
        .iter()
        .filter(|t| {
            format!("{}{}", t.name, t.campus).to_lowercase().replace(' ', "").contains(&q) || t.keywords.contains(&q)
        })
        .collect();
    match hits.len() {
        0 => Err(format!("找不到场地：{spec}")),
        1 => Ok(hits[0].clone()),
        n => {
            let names: Vec<String> = hits.iter().take(15).map(|t| format!("{} {}", t.name, t.campus)).collect();
            Err(format!("匹配到 {n} 块场地，请写得更具体：\n  {}", names.join("\n  ")))
        }
    }
}

/// GPX：沿轨迹每 1 m 一个点，直到目标距离。返回单圈长度。
pub fn export_gpx(path: &Path, cfg: &Config) -> Result<f64, String> {
    let track = cfg.build_track()?;
    let total = cfg.distance_m;
    let mut out = String::with_capacity(64 * (total.max(0.0) as usize + 8));
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<gpx version=\"1.1\" creator=\"ios-campusrun\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n");
    out.push_str("  <trk><name>campus run</name><trkseg>\n");
    let n = if total >= 0.0 { total.floor() as u64 } else { 0 };
    if total >= 0.0 {
        for k in 0..=n {
            let (lat, lon) = track.latlon(k as f64);
            out.push_str(&format!("    <trkpt lat=\"{}\" lon=\"{}\" />\n", py::fixed(lat, 7), py::fixed(lon, 7)));
        }
    }
    out.push_str("  </trkseg></trk>\n</gpx>\n");
    std::fs::write(path, out).map_err(|e| e.to_string())?;
    Ok(track.length)
}

struct Print {
    /// 进度行还没换行
    dl_open: std::sync::atomic::AtomicBool,
}
impl Sink for Print {
    fn log(&self, text: &str, _level: Level) {
        if self.dl_open.swap(false, std::sync::atomic::Ordering::Relaxed) {
            eprintln!();
        }
        println!("{text}");
    }
    fn download(&self, p: &crate::sources::DownloadProgress) {
        use crate::sources::human_bytes;
        use std::io::Write;
        if p.done {
            if self.dl_open.swap(false, std::sync::atomic::Ordering::Relaxed) {
                eprintln!();
            }
            return;
        }
        self.dl_open.store(true, std::sync::atomic::Ordering::Relaxed);
        eprint!(
            "\r下载 {:>5.1}%  {} / {}  {}/s  来源：{}    ",
            p.percent(),
            human_bytes(p.bytes as f64),
            human_bytes(p.total as f64),
            human_bytes(p.speed),
            p.source
        );
        let _ = std::io::stderr().flush();
    }
}

/// 命令行入口；返回退出码。
pub async fn main_cli<D: Device>(dev: &D, a: &Args) -> i32 {
    let dir = data_dir();
    let mut cfg = Config::load(&dir);
    apply_overrides(&mut cfg, a);
    if let Some(spec) = a.get("--track") {
        match resolve_track(spec) {
            Ok(t) => cfg.track = Some(t),
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        }
    }
    if let Some(l) = a.i("--lane") {
        if l != 0 {
            cfg.lane = l;
        }
    }
    if let Some(path) = a.get("--export-gpx") {
        return match export_gpx(Path::new(path), &cfg) {
            Ok(len) => {
                println!("已导出 GPX: {path}（单圈 {} m）", py::fixed(len, 1));
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
    }
    if a.has("--dry-run") {
        let track = match cfg.build_track() {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        };
        let mut rng = py::Random::new(Some(1));
        let mut pace = crate::model::PaceModel::new(cfg.base_pace, cfg.pace_variability, cfg.pace_period_s, &mut rng);
        let speed = pace.step(1.0, &mut rng);
        println!(
            "单圈 {} m；目标 {} m；预计用时 {} 分钟；初始速度 {} m/s",
            py::fixed(track.length, 1),
            py::repr(cfg.distance_m),
            py::fixed(cfg.distance_m / (1000.0 / (60.0 * cfg.base_pace)) / 60.0, 2),
            py::fixed(speed, 2)
        );
        let (lat, lon) = track.latlon(0.0);
        println!("起点 {}, {}", py::fixed(lat, 6), py::fixed(lon, 6));
        return 0;
    }
    let ctl = Control::new(&cfg);
    let printer = Print { dl_open: Default::default() };
    let run = sim::simulate(dev, &cfg, RunOpts { wait_go: false, sink: &printer, ctl: &ctl });
    tokio::pin!(run);
    let res = tokio::select! {
        r = &mut run => Some(r),
        _ = tokio::signal::ctrl_c() => None,
    };
    let res = match res {
        Some(r) => r,
        None => {
            ctl.stop();
            let r = run.await;
            println!("已中断");
            r
        }
    };
    match res {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{}", e.friendly());
            1
        }
    }
}
