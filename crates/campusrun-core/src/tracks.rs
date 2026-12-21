//! 场地：标准跑道几何、拟合、场地库、分享码与导入导出。
//!
//! 场地格式（JSON）：
//! ```json
//! { "id": "t1a2b3c", "name": "阿坝师范学院", "campus": "水磨校区", "region": "",
//!   "geometry": { "type": "stadium", "center": [lat, lon], "heading": 0.0,
//!                 "straight": 84.39, "radius": 36.8 } }
//! ```
//! center 为 WGS-84；heading 为直道方向（正北 0°，顺时针）；radius 为第 1 道计量线半径。

use crate::geo::{Enu, LatLon, TrackPath};
use crate::py;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const LANE_WIDTH: f64 = 1.22;
pub const STANDARD_STRAIGHT: f64 = 84.39;
pub const STANDARD_RADIUS: f64 = 36.80;

// ------------------------------------------------------------------
// 数据结构
// ------------------------------------------------------------------
fn stadium() -> String {
    "stadium".into()
}
fn unnamed() -> String {
    "未命名场地".into()
}
fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    #[serde(rename = "type", default = "stadium")]
    pub kind: String,
    pub center: [f64; 2],
    #[serde(default)]
    pub heading: f64,
    #[serde(default)]
    pub straight: f64,
    #[serde(default)]
    pub radius: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    #[serde(default)]
    pub id: String,
    #[serde(default = "unnamed")]
    pub name: String,
    #[serde(default)]
    pub campus: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub region: String,
    pub geometry: Geometry,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accuracy: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub keywords: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub letter: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub contributor: String,
    /// 只在内存里标记社区场地，不写入文件
    #[serde(default, skip_serializing_if = "is_false")]
    pub community: bool,
}

impl Track {
    /// 补全缺省值（id 为空时生成新 id）。
    pub fn normalized(mut self) -> Track {
        if self.id.is_empty() {
            self.id = make_id();
        }
        self.geometry.kind = "stadium".into();
        self
    }

    pub fn full_name(&self) -> String {
        if self.campus.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.campus)
        }
    }
}

/// 场地 id：t + 6 位十六进制，随机。
pub fn make_id() -> String {
    let mut r = py::Random::new(None);
    format!("t{:06x}", (r.random() * 16777216.0) as u32 & 0xFF_FFFF)
}

// ------------------------------------------------------------------
// 几何
// ------------------------------------------------------------------
/// 某一道的轨迹路径（第 n 道整体外扩 (n-1)*1.22 m）。
pub fn path(g: &Geometry, lane: i64, reverse: bool) -> Result<TrackPath, String> {
    let r = g.radius + (1.max(lane) - 1) as f64 * LANE_WIDTH;
    TrackPath::new((g.center[0], g.center[1]), g.heading, g.straight, r, reverse)
}

pub fn lap_length(g: &Geometry, lane: i64) -> f64 {
    let r = g.radius + (1.max(lane) - 1) as f64 * LANE_WIDTH;
    2.0 * g.straight + 2.0 * std::f64::consts::PI * r
}

/// 把一圈闭合坐标（如 OSM 跑道轮廓）拟合成标准跑道：主方向 + 长宽。
pub fn fit_stadium(latlons: &[LatLon]) -> Geometry {
    let mut pts = latlons;
    if pts.len() > 2 && pts[0] == pts[pts.len() - 1] {
        pts = &pts[..pts.len() - 1];
    }
    let n = pts.len() as f64;
    let lat0 = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let lon0 = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let enu = Enu::new(lat0, lon0);
    let xy: Vec<(f64, f64)> = pts.iter().map(|p| enu.to_xy(p.0, p.1)).collect();
    // 旋转卡壳思路：枚举 0..179° 找使宽度最小的方向
    let mut best: Option<(f64, i32, f64, f64, f64, f64)> = None;
    for deg in 0..180 {
        let t = (deg as f64).to_radians();
        let (ux, uy) = (t.sin(), t.cos());
        let (mut umin, mut umax, mut vmin, mut vmax) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &xy {
            let u = x * ux + y * uy;
            let v = -x * uy + y * ux;
            umin = umin.min(u);
            umax = umax.max(u);
            vmin = vmin.min(v);
            vmax = vmax.max(v);
        }
        let w = vmax - vmin;
        if best.is_none() || w < best.unwrap().0 {
            best = Some((w, deg, umin, umax, vmin, vmax));
        }
    }
    let (w, deg, umin, umax, vmin, vmax) = best.unwrap();
    let length = umax - umin;
    let radius = w / 2.0;
    let straight = 0.0f64.max(length - w);
    let t = (deg as f64).to_radians();
    let (ux, uy) = (t.sin(), t.cos());
    let (vx, vy) = (-uy, ux);
    let (cu, cv) = ((umin + umax) / 2.0, (vmin + vmax) / 2.0);
    let (cx, cy) = (cu * ux + cv * vx, cu * uy + cv * vy);
    let (clat, clon) = enu.to_ll(cx, cy);
    Geometry {
        kind: "stadium".into(),
        center: [py::round_to(clat, 7), py::round_to(clon, 7)],
        heading: deg as f64,
        straight: py::round_to(straight, 2),
        radius: py::round_to(radius, 2),
    }
}

/// 保持直道长度和位置，调整弯道半径使第 1 道一圈正好等于 target 米。
pub fn snap_to_standard(g: &Geometry, target: f64) -> Geometry {
    let mut out = g.clone();
    out.radius = py::round_to(5.0f64.max((target - 2.0 * g.straight) / (2.0 * std::f64::consts::PI)), 2);
    out
}

// ------------------------------------------------------------------
// 分享码 CR2:
// ------------------------------------------------------------------
// 二进制布局（小端）：lat i32（1e-7°）、lon i32、heading u16（0.01°）、straight u16（cm）、
// radius u16（cm），随后是 name \0 campus \0 region（UTF-8），最后 2 字节 Fletcher-16 校验。
// 整体做 base64url（无填充）并加上前缀 "CR2:"。比 JSON+zlib 更短，且不需要压缩库。
pub const SHARE_PREFIX: &str = "CR2:";

fn fletcher16(data: &[u8]) -> [u8; 2] {
    let (mut a, mut b) = (0u16, 0u16);
    for &x in data {
        a = (a + x as u16) % 255;
        b = (b + a) % 255;
    }
    [a as u8, b as u8]
}

pub fn to_share_code(t: &Track) -> String {
    use base64::Engine;
    let g = &t.geometry;
    let mut buf = Vec::with_capacity(64);
    buf.extend_from_slice(&((g.center[0] * 1e7).round() as i32).to_le_bytes());
    buf.extend_from_slice(&((g.center[1] * 1e7).round() as i32).to_le_bytes());
    let h = (py::fmod(g.heading, 360.0) * 100.0).round() as u32 % 36000;
    buf.extend_from_slice(&(h as u16).to_le_bytes());
    let cm = |v: f64| ((v * 100.0).round().clamp(0.0, 65535.0)) as u16;
    buf.extend_from_slice(&cm(g.straight).to_le_bytes());
    buf.extend_from_slice(&cm(g.radius).to_le_bytes());
    let clean = |s: &str| s.replace('\0', "");
    buf.extend_from_slice(clean(&t.name).as_bytes());
    buf.push(0);
    buf.extend_from_slice(clean(&t.campus).as_bytes());
    if !t.region.is_empty() {
        buf.push(0);
        buf.extend_from_slice(clean(&t.region).as_bytes());
    }
    let ck = fletcher16(&buf);
    buf.extend_from_slice(&ck);
    format!("{}{}", SHARE_PREFIX, base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf))
}

fn is_code_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// 文本里所有的 CR2: 分享码
pub fn find_share_codes(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(SHARE_PREFIX) {
        let after = &rest[i + SHARE_PREFIX.len()..];
        let end = after.find(|c: char| !is_code_char(c)).unwrap_or(after.len());
        if end > 0 {
            out.push(&after[..end]);
        }
        rest = &after[end..];
    }
    out
}

pub fn from_share_code(code: &str) -> Result<Track, String> {
    let bad = || "不是有效的场地分享码".to_string();
    let body = *find_share_codes(code).first().ok_or_else(bad)?;
    decode_share_body(body).ok_or_else(bad)
}

fn decode_share_body(body: &str) -> Option<Track> {
    use base64::Engine;
    let buf = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body).ok()?;
    if buf.len() < 17 {
        return None;
    }
    let (data, ck) = buf.split_at(buf.len() - 2);
    if fletcher16(data) != [ck[0], ck[1]] {
        return None;
    }
    let i32le = |o: usize| i32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    let u16le = |o: usize| u16::from_le_bytes(data[o..o + 2].try_into().unwrap());
    let text = std::str::from_utf8(&data[14..]).ok()?;
    let mut parts = text.split('\0');
    let name = parts.next().unwrap_or("").to_string();
    let campus = parts.next().unwrap_or("").to_string();
    let region = parts.next().unwrap_or("").to_string();
    Some(
        Track {
            id: String::new(),
            name: if name.is_empty() { unnamed() } else { name },
            campus,
            region,
            geometry: Geometry {
                kind: stadium(),
                center: [i32le(0) as f64 / 1e7, i32le(4) as f64 / 1e7],
                heading: u16le(8) as f64 / 100.0,
                straight: u16le(10) as f64 / 100.0,
                radius: u16le(12) as f64 / 100.0,
            },
            accuracy: String::new(),
            keywords: String::new(),
            letter: String::new(),
            contributor: String::new(),
            community: false,
        }
        .normalized(),
    )
}

/// 导入：分享码（可夹在任意文字里，可多个）、单个场地 JSON、场地数组，或 {"tracks": [...]}。
pub fn parse_import(text: &str) -> Result<Vec<Track>, String> {
    let bad = || "无法识别的场地数据".to_string();
    let text = text.trim().trim_start_matches('\u{feff}');
    if text.contains(SHARE_PREFIX) {
        let codes = find_share_codes(text);
        return codes
            .iter()
            .map(|c| decode_share_body(c).ok_or_else(|| "不是有效的场地分享码".to_string()))
            .collect();
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Doc {
        Many(Vec<Track>),
        One(Box<Track>),
        Wrapped { tracks: Vec<Track> },
    }
    match serde_json::from_str::<Doc>(text).map_err(|_| bad())? {
        Doc::Many(v) if !v.is_empty() => Ok(v.into_iter().map(Track::normalized).collect()),
        Doc::One(t) => Ok(vec![(*t).normalized()]),
        Doc::Wrapped { tracks } if !tracks.is_empty() => Ok(tracks.into_iter().map(Track::normalized).collect()),
        _ => Err(bad()),
    }
}

/// 导出文件的内容（2 空格缩进，便于阅读和手改）
pub fn export_json(t: &Track) -> String {
    let mut t = t.clone();
    t.community = false;
    serde_json::to_string_pretty(&t).unwrap()
}

/// 导出文件的默认文件名
pub fn export_file_name(t: &Track) -> String {
    let campus = if t.campus.is_empty() { String::new() } else { format!("-{}", t.campus) };
    format!("{}{}.json", t.name, campus).replace('/', "-").replace(" · ", "-")
}

// ------------------------------------------------------------------
// 场地库
// ------------------------------------------------------------------
static COMMUNITY_JSON: &str = include_str!("../../../community/tracks.json");
static COMMUNITY: OnceLock<Vec<Track>> = OnceLock::new();

/// 随程序附带的社区场地（只读，首次用到时才解析）。
pub fn community() -> &'static [Track] {
    COMMUNITY.get_or_init(|| {
        let mut v: Vec<Track> = serde_json::from_str(COMMUNITY_JSON).unwrap_or_default();
        for t in v.iter_mut() {
            t.community = true;
            if t.id.is_empty() {
                t.id = make_id();
            }
        }
        v
    })
}

/// 用户场地库：数据目录下的 tracks.json；社区场地随程序附带。
pub struct Library {
    file: PathBuf,
    mine: Option<Vec<Track>>,
}

impl Library {
    pub fn new(data_dir: &Path) -> Library {
        Library { file: data_dir.join("tracks.json"), mine: None }
    }

    pub fn mine(&mut self) -> &mut Vec<Track> {
        if self.mine.is_none() {
            let v = std::fs::read(&self.file)
                .ok()
                .and_then(|b| serde_json::from_slice::<Vec<Track>>(&b).ok())
                .unwrap_or_default();
            self.mine = Some(v.into_iter().map(Track::normalized).collect());
        }
        self.mine.as_mut().unwrap()
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        let data = serde_json::to_vec(self.mine()).unwrap();
        if let Some(p) = self.file.parent() {
            std::fs::create_dir_all(p)?;
        }
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, &self.file)
    }

    pub fn get(&mut self, id: &str) -> Option<Track> {
        if let Some(t) = self.mine().iter().find(|t| t.id == id) {
            return Some(t.clone());
        }
        community().iter().find(|t| t.id == id).cloned()
    }

    pub fn is_community(id: &str) -> bool {
        community().iter().any(|t| t.id == id)
    }

    pub fn upsert(&mut self, t: Track) -> Result<Track, String> {
        let mut t = t.normalized();
        t.community = false;
        let lst = self.mine();
        match lst.iter_mut().find(|o| o.id == t.id) {
            Some(o) => *o = t.clone(),
            None => lst.push(t.clone()),
        }
        self.save().map_err(|e| e.to_string())?;
        Ok(t)
    }

    pub fn delete(&mut self, id: &str) -> Result<(), String> {
        self.mine().retain(|t| t.id != id);
        self.save().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_code_roundtrip_and_reject() {
        let t = Track {
            id: "x".into(),
            name: "测试大学".into(),
            campus: "东校区".into(),
            region: String::new(),
            geometry: Geometry { kind: stadium(), center: [30.928, 103.416], heading: 30.0, straight: 84.39, radius: 36.8 },
            accuracy: String::new(),
            keywords: String::new(),
            letter: String::new(),
            contributor: String::new(),
            community: false,
        };
        let code = to_share_code(&t);
        // 与 tools/test_issue_to_track.py 共用的固定向量（机器人用 Python 解码）
        assert_eq!(code, "CR2:AD1vEoAHpD24C_cgYA7mtYvor5XlpKflraYA5Lic5qCh5Yy6xbc");
        let back = from_share_code(&format!("看看这个 {code} 谢谢")).unwrap();
        assert_eq!(back.name, "测试大学");
        assert_eq!(back.campus, "东校区");
        assert_eq!(back.geometry.center, [30.928, 103.416]);
        assert_eq!(back.geometry.straight, 84.39);
        assert_eq!(back.geometry.radius, 36.8);
        assert_eq!(back.geometry.heading, 30.0);
        // 改一个字符就校验失败
        let mut broken = code.clone().into_bytes();
        let k = broken.len() - 5;
        broken[k] = if broken[k] == b'A' { b'B' } else { b'A' };
        assert!(from_share_code(std::str::from_utf8(&broken).unwrap()).is_err());
        assert!(from_share_code("hello").is_err());
    }
}
