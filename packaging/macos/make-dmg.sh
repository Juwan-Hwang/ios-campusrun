#!/usr/bin/env bash
# 打包标准拖拽安装 dmg：卷里只有 CampusRun.app 和指向 /Applications 的快捷方式。
# 用法：make-dmg.sh <CampusRun.app> <输出.dmg>
set -euo pipefail
APP="$1"
OUT="$2"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/CampusRun.app"
ln -s /Applications "$STAGE/Applications"
rm -f "$OUT"
for i in 1 2 3; do
  # GitHub 的 macOS 机器上 hdiutil 偶尔报「资源忙」，重试几次
  if hdiutil create -volname CampusRun -srcfolder "$STAGE" -fs HFS+ -format UDZO -imagekey zlib-level=9 -ov "$OUT"; then
    break
  fi
  [ "$i" = 3 ] && exit 1
  sleep 5
done
hdiutil verify "$OUT"
# 挂载检查：内容正确、签名有效
MNT=$(mktemp -d)
hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$OUT" >/dev/null
trap 'hdiutil detach "$MNT" >/dev/null 2>&1 || true; rm -rf "$STAGE"' EXIT
ls -la "$MNT"
[ -L "$MNT/Applications" ]
codesign --verify --deep --strict "$MNT/CampusRun.app"
hdiutil detach "$MNT" >/dev/null
ls -la "$OUT"
