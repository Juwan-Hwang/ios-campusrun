# -*- coding: utf-8 -*-
"""把「贡献新场地」issue 转成 community/tracks.json 的新条目（CI 机器人调用，只依赖 pypinyin）。

用法：python tools/issue_to_track.py <issue_body_file> <issue_number> <author>
成功时改写 community/tracks.json 并把 PR 标题写到 stdout；失败时打印原因并以 1 退出。

分享码格式（与 crates/campusrun-core/src/tracks.rs 一致）：
"CR2:" + base64url（无填充）的二进制：lat i32（1e-7°）、lon i32、heading u16（0.01°）、
straight u16（cm）、radius u16（cm）、name \\0 campus [\\0 region]（UTF-8）、Fletcher-16 校验 2 字节。
"""
import base64
import json
import math
import re
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
COMMUNITY = ROOT / "community" / "tracks.json"
LANE_WIDTH = 1.22


def fletcher16(data):
    a = b = 0
    for x in data:
        a = (a + x) % 255
        b = (b + a) % 255
    return bytes([a, b])


def from_share_code(text):
    m = re.search(r"CR2:([A-Za-z0-9_\-]+)", text or "")
    if not m:
        raise ValueError("no code")
    s = m.group(1)
    buf = base64.urlsafe_b64decode(s + "=" * (-len(s) % 4))
    if len(buf) < 17 or fletcher16(buf[:-2]) != buf[-2:]:
        raise ValueError("bad checksum")
    data = buf[:-2]
    lat, lon, heading, straight, radius = struct.unpack("<iiHHH", data[:14])
    parts = data[14:].decode("utf-8").split("\0")
    parts += [""] * (3 - len(parts))
    return {"name": parts[0] or "未命名场地", "campus": parts[1], "region": parts[2],
            "geometry": {"type": "stadium", "center": [lat / 1e7, lon / 1e7], "heading": heading / 100,
                         "straight": straight / 100, "radius": radius / 100}}


def lap_length(g):
    return 2 * g["straight"] + 2 * math.pi * g["radius"]


def local_xy(lat0, lon0, lat, lon):
    """与程序相同的局部切平面（WGS-84 曲率半径），单位米。"""
    f = 1 / 298.257223563
    e2 = f * (2 - f)
    s, c = math.sin(math.radians(lat0)), math.cos(math.radians(lat0))
    w = math.sqrt(1 - e2 * s * s)
    my = 6378137 * (1 - e2) / w ** 3 * math.pi / 180
    mx = 6378137 / w * c * math.pi / 180
    return (lon - lon0) * mx, (lat - lat0) * my


def section(body, title):
    m = re.search(r"###\s*" + re.escape(title) + r"\s*\n+(.*?)(?=\n###\s|\Z)", body, re.S)
    if not m:
        return ""
    v = m.group(1).strip().strip("`").replace("text\n", "", 1).strip()
    return "" if v in ("_No response_", "None") else v


def keywords(name, campus):
    try:
        from pypinyin import lazy_pinyin
    except Exception:
        return "", ""
    py = lazy_pinyin(name)
    kw = ["".join(py), "".join(w[0] for w in py)]
    if campus:
        kw.append("".join(lazy_pinyin(campus.split(" · ")[0])))
    return " ".join(k for k in kw if k), "".join(py)[0].upper()


def main():
    body = Path(sys.argv[1]).read_text("utf-8")
    number, author = sys.argv[2], sys.argv[3]
    try:
        t = from_share_code(section(body, "场地分享码"))
    except Exception:
        print("没有找到有效的场地分享码（CR2: 开头）。请在 CampusRun 里点「贡献到社区」重新生成。")
        return 1
    school = section(body, "学校") or t["name"]
    campus = section(body, "校区 / 操场") or t.get("campus", "")
    g = t["geometry"]
    lap = lap_length(g)
    lat, lon = g["center"]
    problems = []
    if not (150 <= lap <= 520):
        problems.append(f"一圈 {lap:.0f} 米，超出常见操场范围（150–520 米）")
    if not (3 <= lat <= 54 and 73 <= lon <= 136):
        problems.append("位置不在中国境内")
    if not (5 <= g["radius"] <= 60):
        problems.append(f"弯道半径 {g['radius']:.1f} 米不合理")
    data = json.loads(COMMUNITY.read_text("utf-8"))
    for old in data:
        d = math.hypot(*local_xy(lat, lon, *old["geometry"]["center"]))
        if d < 25:
            problems.append(f"与已有场地「{old['name']} {old.get('campus', '')}」几乎重合（相距 {d:.0f} 米）")
    if problems:
        print("数据检查没通过：\n" + "\n".join("- " + p for p in problems))
        return 1
    kw, letter = keywords(school, campus)
    entry = {"id": "c" + format(zlib.crc32(f"{school}|{campus}|{number}".encode()) & 0xFFFFFFFF, "08x"),
             "name": school, "campus": campus,
             "geometry": {"type": "stadium", "center": [round(lat, 7), round(lon, 7)],
                          "heading": round(g["heading"] % 360, 1), "straight": round(g["straight"], 2),
                          "radius": round(g["radius"], 2)},
             "keywords": kw, "letter": letter, "contributor": author}
    data.append(entry)
    try:
        from pypinyin import lazy_pinyin
        data.sort(key=lambda x: ("".join(lazy_pinyin(x["name"])), "".join(lazy_pinyin(x.get("campus", "")))))
    except Exception:
        pass
    COMMUNITY.write_text(json.dumps(data, ensure_ascii=False, indent=1), "utf-8")
    print(f"新增场地：{school}{(' ' + campus) if campus else ''}（一圈 {lap:.0f} 米）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
