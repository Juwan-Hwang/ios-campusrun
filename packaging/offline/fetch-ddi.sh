#!/usr/bin/env bash
# 下载开发者磁盘镜像到 <输出目录>/ddi/<类型>/<文件>，逐个核对 ddi.sha256 里固定的 SHA-256（离线版打包用）。
set -euo pipefail
OUT=${1:?用法: fetch-ddi.sh <输出目录>}
BASE="https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/ddi-27C47/PersonalizedImages"
HERE=$(cd "$(dirname "$0")" && pwd)
sha() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
n=0
while read -r want path; do
  want=${want%$'\r'}; path=${path%$'\r'}
  [ -z "$want" ] && continue
  dest="$OUT/ddi/$path"
  mkdir -p "$(dirname "$dest")"
  curl -fsSL --retry 3 --retry-delay 5 -o "$dest" "$BASE/$path"
  got=$(sha "$dest")
  if [ "$got" != "$want" ]; then
    echo "SHA-256 不符：$path（$got）" >&2
    exit 1
  fi
  echo "OK $path"
  n=$((n + 1))
done < "$HERE/ddi.sha256"
[ "$n" = 8 ] || { echo "应有 8 个文件，实际 $n" >&2; exit 1; }
