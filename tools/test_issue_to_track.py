# -*- coding: utf-8 -*-
"""机器人解码分享码的测试：固定向量与 Rust 端（tracks.rs 单元测试）相同。"""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import issue_to_track as bot  # noqa: E402

CODE = "CR2:AD1vEoAHpD24C_cgYA7mtYvor5XlpKflraYA5Lic5qCh5Yy6xbc"


def test_decode_fixed_vector():
    t = bot.from_share_code("看看 " + CODE + " 谢谢")
    assert t["name"] == "测试大学" and t["campus"] == "东校区"
    g = t["geometry"]
    assert g["center"] == [30.928, 103.416]
    assert (g["heading"], g["straight"], g["radius"]) == (30.0, 84.39, 36.8)


def test_rejects_corrupted():
    bad = CODE[:-3] + ("A" if CODE[-3] != "A" else "B") + CODE[-2:]
    try:
        bot.from_share_code(bad)
    except Exception:
        return
    raise AssertionError("corrupted code accepted")


def test_issue_body_end_to_end(tmp_path=None):
    body = f"### 学校\n\n测试大学\n\n### 校区 / 操场\n\n东校区\n\n### 场地分享码\n\n```text\n{CODE}\n```\n"
    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        (root / "community").mkdir()
        (root / "tools").mkdir()
        (root / "community" / "tracks.json").write_text("[]", "utf-8")
        src = Path(__file__).resolve().parent / "issue_to_track.py"
        (root / "tools" / "issue_to_track.py").write_text(src.read_text("utf-8"), "utf-8")
        (root / "body.md").write_text(body, "utf-8")
        r = subprocess.run([sys.executable, str(root / "tools" / "issue_to_track.py"), str(root / "body.md"), "7", "me"],
                           capture_output=True, text=True, encoding="utf-8")
        assert r.returncode == 0, r.stdout + r.stderr
        data = json.loads((root / "community" / "tracks.json").read_text("utf-8"))
        assert data[0]["name"] == "测试大学" and data[0]["contributor"] == "me"
        assert data[0]["geometry"]["straight"] == 84.39


if __name__ == "__main__":
    test_decode_fixed_vector()
    test_rejects_corrupted()
    test_issue_body_end_to_end()
    print("OK")
