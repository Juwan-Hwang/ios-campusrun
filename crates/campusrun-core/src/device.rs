//! 真实 iPhone：usbmuxd → lockdown → CoreDeviceProxy 隧道（进程内 TCP 栈，不需要管理员权限）
//! → RSD → DVT LocationSimulation；首次使用时自动挂载开发者磁盘镜像（DDI）。
//!
//! 会话放在独立的 tokio 任务里，持有隧道和 DVT 连接，通过通道接收「设点 / 清除 / 关闭」。

use crate::sim::{Device, ErrKind, Error, Level, Session, Sink};
use idevice::{
    core_device_proxy::CoreDeviceProxy,
    dvt::{location_simulation::LocationSimulationClient, remote_server::RemoteServerClient},
    lockdown::LockdownClient,
    mobile_image_mounter::ImageMounter,
    provider::IdeviceProvider,
    rsd::RsdHandshake,
    usbmuxd::{Connection, UsbmuxdAddr},
    IdeviceError, IdeviceService, RsdService,
};
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

const LABEL: &str = "CampusRun";

/// 把 idevice 的错误归类，便于给出中文提示。
pub fn map_err(e: IdeviceError) -> Error {
    let kind = match &e {
        IdeviceError::DeveloperModeNotEnabled => ErrKind::DeveloperMode,
        IdeviceError::DeviceNotFound => ErrKind::NoDevice,
        IdeviceError::DeviceLocked => ErrKind::Locked,
        IdeviceError::InvalidHostID => ErrKind::PairingPending,
        _ => ErrKind::Other,
    };
    let msg = e.to_string();
    let lower = msg.to_ascii_lowercase();
    let kind = if kind == ErrKind::Other && lower.contains("passwordprotected") {
        ErrKind::Locked
    } else if kind == ErrKind::Other && lower.contains("pairingdialogresponsepending") {
        ErrKind::PairingPending
    } else if kind == ErrKind::Other && lower.contains("userdeniedpairing") {
        ErrKind::PairingDenied
    } else {
        kind
    };
    Error::new(kind, msg)
}

fn usbmux_addr() -> UsbmuxdAddr {
    UsbmuxdAddr::from_env_var().unwrap_or_default()
}

// ------------------------------------------------------------------
// 开发者磁盘镜像
// ------------------------------------------------------------------
/// 镜像来源：pymobiledevice3 使用的同一个仓库与固定版本标签。
const DDI_REF: &str = "ddi-27C47";
const DDI_BUILD: &str = "27C47";
const DDI_URL: &str = "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage";

async fn http_get(url: &str) -> Result<Vec<u8>, Error> {
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(300),
        crate::net::request("GET", url, &[("User-Agent", crate::osm::USER_AGENT)], &[]),
    )
    .await
    .map_err(|_| Error::other("下载超时"))?
    .map_err(Error::other)?;
    if resp.status != 200 {
        return Err(Error::other(format!("HTTP Error {}", resp.status)));
    }
    Ok(resp.body)
}

/// 下载（或读取缓存的）一组镜像文件，返回内容，顺序与 names 相同。
async fn fetch_ddi(kind: &str, names: &[&str], sink: &dyn Sink) -> Result<Vec<Vec<u8>>, Error> {
    let dir: PathBuf = crate::config::data_dir().join("ddi").join(DDI_BUILD).join(kind);
    let mut out = Vec::new();
    let cached: Vec<Option<Vec<u8>>> = names.iter().map(|n| std::fs::read(dir.join(n)).ok().filter(|b| !b.is_empty())).collect();
    if cached.iter().all(|c| c.is_some()) {
        return Ok(cached.into_iter().map(|c| c.unwrap()).collect());
    }
    sink.log("正在下载开发者镜像（首次使用，约 20 MB）…", Level::Info);
    let _ = std::fs::create_dir_all(&dir);
    for n in names {
        let url = format!("{DDI_URL}/{DDI_REF}/PersonalizedImages/{kind}/{n}");
        let data = http_get(&url).await?;
        let tmp = dir.join(format!("{n}.part"));
        if std::fs::write(&tmp, &data).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join(n));
        }
        out.push(data);
    }
    Ok(out)
}

/// 已挂载则跳过；失败只记 debug 日志不中断（与旧版一致），开发者模式未开则报错。
/// 返回 true 表示这次新挂载了镜像（RSD 服务列表会变化，需要重新握手）。
async fn ensure_developer_image(
    provider: &dyn IdeviceProvider,
    major: u32,
    chip_id: Option<u64>,
    adapter: &mut idevice::tcp::handle::AdapterHandle,
    handshake: &mut RsdHandshake,
    sink: &dyn Sink,
) -> Result<bool, Error> {
    let mut mounter = match ImageMounter::connect(provider).await {
        Ok(m) => m,
        Err(e) => {
            sink.log(&format!("跳过镜像检查：{e}"), Level::Debug);
            return Ok(false);
        }
    };
    if let Ok(false) = mounter.query_developer_mode_status().await {
        return Err(Error::new(ErrKind::DeveloperMode, "Developer mode is not enabled"));
    }
    if mounter.lookup_image("Personalized").await.is_ok() {
        return Ok(false);
    }
    let r: Result<bool, Error> = async {
        if major >= 27 {
            // iOS 27 起只能以 Cryptex1 形式通过 cryptexd 安装
            if idevice::cryptexd::installed_ddi(adapter, handshake).await.map_err(map_err)?.is_some() {
                return Ok(false);
            }
            let files = fetch_ddi(
                "Xcode_iOS_DDI_Cryptex",
                &["BuildManifest.plist", "Image.dmg", "Image.dmg.trustcache", "Image.dmg.cryptex_info", "Image.dmg.root_hash"],
                sink,
            )
            .await?;
            let manifest: plist::Dictionary = plist::from_bytes(&files[0]).map_err(|e| Error::other(e.to_string()))?;
            let identity = idevice::tss::select_cryptex_build_identity(&manifest).map_err(map_err)?.clone();
            let mut it = files.into_iter().skip(1);
            let assets = idevice::cryptexd::Cryptex1Assets::from_parts(
                it.next().unwrap(),
                it.next().unwrap(),
                it.next().unwrap(),
                it.next().unwrap(),
                identity,
            );
            idevice::cryptexd::install_ddi(adapter, handshake, &assets).await.map_err(map_err)?;
        } else {
            let chip = chip_id.ok_or_else(|| Error::other("missing UniqueChipID"))?;
            let mut files = fetch_ddi(
                "Xcode_iOS_DDI_Personalized",
                &["BuildManifest.plist", "Image.dmg", "Image.dmg.trustcache"],
                sink,
            )
            .await?;
            let tc = files.pop().unwrap();
            let image = files.pop().unwrap();
            let manifest = files.pop().unwrap();
            mounter
                .mount_personalized(provider, image, tc, &manifest, None, chip)
                .await
                .map_err(map_err)?;
        }
        Ok(true)
    }
    .await;
    match r {
        Ok(true) => {
            sink.log("已挂载开发者镜像", Level::Info);
            Ok(true)
        }
        Ok(false) => Ok(false),
        Err(e) => {
            sink.log(&format!("开发者镜像未挂载：{e}"), Level::Debug);
            Ok(false)
        }
    }
}

// ------------------------------------------------------------------
// 会话
// ------------------------------------------------------------------
enum Cmd {
    Set(f64, f64, oneshot::Sender<Result<(), Error>>),
    Clear(oneshot::Sender<Result<(), Error>>),
}

enum Ev {
    Log(String, Level),
    Ready(Result<(), Error>),
}

#[derive(Default)]
pub struct RealDevice;

pub struct RealSession {
    tx: Option<mpsc::Sender<Cmd>>,
    task: Option<oneshot::Receiver<()>>,
}

struct ChanSink(mpsc::UnboundedSender<Ev>);
impl Sink for ChanSink {
    fn log(&self, text: &str, level: Level) {
        let _ = self.0.send(Ev::Log(text.to_string(), level));
    }
}

async fn pick_device(udid: &str) -> Result<idevice::usbmuxd::UsbmuxdDevice, Error> {
    let addr = usbmux_addr();
    let mut mux = addr
        .connect(0)
        .await
        .map_err(|e| Error::new(ErrKind::NoDriver, format!("usbmuxd: {e}")))?;
    let devs = mux.get_devices().await.map_err(map_err)?;
    let usb = devs.iter().filter(|d| d.connection_type == Connection::Usb);
    let found = if udid.is_empty() {
        usb.clone().next().or_else(|| devs.first())
    } else {
        devs.iter().find(|d| d.udid == udid)
    };
    found.cloned().ok_or_else(|| Error::new(ErrKind::NoDevice, "NoDeviceConnectedError"))
}

/// 连接并保持会话（在独立任务里运行，直到通道关闭）。
async fn session_task(udid: String, mut rx: mpsc::Receiver<Cmd>, ev: mpsc::UnboundedSender<Ev>) {
    let sink = ChanSink(ev.clone());
    let opened: Result<(idevice::tcp::handle::AdapterHandle, RemoteServerClient<Box<dyn idevice::ReadWrite>>), Error> = async {
        let dev = pick_device(&udid).await?;
        let provider = dev.to_provider(usbmux_addr(), LABEL);

        // 系统版本与芯片号（挂载个性化镜像要用）
        let mut lockdown = LockdownClient::connect(&provider).await.map_err(map_err)?;
        let pairing = provider.get_pairing_file().await.map_err(map_err)?;
        lockdown.start_session(&pairing).await.map_err(map_err)?;
        let version = lockdown
            .get_value(Some("ProductVersion"), None)
            .await
            .ok()
            .and_then(|v| v.as_string().map(|s| s.to_string()))
            .unwrap_or_default();
        let major: u32 = version.split('.').next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let chip_id = lockdown
            .get_value(Some("UniqueChipID"), None)
            .await
            .ok()
            .and_then(|v| v.as_unsigned_integer());
        drop(lockdown);
        if major != 0 && major < 17 {
            return Err(Error::other(format!("iOS {version} 不受支持，需要 iOS 17.4 及以上")));
        }

        // 进程内隧道：CoreDeviceProxy + 用户态 TCP 栈
        let proxy = CoreDeviceProxy::connect(&provider).await.map_err(map_err)?;
        let rsd_port = proxy.tunnel_info().server_rsd_port;
        let adapter = proxy.create_software_tunnel().map_err(map_err)?;
        let mut adapter = adapter.to_async_handle();
        let stream = adapter.connect(rsd_port).await.map_err(|e| Error::other(e.to_string()))?;
        let mut handshake = RsdHandshake::new(stream).await.map_err(map_err)?;

        if ensure_developer_image(&provider, major, chip_id, &mut adapter, &mut handshake, &sink).await? {
            // 新挂载的镜像带来 DVT 等服务：重新取一次 RSD 服务列表
            let stream = adapter.connect(rsd_port).await.map_err(|e| Error::other(e.to_string()))?;
            handshake = RsdHandshake::new(stream).await.map_err(map_err)?;
        }

        let mut client = RemoteServerClient::connect_rsd(&mut adapter, &mut handshake).await.map_err(map_err)?;
        client.read_message(0).await.map_err(map_err)?;
        Ok((adapter, client))
    }
    .await;

    let (_adapter, mut client) = match opened {
        Ok(v) => v,
        Err(e) => {
            let _ = ev.send(Ev::Ready(Err(e)));
            return;
        }
    };
    let mut sim = match LocationSimulationClient::new(&mut client).await {
        Ok(s) => s,
        Err(e) => {
            let _ = ev.send(Ev::Ready(Err(map_err(e))));
            return;
        }
    };
    let _ = ev.send(Ev::Ready(Ok(())));
    drop(ev);
    drop(sink);
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Cmd::Set(lat, lon, done) => {
                let _ = done.send(sim.set(lat, lon).await.map_err(map_err));
            }
            Cmd::Clear(done) => {
                let _ = done.send(sim.clear().await.map_err(map_err));
            }
        }
    }
    // 通道关闭：连接随任务结束一起断开
}

impl Device for RealDevice {
    type S = RealSession;
    async fn open(&self, udid: &str, sink: &dyn Sink) -> Result<RealSession, Error> {
        let (tx, rx) = mpsc::channel(4);
        let (etx, mut erx) = mpsc::unbounded_channel();
        // idevice 的部分 future 不满足 Send（dyn 生命周期），会话放在自己的单线程运行时里，
        // 隧道、TCP 栈与 DVT 读取任务都在这个线程上，会话结束线程即退出
        let (done_tx, done) = oneshot::channel::<()>();
        let udid = udid.to_string();
        let spawned = std::thread::Builder::new().name("campusrun-device".into()).stack_size(2 * 1024 * 1024).spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                rt.block_on(session_task(udid, rx, etx));
            }
            let _ = done_tx.send(());
        });
        if let Err(e) = spawned {
            return Err(Error::other(e.to_string()));
        }
        let task = done;
        loop {
            match erx.recv().await {
                Some(Ev::Log(t, l)) => sink.log(&t, l),
                Some(Ev::Ready(Ok(()))) => break,
                Some(Ev::Ready(Err(e))) => {
                    let _ = task.await;
                    return Err(e);
                }
                None => {
                    let _ = task.await;
                    return Err(Error::other("设备会话意外结束"));
                }
            }
        }
        sink.log("已连接 iPhone", Level::Info);
        Ok(RealSession { tx: Some(tx), task: Some(task) })
    }
}

impl RealSession {
    async fn call(&mut self, make: impl FnOnce(oneshot::Sender<Result<(), Error>>) -> Cmd) -> Result<(), Error> {
        let tx = self.tx.as_ref().ok_or_else(|| Error::other("会话已关闭"))?;
        let (done, wait) = oneshot::channel();
        tx.send(make(done)).await.map_err(|_| Error::other("连接已断开"))?;
        wait.await.map_err(|_| Error::other("连接已断开"))?
    }
}

impl Session for RealSession {
    async fn set_point(&mut self, lat: f64, lon: f64) -> Result<(), Error> {
        self.call(|d| Cmd::Set(lat, lon, d)).await
    }
    async fn clear(&mut self) -> Result<(), Error> {
        if self.tx.is_none() {
            return Ok(());
        }
        self.call(Cmd::Clear).await
    }
    async fn close(&mut self) {
        self.tx = None;
        if let Some(t) = self.task.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), t).await;
        }
    }
}

// ------------------------------------------------------------------
// USB 插拔监听（usbmuxd Listen，事件驱动，不轮询）
// ------------------------------------------------------------------
async fn mux_send(sock: &mut Box<dyn idevice::ReadWrite>, tag: u32, msg: plist::Dictionary) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut body = Vec::new();
    plist::to_writer_xml(&mut body, &msg).map_err(std::io::Error::other)?;
    let mut pkt = Vec::with_capacity(16 + body.len());
    for v in [16 + body.len() as u32, 1, 8, tag] {
        pkt.extend_from_slice(&v.to_le_bytes());
    }
    pkt.extend_from_slice(&body);
    sock.write_all(&pkt).await
}

async fn mux_recv(sock: &mut Box<dyn idevice::ReadWrite>) -> std::io::Result<plist::Dictionary> {
    use tokio::io::AsyncReadExt;
    let mut head = [0u8; 16];
    sock.read_exact(&mut head).await?;
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()).saturating_sub(16) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("usbmuxd packet too large"));
    }
    let mut body = vec![0u8; len];
    sock.read_exact(&mut body).await?;
    plist::from_bytes(&body).map_err(std::io::Error::other)
}

fn mux_request(kind: &str) -> plist::Dictionary {
    let mut d = plist::Dictionary::new();
    d.insert("MessageType".into(), kind.into());
    d.insert("ClientVersionString".into(), "campusrun".into());
    d.insert("ProgName".into(), "campusrun".into());
    d.insert("kLibUSBMuxVersion".into(), 3u64.into());
    d
}

/// 从 Attached / DeviceList 条目里取 (DeviceID, UDID)，只要 USB 连接的。
fn usb_entry(d: &plist::Dictionary) -> Option<(u64, String)> {
    let props = d.get("Properties")?.as_dictionary()?;
    let conn = props.get("ConnectionType").and_then(|v| v.as_string()).unwrap_or("USB");
    if conn != "USB" {
        return None;
    }
    let id = d.get("DeviceID").or_else(|| props.get("DeviceID"))?.as_unsigned_integer()?;
    let udid = props.get("SerialNumber").and_then(|v| v.as_string()).unwrap_or("").to_string();
    Some((id, udid))
}

/// 监听 USB 插拔（usbmuxd Listen，事件驱动，空闲时零轮询）。回调参数是当前通过 USB
/// 连着的设备 UDID；`None` 表示 usbmuxd 不可用（未安装 Apple 设备服务），此时每 2 秒重试连接。
pub async fn watch_usb(mut on_change: impl FnMut(Option<Vec<String>>) + Send) {
    let mut last: Option<Option<Vec<String>>> = None;
    loop {
        let mut devices: Vec<(u64, String)> = Vec::new();
        let r: std::io::Result<()> = async {
            let mut sock = usbmux_addr().to_socket().await.map_err(std::io::Error::other)?;
            mux_send(&mut sock, 1, mux_request("Listen")).await?;
            let ack = mux_recv(&mut sock).await?;
            if ack.get("Number").and_then(|v| v.as_unsigned_integer()) != Some(0) {
                return Err(std::io::Error::other("Listen refused"));
            }
            let mut report = |devs: &Vec<(u64, String)>, last: &mut Option<Option<Vec<String>>>| {
                let mut v: Vec<String> = devs.iter().map(|x| x.1.clone()).collect();
                v.sort();
                let v = Some(v);
                if last.as_ref() != Some(&v) {
                    *last = Some(v.clone());
                    on_change(v);
                }
            };
            // 读取放在单独任务里（read_exact 不能被超时取消），这里只从通道取消息
            let (tx, mut rx) = mpsc::unbounded_channel();
            let reader = tokio::spawn(async move {
                while let Ok(m) = mux_recv(&mut sock).await {
                    if tx.send(m).is_err() {
                        break;
                    }
                }
            });
            // Listen 会先把已连接的设备逐个发来：首个事件前等一小会儿，连续事件合并后再报告
            let mut wait = std::time::Duration::from_millis(300);
            loop {
                let msg = match tokio::time::timeout(wait, rx.recv()).await {
                    Ok(Some(m)) => m,
                    Ok(None) => break,
                    Err(_) => {
                        report(&devices, &mut last);
                        match rx.recv().await {
                            Some(m) => m,
                            None => break,
                        }
                    }
                };
                wait = std::time::Duration::from_millis(50);
                match msg.get("MessageType").and_then(|v| v.as_string()) {
                    Some("Attached") => {
                        if let Some(e) = usb_entry(&msg) {
                            if !devices.iter().any(|x| x.0 == e.0) {
                                devices.push(e);
                            }
                        }
                    }
                    Some("Detached") => {
                        if let Some(id) = msg.get("DeviceID").and_then(|v| v.as_unsigned_integer()) {
                            devices.retain(|x| x.0 != id);
                        }
                    }
                    _ => {}
                }
            }
            reader.abort();
            Err(std::io::Error::other("usbmuxd closed"))
        }
        .await;
        let _ = r;
        if last.as_ref() != Some(&None) {
            last = Some(None);
            on_change(None);
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}
