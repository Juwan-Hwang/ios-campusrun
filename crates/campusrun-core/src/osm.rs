//! OpenStreetMap：按校名搜地点（Nominatim，失败时 Photon），在附近找跑道（Overpass）。

use crate::py;
use crate::geo::Enu;
use crate::tracks::{self, Geometry};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

pub const USER_AGENT: &str = "CampusRun/1.0 (+https://github.com/Juwan-Hwang/ios-campusrun)";
const NOMINATIM: &str = "https://nominatim.openstreetmap.org/search";
const PHOTON: &str = "https://photon.komoot.io/api/";
const OVERPASS: [&str; 4] = [
    "https://overpass-api.de/api/interpreter",
    "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
    "https://overpass.private.coffee/api/interpreter",
    "https://overpass.kumi.systems/api/interpreter",
];

#[derive(Debug, Clone, Serialize)]
pub struct Place {
    pub name: String,
    pub detail: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub osm_id: i64,
    pub name: String,
    pub geometry: Geometry,
    pub lap: f64,
    pub distance: i64,
}

async fn request(url: String, body: Option<Vec<u8>>, timeout: Duration) -> Result<Value, String> {
    let fut = match &body {
        Some(b) => crate::net::request(
            "POST",
            &url,
            &[("User-Agent", USER_AGENT), ("Content-Type", "application/x-www-form-urlencoded")],
            b,
        ),
        None => crate::net::request("GET", &url, &[("User-Agent", USER_AGENT), ("Accept-Language", "zh-CN,zh")], &[]),
    };
    let resp = tokio::time::timeout(timeout, fut).await.map_err(|_| "timed out".to_string())??;
    if resp.status != 200 {
        return Err(format!("HTTP Error {}", resp.status));
    }
    serde_json::from_slice(&resp.body).map_err(|e| {
        // 公共服务出错时常返回 200 + HTML 错误页：取出其中的 "Error: ..." 说明
        let text = String::from_utf8_lossy(&resp.body);
        match text.find("Error:") {
            Some(i) => {
                let msg: String = text[i..].chars().take_while(|&c| c != '<' && c != '\n').take(80).collect();
                format!("服务器出错（{}）", msg.trim())
            }
            None if text.trim_start().starts_with('<') => "服务器返回了错误页面".to_string(),
            None => e.to_string(),
        }
    })
}

fn f(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

async fn nominatim(query: &str, limit: usize) -> Result<Vec<Place>, String> {
    let q = py::urlencode(&[
        ("q", query.to_string()),
        ("format", "jsonv2".into()),
        ("limit", limit.to_string()),
        ("addressdetails", "1".into()),
        ("accept-language", "zh-CN".into()),
    ]);
    match request(format!("{NOMINATIM}?{q}"), None, Duration::from_secs(12)).await? {
        Value::Array(res) => Ok(res
            .iter()
            .filter_map(|r| {
                let display = r.get("display_name").and_then(|v| v.as_str()).unwrap_or("");
                let name = r
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| display.split(',').next().unwrap_or(""));
                Some(Place { name: name.to_string(), detail: display.to_string(), lat: f(r.get("lat")?)?, lon: f(r.get("lon")?)? })
            })
            .collect()),
        _ => Err("bad response".to_string()),
    }
}

async fn photon(query: &str, limit: usize) -> Result<Vec<Place>, String> {
    let q = py::urlencode(&[("q", query.to_string()), ("limit", limit.to_string())]);
    let res = request(format!("{PHOTON}?{q}"), None, Duration::from_secs(12)).await?;
    let feats = res.get("features").and_then(|v| v.as_array()).ok_or("bad response")?;
    let mut out = Vec::new();
    for ft in feats {
        let p = ft.get("properties").cloned().unwrap_or(Value::Null);
        let Some(c) = ft.pointer("/geometry/coordinates").and_then(|v| v.as_array()) else { continue };
        let (Some(lon), Some(lat)) = (c.first().and_then(f), c.get(1).and_then(f)) else { continue };
        let detail = ["city", "state", "country"]
            .iter()
            .filter_map(|k| p.get(*k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
            .collect::<Vec<_>>()
            .join(" ");
        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or(query).to_string();
        out.push(Place { name, detail, lat, lon });
    }
    Ok(out)
}

/// 地点搜索服务（默认顺序）；上次成功的那个排到最前（记在 sources.json 的 "geocode"）。
pub const GEOCODERS: [&str; 2] = ["nominatim", "photon"];

/// 按学校名搜索地点：Nominatim 与 Photon 依次尝试，记住能用的那个。
pub async fn search_places(query: &str, limit: usize) -> Result<Vec<Place>, String> {
    let mut errors = Vec::new();
    for id in crate::sources::ordered("geocode", &GEOCODERS, |s| *s) {
        let r = if id == "photon" { photon(query, limit).await } else { nominatim(query, limit).await };
        match r {
            Ok(v) => {
                crate::sources::remember("geocode", id);
                return Ok(v);
            }
            Err(e) => errors.push(e),
        }
    }
    errors.truncate(2);
    Err(format!("地图搜索服务暂时连不上：{}", errors.join("；")))
}

/// 在某点附近查找 OSM 上标注的跑道，返回拟合后的场地候选（按距离排序）。
pub async fn find_tracks(lat: f64, lon: f64, radius_m: i64) -> Result<Vec<Candidate>, String> {
    let (la, lo) = (py::repr(lat), py::repr(lon));
    let q = format!(
        "[out:json][timeout:20];\n(\n  way[\"leisure\"=\"track\"](around:{r},{la},{lo});\n  way[\"sport\"=\"athletics\"](around:{r},{la},{lo});\n  way[\"sport\"=\"running\"][\"leisure\"=\"pitch\"](around:{r},{la},{lo});\n);\nout geom tags;",
        r = radius_m
    );
    let body = py::urlencode(&[("data", q)]).into_bytes();
    // 几个镜像同时请求，谁先返回用谁；公共镜像经常偶发 502/504，快速失败就再来一轮
    let deadline = Instant::now() + Duration::from_secs(24);
    let mut errors: Vec<String> = Vec::new();
    let mut data: Option<Value> = None;
    for _round in 0..3 {
        let left = deadline.saturating_duration_since(Instant::now());
        if left <= Duration::from_secs(2) {
            break;
        }
        let mut set = tokio::task::JoinSet::new();
        for base in OVERPASS {
            let b = body.clone();
            set.spawn(async move {
                let d = request(base.to_string(), Some(b), Duration::from_secs(18)).await?;
                if d.get("elements").is_none() {
                    return Err("bad response".to_string());
                }
                Ok(d)
            });
        }
        let got = tokio::time::timeout(left, async {
            while let Some(r) = set.join_next().await {
                match r {
                    Ok(Ok(d)) => return Some(d),
                    Ok(Err(e)) => errors.push(e),
                    Err(e) => errors.push(e.to_string()),
                }
            }
            None
        })
        .await;
        set.abort_all();
        match got {
            Ok(Some(d)) => {
                data = Some(d);
                break;
            }
            Ok(None) => {}
            Err(_) => errors.push("超时".into()),
        }
    }
    let Some(data) = data else {
        errors.truncate(2);
        return Err(format!("跑道数据服务暂时连不上：{}", errors.join("；")));
    };
    Ok(candidates(&data, lat, lon))
}

/// 把 Overpass 返回的 way 拟合成标准跑道候选。
pub fn candidates(data: &Value, lat: f64, lon: f64) -> Vec<Candidate> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for el in data.get("elements").and_then(|v| v.as_array()).into_iter().flatten() {
        let geom = el.get("geometry").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let id = el.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
        if geom.len() < 8 || seen.contains(&id) {
            continue;
        }
        seen.insert(id);
        let pts: Vec<(f64, f64)> = geom
            .iter()
            .filter_map(|g| Some((f(g.get("lat")?)?, f(g.get("lon")?)?)))
            .collect();
        if pts.len() < 8 {
            continue;
        }
        let closed = py::dist(pts[0], pts[pts.len() - 1]) < 1e-5;
        let mut g = tracks::fit_stadium(&pts);
        let lap = tracks::lap_length(&g, 1);
        if !closed || !(150.0..=700.0).contains(&lap) || g.radius < 10.0 {
            continue;
        }
        // OSM 的跑道多画在跑道外沿或面状区域：一圈明显超过 400 m 时吸附到标准 400 m
        if lap > 400.0 && lap <= 520.0 {
            g = tracks::snap_to_standard(&g, 400.0);
        }
        let name = el.pointer("/tags/name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let (x, y) = Enu::new(lat, lon).to_xy(g.center[0], g.center[1]);
        let dist = py::hypot(x, y);
        out.push(Candidate {
            osm_id: id,
            name,
            lap: py::round_to(tracks::lap_length(&g, 1), 1),
            geometry: g,
            distance: py::round_int(dist),
        });
    }
    out.sort_by_key(|c| c.distance);
    out
}
