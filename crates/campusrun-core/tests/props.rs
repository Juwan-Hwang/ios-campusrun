//! 性质测试：跑道几何（每道一圈长度、闭合、连续、切向）、距离精度、配速、定时、运行流程。
//! 另移植自 tests/test_core.py 与 tests/test_tracks.py 中仍适用的用例。

use campusrun_core::config::Config;
use campusrun_core::geo::{geodesic_m, Enu, TrackPath};
use campusrun_core::model::{HoldDrift, PaceModel, SmoothNoise};
use campusrun_core::py::{self, Random};
use campusrun_core::sim::{self, Control, Device, Error, Level, RunOpts, Session, Sink};
use campusrun_core::tracks::{self, Geometry, Track};
use std::f64::consts::PI;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn std_geom() -> Geometry {
    Geometry { kind: "stadium".into(), center: [30.928, 103.416], heading: 30.0, straight: 84.39, radius: 36.8 }
}

fn track(name: &str, g: Geometry) -> Track {
    serde_json::from_value(serde_json::json!({"name": name, "geometry": g})).unwrap()
}

fn cfg_with(g: Geometry) -> Config {
    Config { track: Some(track("A", g)), ..Config::default() }
}

/// 沿路径细分求椭球面距离之和
fn geodesic_length(p: &TrackPath, from: f64, to: f64, n: usize) -> f64 {
    let mut sum = 0.0;
    let mut prev = p.latlon(from);
    for i in 1..=n {
        let cur = p.latlon(from + (to - from) * i as f64 / n as f64);
        sum += geodesic_m(prev, cur);
        prev = cur;
    }
    sum
}

// ------------------------------------------------------------------
// 几何
// ------------------------------------------------------------------
#[test]
fn lap_length_per_lane_is_exact() {
    let g = std_geom();
    for lane in 1..=8i64 {
        let p = tracks::path(&g, lane, false).unwrap();
        let expect = 2.0 * g.straight + 2.0 * PI * (g.radius + (lane - 1) as f64 * 1.22);
        assert!((p.length - expect).abs() < 1e-9, "lane {lane}");
        assert!((tracks::lap_length(&g, lane) - expect).abs() < 1e-9);
        // 真实（椭球面）长度与名义长度一致：误差 < 1 cm
        let real = geodesic_length(&p, 0.0, p.length, 4000);
        assert!((real - expect).abs() < 0.01, "lane {lane}: {real} vs {expect}");
    }
    assert!((tracks::lap_length(&g, 1) - 400.0).abs() < 1.0);
    let d = tracks::lap_length(&g, 2) - tracks::lap_length(&g, 1);
    assert!((d - 2.0 * PI * 1.22).abs() < 1e-9);
}

#[test]
fn geodesy_holds_at_many_latitudes_and_headings() {
    for &lat in &[-60.0, -33.9, 0.0, 22.6, 40.0, 53.9, 70.0] {
        for &h in &[0.0, 17.5, 90.0, 135.0, 359.0] {
            let g = Geometry { center: [lat, 116.3], heading: h, ..std_geom() };
            let p = tracks::path(&g, 3, false).unwrap();
            let real = geodesic_length(&p, 0.0, p.length, 2000);
            assert!((real - p.length).abs() / p.length < 2e-5, "lat {lat} h {h}: {real} vs {}", p.length);
        }
    }
}

#[test]
fn path_is_closed_continuous_and_unit_tangent() {
    let g = std_geom();
    for rev in [false, true] {
        let p = tracks::path(&g, 1, rev).unwrap();
        let a = p.at(0.0);
        let b = p.at(p.length);
        assert!((a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9);
        let step = 0.05;
        let mut s = 0.0;
        while s < p.length * 1.02 {
            let c = p.at(s);
            assert!((c.tx.hypot(c.ty) - 1.0).abs() < 1e-12);
            let d = p.at(s + step);
            let dist = (d.x - c.x).hypot(d.y - c.y);
            // 弧长参数化：步长 = 弦长（弯道上弦略短于弧）
            assert!(dist <= step + 1e-9 && dist > step * 0.9999, "s={s} dist={dist}");
            // 切向与位移方向一致
            let dot = ((d.x - c.x) * c.tx + (d.y - c.y) * c.ty) / dist;
            assert!(dot > 0.9999, "s={s}");
            s += step;
        }
    }
}

#[test]
fn start_is_on_first_straight_and_reverse_runs_backwards() {
    let g = std_geom();
    let f = tracks::path(&g, 1, false).unwrap();
    let r = tracks::path(&g, 1, true).unwrap();
    let (a, b) = (f.at(0.0), r.at(0.0));
    assert!((a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12);
    // 反向第 s 米 = 正向倒数第 s 米
    for s in [1.0, 50.0, 133.3, 399.0] {
        let x = r.at(s);
        let y = f.at(f.length - s);
        assert!((x.x - y.x).abs() < 1e-9 && (x.y - y.y).abs() < 1e-9);
        assert!((x.tx + y.tx).abs() < 1e-9 && (x.ty + y.ty).abs() < 1e-9);
    }
    // 起点在右侧直道（v = -r），离中心 r 米
    let enu = Enu::new(g.center[0], g.center[1]);
    let (x, y) = enu.to_xy(f.latlon(0.0).0, f.latlon(0.0).1);
    let d_center = (x * x + y * y).sqrt();
    let expect = (g.radius.powi(2) + (g.straight / 2.0).powi(2)).sqrt();
    assert!((d_center - expect).abs() < 1e-6);
    // 正向第 5 米与反向第 5 米分开（方向确实相反）
    let (p5, q5) = (f.at(5.0), r.at(5.0));
    assert!((p5.x - q5.x).hypot(p5.y - q5.y) > 5.0);
}

#[test]
fn lane_offset_is_parallel() {
    let g = std_geom();
    let l1 = tracks::path(&g, 1, false).unwrap();
    let l4 = tracks::path(&g, 4, false).unwrap();
    // 第 4 道上每一点到第 1 道的最近距离都是 3×1.22 m
    let pts1 = l1.sample(20000);
    for i in 0..40 {
        let q = l4.at(l4.length * i as f64 / 40.0);
        let best = pts1.iter().map(|p| (p.0 - q.x).hypot(p.1 - q.y)).fold(f64::INFINITY, f64::min);
        assert!((best - 3.0 * 1.22).abs() < 0.01, "{best}");
    }
}

#[test]
fn offset_goes_to_the_right_of_travel() {
    let p = tracks::path(&std_geom(), 1, false).unwrap();
    let (_, (x, y)) = p.offset(10.0, 1.0);
    let a = p.at(10.0);
    let (dx, dy) = (x - a.x, y - a.y);
    assert!((dx.hypot(dy) - 1.0).abs() < 1e-12);
    // 右侧：切向 × 偏移 的 z 分量为负
    assert!(a.tx * dy - a.ty * dx < 0.0);
}

#[test]
fn fit_recovers_geometry() {
    for &(h, straight, radius) in &[(30.0, 84.39, 36.8), (0.0, 80.0, 38.0), (123.0, 60.0, 30.0)] {
        let g = Geometry { heading: h, straight, radius, ..std_geom() };
        let p = tracks::path(&g, 1, false).unwrap();
        let pts: Vec<_> = (0..400).map(|i| p.latlon(p.length * i as f64 / 400.0)).collect();
        let f = tracks::fit_stadium(&pts);
        assert!((f.straight - straight).abs() < 1.5, "{f:?}");
        assert!((f.radius - radius).abs() < 0.5, "{f:?}");
        let dh = py::fmod(f.heading - h, 180.0);
        assert!(dh <= 1.0 || dh >= 179.0, "{f:?}");
        let c = Enu::new(g.center[0], g.center[1]).to_xy(f.center[0], f.center[1]);
        assert!(c.0.hypot(c.1) < 1.0);
    }
}

#[test]
fn snap_makes_400m() {
    let g = Geometry { radius: 45.0, ..std_geom() };
    let s = tracks::snap_to_standard(&g, 400.0);
    assert!((tracks::lap_length(&s, 1) - 400.0).abs() < 0.02);
    assert_eq!(s.straight, g.straight);
}

#[test]
fn bad_geometry_is_rejected() {
    let mut c = cfg_with(Geometry { radius: 0.0, ..std_geom() });
    assert!(c.build_track().is_err());
    c.track = None;
    assert!(c.build_track().is_err());
}

// ------------------------------------------------------------------
// 运动模型
// ------------------------------------------------------------------
#[test]
fn pace_adheres_to_base_on_average() {
    for &(base, var) in &[(6.5, 0.4), (4.0, 0.0), (8.0, 1.0)] {
        let mut rng = Random::new(Some(11));
        let mut pm = PaceModel::new(base, var, 30.0, &mut rng);
        let (mut dist, mut t) = (0.0, 0.0);
        let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
        for _ in 0..20000 {
            let v = pm.step(1.0, &mut rng);
            dist += v;
            t += 1.0;
            let pace = 1000.0 / (v * 60.0);
            lo = lo.min(pace);
            hi = hi.max(pace);
        }
        let avg = (t / 60.0) / (dist / 1000.0);
        // 平均配速落在设定区间中部；瞬时配速不超出 base ± var
        assert!((avg - base).abs() < 0.1 + var * 0.15, "base {base} var {var}: avg {avg}");
        assert!(lo >= base - var - 1e-9 && hi <= base + var + 1e-9, "{lo}..{hi}");
    }
}

#[test]
fn pace_retarget_moves_speed() {
    let mut rng = Random::new(Some(1));
    let mut pm = PaceModel::new(6.0, 0.0, 30.0, &mut rng);
    for _ in 0..5 {
        pm.step(1.0, &mut rng);
    }
    pm.retarget(4.0, 0.0, None, &mut rng);
    let mut v = 0.0;
    for _ in 0..120 {
        v = pm.step(1.0, &mut rng);
    }
    assert!((1000.0 / (v * 60.0) - 4.0).abs() < 0.05);
}

#[test]
fn noise_is_bounded_and_smooth() {
    let mut rng = Random::new(Some(5));
    let mut n = SmoothNoise::new(35.0, &mut rng);
    let mut prev = n.value(0.0, &mut rng);
    let mut d = 0.0;
    while d < 2000.0 {
        d += 0.5;
        let v = n.value(d, &mut rng);
        assert!((-1.0..=1.0).contains(&v));
        assert!((v - prev).abs() < 0.05, "jump at {d}");
        prev = v;
    }
}

#[test]
fn hold_drift_stays_within_radius() {
    let mut rng = Random::new(Some(9));
    let mut h = HoldDrift::new(0.5);
    for _ in 0..5000 {
        let (n, e) = h.next(&mut rng);
        assert!(n.hypot(e) <= 0.5 + 1e-9);
    }
    let mut z = HoldDrift::new(0.0);
    assert_eq!(z.next(&mut rng), (0.0, 0.0));
}

#[test]
fn seeded_rng_matches_python() {
    let mut r = Random::new(Some(1));
    // python3 -c "import random;r=random.Random(1);print(r.random(), r.uniform(5.9,6.9))"
    assert_eq!(py::repr(r.random()), "0.13436424411240122");
    assert_eq!(py::repr(r.uniform(5.9, 6.9)), "6.747433736937233");
}

/// 按默认参数走完 1600 m：横向偏移有界、绝不后退、行进距离与积分距离一致
#[test]
fn motion_never_moves_backwards_and_distance_is_accurate() {
    let cfg = cfg_with(std_geom());
    let p = cfg.build_track().unwrap();
    let mut rng = Random::new(Some(3));
    let mut lateral = SmoothNoise::new(cfg.lateral_spacing_m, &mut rng);
    let mut jitter = SmoothNoise::new(cfg.jitter_spacing_m, &mut rng);
    let mut pace = PaceModel::new(cfg.base_pace, cfg.pace_variability, cfg.pace_period_s, &mut rng);
    let (mut dist, mut prev): (f64, Option<(f64, f64)>) = (0.0, None);
    let mut centerline = 0.0;
    let mut prev_c = p.latlon(0.0);
    while dist < cfg.distance_m {
        dist += pace.step(1.0, &mut rng);
        let off = lateral.value(dist, &mut rng) * cfg.lateral_m + jitter.value(dist, &mut rng) * cfg.jitter_m;
        assert!(off.abs() <= cfg.lateral_m + cfg.jitter_m + 1e-9);
        let (_, xy) = p.offset(dist, off);
        let t = p.at(dist);
        if let Some(q) = prev {
            assert!((xy.0 - q.0) * t.tx + (xy.1 - q.1) * t.ty > 0.0, "backwards at {dist}");
        }
        prev = Some(xy);
        let c = p.latlon(dist);
        centerline += geodesic_m(prev_c, c);
        prev_c = c;
    }
    // 1 s 一个点的折线在弯道上略短于弧长（弦长误差），相对误差应 < 0.1%
    assert!((centerline - dist).abs() / dist < 1e-3, "{centerline} vs {dist}");
}

// ------------------------------------------------------------------
// 设置
// ------------------------------------------------------------------
#[test]
fn validate_rejects_bad_values() {
    for key in ["distance_m", "base_pace", "interval_s"] {
        let c = Config::default().merged(&serde_json::json!({ key: 0 })).unwrap();
        assert!(c.validate().is_err(), "{key}");
    }
    for key in ["start_hold_s", "end_hold_s", "hold_drift_m", "pace_variability"] {
        let c = Config::default().merged(&serde_json::json!({ key: -1 })).unwrap();
        assert!(c.validate().is_err(), "{key}");
    }
    assert!(Config::default().validate().is_ok());
}

#[test]
fn merge_converts_types_like_the_ui_expects() {
    let base = Config::default();
    let c = base
        .merged(&serde_json::json!({"lane": 3.0, "distance_m": 2000, "auto_ready": 0, "udid": " abc ", "seed": "", "track": {"x": 1}, "nope": 1}))
        .unwrap();
    assert_eq!(c.lane, 3);
    assert_eq!(c.distance_m, 2000.0);
    assert!(!c.auto_ready);
    assert_eq!(c.udid, "abc");
    assert_eq!(c.seed, None);
    assert_eq!(c.track, None);
    assert!(base.merged(&serde_json::json!({"distance_m": null})).is_err());
    assert!(base.merged(&serde_json::json!({"distance_m": "x"})).is_err());
}

#[test]
fn config_roundtrip_on_disk() {
    let dir = tempdir("cfg");
    let mut c = cfg_with(std_geom());
    c.lane = 2;
    c.save(&dir);
    assert_eq!(Config::load(&dir), c);
    std::fs::write(dir.join("config.json"), "garbage").unwrap();
    assert_eq!(Config::load(&dir), Config::default());
}

// ------------------------------------------------------------------
// 场地库 / 分享码 / 导入导出
// ------------------------------------------------------------------
fn tempdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("campusrun-test-{tag}-{}-{}", std::process::id(), tracks::make_id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn share_code_roundtrip() {
    let t = track("测试大学", std_geom());
    let mut t = t;
    t.campus = "东校区".into();
    let code = tracks::to_share_code(&t);
    assert!(code.starts_with("CR2:") && code.len() < 160);
    let back = tracks::from_share_code(&format!("看看这个 {code} 谢谢")).unwrap();
    assert_eq!(back.name, "测试大学");
    assert_eq!(back.campus, "东校区");
    assert!((back.geometry.straight - 84.39).abs() < 0.01);
    // 每个社区场地都能无损往返（精度 1e-7° / 0.01°/ 1 cm）
    for c in tracks::community() {
        let b = tracks::from_share_code(&tracks::to_share_code(c)).unwrap();
        assert_eq!(b.name, c.name);
        assert_eq!(b.campus, c.campus);
        assert!((b.geometry.center[0] - c.geometry.center[0]).abs() < 6e-8);
        assert!((b.geometry.center[1] - c.geometry.center[1]).abs() < 6e-8);
        assert!((b.geometry.straight - c.geometry.straight).abs() < 0.006);
        assert!((b.geometry.radius - c.geometry.radius).abs() < 0.006);
        assert!(py::fmod(b.geometry.heading - c.geometry.heading + 0.01, 360.0) < 0.02);
    }
}

#[test]
fn parse_import_variants() {
    let t = track("A", std_geom()).normalized();
    let one = serde_json::to_string(&t).unwrap();
    assert_eq!(tracks::parse_import(&one).unwrap().len(), 1);
    let two = serde_json::to_string(&vec![t.clone(), t.clone()]).unwrap();
    assert_eq!(tracks::parse_import(&two).unwrap().len(), 2);
    let wrapped = format!("{{\"tracks\": {two}}}");
    assert_eq!(tracks::parse_import(&wrapped).unwrap().len(), 2);
    let exported = tracks::export_json(&t);
    assert_eq!(tracks::parse_import(&format!("\u{feff}{exported}")).unwrap()[0].geometry, t.geometry);
    let codes = format!("{} 和 {}", tracks::to_share_code(&t), tracks::to_share_code(&t));
    assert_eq!(tracks::parse_import(&codes).unwrap().len(), 2);
    assert!(tracks::parse_import("hello").is_err());
    assert!(tracks::parse_import("[]").is_err());
    assert!(tracks::parse_import("{}").is_err());
    assert_eq!(tracks::export_file_name(&Track { campus: "东 · 北/区".into(), ..t }), "A-东-北-区.json");
}

#[test]
fn community_tracks_valid() {
    let com = tracks::community();
    assert!(com.len() >= 150);
    let ids: std::collections::HashSet<_> = com.iter().map(|t| &t.id).collect();
    assert_eq!(ids.len(), com.len());
    for t in com {
        assert!(t.community);
        let lap = tracks::lap_length(&t.geometry, 1);
        assert!(200.0 < lap && lap < 480.0, "{} {} {lap}", t.name, t.campus);
        let [lat, lon] = t.geometry.center;
        assert!(18.0 < lat && lat < 54.0 && 73.0 < lon && lon < 135.0);
        assert!(tracks::path(&t.geometry, 1, false).is_ok());
    }
}

#[test]
fn library_crud() {
    let dir = tempdir("lib");
    let mut lib = tracks::Library::new(&dir);
    let t = lib.upsert(track("我的学校", std_geom())).unwrap();
    assert_eq!(lib.get(&t.id).unwrap().name, "我的学校");
    let t2 = lib.upsert(Track { campus: "北区".into(), ..t.clone() }).unwrap();
    assert_eq!(lib.mine().len(), 1);
    assert_eq!(t2.campus, "北区");
    let mut lib2 = tracks::Library::new(&dir);
    assert_eq!(lib2.mine()[0].campus, "北区");
    lib2.delete(&t.id).unwrap();
    assert!(tracks::Library::new(&dir).mine().is_empty());
    // 社区场地可以按 id 取到
    let cid = tracks::community()[0].id.clone();
    assert!(lib2.get(&cid).unwrap().community);
}

#[test]
fn gpx_export_has_one_point_per_meter() {
    let dir = tempdir("gpx");
    let mut c = cfg_with(std_geom());
    c.distance_m = 50.0;
    let f = dir.join("r.gpx");
    let len = campusrun_core::cli::export_gpx(&f, &c).unwrap();
    assert!((len - tracks::lap_length(&std_geom(), 1)).abs() < 1e-9);
    let text = std::fs::read_to_string(&f).unwrap();
    assert_eq!(text.matches("<trkpt").count(), 51);
    assert!(text.starts_with("<?xml") && text.ends_with("</gpx>\n"));
}

#[test]
fn cli_parses_like_argparse() {
    let p = |v: &[&str]| campusrun_core::cli::parse("CampusRun", &v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let a = p(&["--dry-run", "--dist", "2000", "--lane=2", "--track", "清华"]).unwrap();
    assert!(a.is_cli());
    assert_eq!(a.get("--distance"), Some("2000"));
    assert_eq!(a.get("--lane"), Some("2"));
    let e = p(&["--la", "2"]).unwrap_err();
    assert_eq!(e.0, 2);
    assert!(e.1.contains("ambiguous option: --la could match --lateral, --lateral-spacing, --lane"));
    assert!(p(&["--distance", "abc"]).unwrap_err().1.contains("invalid float value: 'abc'"));
    assert!(p(&["--direction", "x"]).unwrap_err().1.contains("invalid choice"));
    assert!(p(&["--foo"]).unwrap_err().1.contains("unrecognized arguments: --foo"));
    assert!(p(&["--distance"]).unwrap_err().1.contains("expected one argument"));
    let h = p(&["--help"]).unwrap_err();
    assert_eq!(h.0, 0);
    assert!(h.1.contains("--export-gpx EXPORT_GPX") && h.1.contains("只计算轨迹"));
    assert!(!p(&[]).unwrap().is_cli());
    let t = campusrun_core::cli::resolve_track("上海交通大学闵行").unwrap_err();
    assert!(t.contains("匹配到"));
    assert!(campusrun_core::cli::resolve_track("四川大学华西").is_ok());
    assert!(campusrun_core::cli::resolve_track("不存在的学校xyz").is_err());
}

// ------------------------------------------------------------------
// 运行引擎（假设备）
// ------------------------------------------------------------------
#[derive(Default)]
struct Shared {
    opened: usize,
    closed: usize,
    points: Vec<(Instant, f64, f64)>,
    cleared: bool,
    fail_plan: Vec<&'static str>,
}

#[derive(Clone, Default)]
struct TestDev(Arc<Mutex<Shared>>);
struct TestSess(Arc<Mutex<Shared>>, usize);

impl Session for TestSess {
    async fn set_point(&mut self, lat: f64, lon: f64) -> Result<(), Error> {
        let mut s = self.0.lock().unwrap();
        if self.1 == 5 && s.fail_plan.first() == Some(&"send") {
            s.fail_plan.remove(0);
            return Err(Error::other("send failed"));
        }
        self.1 += 1;
        s.points.push((Instant::now(), lat, lon));
        Ok(())
    }
    async fn clear(&mut self) -> Result<(), Error> {
        self.0.lock().unwrap().cleared = true;
        Ok(())
    }
    async fn close(&mut self) {
        self.0.lock().unwrap().closed += 1;
    }
}

impl Device for TestDev {
    type S = TestSess;
    async fn open(&self, _udid: &str, sink: &dyn Sink) -> Result<TestSess, Error> {
        let mut s = self.0.lock().unwrap();
        if s.fail_plan.first() == Some(&"open") {
            s.fail_plan.remove(0);
            return Err(Error::other("open failed"));
        }
        s.opened += 1;
        sink.log("已连接 iPhone", Level::Info);
        Ok(TestSess(self.0.clone(), 0))
    }
}

#[derive(Default)]
struct Rec {
    logs: Mutex<Vec<String>>,
    phases: Mutex<Vec<&'static str>>,
    progress: Mutex<Vec<f64>>,
}
impl Sink for Rec {
    fn log(&self, text: &str, _l: Level) {
        self.logs.lock().unwrap().push(text.to_string());
    }
    fn phase(&self, n: &'static str) {
        self.phases.lock().unwrap().push(n);
    }
    fn progress(&self, d: f64, _e: f64, _p: f64, _pt: (f64, f64), _xy: (f64, f64)) {
        self.progress.lock().unwrap().push(d);
    }
}

fn fast_cfg() -> Config {
    Config {
        distance_m: 30.0,
        base_pace: 3.0,
        pace_variability: 0.0,
        interval_s: 0.01,
        start_hold_s: 0.0,
        end_hold_s: 0.0,
        burst_samples: 1,
        burst_interval_s: 0.0,
        hold_after_finish: false,
        ..cfg_with(std_geom())
    }
}

#[tokio::test(start_paused = true)]
async fn reconnect_counts_open_failures_and_cleans_up() {
    let dev = TestDev::default();
    dev.0.lock().unwrap().fail_plan = vec!["send", "open"];
    let rec = Rec::default();
    let cfg = fast_cfg();
    let ctl = Control::new(&cfg);
    sim::simulate(&dev, &cfg, RunOpts { wait_go: false, sink: &rec, ctl: &ctl }).await.unwrap();
    let logs = rec.logs.lock().unwrap();
    assert!(logs.iter().any(|l| l.contains("重连成功（第 2/3 次）")), "{logs:?}");
    let s = dev.0.lock().unwrap();
    assert!(s.cleared);
    assert_eq!(s.opened, 2);
    assert_eq!(s.closed, s.opened);
}

#[tokio::test(start_paused = true)]
async fn reconnect_gives_up_after_three() {
    let dev = TestDev::default();
    dev.0.lock().unwrap().fail_plan = vec!["send", "open", "open", "open"];
    let cfg = fast_cfg();
    let ctl = Control::new(&cfg);
    let e = sim::simulate(&dev, &cfg, RunOpts { wait_go: false, sink: &Rec::default(), ctl: &ctl }).await.unwrap_err();
    assert!(e.msg.contains("重连 3 次均失败"), "{e}");
    let s = dev.0.lock().unwrap();
    assert_eq!(s.closed, s.opened);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waits_at_start_then_holds_at_finish_until_stop() {
    let dev = TestDev::default();
    let cfg = Config { hold_after_finish: true, hold_drift_m: 0.3, ..fast_cfg() };
    let ctl = Arc::new(Control::new(&cfg));
    let rec = Arc::new(Rec::default());
    let (d2, c2, r2, cfg2) = (dev.clone(), ctl.clone(), rec.clone(), cfg.clone());
    let task = tokio::spawn(async move {
        sim::simulate(&d2, &cfg2, RunOpts { wait_go: true, sink: &*r2, ctl: &c2 }).await
    });
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(*rec.phases.lock().unwrap(), vec!["ready"]);
    let start = cfg.build_track().unwrap().latlon(0.0);
    {
        let s = dev.0.lock().unwrap();
        assert!(s.points.len() >= 3);
        assert!(s.points.iter().all(|p| geodesic_m((p.1, p.2), start) < 1.0));
    }
    ctl.go();
    let t0 = Instant::now();
    while !rec.phases.lock().unwrap().contains(&"holding") && t0.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(*rec.phases.lock().unwrap(), vec!["ready", "running", "holding"]);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!task.is_finished() && !dev.0.lock().unwrap().cleared);
    let n_before = dev.0.lock().unwrap().points.len();
    let stop_at = Instant::now();
    ctl.stop();
    task.await.unwrap().unwrap();
    // 停止是立即生效的（不必等当前停留周期结束）
    assert!(stop_at.elapsed() < Duration::from_millis(200));
    let s = dev.0.lock().unwrap();
    assert!(s.cleared && s.closed == 1);
    assert!(s.points.len() >= n_before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_distance_change_resumes_from_finish() {
    let dev = TestDev::default();
    let cfg = Config { hold_after_finish: true, distance_m: 20.0, ..fast_cfg() };
    let ctl = Arc::new(Control::new(&cfg));
    let rec = Arc::new(Rec::default());
    let (d2, c2, r2, cfg2) = (dev.clone(), ctl.clone(), rec.clone(), cfg.clone());
    let task = tokio::spawn(async move {
        sim::simulate(&d2, &cfg2, RunOpts { wait_go: false, sink: &*r2, ctl: &c2 }).await
    });
    let wait_holding = |n: usize| {
        let rec = rec.clone();
        async move {
            let t0 = Instant::now();
            while rec.phases.lock().unwrap().iter().filter(|p| **p == "holding").count() < n && t0.elapsed() < Duration::from_secs(20) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    wait_holding(1).await;
    let last = *rec.progress.lock().unwrap().last().unwrap();
    assert!((20.0..25.0).contains(&last), "{last}");
    ctl.update_live(|l| {
        l.distance_m = 40.0;
        l.base_pace = 2.5;
    });
    wait_holding(2).await;
    assert_eq!(*rec.phases.lock().unwrap(), vec!["running", "holding", "running", "holding"]);
    let last = *rec.progress.lock().unwrap().last().unwrap();
    assert!((40.0..45.0).contains(&last), "{last}");
    ctl.stop();
    task.await.unwrap().unwrap();
}

/// 定时：间隔 0.2 s 时，第 n 个点落在 t0 + n·0.2 s 附近，不累计漂移
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn updates_are_evenly_spaced_without_drift() {
    let dev = TestDev::default();
    let cfg = Config { distance_m: 10_000.0, interval_s: 0.2, ..fast_cfg() };
    let ctl = Arc::new(Control::new(&cfg));
    let rec = Arc::new(Rec::default());
    let (d2, c2, r2, cfg2) = (dev.clone(), ctl.clone(), rec.clone(), cfg.clone());
    let task = tokio::spawn(async move {
        sim::simulate(&d2, &cfg2, RunOpts { wait_go: false, sink: &*r2, ctl: &c2 }).await
    });
    let t0 = Instant::now();
    while rec.progress.lock().unwrap().len() < 26 && t0.elapsed() < Duration::from_secs(15) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    ctl.stop();
    task.await.unwrap().unwrap();
    let pts = dev.0.lock().unwrap().points.clone();
    // 跑步阶段的点（突发注入后）
    let run: Vec<Instant> = pts.iter().skip(1).map(|p| p.0).collect();
    assert!(run.len() >= 25);
    let base = run[1];
    for (k, t) in run.iter().enumerate().skip(1).take(24) {
        let ideal = base + Duration::from_secs_f64(0.2 * (k - 1) as f64);
        let err = if *t > ideal { *t - ideal } else { ideal - *t };
        assert!(err < Duration::from_millis(40), "point {k}: off by {err:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fake_device_full_flow() {
    let cfg = Config { hold_after_finish: false, ..fast_cfg() };
    let ctl = Control::new(&cfg);
    let rec = Rec::default();
    sim::simulate(&sim::FakeDevice, &cfg, RunOpts { wait_go: false, sink: &rec, ctl: &ctl }).await.unwrap();
    let logs = rec.logs.lock().unwrap();
    assert!(logs[0].starts_with("单圈 400.0 m，目标 30 m"), "{logs:?}");
    assert!(logs.iter().any(|l| l == "已连接 iPhone"));
    assert!(logs.iter().any(|l| l.starts_with("完成 0.03 km")));
    assert_eq!(logs.last().unwrap(), "已恢复手机真实定位");
}
