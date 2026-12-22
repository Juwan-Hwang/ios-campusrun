#!/bin/sh
# CampusRun 离线版：安装随包附带的 usbmuxd（由程序通过 pkexec 以 root 运行）。
# 安装到 /opt/campusrun/usbmuxd，systemd 服务 campusrun-usbmuxd.service，udev 规则 39-campusrun-usbmuxd.rules。
# 卸载：sudo sh /opt/campusrun/usbmuxd/uninstall.sh
set -eu
SRC=$(cd "$(dirname "$0")" && pwd)
PREFIX=/opt/campusrun/usbmuxd

if [ "$(id -u)" != "0" ]; then
  echo "需要以 root 运行" >&2
  exit 1
fi

mkdir -p "$PREFIX/lib"
cp -f "$SRC/usbmuxd" "$PREFIX/usbmuxd"
chmod 755 "$PREFIX/usbmuxd"
cp -a "$SRC/lib/." "$PREFIX/lib/"
for f in NOTICE uninstall.sh; do
  [ -f "$SRC/$f" ] && cp -f "$SRC/$f" "$PREFIX/$f"
done
[ -d "$SRC/licenses" ] && { rm -rf "$PREFIX/licenses"; cp -a "$SRC/licenses" "$PREFIX/licenses"; }
chmod 755 "$PREFIX/uninstall.sh" 2>/dev/null || true

if [ -d /etc/udev/rules.d ]; then
  cp -f "$SRC/39-campusrun-usbmuxd.rules" /etc/udev/rules.d/39-campusrun-usbmuxd.rules
  udevadm control --reload-rules 2>/dev/null || true
fi

if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  cp -f "$SRC/campusrun-usbmuxd.service" /etc/systemd/system/campusrun-usbmuxd.service
  systemctl daemon-reload
  systemctl enable campusrun-usbmuxd.service
  systemctl restart campusrun-usbmuxd.service
else
  # 没有 systemd：直接启动（后台运行），开机不会自动启动
  LD_LIBRARY_PATH="$PREFIX/lib" "$PREFIX/usbmuxd"
  echo "已启动 usbmuxd（没有 systemd，开机后需重新启动）"
fi

udevadm trigger --subsystem-match=usb --attr-match=idVendor=05ac --action=add 2>/dev/null || true
echo "usbmuxd 已安装到 $PREFIX"
