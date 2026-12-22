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

1. 到 [Releases](../../releases/latest) 下载对应系统的安装包：

   | 系统 | 文件 | 打开方式 |
   | --- | --- | --- |
   | Windows 10 / 11（x64） | `CampusRun-Windows-x64.zip` | 解压后打开 `CampusRun` 文件夹，双击 `CampusRun.exe` |
   | macOS 13+（Apple 芯片） | `CampusRun-macOS-arm64.zip` | 解压后把 `CampusRun.app` 拖进「应用程序」再打开 |
   | Linux x64（Ubuntu 22.04+ 等） | `CampusRun-Linux-x64.deb` 或 `CampusRun-Linux-x64.AppImage` | `sudo apt install ./CampusRun-Linux-x64.deb`；或 `chmod +x CampusRun-Linux-x64.AppImage` 后直接运行 |

2. 安装 iPhone 的 USB 服务：
   - **Windows**：在 Microsoft Store 安装「Apple Devices」（或 iTunes）。
   - **macOS**：系统自带，不需要额外安装。
   - **Linux**：需要系统的 `usbmuxd` 守护进程（`sudo apt install usbmuxd`，其它发行版同名包；`.deb` 会自动装上）。它自带 udev 规则，插上 iPhone 时自动启动；配对记录保存在 `/var/lib/lockdown`。用 AppImage 时请先手动安装 usbmuxd。
3. iPhone 用数据线连接电脑，解锁，点「信任此电脑」。
4. iPhone 打开「设置 → 隐私与安全性 → 开发者模式」，按提示重启并确认。
5. 在 CampusRun 里选择你的操场，设好距离和配速。
6. 插上 iPhone 会自动定位到起点；打开要记录的 App，准备好后点「出发」。
7. 跑完停在终点，App 结算完成后点「停止」，手机恢复真实定位。

开发者磁盘镜像会在首次连接时自动下载并挂载，不需要 Xcode。支持 iOS 17.4 及以上。

### 运行时注意

- 跑步期间保持 iPhone **亮屏**、记录用的 App 留在前台。多数 App 锁屏或切到后台后会停止记录，可以把「自动锁定」设为「永不」。
- 中途关闭窗口会先恢复真实定位再退出。
- iOS 17.4+ 需要一条设备隧道，程序在进程内自动建立，不需要管理员权限，也不会弹授权窗口。
- 首次连接需要联网下载开发者磁盘镜像（约 20 MB），之后会缓存起来。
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
换一根能传数据的线，手机解锁并点过「信任此电脑」；Windows 还要确认已安装「Apple Devices」或 iTunes，Linux 确认已安装并运行 `usbmuxd`。

**提示需要开发者模式**
「设置 → 隐私与安全性 → 开发者模式」打开后重启手机，开机时再确认一次。

**定位没有变化**
保持手机亮屏；首次连接需要联网下载开发者磁盘镜像（会使用系统代理或 `HTTPS_PROXY`）。iOS 17.4 以下的系统不支持。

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
cargo run -p campusrun-core --example net_probe   # 联网自检：地点搜索、跑道识别、开发者镜像下载
```

- `CAMPUSRUN_FAKE_DEVICE=1`：用假设备跑完整流程（并当作一直插着 iPhone），方便在没有 iPhone 的机器上调试。
- `CAMPUSRUN_DATA_DIR`：把数据目录换到别处；`CAMPUSRUN_DEBUG=1`：打开 WebView 开发者工具。
- 直接用浏览器打开 `web/index.html` 会进入演示模式。
- CI（`.github/workflows/build.yml`）在每次推送时运行测试，并打包 Windows（zip）、macOS（zip）、Linux（AppImage / deb）；推送 `v*` 标签会发布 Release，说明取自 `docs/release-notes/<标签>.md`。

与 iPhone 的通信用 [idevice](https://github.com/jkcoxson/idevice)（固定版本）：usbmuxd → lockdown → CoreDeviceProxy 隧道（进程内用户态 TCP 栈）→ RSD → DVT 位置模拟；首次使用时自动挂载个性化开发者镜像（通过 Apple TSS 签名）。

| 文件 | 作用 |
| --- | --- |
| `crates/campusrun-core/src/geo.rs` | 局部切平面（WGS-84）与按弧长参数化的标准跑道路径 |
| `crates/campusrun-core/src/model.rs` | 平滑配速、横向偏移 / 抖动、停留漂移 |
| `crates/campusrun-core/src/sim.rs` | 运行引擎：起点注入 → 待命 → 跑步 → 终点常驻 → 清除定位；断线重连；假设备 |
| `crates/campusrun-core/src/device.rs` | 真实 iPhone 会话（idevice）、开发者镜像挂载、USB 插拔监听 |
| `crates/campusrun-core/src/app.rs` | 界面后端状态机：设置、场地库、自动就位、日志与进度推送 |
| `crates/campusrun-core/src/tracks.rs` · `osm.rs` · `net.rs` | 场地库与分享码；OpenStreetMap 搜索与跑道识别；支持系统代理的 HTTPS 客户端 |
| `crates/campusrun-core/src/cli.rs` · `config.rs` | 命令行；设置读写与校验 |
| `crates/campusrun-core/tests/` | 性质测试与假设备端到端测试 |
| `src-tauri/` | 桌面程序（Tauri）：窗口、命令转发、文件对话框、图标与打包配置 |
| `web/index.html` | 界面（单文件，无框架） |
| `community/` | 社区场地数据与来源说明 |
| `tools/issue-to-track/` | 把「贡献新场地」issue 转成数据条目（CI 机器人使用，Rust，复用核心库的分享码解码） |
| `docs/` | 截图与各版本发布说明 |
| `packaging/` | README 用的图标 |

## 致谢

- [idevice](https://github.com/jkcoxson/idevice)：与 iOS 设备通信。
- [Tauri](https://tauri.app)：桌面窗口。
- 开发者磁盘镜像来自 [doronz88/DeveloperDiskImage](https://github.com/doronz88/DeveloperDiskImage)。
- 社区场地数据主要来自 [jhy354/RealRunUSB](https://github.com/jhy354/RealRunUSB) 整理的 OpenStreetMap 数据（© OpenStreetMap contributors，ODbL），详见 [`community/SOURCES.md`](community/SOURCES.md)。
- 卫星图 © Esri；地点搜索 Nominatim / Photon；跑道识别 Overpass API。
