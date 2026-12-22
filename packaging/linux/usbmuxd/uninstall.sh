#!/bin/sh
# 卸载 CampusRun 安装的 usbmuxd：sudo sh /opt/campusrun/usbmuxd/uninstall.sh
set -u
if command -v systemctl >/dev/null 2>&1; then
  systemctl disable --now campusrun-usbmuxd.service 2>/dev/null
  rm -f /etc/systemd/system/campusrun-usbmuxd.service
  systemctl daemon-reload 2>/dev/null
fi
rm -f /etc/udev/rules.d/39-campusrun-usbmuxd.rules
udevadm control --reload-rules 2>/dev/null
rm -rf /opt/campusrun/usbmuxd
rmdir /opt/campusrun 2>/dev/null
echo "已卸载"
