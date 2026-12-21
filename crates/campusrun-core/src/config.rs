//! 设置：默认值、读写、校验，以及按设置生成轨迹。

use crate::geo::TrackPath;
use crate::tracks::{self, Track};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const APP_ID: &str = "io.github.juwanhwang.campusrun";

/// 平台惯用的应用数据目录（与 Tauri 的 app_data_dir 相同）：
/// Windows `%APPDATA%\io.github.juwanhwang.campusrun`，
/// macOS `~/Library/Application Support/io.github.juwanhwang.campusrun`，
/// Linux `$XDG_DATA_HOME/io.github.juwanhwang.campusrun`（默认 `~/.local/share/...`）。
/// 环境变量 `CAMPUSRUN_DATA_DIR` 可以改到别处（测试用）。
pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("CAMPUSRUN_DATA_DIR") {
        return PathBuf::from(p);
    }
    let home = || {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Roaming"))
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".local").join("share"))
    };
    base.join(APP_ID)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub udid: String,
    pub track: Option<Track>,
    pub lane: i64,
    pub direction: String,
    pub distance_m: f64,
    pub base_pace: f64,
    pub pace_variability: f64,
    pub pace_period_s: f64,
    pub lateral_m: f64,
    pub lateral_spacing_m: f64,
    pub jitter_m: f64,
    pub jitter_spacing_m: f64,
    pub interval_s: f64,
    pub start_hold_s: f64,
    pub end_hold_s: f64,
    pub burst_samples: i64,
    pub burst_interval_s: f64,
    pub hold_drift_m: f64,
    pub hold_after_finish: bool,
    pub auto_ready: bool,
    pub clear_on_finish: bool,
    pub seed: Option<i64>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            udid: String::new(),
            track: None,
            lane: 1,
            direction: "forward".into(),
            distance_m: 1600.0,
            base_pace: 6.5,
            pace_variability: 0.4,
            pace_period_s: 30.0,
            lateral_m: 1.5,
            lateral_spacing_m: 35.0,
            jitter_m: 0.6,
            jitter_spacing_m: 6.0,
            interval_s: 1.0,
            start_hold_s: 3.0,
            end_hold_s: 2.0,
            burst_samples: 8,
            burst_interval_s: 0.25,
            hold_drift_m: 0.5,
            hold_after_finish: true,
            auto_ready: true,
            clear_on_finish: true,
            seed: None,
        }
    }
}

/// 运行中可以实时调整的参数
pub const LIVE_KEYS: [&str; 8] = [
    "distance_m", "base_pace", "pace_variability", "pace_period_s", "lateral_m", "jitter_m", "hold_drift_m", "interval_s",
];
/// 起点待命时改了要重新就位的参数
pub const RESTART_KEYS: [&str; 3] = ["direction", "lane", "udid"];

impl Config {
    pub fn file(dir: &Path) -> PathBuf {
        dir.join("config.json")
    }

    /// 读取设置；文件不存在或损坏时用默认值。
    pub fn load(dir: &Path) -> Config {
        std::fs::read(Self::file(dir))
            .ok()
            .and_then(|b| serde_json::from_slice::<Config>(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        let path = Self::file(dir);
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec(self).unwrap()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.distance_m.is_nan() || self.distance_m <= 0.0 {
            return Err("总距离必须 > 0".into());
        }
        if self.base_pace.is_nan() || self.base_pace <= 0.0 {
            return Err("配速必须 > 0".into());
        }
        if self.pace_variability < 0.0 {
            return Err("配速变异率不能为负".into());
        }
        if self.interval_s.is_nan() || self.interval_s <= 0.0 {
            return Err("更新间隔必须 > 0".into());
        }
        if self.lateral_m < 0.0 || self.jitter_m < 0.0 {
            return Err("偏移幅度不能为负".into());
        }
        for (v, name) in [
            (self.start_hold_s, "起跑停留"),
            (self.end_hold_s, "终点停留"),
            (self.hold_drift_m, "停留漂移"),
            (self.burst_interval_s, "突发间隔"),
        ] {
            if v < 0.0 {
                return Err(format!("{name}不能为负"));
            }
        }
        Ok(())
    }

    /// 按场地几何、跑道编号、方向生成轨迹路径。
    pub fn build_track(&self) -> Result<TrackPath, String> {
        let t = self.track.as_ref().ok_or_else(|| "还没有选择场地".to_string())?;
        let lane = if self.lane == 0 { 1 } else { self.lane };
        tracks::path(&t.geometry, lane, self.direction == "reverse")
    }

    pub fn get(&self, key: &str) -> Value {
        match serde_json::to_value(self).unwrap() {
            Value::Object(mut m) => m.remove(key).unwrap_or(Value::Null),
            _ => Value::Null,
        }
    }

    /// 合并界面传来的设置（只接受已知键，不改场地），按字段类型转换。
    pub fn merged(&self, incoming: &Value) -> Result<Config, String> {
        let Some(obj) = incoming.as_object() else {
            return Ok(self.clone());
        };
        let mut cur = match serde_json::to_value(self).unwrap() {
            Value::Object(m) => m,
            _ => unreachable!(),
        };
        let defaults = Config::default();
        let defv = serde_json::to_value(&defaults).unwrap();
        for (key, val) in obj {
            if key == "track" || !defv.as_object().unwrap().contains_key(key) {
                continue;
            }
            let bad = || format!("设置项格式不对：{key}");
            let conv = match &defv[key.as_str()] {
                Value::Bool(_) => Value::Bool(match val {
                    Value::Bool(b) => *b,
                    Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
                    Value::String(s) => !s.is_empty(),
                    Value::Null => false,
                    _ => true,
                }),
                Value::Number(n) if n.is_f64() => {
                    let f = num(val).ok_or_else(bad)?;
                    serde_json::Number::from_f64(f).map(Value::Number).ok_or_else(bad)?
                }
                Value::Number(_) => {
                    let f = num(val).ok_or_else(bad)?;
                    if !f.is_finite() {
                        return Err(bad());
                    }
                    Value::from(f.trunc() as i64)
                }
                Value::String(_) => Value::String(match val {
                    Value::String(s) => s.trim().to_string(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                }),
                // seed：空 → None
                _ => match val {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() => Value::Null,
                    other => Value::from(num(other).filter(|f| f.is_finite()).ok_or_else(bad)?.trunc() as i64),
                },
            };
            cur.insert(key.clone(), conv);
        }
        serde_json::from_value(Value::Object(cur)).map_err(|e| e.to_string())
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(*b as i64 as f64),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}
