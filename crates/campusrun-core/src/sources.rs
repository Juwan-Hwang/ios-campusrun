//! 下载源与镜像：每类资源有一组按优先级排列的源，记住上次成功的源（用户数据目录下的
//! `sources.json`），下次优先用它；开发者磁盘镜像（DDI）的每个文件都固定了 SHA-256，
//! 不论来自哪个镜像、随包附带还是本地缓存，哈希不符一律丢弃并换下一个源。
//!
//! DDI 查找顺序：随包附带的资源目录（离线版）→ 用户缓存 → 网络（GitHub 原站 → 国内加速 → jsDelivr 各 CDN）。

use crate::net;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------
// 记住上次成功的源
// ------------------------------------------------------------------
fn state_file() -> PathBuf {
    crate::config::data_dir().join("sources.json")
}

fn load_state(path: &Path) -> Value {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|v: &Value| v.is_object()).unwrap_or_else(|| json!({}))
}

/// 读 `sources.json` 里某类资源上次成功的源。
pub fn last_good_in(path: &Path, key: &str) -> Option<String> {
    load_state(path).get(key).and_then(|v| v.as_str()).map(str::to_string)
}

/// 记下某类资源这次成功的源（与上次相同则不写文件）。
pub fn remember_in(path: &Path, key: &str, id: &str) {
    let mut v = load_state(path);
    if v.get(key).and_then(|x| x.as_str()) == Some(id) {
        return;
    }
    v[key] = Value::String(id.to_string());
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

pub fn last_good(key: &str) -> Option<String> {
    last_good_in(&state_file(), key)
}

pub fn remember(key: &str, id: &str) {
    remember_in(&state_file(), key, id)
}

/// 默认顺序，上次成功的源（若仍在列表里）提到最前，其余保持原顺序。
pub fn ordered_with<T: Clone>(items: &[T], id: impl Fn(&T) -> &str, last: Option<&str>) -> Vec<T> {
    let mut out: Vec<T> = items.to_vec();
    if let Some(l) = last {
        if let Some(i) = out.iter().position(|x| id(x) == l) {
            let first = out.remove(i);
            out.insert(0, first);
        }
    }
    out
}

/// 按 `sources.json` 记录排好序的源。
pub fn ordered<T: Clone>(key: &str, items: &[T], id: impl Fn(&T) -> &str) -> Vec<T> {
    ordered_with(items, id, last_good(key).as_deref())
}

// ------------------------------------------------------------------
// 开发者磁盘镜像
// ------------------------------------------------------------------
/// pymobiledevice3 使用的同一个仓库与固定版本标签。
pub const DDI_REPO: &str = "doronz88/DeveloperDiskImage";
pub const DDI_REF: &str = "ddi-27C47";
pub const DDI_BUILD: &str = "27C47";

pub struct DdiFile {
    pub kind: &'static str,
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// 固定的文件大小与 SHA-256（ddi-27C47）。
pub const DDI_FILES: [DdiFile; 8] = [
    DdiFile { kind: "Xcode_iOS_DDI_Personalized", name: "BuildManifest.plist", size: 800_656, sha256: "9fee1f773fae2c81f313d4e04872a756d4cce2896354d6321e6d66fbb9b91816" },
    DdiFile { kind: "Xcode_iOS_DDI_Personalized", name: "Image.dmg", size: 19_532_800, sha256: "90e3ceb3dfb331f1336a8825a033057ca9472ed7a327bb9aedf86caf734bc51e" },
    DdiFile { kind: "Xcode_iOS_DDI_Personalized", name: "Image.dmg.trustcache", size: 1_983, sha256: "9a37d231c13a26745a40d5f786c57dc6b7ea9de4243fd196aba02cbd576370f5" },
    DdiFile { kind: "Xcode_iOS_DDI_Cryptex", name: "BuildManifest.plist", size: 804_097, sha256: "82dfaea6380c3c4e4c9f2d367b0f8524d3ccf3669ad5ce7d4a4f84b9daed61cb" },
    DdiFile { kind: "Xcode_iOS_DDI_Cryptex", name: "Image.dmg", size: 19_717_632, sha256: "e4b0de4bdf85edaacd01da60813e19aace08c727acb4ceb0e5309c7a3d2d8cea" },
    DdiFile { kind: "Xcode_iOS_DDI_Cryptex", name: "Image.dmg.cryptex_info", size: 428, sha256: "d4cc2a0ac05e7df055e508a121188f046e0c811fb51df3196b47fa6d27631dfc" },
    DdiFile { kind: "Xcode_iOS_DDI_Cryptex", name: "Image.dmg.root_hash", size: 229, sha256: "757685da3dbc0d572682359ae9fb6ddcc53bf46f9af178359d55a03c6d40f500" },
    DdiFile { kind: "Xcode_iOS_DDI_Cryptex", name: "Image.dmg.trustcache", size: 1_983, sha256: "d679b8aba65c3b38a0effb50c6e64865bcf83501bf614e212bd1343731b540ba" },
];

pub fn ddi_file(kind: &str, name: &str) -> Option<&'static DdiFile> {
    DDI_FILES.iter().find(|f| f.kind == kind && f.name == name)
}

/// 一个下载源：`url` 里的 `{kind}`、`{name}` 换成镜像类型与文件名。
#[derive(Debug, Clone)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub url: String,
}

impl Source {
    pub fn new(id: &str, name: &str, url: impl Into<String>) -> Source {
        Source { id: id.into(), name: name.into(), url: url.into() }
    }
    pub fn url_for(&self, kind: &str, name: &str) -> String {
        self.url.replace("{kind}", kind).replace("{name}", name)
    }
}

/// DDI 的网络源（默认顺序）：GitHub 原站 → 国内 GitHub 加速 → jsDelivr 各 CDN。
pub fn ddi_sources() -> Vec<Source> {
    let raw = format!("https://raw.githubusercontent.com/{DDI_REPO}/{DDI_REF}/PersonalizedImages/{{kind}}/{{name}}");
    let jsd = |host: &str| format!("https://{host}/gh/{DDI_REPO}@{DDI_REF}/PersonalizedImages/{{kind}}/{{name}}");
    vec![
        Source::new("github", "GitHub", raw.clone()),
        Source::new("gh-proxy", "gh-proxy.com", format!("https://gh-proxy.com/{raw}")),
        Source::new("ghproxy-net", "ghproxy.net", format!("https://ghproxy.net/{raw}")),
        Source::new("ghfast", "ghfast.top", format!("https://ghfast.top/{raw}")),
        Source::new("jsd-fastly", "jsDelivr (Fastly)", jsd("fastly.jsdelivr.net")),
        Source::new("jsd-testingcf", "jsDelivr (Cloudflare)", jsd("testingcf.jsdelivr.net")),
        Source::new("jsd-gcore", "jsDelivr (Gcore)", jsd("gcore.jsdelivr.net")),
        Source::new("jsd-cdn", "jsDelivr", jsd("cdn.jsdelivr.net")),
    ]
}

/// 随包资源目录（离线版把 `ddi/`、`driver/`、`usbmuxd/` 放在这里）：
/// `CAMPUSRUN_RESOURCE_DIR`；可执行文件旁边（Windows 离线版 zip）；`../Resources`（macOS .app）；
/// `../share/campusrun` 与 `$APPDIR/usr/share/campusrun`（Linux AppImage）。
pub fn resource_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("CAMPUSRUN_RESOURCE_DIR") {
        v.push(PathBuf::from(p));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        v.push(dir.join("resources"));
        v.push(dir.clone());
        v.push(dir.join("..").join("Resources"));
        v.push(dir.join("..").join("share").join("campusrun"));
    }
    if let Some(a) = std::env::var_os("APPDIR") {
        v.push(PathBuf::from(a).join("usr").join("share").join("campusrun"));
    }
    v
}

/// 在随包资源目录里找一个相对路径。
pub fn find_resource(rel: &str) -> Option<PathBuf> {
    resource_dirs().into_iter().map(|d| d.join(rel)).find(|p| p.exists())
}

/// 离线版自检：随包资源目录里 8 个镜像文件齐全且哈希正确。返回找到的目录。
pub fn check_bundled_ddi() -> Result<PathBuf, String> {
    let mut last = String::new();
    for d in resource_dirs() {
        let bad: Vec<String> = DDI_FILES
            .iter()
            .filter(|f| !std::fs::read(d.join("ddi").join(f.kind).join(f.name)).is_ok_and(|b| verify(&b, f.size, f.sha256)))
            .map(|f| format!("{}/{}", f.kind, f.name))
            .collect();
        if bad.is_empty() {
            return Ok(d);
        }
        if bad.len() < DDI_FILES.len() {
            last = format!("{}：缺少或校验失败 {}", d.display(), bad.join(", "));
        }
    }
    Err(if last.is_empty() { "没有找到随包的开发者镜像".into() } else { last })
}

// ------------------------------------------------------------------
// 校验与进度
// ------------------------------------------------------------------
pub fn sha256_hex(data: &[u8]) -> String {
    hex(ring::digest::digest(&ring::digest::SHA256, data).as_ref())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 内容与固定的大小、哈希一致。
pub fn verify(data: &[u8], size: u64, sha256: &str) -> bool {
    data.len() as u64 == size && sha256_hex(data).eq_ignore_ascii_case(sha256)
}

/// 下载进度（推给界面与命令行）。
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadProgress {
    /// 正在下载的文件（界面显示用）
    pub file: String,
    /// 当前来源的名字
    pub source: String,
    /// 这一批里已完成的字节（含之前已下好的文件）
    pub bytes: u64,
    /// 这一批的总字节
    pub total: u64,
    /// 字节/秒（最近几秒的平均）
    pub speed: f64,
    pub done: bool,
}

impl DownloadProgress {
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            return if self.done { 100.0 } else { 0.0 };
        }
        (self.bytes as f64 * 100.0 / self.total as f64).clamp(0.0, 100.0)
    }
}

/// 速度计：最近 `window` 内的平均速度；整批进度 = 之前完成的 + 当前文件已收到的。
pub struct Meter {
    pub total: u64,
    pub base: u64,
    window: Duration,
    samples: VecDeque<(Duration, u64)>,
}

impl Meter {
    pub fn new(total: u64) -> Meter {
        Meter { total, base: 0, window: Duration::from_secs(3), samples: VecDeque::new() }
    }
    /// 记一个样本（t = 从开始算起的时间，got = 整批已完成字节），返回速度（字节/秒）。
    pub fn sample(&mut self, t: Duration, got: u64) -> f64 {
        self.samples.push_back((t, got));
        while self.samples.len() > 2 && t.saturating_sub(self.samples[1].0) >= self.window {
            self.samples.pop_front();
        }
        let (t0, b0) = self.samples[0];
        let dt = t.saturating_sub(t0).as_secs_f64();
        if dt <= 0.0 {
            return 0.0;
        }
        got.saturating_sub(b0) as f64 / dt
    }
    /// 换源或换文件时清空速度样本（新连接的速度与旧的无关）。
    pub fn reset_speed(&mut self) {
        self.samples.clear();
    }
}

pub fn human_bytes(n: f64) -> String {
    if n >= 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else if n >= 1024.0 {
        format!("{:.0} KB", n / 1024.0)
    } else {
        format!("{n:.0} B")
    }
}

// ------------------------------------------------------------------
// 带校验、自动换源的下载
// ------------------------------------------------------------------
pub enum FetchEvent {
    Log(String),
    Progress(DownloadProgress),
}

/// 单次读取最多等多久（连不上的源由 net 的连接/握手超时尽快放弃）。
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(15);
/// 下载满这么久后平均速度仍低于 [`SLOW_BPS`]，且还有别的源可试，就换源。
const SLOW_AFTER: Duration = Duration::from_secs(20);
const SLOW_BPS: f64 = 16.0 * 1024.0;

/// 从 `sources` 依次尝试下载一个文件到 `dest`（先写 `.part`，校验通过再改名）。
/// 返回内容和成功的源在 `sources` 里的下标。
#[allow(clippy::too_many_arguments)]
pub async fn fetch_one(
    sources: &[Source],
    kind: &str,
    name: &str,
    dest: &Path,
    size: u64,
    sha256: &str,
    meter: &mut Meter,
    started: Instant,
    report: &(dyn Fn(FetchEvent) + Sync),
) -> Result<(Vec<u8>, usize), String> {
    let part = dest.with_file_name(format!("{}.part", dest.file_name().and_then(|n| n.to_str()).unwrap_or("download")));
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("无法创建缓存目录：{e}"))?;
    }
    let mut errors: Vec<String> = Vec::new();
    for (i, src) in sources.iter().enumerate() {
        if i > 0 {
            report(FetchEvent::Log(format!("改用镜像源 {}", src.name)));
        }
        let url = src.url_for(kind, name);
        let _ = std::fs::remove_file(&part);
        let mut file = match std::fs::File::create(&part) {
            Ok(f) => f,
            Err(e) => return Err(format!("无法写入缓存：{e}")),
        };
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        let mut got: u64 = 0;
        let mut last_emit: Option<Instant> = None;
        let attempt_start = Instant::now();
        let has_next = i + 1 < sources.len();
        if i > 0 {
            // 换了源：旧连接的速度不再有参考价值
            meter.reset_speed();
        }
        let base = meter.base;
        let total = meter.total;
        let r = {
            let mut on_start = |_len: Option<u64>| {};
            let mut on_data = |d: &[u8]| -> Result<(), String> {
                if got + d.len() as u64 > size {
                    return Err("文件比预期大".into());
                }
                file.write_all(d).map_err(|e| format!("写入失败：{e}"))?;
                ctx.update(d);
                got += d.len() as u64;
                let now = Instant::now();
                if last_emit.is_none_or(|t| now - t >= Duration::from_millis(200)) {
                    last_emit = Some(now);
                    let speed = meter.sample(now - started, base + got);
                    report(FetchEvent::Progress(DownloadProgress {
                        file: name.to_string(),
                        source: src.name.clone(),
                        bytes: base + got,
                        total,
                        speed,
                        done: false,
                    }));
                }
                let el = now - attempt_start;
                if has_next && el >= SLOW_AFTER && (got as f64) / el.as_secs_f64() < SLOW_BPS {
                    return Err("速度过慢".into());
                }
                Ok(())
            };
            net::download(&url, &[("User-Agent", crate::osm::USER_AGENT)], IDLE_TIMEOUT, &|_| true, &mut on_start, &mut on_data).await
        };
        let flushed = file.flush().and_then(|_| file.sync_all());
        drop(file);
        let digest = hex(ctx.finish().as_ref());
        let err = match (r, flushed) {
            (Err(e), _) => e,
            (Ok(_), Err(e)) => format!("写入失败：{e}"),
            (Ok(_), Ok(())) if got != size => format!("大小不符（{got}/{size} 字节）"),
            (Ok(_), Ok(())) if !digest.eq_ignore_ascii_case(sha256) => "校验失败（SHA-256 不符）".to_string(),
            (Ok(_), Ok(())) => {
                let data = std::fs::read(&part).map_err(|e| e.to_string())?;
                // 再核对一次落盘内容，防止写入过程出错
                if !verify(&data, size, sha256) {
                    let _ = std::fs::remove_file(&part);
                    errors.push(format!("{}：落盘内容校验失败", src.name));
                    continue;
                }
                std::fs::rename(&part, dest).map_err(|e| format!("无法保存：{e}"))?;
                meter.base += size;
                return Ok((data, i));
            }
        };
        let _ = std::fs::remove_file(&part);
        report(FetchEvent::Log(format!("镜像源 {} 不可用：{err}", src.name)));
        errors.push(format!("{}：{err}", src.name));
    }
    errors.truncate(3);
    Err(format!("所有镜像源都不可用（{}）", errors.join("；")))
}

/// 取一组开发者镜像文件（顺序与 `names` 相同）：随包资源 → 缓存 → 网络。
/// `cache` 为缓存目录（`<数据目录>/ddi/<版本>/<类型>`），`sources` 为已排好序的网络源。
/// 成功从某个网络源下载后记下它，下次优先使用。
pub async fn fetch_ddi(
    kind: &str,
    names: &[&str],
    bundled: &[PathBuf],
    cache: &Path,
    sources: &[Source],
    remember_good: &(dyn Fn(&str) + Sync),
    report: &(dyn Fn(FetchEvent) + Sync),
) -> Result<Vec<Vec<u8>>, String> {
    let mut out: Vec<Option<Vec<u8>>> = vec![None; names.len()];
    let mut missing: Vec<(usize, &'static DdiFile)> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let f = ddi_file(kind, n).ok_or_else(|| format!("未知的镜像文件：{kind}/{n}"))?;
        // 随包附带（离线版）：只读，不符就跳过
        let from_bundle = bundled
            .iter()
            .map(|d| d.join("ddi").join(kind).join(n))
            .find_map(|p| std::fs::read(&p).ok().filter(|b| verify(b, f.size, f.sha256)));
        if let Some(b) = from_bundle {
            out[i] = Some(b);
            continue;
        }
        let p = cache.join(n);
        match std::fs::read(&p) {
            Ok(b) if verify(&b, f.size, f.sha256) => out[i] = Some(b),
            Ok(_) => {
                report(FetchEvent::Log(format!("缓存的 {n} 校验不符，已删除并重新下载")));
                let _ = std::fs::remove_file(&p);
                missing.push((i, f));
            }
            Err(_) => missing.push((i, f)),
        }
    }
    if !missing.is_empty() {
        let total: u64 = missing.iter().map(|(_, f)| f.size).sum();
        let first = sources.first().map(|s| s.name.as_str()).unwrap_or("");
        report(FetchEvent::Log(format!("正在下载开发者镜像（首次使用，{}），来源：{first}", human_bytes(total as f64))));
        let mut meter = Meter::new(total);
        let started = Instant::now();
        // 某个源成功后，后面的文件从它开始试
        let mut order: Vec<Source> = sources.to_vec();
        for (i, f) in missing {
            let (data, k) = fetch_one(&order, kind, f.name, &cache.join(f.name), f.size, f.sha256, &mut meter, started, report).await?;
            if k > 0 {
                let s = order.remove(k);
                order.insert(0, s);
            }
            remember_good(&order[0].id);
            out[i] = Some(data);
        }
        report(FetchEvent::Progress(DownloadProgress {
            file: String::new(),
            source: order.first().map(|s| s.name.clone()).unwrap_or_default(),
            bytes: total,
            total,
            speed: 0.0,
            done: true,
        }));
        report(FetchEvent::Log(format!("开发者镜像已下载并校验（来源：{}）", order.first().map(|s| s.name.as_str()).unwrap_or(""))));
    }
    Ok(out.into_iter().map(|b| b.unwrap_or_default()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("campusrun-src-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ordering_puts_last_good_first() {
        let s = ddi_sources();
        let ids = |v: &[Source]| v.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&ordered_with(&s, |x| &x.id, None)), ids(&s));
        let o = ordered_with(&s, |x| &x.id, Some("jsd-gcore"));
        assert_eq!(o[0].id, "jsd-gcore");
        assert_eq!(o.len(), s.len());
        // 其余保持原顺序
        let rest: Vec<String> = ids(&s).into_iter().filter(|x| x != "jsd-gcore").collect();
        assert_eq!(ids(&o[1..]), rest);
        // 记录的源已不在列表里：保持默认
        assert_eq!(ids(&ordered_with(&s, |x| &x.id, Some("gone"))), ids(&s));
        assert_eq!(s[0].id, "github");
        assert!(s[0].url_for("K", "N").ends_with("/ddi-27C47/PersonalizedImages/K/N"));
        assert!(s[4].url_for("K", "N").starts_with("https://fastly.jsdelivr.net/gh/doronz88/DeveloperDiskImage@ddi-27C47/"));
    }

    #[test]
    fn packaging_manifest_matches_pinned_table() {
        // CI 打离线版用的清单与程序内置的固定哈希必须一致
        let text = include_str!("../../../packaging/offline/ddi.sha256");
        let rows: Vec<(String, String)> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let (h, p) = l.split_once("  ").unwrap();
                (h.trim().to_string(), p.trim().to_string())
            })
            .collect();
        assert_eq!(rows.len(), DDI_FILES.len());
        for f in &DDI_FILES {
            let path = format!("{}/{}", f.kind, f.name);
            assert!(rows.iter().any(|(h, p)| *p == path && h == f.sha256), "{path}");
        }
    }

    #[test]
    fn remember_roundtrip() {
        let d = tmpdir("state");
        let p = d.join("sources.json");
        assert_eq!(last_good_in(&p, "ddi"), None);
        remember_in(&p, "ddi", "ghfast");
        remember_in(&p, "geocode", "photon");
        assert_eq!(last_good_in(&p, "ddi").as_deref(), Some("ghfast"));
        assert_eq!(last_good_in(&p, "geocode").as_deref(), Some("photon"));
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(last_good_in(&p, "ddi"), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hashes_and_progress_math() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(verify(b"abc", 3, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"));
        assert!(!verify(b"abd", 3, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert!(!verify(b"abc", 4, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        // 固定表：8 个文件，哈希都是 64 位十六进制
        assert_eq!(DDI_FILES.len(), 8);
        assert!(DDI_FILES.iter().all(|f| f.sha256.len() == 64 && f.size > 0));
        let total: u64 = DDI_FILES.iter().filter(|f| f.kind == "Xcode_iOS_DDI_Personalized").map(|f| f.size).sum();
        assert_eq!(total, 20_335_439);

        let p = DownloadProgress { file: "a".into(), source: "s".into(), bytes: 25, total: 200, speed: 0.0, done: false };
        assert!((p.percent() - 12.5).abs() < 1e-9);
        let p = DownloadProgress { bytes: 300, ..p };
        assert_eq!(p.percent(), 100.0);
        let p = DownloadProgress { total: 0, done: true, ..p };
        assert_eq!(p.percent(), 100.0);

        let mut m = Meter::new(10_000);
        assert_eq!(m.sample(Duration::from_secs(0), 0), 0.0);
        assert!((m.sample(Duration::from_secs(1), 1000) - 1000.0).abs() < 1e-6);
        assert!((m.sample(Duration::from_secs(2), 3000) - 1500.0).abs() < 1e-6);
        // 超过 3 秒窗口的旧样本被丢掉：只看最近的速度
        m.sample(Duration::from_secs(5), 3000);
        let v = m.sample(Duration::from_secs(6), 3000);
        assert!(v < 1000.0, "{v}");
        m.reset_speed();
        assert_eq!(m.sample(Duration::from_secs(7), 4000), 0.0);
        assert_eq!(human_bytes(19_532_800.0), "18.6 MB");
    }

    /// 本地 HTTP 服务：按路径返回内容；`/bad/...` 返回错误内容，`/404/...` 返回 404。
    async fn serve(good: Vec<u8>) -> (u16, std::sync::Arc<Mutex<Vec<String>>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(Mutex::new(Vec::new()));
        let h = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { break };
                let good = good.clone();
                let h = h.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let mut req = Vec::new();
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        req.extend_from_slice(&buf[..n]);
                    }
                    let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    h.lock().unwrap().push(path.clone());
                    let (status, body) = if path.starts_with("/bad/") {
                        ("200 OK", vec![b'x'; good.len()])
                    } else if path.starts_with("/404/") {
                        ("404 Not Found", b"nope".to_vec())
                    } else {
                        ("200 OK", good.clone())
                    };
                    let head = format!("HTTP/1.0 {status}\r\nContent-Length: {}\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(&body).await;
                    let _ = s.shutdown().await;
                });
            }
        });
        (port, hits)
    }

    #[tokio::test]
    async fn hash_mismatch_is_rejected_and_next_source_used() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let sha = sha256_hex(&data);
        let (port, hits) = serve(data.clone()).await;
        let base = format!("http://127.0.0.1:{port}");
        let sources = vec![
            Source::new("bad", "坏镜像", format!("{base}/bad/{{kind}}/{{name}}")),
            Source::new("missing", "缺文件", format!("{base}/404/{{kind}}/{{name}}")),
            Source::new("good", "好镜像", format!("{base}/ok/{{kind}}/{{name}}")),
        ];
        let d = tmpdir("fetch");
        let dest = d.join("f.bin");
        let logs = Mutex::new(Vec::<String>::new());
        let prog = Mutex::new(Vec::<DownloadProgress>::new());
        let report = |e: FetchEvent| match e {
            FetchEvent::Log(t) => logs.lock().unwrap().push(t),
            FetchEvent::Progress(p) => prog.lock().unwrap().push(p),
        };
        let mut meter = Meter::new(data.len() as u64);
        let (got, idx) =
            fetch_one(&sources, "K", "f.bin", &dest, data.len() as u64, &sha, &mut meter, Instant::now(), &report).await.unwrap();
        assert_eq!(idx, 2);
        assert_eq!(got, data);
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert!(!d.join("f.bin.part").exists());
        assert_eq!(meter.base, data.len() as u64);
        let logs = logs.lock().unwrap().join("\n");
        assert!(logs.contains("坏镜像 不可用：校验失败"), "{logs}");
        assert!(logs.contains("缺文件 不可用：HTTP Error 404"), "{logs}");
        assert!(logs.contains("改用镜像源 好镜像"), "{logs}");
        assert!(prog.lock().unwrap().iter().all(|p| p.bytes <= p.total));
        assert_eq!(hits.lock().unwrap().len(), 3);

        // 全部失败：报错，不留 .part
        let dest2 = d.join("g.bin");
        let mut meter = Meter::new(data.len() as u64);
        let r = fetch_one(&sources[..2], "K", "g.bin", &dest2, data.len() as u64, &sha, &mut meter, Instant::now(), &report).await;
        assert!(r.unwrap_err().contains("所有镜像源都不可用"));
        assert!(!dest2.exists() && !d.join("g.bin.part").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn ddi_prefers_bundle_then_cache_and_rejects_bad_cache() {
        let kind = "Xcode_iOS_DDI_Personalized";
        let local = PathBuf::from("/workspace/tools/ddi").join(kind);
        let d = tmpdir("ddi");
        let cache = d.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        // 缓存里放一个坏的 trustcache：应被删除，并因没有可用源而报错
        std::fs::write(cache.join("Image.dmg.trustcache"), b"broken").unwrap();
        let none: Vec<Source> = vec![Source::new("x", "不可达", "http://127.0.0.1:9/{kind}/{name}")];
        let logs = Mutex::new(Vec::<String>::new());
        let report = |e: FetchEvent| {
            if let FetchEvent::Log(t) = e {
                logs.lock().unwrap().push(t)
            }
        };
        let r = fetch_ddi(kind, &["Image.dmg.trustcache"], &[], &cache, &none, &|_| {}, &report).await;
        assert!(r.is_err());
        assert!(!cache.join("Image.dmg.trustcache").exists());
        assert!(logs.lock().unwrap().iter().any(|l| l.contains("校验不符")));
        if local.exists() {
            // 随包目录（布局 ddi/<类型>/<文件>）里有正确文件：直接用，不碰网络
            let bundle = d.join("bundle");
            std::fs::create_dir_all(bundle.join("ddi").join(kind)).unwrap();
            std::fs::copy(local.join("Image.dmg.trustcache"), bundle.join("ddi").join(kind).join("Image.dmg.trustcache")).unwrap();
            let r = fetch_ddi(kind, &["Image.dmg.trustcache"], &[bundle], &cache, &none, &|_| {}, &report).await.unwrap();
            assert_eq!(r[0].len(), 1983);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
