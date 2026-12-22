//! 把「贡献新场地」issue 转成 community/tracks.json 的新条目（CI 机器人调用）。
//!
//! 用法：issue-to-track <issue_body_file> <issue_number> <author>
//! （CI 里：cargo run --release -p issue-to-track -- <issue_body_file> <issue_number> <author>）
//! 成功时改写 community/tracks.json 并把 PR 标题写到 stdout；失败时把原因写到 stdout 并以 1 退出。
//!
//! 分享码（CR2:）的解码直接用核心库 `campusrun_core::tracks::from_share_code`，与程序完全一致。
//! 环境变量 `COMMUNITY_TRACKS_JSON` 可以指定别的数据文件（测试用）。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use campusrun_core::geo::Enu;
use campusrun_core::tracks::{self, Geometry};
use pinyin::ToPinyin;
use serde_json::{json, Value};

fn default_json_path() -> PathBuf {
    if let Some(p) = std::env::var_os("COMMUNITY_TRACKS_JSON") {
        return PathBuf::from(p);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../community/tracks.json")
}

/// issue 表单里「### 标题」下面的内容；没填（_No response_）时为空。
fn section(body: &str, title: &str) -> String {
    let re = regex::Regex::new(&format!(r"(?s)###\s*{}\s*\n+(.*?)(?:\n###\s|\z)", regex::escape(title))).unwrap();
    let Some(c) = re.captures(body) else { return String::new() };
    let v = c[1].trim().trim_matches('`');
    let v = v.replacen("text\n", "", 1);
    let v = v.trim();
    if v == "_No response_" || v == "None" {
        String::new()
    } else {
        v.to_string()
    }
}

/// 多音字：pinyin 库只给每个字的第一个读音，pypinyin 还会按词组判断。
/// 这里补上地名、校名里常见的词组和读音，与 pypinyin 的结果对齐（community/tracks.json 已全部核对）。
const PHRASES: &[(&str, &[&str])] = &[
    ("重庆", &["chong", "qing"]),
    ("厦门", &["xia", "men"]),
    ("蚌埠", &["beng", "bu"]),
    ("六安", &["lu", "an"]),
    ("番禺", &["pan", "yu"]),
    ("莘庄", &["xin", "zhuang"]),
    ("银行", &["yin", "hang"]),
    ("朝阳", &["chao", "yang"]),
    // pypinyin 把「校本」当作词（jiao ben）；照搬它，现有数据的排序才不会变
    ("校本", &["jiao", "ben"]),
];
const CHARS: &[(char, &str)] = &[('都', "du"), ('长', "chang"), ('佛', "fo"), ('厦', "sha"), ('重', "zhong"), ('行', "xing")];

/// 与 pypinyin.lazy_pinyin 相同的切分：每个汉字一个拼音（不带声调），连续的非汉字合成一段。
fn lazy_pinyin(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut other = String::new();
    let mut rest = s;
    'outer: while let Some(ch) = rest.chars().next() {
        for (phrase, py) in PHRASES {
            if rest.starts_with(phrase) {
                if !other.is_empty() {
                    out.push(std::mem::take(&mut other));
                }
                out.extend(py.iter().map(|p| p.to_string()));
                rest = &rest[phrase.len()..];
                continue 'outer;
            }
        }
        rest = &rest[ch.len_utf8()..];
        let fixed = CHARS.iter().find(|(c, _)| *c == ch).map(|(_, p)| p.to_string());
        match fixed.or_else(|| ch.to_pinyin().map(|p| p.plain().to_string())) {
            Some(p) => {
                if !other.is_empty() {
                    out.push(std::mem::take(&mut other));
                }
                out.push(p);
            }
            None => other.push(ch),
        }
    }
    if !other.is_empty() {
        out.push(other);
    }
    out
}

/// 搜索关键字（全拼、首字母、校区全拼）与索引字母。
fn keywords(name: &str, campus: &str) -> (String, String) {
    let py = lazy_pinyin(name);
    let full: String = py.concat();
    let initials: String = py.iter().filter_map(|w| w.chars().next()).collect();
    let mut kw = vec![full.clone(), initials];
    if !campus.is_empty() {
        kw.push(lazy_pinyin(campus.split(" · ").next().unwrap_or("")).concat());
    }
    let kw = kw.into_iter().filter(|k| !k.is_empty()).collect::<Vec<_>>().join(" ");
    let letter = full.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    (kw, letter)
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

fn round_to(x: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (x * k).round() / k
}

/// 与 Python `json.dumps(data, ensure_ascii=False, indent=1)` 相同的排版。
fn dump(data: &Value) -> String {
    use serde::Serialize;
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    data.serialize(&mut ser).unwrap();
    String::from_utf8(buf).unwrap()
}

/// 处理一个 issue：成功返回 PR 标题（并已改写数据文件），失败返回给贡献者看的原因。
fn run(body: &str, number: &str, author: &str, json_path: &Path) -> Result<String, String> {
    let t = tracks::from_share_code(&section(body, "场地分享码"))
        .map_err(|_| "没有找到有效的场地分享码（CR2: 开头）。请在 CampusRun 里点「贡献到社区」重新生成。".to_string())?;
    let school = Some(section(body, "学校")).filter(|s| !s.is_empty()).unwrap_or_else(|| t.name.clone());
    let campus = Some(section(body, "校区 / 操场")).filter(|s| !s.is_empty()).unwrap_or_else(|| t.campus.clone());
    let g: &Geometry = &t.geometry;
    let lap = tracks::lap_length(g, 1);
    let [lat, lon] = g.center;
    let mut problems = Vec::new();
    if !(150.0..=520.0).contains(&lap) {
        problems.push(format!("一圈 {lap:.0} 米，超出常见操场范围（150–520 米）"));
    }
    if !((3.0..=54.0).contains(&lat) && (73.0..=136.0).contains(&lon)) {
        problems.push("位置不在中国境内".to_string());
    }
    if !(5.0..=60.0).contains(&g.radius) {
        problems.push(format!("弯道半径 {:.1} 米不合理", g.radius));
    }
    let text = std::fs::read_to_string(json_path).map_err(|e| format!("读不到 {}：{e}", json_path.display()))?;
    let mut data: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("tracks.json 格式错误：{e}"))?;
    let enu = Enu::new(lat, lon);
    for old in &data {
        let c = &old["geometry"]["center"];
        let (Some(olat), Some(olon)) = (c[0].as_f64(), c[1].as_f64()) else { continue };
        let (x, y) = enu.to_xy(olat, olon);
        let d = x.hypot(y);
        if d < 25.0 {
            problems.push(format!(
                "与已有场地「{} {}」几乎重合（相距 {d:.0} 米）",
                old["name"].as_str().unwrap_or(""),
                old["campus"].as_str().unwrap_or("")
            ));
        }
    }
    if !problems.is_empty() {
        let lines: Vec<String> = problems.iter().map(|p| format!("- {p}")).collect();
        return Err(format!("数据检查没通过：\n{}", lines.join("\n")));
    }
    let (kw, letter) = keywords(&school, &campus);
    let id = format!("c{:08x}", crc32(format!("{school}|{campus}|{number}").as_bytes()));
    data.push(json!({
        "id": id,
        "name": school,
        "campus": campus,
        "geometry": {
            "type": "stadium",
            "center": [round_to(lat, 7), round_to(lon, 7)],
            "heading": round_to(g.heading.rem_euclid(360.0), 1),
            "straight": round_to(g.straight, 2),
            "radius": round_to(g.radius, 2),
        },
        "keywords": kw,
        "letter": letter,
        "contributor": author,
    }));
    let key = |v: &Value| {
        (
            lazy_pinyin(v["name"].as_str().unwrap_or("")).concat(),
            lazy_pinyin(v["campus"].as_str().unwrap_or("")).concat(),
        )
    };
    data.sort_by_cached_key(key);
    std::fs::write(json_path, dump(&Value::Array(data))).map_err(|e| format!("写不进 {}：{e}", json_path.display()))?;
    let campus_part = if campus.is_empty() { String::new() } else { format!(" {campus}") };
    Ok(format!("新增场地：{school}{campus_part}（一圈 {lap:.0} 米）"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        println!("用法：issue-to-track <issue_body_file> <issue_number> <author>");
        return ExitCode::from(1);
    }
    let body = match std::fs::read_to_string(&args[1]) {
        Ok(b) => b,
        Err(e) => {
            println!("读不到 issue 内容 {}：{e}", args[1]);
            return ExitCode::from(1);
        }
    };
    match run(&body, &args[2], &args[3], &default_json_path()) {
        Ok(title) => {
            println!("{title}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!("{why}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 与 crates/campusrun-core/src/tracks.rs 单元测试共用的固定向量
    const CODE: &str = "CR2:AD1vEoAHpD24C_cgYA7mtYvor5XlpKflraYA5Lic5qCh5Yy6xbc";

    fn body(code: &str) -> String {
        format!("### 学校\n\n测试大学\n\n### 校区 / 操场\n\n东校区\n\n### 场地分享码\n\n```text\n{code}\n```\n")
    }

    fn tempfile(tag: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("issue-to-track-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tracks.json");
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn decode_fixed_vector() {
        let t = tracks::from_share_code(&format!("看看 {CODE} 谢谢")).unwrap();
        assert_eq!((t.name.as_str(), t.campus.as_str()), ("测试大学", "东校区"));
        let g = t.geometry;
        assert_eq!(g.center, [30.928, 103.416]);
        assert_eq!((g.heading, g.straight, g.radius), (30.0, 84.39, 36.8));
    }

    #[test]
    fn rejects_corrupted() {
        let b = CODE.as_bytes();
        let k = b.len() - 3;
        let mut bad = b.to_vec();
        bad[k] = if b[k] == b'A' { b'B' } else { b'A' };
        let bad = String::from_utf8(bad).unwrap();
        assert!(tracks::from_share_code(&bad).is_err());
        let p = tempfile("corrupt", "[]");
        let err = run(&body(&bad), "7", "me", &p).unwrap_err();
        assert!(err.contains("没有找到有效的场地分享码"), "{err}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "[]");
    }

    #[test]
    fn issue_body_end_to_end() {
        let p = tempfile("e2e", "[]");
        let title = run(&body(CODE), "7", "me", &p).unwrap();
        assert_eq!(title, "新增场地：测试大学 东校区（一圈 400 米）");
        let data: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(data.len(), 1);
        let e = &data[0];
        assert_eq!(e["name"], "测试大学");
        assert_eq!(e["campus"], "东校区");
        assert_eq!(e["contributor"], "me");
        assert_eq!(e["geometry"]["straight"], 84.39);
        assert_eq!(e["geometry"]["center"], json!([30.928, 103.416]));
        assert_eq!(e["keywords"], "ceshidaxue csdx dongxiaoqu");
        assert_eq!(e["letter"], "C");
        assert_eq!(e["id"], format!("c{:08x}", crc32("测试大学|东校区|7".as_bytes())));
        // 同一位置再提交一次：判为重合，文件不变
        let before = std::fs::read_to_string(&p).unwrap();
        let err = run(&body(CODE), "8", "you", &p).unwrap_err();
        assert!(err.contains("几乎重合"), "{err}");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), before);
    }

    #[test]
    fn section_handles_empty_and_missing() {
        let b = "### 学校\n\n_No response_\n\n### 校区 / 操场\n\nA · B\n";
        assert_eq!(section(b, "学校"), "");
        assert_eq!(section(b, "校区 / 操场"), "A · B");
        assert_eq!(section(b, "场地分享码"), "");
    }

    #[test]
    fn pinyin_like_pypinyin() {
        assert_eq!(lazy_pinyin("北京大学"), ["bei", "jing", "da", "xue"]);
        assert_eq!(lazy_pinyin("A区操场"), ["A", "qu", "cao", "chang"]);
        assert_eq!(lazy_pinyin("重庆大学"), ["chong", "qing", "da", "xue"]);
        assert_eq!(lazy_pinyin("厦门大学"), ["xia", "men", "da", "xue"]);
        assert_eq!(lazy_pinyin("成都长安千佛山"), ["cheng", "du", "chang", "an", "qian", "fo", "shan"]);
        assert_eq!(keywords("北京大学", "昌平校区 · 田径场"), ("beijingdaxue bjdx changpingxiaoqu".into(), "B".into()));
    }

    #[test]
    fn crc32_matches_zlib() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn dump_matches_python_indent1() {
        let v = json!([{"a": 1.0, "b": [1, 2], "c": "中"}]);
        assert_eq!(dump(&v), "[\n {\n  \"a\": 1.0,\n  \"b\": [\n   1,\n   2\n  ],\n  \"c\": \"中\"\n }\n]");
    }
}
