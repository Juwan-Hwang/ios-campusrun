<p align="center">
  <img src="packaging/icon.png" width="88" alt="CampusRun">
</p>

<h1 align="center">CampusRun</h1>

<p align="center">
  插上 iPhone，选好操场，出发。<br>
  适用于 Windows、macOS 和 Linux。
</p>

<p align="center">
  <a href="../../releases/latest"><b>下载</b></a> ·
  <a href="#开始使用">开始使用</a> ·
  <a href="#添加你的操场">添加操场</a> ·
  <a href="#常见问题">常见问题</a>
</p>

![主界面](docs/images/main.png)

> [!IMPORTANT]
> 本项目用于学习 iOS 开发者定位接口，以及测试依赖定位的应用。用它替代真实运动完成学校体育打卡，可能违反学校或应用的规定，后果由使用者自行承担。

## 亮点

- **即插即用**：插上 iPhone 自动连接并停在起点。无需越狱、无需 Xcode、无需管理员权限。
- **真实自然**：配速平滑起伏，轨迹贴合跑道。跑步中随时调整，跑完停在终点等你结束。
- **哪所学校都能用**：内置数十所学校的操场，搜校名、简称或拼音即可。
- **一键分享**：一行分享码，把操场发给同学。
- **国内网络友好**：自动选择最快的下载线路，网络不好可用离线版。
- **小巧省电**：安装包仅几 MB，运行时几乎不占资源。

## 开始使用

1. 从 [Releases](../../releases/latest) 下载对应系统的版本。网络较慢时，选文件名带 **Offline** 的离线版（Windows 离线版是压缩包，解压后打开 `CampusRun.exe`）。

   | 系统 | 下载 |
   | --- | --- |
   | Windows 10 / 11 | `CampusRun-Windows-x64.exe`，下载后直接双击运行 |
   | macOS 13+（Apple 芯片） | `CampusRun-macOS-arm64.dmg`，打开 dmg，把 CampusRun 拖进「应用程序」 |
   | Linux | `CampusRun-Linux-x64.deb` 或 `CampusRun-Linux-x64.AppImage` |

2. 用数据线连接 iPhone，解锁并点「信任此电脑」。
3. 在 iPhone 上打开「设置 → 隐私与安全性 → 开发者模式」，按提示重启。
4. 在 CampusRun 里选择操场，设好距离和配速。
5. 打开要记录的 App，点「出发」。跑完后点「停止」，手机恢复真实定位。

首次使用时，CampusRun 会检查电脑是否缺少必要组件，并提供一键安装。支持 iOS 17.4 及以上。

**小提示**：跑步时保持 iPhone 亮屏，记录用的 App 留在前台。

## 添加你的操场

![场地编辑器](docs/images/editor.png)

1. 「选择操场 → 在卫星图上新建」，搜索学校名称。
2. 如果地图上已有跑道，会自动识别；没有的话，把操场移到中间，点「在这里放置跑道」。
3. 拖动调整位置、长度和方向，让青色线压在跑道最内圈，保存。

想让更多同学用上？在「我的场地」里点「···」→「贡献到社区」即可提交。

## 常见问题

**一直显示「未插入 iPhone」**
换一根能传数据的线，解锁手机并点「信任此电脑」。Windows 和 Linux 上，点右上角「?」里的「安装驱动」。

**定位没有变化**
保持手机亮屏，确认已开启开发者模式。首次连接需要联网，网络不好请使用离线版。

**跑完手机还停在操场**
点「停止」即可恢复。如果程序被强制关闭，重新打开 CampusRun 再点一次「停止」，或重启手机。

**macOS 提示「已损坏」**
在终端执行 `xattr -cr /Applications/CampusRun.app` 后再打开。

## 更多

- [技术说明](docs/TECHNICAL.md)：镜像线路、离线版内容、命令行、开发与构建。
- 离线版包含 Apple Inc. 的原版文件，仅为方便用户，未作任何修改，也不代表 Apple 认可本项目；如权利人要求将立即移除。不需要请使用普通版。

## 致谢

[idevice](https://github.com/jkcoxson/idevice) · [Tauri](https://tauri.app) · [DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage) · [RealRunUSB](https://github.com/jhy354/RealRunUSB) · [usbmuxd](https://github.com/libimobiledevice/usbmuxd) · 地图数据 © OpenStreetMap contributors · 卫星图 © Esri、EOX Sentinel-2 cloudless。详见[技术说明](docs/TECHNICAL.md)与 [`community/SOURCES.md`](community/SOURCES.md)。

## 许可

[MIT](LICENSE)。离线版附带的第三方文件各自遵循其原始许可。
