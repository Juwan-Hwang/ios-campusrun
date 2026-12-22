<p align="center">
  <img src="packaging/icon.png" width="88" alt="CampusRun">
</p>

<h1 align="center">CampusRun</h1>

<p align="center">
  通过 USB 给 iPhone 模拟定位，沿学校操场按真实配速绕圈。<br>
  Windows / macOS / Linux 桌面应用（Rust + Tauri），支持 iOS 17.4+，无需越狱、无需 Xcode、无需管理员权限。
</p>

<p align="center">
  <a href="../../releases/latest"><b>下载</b></a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#场地">场地</a> ·
  <a href="#贡献场地">贡献场地</a> ·
  <a href="#常见问题">常见问题</a>
</p>

![主界面](docs/images/main.png)

> [!IMPORTANT]
> 本项目用于学习 iOS 开发者定位接口，以及测试依赖定位的应用。用它替代真实运动去完成学校的体育打卡，可能违反学校或应用的规定，后果由使用者自行承担。

## 特性

- **任意学校都能用**：内置 46 所学校、157 块社区操场，按校名、简称或拼音搜索（`川大`、`cx`、`chengxin` 都行）；没有的学校在卫星图上几分钟就能画好。
- **贴近真实的轨迹**：沿第 1 道计量线（可选 1–8 道）绕圈，配速在设定值附近平滑起伏，并带有细小的横向摆动。
- **插上就就位**：插上 iPhone 自动连接并停在起点，点「出发」才开始跑。
- **跑步中随时调整**：距离、配速、波动等改完立即生效；把距离调大会从终点接着跑。
- **停在终点**：跑完一直停在终点，点「停止」才恢复真实定位，不怕记录 App 还没结算。
- **场地分享**：一行分享码（`CR2:` 开头，带校验）发给同学即可导入，完全离线；也可以导出为 JSON 文件。
- **轻量**：Rust + Tauri 单个可执行文件（约 6 MB），界面用系统自带的 WebView（Windows 的 WebView2、macOS 的 WKWebView、Linux 的 WebKitGTK），不打包浏览器内核；与 iPhone 的隧道在进程内建立，不需要管理员权限；空闲时几乎不占 CPU。

## 快速开始

1. 到 [Releases](../../releases/latest) 下载对应系统的安装包。每个系统有**普通版**和**离线版**，功能完全一样：

   | 系统 | 普通版 | 离线版（多带开发者镜像等，见下文） | 打开方式 |
   | --- | --- | --- | --- |
   | Windows 10 / 11（x64） | `CampusRun-Windows-x64.zip` | `CampusRun-Windows-x64-Offline.zip` | 解压后打开 `CampusRun` 文件夹，双击 `CampusRun.exe` |
   | macOS 13+（Apple 芯片） | `CampusRun-macOS-arm64.zip` | `CampusRun-macOS-arm64-Offline.zip` | 解压后把 `CampusRun.app` 拖进「应用程序」再打开 |
   | Linux x64（Ubuntu 22.04+ 等） | `CampusRun-Linux-x64.deb` 或 `CampusRun-Linux-x64.AppImage` | `CampusRun-Linux-x64-Offline.AppImage` | `sudo apt install ./CampusRun-Linux-x64.deb`；或 `chmod +x *.AppImage` 后直接运行 |

   网络不太好（校园网、访问 GitHub 慢）就直接下离线版：首次连接 iPhone 不用再下载任何东西。

2. 安装 iPhone 的 USB 服务（程序的「开始之前」里会检测并给出一键按钮）：
   - **Windows**：需要 Apple 设备服务（Apple Mobile Device Service）。点「安装驱动」：离线版直接安装随包附带的 Apple 官方驱动；普通版从 Apple 官网下载 iTunes 安装程序（约 200 MB），核对 Apple 数字签名后运行。也可以自己在 Microsoft Store 安装「Apple Devices」或安装 iTunes。服务已装但没运行时，按钮变成「启动服务」。
   - **macOS**：系统自带，不需要额外安装。
   - **Linux**：需要 `usbmuxd` 守护进程。`.deb` 会自动装上；普通 AppImage 请先 `sudo apt install usbmuxd`（其它发行版同名包）；离线 AppImage 可以点「安装 usbmuxd」，输入一次系统密码后自动安装（见下文）。usbmuxd 自带 udev 规则，插上 iPhone 时自动启动；配对记录保存在 `/var/lib/lockdown`。
3. iPhone 用数据线连接电脑，解锁，点「信任此电脑」。
4. iPhone 打开「设置 → 隐私与安全性 → 开发者模式」，按提示重启并确认。
5. 在 CampusRun 里选择你的操场，设好距离和配速。
6. 插上 iPhone 会自动定位到起点；打开要记录的 App，准备好后点「出发」。
7. 跑完停在终点，App 结算完成后点「停止」，手机恢复真实定位。

开发者磁盘镜像会在首次连接时自动下载（离线版已附带）并挂载，不需要 Xcode。支持 iOS 17.4 及以上。

### 国内网络：镜像与自动切换

需要联网的地方都有多个来源，连不上或太慢会自动换下一个，并记住上次能用的来源（保存在数据目录的 `sources.json`），下次直接用它：

| 用途 | 来源（按默认顺序） | 切换规则 |
| --- | --- | --- |
| 开发者磁盘镜像（约 20 MB，仅首次） | GitHub 原站 → gh-proxy.com → ghproxy.net → ghfast.top → jsDelivr（Fastly / Cloudflare / Gcore / cdn） | 连接 4 秒、TLS 握手 6 秒、15 秒无数据、或 20 秒后仍低于 16 KB/s 就换源；每个文件都按程序内置的 SHA-256 校验，不符就删掉换源 |
| 地点搜索 | Nominatim → Photon | 失败换另一个，记住能用的 |
| 跑道识别 | Overpass：overpass-api.de、maps.mail.ru、private.coffee、kumi.systems | 四个同时查询，谁先返回用谁 |
| 卫星图 | Esri（server）→ Esri（services）→ Esri Clarity → EOX Sentinel-2 无云影像 | 图块 5 秒内没加载出来就换下一个，能用的记在界面本地存储 |

- 所有来源都是 WGS-84 坐标，与 GPS 直接对齐，不需要做火星坐标偏移。
- 下载开发者镜像时界面会显示进度条（百分比、速度、当前来源），命令行模式在终端显示进度。
- **系统代理照常生效**：设置了 `HTTPS_PROXY` / `ALL_PROXY`（遵守 `NO_PROXY`），或 Windows「Internet 选项」/ macOS 网络设置里的 HTTP 代理时，所有请求先走代理，代理连不上再直连。只支持 HTTP 代理（CONNECT），不支持 SOCKS。
- 镜像文件的查找顺序：随包附带（离线版）→ 本地缓存（数据目录的 `ddi/`）→ 网络。缓存文件同样会校验，损坏会自动重新下载。

### 离线版

离线版和普通版是同一个程序，只是多带了一些文件，首次连接 iPhone 时不用联网下载：

| 离线版 | 多带的内容 |
| --- | --- |
| Windows（`-Offline.zip`） | 开发者磁盘镜像（`ddi/`）；Apple 设备驱动 `AppleMobileDeviceSupport64.msi`（`driver/`，从 Apple 官网的 iTunes 安装程序里原样取出，保留 Apple 数字签名，安装前程序会再核对一次签名；新版 iTunes 已不再单独提供 Apple Application Support）；`NOTICE.txt` |
| macOS（`-Offline.zip`） | 开发者磁盘镜像（在 `CampusRun.app/Contents/Resources/ddi`）。macOS 自带 usbmuxd，不需要驱动 |
| Linux（`-Offline.AppImage`） | 开发者磁盘镜像；`usbmuxd` 及其依赖库（取自 Ubuntu 22.04 官方软件包，GPL / LGPL，许可证与源码地址见包内 `usbmuxd/NOTICE`） |

Linux 离线版点「安装 usbmuxd」时：先把文件复制到 `/tmp`，再通过 `pkexec` 以 root 安装到 `/opt/campusrun/usbmuxd`，注册 systemd 服务 `campusrun-usbmuxd` 和 udev 规则 `39-campusrun-usbmuxd.rules` 并启动。没有 `pkexec` 时请用 `sudo apt install usbmuxd`。卸载：`sudo sh /opt/campusrun/usbmuxd/uninstall.sh`。系统已经装了 usbmuxd 时不会重复安装。

> [!NOTE]
> **关于 Apple 文件的说明**：离线版附带的开发者磁盘镜像与 Windows 驱动安装包版权归 Apple Inc. 所有。CampusRun 附带它们仅为方便网络不好的用户，未作任何修改，也不代表 Apple 认可本项目；如权利人要求，我们会立即从发布中删除。不想要这些文件请使用普通版：普通版不包含任何 Apple 文件。

### 运行时注意

- 跑步期间保持 iPhone **亮屏**、记录用的 App 留在前台。多数 App 锁屏或切到后台后会停止记录，可以把「自动锁定」设为「永不」。
- 中途关闭窗口会先恢复真实定位再退出。
- iOS 17.4+ 需要一条设备隧道，程序在进程内自动建立，不需要管理员权限，也不会弹授权窗口。
- 首次连接需要联网下载开发者磁盘镜像（约 20 MB，离线版不需要），之后会缓存起来；下载慢会自动换镜像。
- Linux 上如果一直连不上，先用 `idevicepair pair`（`libimobiledevice-utils` 包）确认能配对，并确认 `usbmuxd` 在运行（`systemctl status usbmuxd`）。
- macOS 提示「已损坏」或「无法验证开发者」时，在终端执行 `xattr -cr /Applications/CampusRun.app` 后再打开。

## 场地

![选择操场](docs/images/picker.png)

每块操场存成一个标准跑道（WGS-84 坐标）：中心点、直道朝向、直道长度、弯道半径。轨迹沿第 1 道计量线生成，选第 n 道时整体外扩 (n − 1) × 1.22 米，和田径场的分道一致；轨迹按弧长精确计算，一圈长度就是 2 × 直道 + 2π × 半径。

| 来源 | 说明 |
| --- | --- |
| 社区场地 | 随程序附带的 [`community/tracks.json`](community/tracks.json)，来源与许可见 [`community/SOURCES.md`](community/SOURCES.md) |
| 我的场地 | 自己新建或基于社区场地修改的，保存在应用数据目录的 `tracks.json`（Windows：`%APPDATA%\io.github.juwanhwang.campusrun`；macOS：`~/Library/Application Support/io.github.juwanhwang.campusrun`；Linux：`~/.local/share/io.github.juwanhwang.campusrun`） |
| 导入 | 粘贴分享码（`CR2:` 开头），或选择导出的 JSON 文件 |

### 在卫星图上新建

![场地编辑器](docs/images/editor.png)

1. 「选择操场 → 在卫星图上新建」，搜索学校名称。
2. 如果 OpenStreetMap 上有这块跑道，会自动识别并套用；没有的话，把操场移到十字中间，点「在这里放置跑道」（或直接双击操场）。
3. 拖动跑道移动位置；白点分别调直道长度和弯道宽度；青色旋钮旋转方向（按住 Shift 以 5° 吸附）。键盘 Q / E 微调角度，方向键平移。
4. 让青色线压在跑道最内圈，必要时点「吸附到标准 400 米」，保存。

卫星图与地点搜索需要联网，其余功能都可以离线使用。

## 贡献场地

在「我的场地」里点「···」→「贡献到社区…」，浏览器会打开一个预填好的 issue，确认后提交即可。仓库里的机器人会检查数据（一圈长度、位置、是否与已有场地重合），通过后自动开 PR，合并后下个版本就能搜到。

也可以直接提 PR，按 [`community/SOURCES.md`](community/SOURCES.md) 里的格式把条目加入 `community/tracks.json`。

## 常见问题

**一直显示「未插入 iPhone」**
换一根能传数据的线，手机解锁并点过「信任此电脑」；Windows 还要确认已安装「Apple Devices」或 iTunes（右上角「?」里的「安装驱动」可以一键安装），Linux 确认已安装并运行 `usbmuxd`。

**提示需要开发者模式**
「设置 → 隐私与安全性 → 开发者模式」打开后重启手机，开机时再确认一次。

**定位没有变化**
保持手机亮屏；首次连接需要联网下载开发者磁盘镜像（会自动在多个镜像间切换，也会使用系统代理或 `HTTPS_PROXY`；实在下不下来就用离线版）。iOS 17.4 以下的系统不支持。

**跑完手机还停在操场**
点「停止」会恢复真实定位。如果程序被强制关闭，重新打开 CampusRun 连上手机再点一次「停止」，或者重启手机。

**自动识别跑道很慢或找不到**
识别依赖 OpenStreetMap 的公共查询服务，偶尔会慢；部分学校地图上没有画跑道，这时手动放置即可。

## 命令行

同一个程序带参数运行就是命令行模式（Windows 用 `CampusRun.exe`，macOS 用 `CampusRun.app/Contents/MacOS/CampusRun`，Linux 用 `CampusRun`（deb 安装在 `/usr/bin`）或 AppImage 本身）：

```bash
CampusRun --dry-run --track 上海交通大学徐汇           # 只计算轨迹，不连设备
CampusRun --cli --track "CR2:..." --distance 2000 --pace 6.5
CampusRun --export-gpx route.gpx --track 清华大学深圳 --lane 2
```

`--track` 可以是分享码、场地 JSON 文件，或社区场地的名称关键字；不写时使用界面里最后选择的场地。完整参数见 `CampusRun --help`。

## 开发

需要 [Rust](https://rustup.rs)（stable，1.85+）。Linux 上编译界面还需要 WebKitGTK 等：

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev
```

```bash
cargo run -p campusrun                            # 图形界面（调试版）
cargo build -p campusrun --release                # 发布版可执行文件：target/release/CampusRun(.exe)
cargo test -p campusrun-core                      # 测试：几何、配速、定时、场地库、分享码、假设备完整流程
cargo test -p issue-to-track                      # 社区场地机器人测试
npx @tauri-apps/cli@2 build --bundles app         # macOS：打包 CampusRun.app
npx @tauri-apps/cli@2 build --bundles appimage,deb  # Linux：打包 AppImage 与 deb
cargo run -p campusrun-core --example net_probe   # 联网自检：地点搜索、跑道识别、各镜像源、卫星图源、iTunes 下载地址
```

- `CAMPUSRUN_FAKE_DEVICE=1`：用假设备跑完整流程（并当作一直插着 iPhone），方便在没有 iPhone 的机器上调试。
- `CAMPUSRUN_DATA_DIR`：把数据目录换到别处；`CAMPUSRUN_DEBUG=1`：打开 WebView 开发者工具。
- 直接用浏览器打开 `web/index.html` 会进入演示模式。
- `CAMPUSRUN_RESOURCE_DIR`：额外的随包资源目录（`ddi/`、`driver/`、`usbmuxd/`），调试离线版用。
- CI（`.github/workflows/build.yml`）在每次推送时运行测试，并打包 Windows（zip）、macOS（zip）、Linux（AppImage / deb）及三个离线版（开发者镜像用 `packaging/offline/ddi.sha256` 校验；Windows 驱动从 iTunes 官方安装包用 7-Zip 解出并核对 Apple 签名；Linux 解开 AppImage 加入文件后用 appimagetool 重新打包；macOS 加入资源后重新 ad-hoc 签名）；推送 `v*` 标签会发布 Release，说明取自 `docs/release-notes/<标签>.md`。

与 iPhone 的通信用 [idevice](https://github.com/jkcoxson/idevice)（固定版本）：usbmuxd → lockdown → CoreDeviceProxy 隧道（进程内用户态 TCP 栈）→ RSD → DVT 位置模拟；首次使用时自动挂载个性化开发者镜像（通过 Apple TSS 签名）。

| 文件 | 作用 |
| --- | --- |
| `crates/campusrun-core/src/geo.rs` | 局部切平面（WGS-84）与按弧长参数化的标准跑道路径 |
| `crates/campusrun-core/src/model.rs` | 平滑配速、横向偏移 / 抖动、停留漂移 |
| `crates/campusrun-core/src/sim.rs` | 运行引擎：起点注入 → 待命 → 跑步 → 终点常驻 → 清除定位；断线重连；假设备 |
| `crates/campusrun-core/src/device.rs` | 真实 iPhone 会话（idevice）、开发者镜像挂载、USB 插拔监听 |
| `crates/campusrun-core/src/sources.rs` | 镜像源列表与自动切换、记住上次可用的源、开发者镜像的固定 SHA-256 与带校验的下载 |
| `crates/campusrun-core/src/driver.rs` | Windows / Linux 的 USB 服务检测与一键安装（Apple 签名校验、pkexec） |
| `crates/campusrun-core/src/app.rs` | 界面后端状态机：设置、场地库、自动就位、日志与进度推送 |
| `crates/campusrun-core/src/tracks.rs` · `osm.rs` · `net.rs` | 场地库与分享码；OpenStreetMap 搜索与跑道识别；支持系统代理的 HTTPS 客户端 |
| `crates/campusrun-core/src/cli.rs` · `config.rs` | 命令行；设置读写与校验 |
| `crates/campusrun-core/tests/` | 性质测试与假设备端到端测试 |
| `src-tauri/` | 桌面程序（Tauri）：窗口、命令转发、文件对话框、图标与打包配置 |
| `web/index.html` | 界面（单文件，无框架） |
| `community/` | 社区场地数据与来源说明 |
| `tools/issue-to-track/` | 把「贡献新场地」issue 转成数据条目（CI 机器人使用，Rust，复用核心库的分享码解码） |
| `docs/` | 截图与各版本发布说明 |
| `packaging/` | 图标；离线版的镜像清单、说明与免责声明（`offline/`）；Linux 离线版的 usbmuxd 安装脚本、systemd 服务与 udev 规则（`linux/usbmuxd/`） |

## 致谢

- [idevice](https://github.com/jkcoxson/idevice)：与 iOS 设备通信。
- [Tauri](https://tauri.app)：桌面窗口。
- 开发者磁盘镜像来自 [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage)。
- 社区场地数据主要来自 [jhy354/RealRunUSB](https://github.com/jhy354/RealRunUSB) 整理的 OpenStreetMap 数据（© OpenStreetMap contributors，ODbL），详见 [`community/SOURCES.md`](community/SOURCES.md)。
- 卫星图 © Esri；备用卫星图 Sentinel-2 cloudless（s2maps.eu，EOX IT Services GmbH，含经修改的 Copernicus Sentinel 数据）；地点搜索 Nominatim / Photon；跑道识别 Overpass API。
- 开发者镜像国内加速：gh-proxy.com、ghproxy.net、ghfast.top、jsDelivr。
- Linux 离线版附带的 [usbmuxd](https://github.com/libimobiledevice/usbmuxd)（libimobiledevice 项目，GPL）。
