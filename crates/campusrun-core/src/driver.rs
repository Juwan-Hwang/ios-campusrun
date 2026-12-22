//! 连接 iPhone 需要的系统服务（usbmuxd）：检测与一键安装。
//!
//! - Windows：Apple Mobile Device Service（随 iTunes / Microsoft Store 的「Apple Devices」安装），
//!   运行时在 127.0.0.1:27015 监听。离线版随包附带从 iTunes 官方安装包里原样取出的
//!   `AppleMobileDeviceSupport64.msi`，一键用 msiexec 安装（UAC 确认一次）；
//!   普通版从 www.apple.com 下载官方 iTunes 安装程序（重定向只允许 apple.com 的主机），
//!   校验 Authenticode 签名（有效且签名者为 Apple Inc.）后再运行。失败时打开 Microsoft Store 与 Apple 中国官网。
//! - Linux：系统的 usbmuxd 守护进程（deb 依赖它）。离线 AppImage 附带 usbmuxd，一键用 pkexec 安装到
//!   /opt/campusrun/usbmuxd（systemd 服务 + udev 规则）；没有 pkexec 时提示 `sudo apt install usbmuxd`。
//! - macOS：系统自带 usbmuxd，无需安装。

use crate::sources::{self, FetchEvent};
#[cfg(windows)]
use crate::sources::DownloadProgress;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// 服务在运行（或系统自带）
    Ok,
    /// 已安装但没有运行
    Stopped,
    /// 没有安装
    Missing,
}

/// 一键操作失败：说明 + 需要替用户打开的网页（手动安装的入口）。
#[derive(Debug, Clone)]
pub struct InstallError {
    pub msg: String,
    pub open: Vec<String>,
}

impl InstallError {
    fn new(msg: impl Into<String>) -> InstallError {
        InstallError { msg: msg.into(), open: Vec::new() }
    }
}

/// 只允许 Apple 的主机（下载 iTunes 时检查每一跳重定向）。
pub fn is_apple_host(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "apple.com" || h.ends_with(".apple.com")
}

/// Windows 手动安装入口：Microsoft Store 的 Apple Devices 与 Apple 中国官网的 iTunes 页面。
pub const STORE_URL: &str = "https://apps.microsoft.com/detail/9np83lwlpz9k";
pub const ITUNES_CN_URL: &str = "https://www.apple.com.cn/itunes/";
/// 官方 iTunes 64 位安装程序（会重定向到 secure-appldnld.apple.com）。
pub const ITUNES_URL: &str = "https://www.apple.com/itunes/download/win64";
/// Windows 服务名
pub const AMDS_SERVICES: [&str; 2] = ["Apple Mobile Device Service", "AppleMobileDeviceService"];
/// 离线版随包的驱动安装包（相对资源目录）。较新的 iTunes 安装程序里只有它（Apple Application
/// Support 已不再单独提供）；若随包里也有 `AppleApplicationSupport64.msi`（取自旧版 iTunes），先装它。
pub const WIN_MSI: &str = "driver/AppleMobileDeviceSupport64.msi";
pub const WIN_MSI_OPTIONAL: &str = "driver/AppleApplicationSupport64.msi";
/// Linux 离线版附带的 usbmuxd（相对资源目录）
pub const LINUX_BUNDLE: &str = "usbmuxd";
pub const LINUX_PREFIX: &str = "/opt/campusrun/usbmuxd";

static BUSY: AtomicBool = AtomicBool::new(false);

fn port_open() -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], 27015).into(), Duration::from_millis(300)).is_ok()
}

#[cfg(windows)]
fn service_installed() -> bool {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ};
    AMDS_SERVICES.iter().any(|name| {
        let path: Vec<u16> = format!("SYSTEM\\CurrentControlSet\\Services\\{name}\0").encode_utf16().collect();
        let mut key: HKEY = std::ptr::null_mut();
        let ok = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) } == 0;
        if ok {
            unsafe { RegCloseKey(key) };
        }
        ok
    })
}

#[cfg(not(windows))]
fn service_installed() -> bool {
    false
}

fn linux_socket() -> bool {
    std::env::var_os("USBMUXD_SOCKET_ADDRESS").is_some() || Path::new("/var/run/usbmuxd").exists() || Path::new("/run/usbmuxd").exists()
}

fn linux_installed() -> bool {
    ["/usr/sbin/usbmuxd", "/usr/bin/usbmuxd", "/usr/local/sbin/usbmuxd"].iter().any(|p| Path::new(p).exists())
        || Path::new(LINUX_PREFIX).join("usbmuxd").exists()
}

pub fn detect() -> State {
    if cfg!(windows) {
        if port_open() {
            State::Ok
        } else if service_installed() {
            State::Stopped
        } else {
            State::Missing
        }
    } else if cfg!(target_os = "linux") {
        if linux_socket() {
            State::Ok
        } else if linux_installed() {
            // 由 udev 在插上 iPhone 时拉起，没插时不在运行是正常的
            State::Stopped
        } else {
            State::Missing
        }
    } else {
        State::Ok
    }
}

/// 离线版随包的 Windows 安装包，按安装顺序；没有 AppleMobileDeviceSupport64.msi 就是 None。
pub fn bundled_msis() -> Option<Vec<PathBuf>> {
    let amds = sources::find_resource(WIN_MSI)?;
    let mut v: Vec<PathBuf> = sources::find_resource(WIN_MSI_OPTIONAL).into_iter().collect();
    v.push(amds);
    Some(v)
}

fn which(cmd: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(cmd)).find(|p| p.is_file())
}

/// 离线 AppImage 随包的 usbmuxd 目录（含 install.sh）。
pub fn linux_bundle() -> Option<PathBuf> {
    sources::find_resource(LINUX_BUNDLE).filter(|d| d.join("install.sh").is_file() && d.join("usbmuxd").is_file())
}

/// 环境检查里驱动一项：(是否就绪, 标题, 提示, 按钮动作, 按钮文字)
pub fn env_item(fake: bool) -> Option<(bool, &'static str, String, Option<&'static str>, &'static str)> {
    let st = if fake { State::Ok } else { detect() };
    if cfg!(windows) {
        let title = "Apple 设备驱动";
        Some(match st {
            State::Ok => (true, title, String::new(), None, ""),
            State::Stopped => (
                false,
                title,
                "Apple Mobile Device Service 已安装但没有运行：点「启动服务」（需要管理员确认一次），或重启电脑".into(),
                Some("start"),
                "启动服务",
            ),
            State::Missing if bundled_msis().is_some() => (
                false,
                title,
                "点「安装驱动」安装随包附带的 Apple 设备驱动（Apple 官方原版，需要管理员确认一次）".into(),
                Some("install"),
                "安装驱动",
            ),
            State::Missing => (
                false,
                title,
                "点「安装驱动」从 Apple 官网下载 iTunes 安装（约 200 MB），或在 Microsoft Store 安装「Apple Devices」".into(),
                Some("install"),
                "安装驱动",
            ),
        })
    } else if cfg!(target_os = "linux") {
        let title = "usbmuxd 服务";
        Some(match st {
            State::Ok => (true, title, String::new(), None, ""),
            State::Stopped => (true, title, "已安装，插上 iPhone 后会自动启动".into(), None, ""),
            State::Missing if linux_bundle().is_some() && which("pkexec").is_some() => (
                false,
                title,
                "点「安装 usbmuxd」安装随包附带的 usbmuxd（需要输入一次系统密码），或在终端运行 sudo apt install usbmuxd".into(),
                Some("install"),
                "安装 usbmuxd",
            ),
            State::Missing => (false, title, "在终端运行 sudo apt install usbmuxd（其它发行版用对应的包管理器），插上 iPhone 后会自动启动".into(), None, ""),
        })
    } else {
        None
    }
}

/// 一键安装 / 启动。返回给用户看的结果说明。
pub async fn install(report: &(dyn Fn(FetchEvent) + Sync)) -> Result<String, InstallError> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err(InstallError::new("正在安装，请稍候"));
    }
    let r = install_inner(report).await;
    BUSY.store(false, Ordering::SeqCst);
    r
}

#[cfg(windows)]
async fn install_inner(report: &(dyn Fn(FetchEvent) + Sync)) -> Result<String, InstallError> {
    let manual = || vec![STORE_URL.to_string(), ITUNES_CN_URL.to_string()];
    let fail = |msg: String| InstallError { msg: format!("{msg}。已为你打开 Microsoft Store 和 Apple 官网，可以手动安装「Apple Devices」或 iTunes"), open: manual() };
    match detect() {
        State::Ok => return Ok("Apple 设备服务已在运行".into()),
        State::Stopped => {
            report(FetchEvent::Log("正在启动 Apple Mobile Device Service…".into()));
            let script = "$ErrorActionPreference='SilentlyContinue'\nforeach($n in @('Apple Mobile Device Service','AppleMobileDeviceService')){ Set-Service -Name $n -StartupType Automatic; Start-Service -Name $n }\nexit 0\n";
            win::run_elevated(script).await.map_err(InstallError::new)?;
            return if win::wait_port(Duration::from_secs(15)).await {
                Ok("Apple 设备服务已启动".into())
            } else {
                Err(InstallError::new("服务没有启动成功，请重启电脑后再试"))
            };
        }
        State::Missing => {}
    }
    if let Some(msis) = bundled_msis() {
        // 离线版：随包的 Apple 官方安装包（先核对签名，防止被替换）
        for m in &msis {
            win::check_apple_signature(m).await.map_err(|e| fail(format!("随包的安装包签名无效：{e}")))?;
        }
        report(FetchEvent::Log("正在安装随包附带的 Apple 设备驱动（请在弹出的窗口里点「是」）…".into()));
        let mut script = String::from("$ErrorActionPreference='Stop'\n");
        for m in &msis {
            script.push_str(&format!(
                "$r = (Start-Process -FilePath msiexec.exe -ArgumentList '/i', '\"{}\"', '/passive', '/norestart' -Wait -PassThru).ExitCode\nif ($r -ne 0 -and $r -ne 3010 -and $r -ne 1641) {{ exit $r }}\n",
                win::ps_quote(&m.to_string_lossy())
            ));
        }
        script.push_str("foreach($n in @('Apple Mobile Device Service','AppleMobileDeviceService')){ Start-Service -Name $n -ErrorAction SilentlyContinue }\nexit 0\n");
        win::run_elevated(&script).await.map_err(|e| fail(format!("安装没有完成：{e}")))?;
        return if win::wait_port(Duration::from_secs(20)).await {
            Ok("Apple 设备驱动已安装并在运行".into())
        } else {
            Err(fail("安装完成但服务还没有运行，请重启电脑后再试".into()))
        };
    }
    // 普通版：从 Apple 官网下载 iTunes
    let dir = std::env::temp_dir().join("CampusRun");
    let _ = std::fs::create_dir_all(&dir);
    let exe = dir.join("iTunes64Setup.exe");
    let got = win::download_itunes(&exe, report).await;
    report(FetchEvent::Progress(DownloadProgress { file: String::new(), source: String::new(), bytes: 0, total: 0, speed: 0.0, done: true }));
    got.map_err(|e| fail(format!("下载 iTunes 失败：{e}")))?;
    if let Err(e) = win::check_apple_signature(&exe).await {
        let _ = std::fs::remove_file(&exe);
        return Err(fail(format!("下载的安装程序签名校验未通过（{e}），已删除")));
    }
    report(FetchEvent::Log("iTunes 安装程序签名有效（Apple Inc.），正在启动安装…".into()));
    let script = format!(
        "$ErrorActionPreference='Stop'\n$p = Start-Process -FilePath '{}' -Wait -PassThru\nexit $p.ExitCode\n",
        win::ps_quote(&exe.to_string_lossy())
    );
    let r = win::run_plain(&script).await;
    if win::wait_port(Duration::from_secs(20)).await {
        let _ = std::fs::remove_file(&exe);
        return Ok("iTunes 已安装，Apple 设备服务在运行".into());
    }
    match r {
        Ok(()) => Err(fail("安装程序已结束，但 Apple 设备服务还没有运行；如果安装已完成，请重启电脑".into())),
        Err(e) => Err(fail(format!("安装没有完成：{e}"))),
    }
}

#[cfg(target_os = "linux")]
async fn install_inner(report: &(dyn Fn(FetchEvent) + Sync)) -> Result<String, InstallError> {
    if detect() != State::Missing {
        return Ok("usbmuxd 已安装，插上 iPhone 后会自动启动".into());
    }
    let hint = "请在终端运行 sudo apt install usbmuxd（其它发行版用对应的包管理器）";
    let Some(bundle) = linux_bundle() else { return Err(InstallError::new(hint)) };
    let Some(pkexec) = which("pkexec") else { return Err(InstallError::new(format!("没有找到 pkexec：{hint}"))) };
    report(FetchEvent::Log("正在安装随包附带的 usbmuxd（请在弹出的窗口里输入系统密码）…".into()));
    // AppImage 挂载点 root 进不去：先复制到 /tmp
    let tmp = std::env::temp_dir().join(format!("campusrun-usbmuxd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(&bundle, &tmp).map_err(|e| InstallError::new(format!("复制安装文件失败：{e}")))?;
    let script = tmp.join("install.sh");
    let out = tokio::task::spawn_blocking(move || std::process::Command::new(pkexec).arg("/bin/sh").arg(script).output())
        .await
        .map_err(|e| InstallError::new(e.to_string()))?;
    let _ = std::fs::remove_dir_all(&tmp);
    let out = out.map_err(|e| InstallError::new(format!("无法运行 pkexec：{e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("").to_string();
        let code = out.status.code().unwrap_or(-1);
        let why = if code == 126 || code == 127 { "已取消授权".to_string() } else { format!("安装脚本出错（{code}）：{err}") };
        return Err(InstallError::new(format!("{why}。{hint}")));
    }
    Ok(format!("usbmuxd 已安装到 {LINUX_PREFIX}，插上 iPhone 后会自动启动"))
}

#[cfg(not(any(windows, target_os = "linux")))]
async fn install_inner(_report: &(dyn Fn(FetchEvent) + Sync)) -> Result<String, InstallError> {
    Ok("macOS 自带 usbmuxd，无需安装驱动".into())
}

#[cfg(target_os = "linux")]
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        let ft = e.file_type()?;
        if ft.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(e.path())?;
            std::os::unix::fs::symlink(target, &t)?;
        } else {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// PowerShell 单引号字符串里的转义
    pub fn ps_quote(s: &str) -> String {
        s.replace('\'', "''")
    }

    fn encode(script: &str) -> String {
        use base64::Engine;
        let utf16: Vec<u8> = script.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        base64::engine::general_purpose::STANDARD.encode(utf16)
    }

    async fn powershell(script: String) -> Result<std::process::Output, String> {
        tokio::task::spawn_blocking(move || {
            std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encode(&script)])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("无法运行 PowerShell：{e}"))
    }

    fn exit_text(code: i32) -> String {
        match code {
            1223 => "已取消管理员授权".into(),
            1602 => "已取消安装".into(),
            1618 => "另一个安装程序正在运行，请稍后再试".into(),
            c => format!("退出码 {c}"),
        }
    }

    /// 以管理员身份运行一段 PowerShell（弹 UAC），等它结束。
    pub async fn run_elevated(script: &str) -> Result<(), String> {
        let outer = format!(
            "try {{ $p = Start-Process -FilePath powershell.exe -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-EncodedCommand','{}'; exit $p.ExitCode }} catch {{ exit 1223 }}",
            encode(script)
        );
        let out = powershell(outer).await?;
        match out.status.code() {
            Some(0) => Ok(()),
            Some(c) => Err(exit_text(c)),
            None => Err("被中断".into()),
        }
    }

    /// 用 ShellExecute 启动（安装程序自己会请求管理员权限），等它结束。
    pub async fn run_plain(script: &str) -> Result<(), String> {
        let wrapped = format!("try {{\n{script}\n}} catch {{ exit 1223 }}");
        let out = powershell(wrapped).await?;
        match out.status.code() {
            Some(0) | Some(3010) | Some(1641) => Ok(()),
            Some(c) => Err(exit_text(c)),
            None => Err("被中断".into()),
        }
    }

    /// Authenticode：签名有效，且签名证书的主体是 Apple Inc.
    pub async fn check_apple_signature(path: &Path) -> Result<(), String> {
        let script = format!(
            "$s = Get-AuthenticodeSignature -LiteralPath '{}'\nWrite-Output ([string]$s.Status)\nWrite-Output ([string]$s.SignerCertificate.Subject)\n",
            ps_quote(&path.to_string_lossy())
        );
        let out = powershell(script).await?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let status = lines.next().unwrap_or("");
        let subject = lines.next().unwrap_or("");
        super::check_signature_fields(status, subject)
    }

    pub async fn wait_port(max: Duration) -> bool {
        let end = std::time::Instant::now() + max;
        loop {
            if port_open() {
                return true;
            }
            if std::time::Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// 下载官方 iTunes 安装程序（只允许 apple.com 的主机），带进度。
    pub async fn download_itunes(dest: &Path, report: &(dyn Fn(FetchEvent) + Sync)) -> Result<(), String> {
        use std::io::Write;
        let part = dest.with_extension("exe.part");
        let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        report(FetchEvent::Log("正在从 Apple 官网下载 iTunes 安装程序（约 200 MB）…".into()));
        let started = std::time::Instant::now();
        let mut meter = sources::Meter::new(0);
        let total = std::sync::atomic::AtomicU64::new(0);
        let mut got: u64 = 0;
        let mut last: Option<std::time::Instant> = None;
        let r = {
            let mut on_start = |len: Option<u64>| {
                total.store(len.unwrap_or(0), Ordering::Relaxed);
            };
            let mut on_data = |d: &[u8]| -> Result<(), String> {
                file.write_all(d).map_err(|e| e.to_string())?;
                got += d.len() as u64;
                let now = std::time::Instant::now();
                if last.is_none_or(|t| now - t >= Duration::from_millis(200)) {
                    last = Some(now);
                    let speed = meter.sample(now - started, got);
                    report(FetchEvent::Progress(DownloadProgress {
                        file: "iTunes64Setup.exe".into(),
                        source: "Apple".into(),
                        bytes: got,
                        total: total.load(Ordering::Relaxed).max(got),
                        speed,
                        done: false,
                    }));
                }
                Ok(())
            };
            crate::net::download(
                ITUNES_URL,
                &[("User-Agent", crate::osm::USER_AGENT)],
                Duration::from_secs(30),
                &is_apple_host,
                &mut on_start,
                &mut on_data,
            )
            .await
        };
        let _ = file.flush();
        drop(file);
        if let Err(e) = r {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        if got < 50 * 1024 * 1024 {
            let _ = std::fs::remove_file(&part);
            return Err(format!("文件太小（{got} 字节），不像是 iTunes 安装程序"));
        }
        let _ = std::fs::remove_file(dest);
        std::fs::rename(&part, dest).map_err(|e| e.to_string())
    }
}

/// `Get-AuthenticodeSignature` 的 Status 与签名者主体：必须 Valid 且 O=Apple Inc.
pub fn check_signature_fields(status: &str, subject: &str) -> Result<(), String> {
    if status != "Valid" {
        return Err(format!("签名状态：{}", if status.is_empty() { "无签名" } else { status }));
    }
    let org = subject.split(',').map(str::trim).find_map(|kv| kv.strip_prefix("O=")).unwrap_or("").trim_matches('"');
    if org != "Apple Inc." {
        return Err(format!("签名者不是 Apple Inc.（{subject}）"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_hosts_only() {
        assert!(is_apple_host("www.apple.com"));
        assert!(is_apple_host("secure-appldnld.apple.com"));
        assert!(is_apple_host("apple.com"));
        assert!(is_apple_host("APPLE.COM."));
        assert!(!is_apple_host("apple.com.evil.cn"));
        assert!(!is_apple_host("notapple.com"));
        assert!(!is_apple_host("apple.com.cn"));
        assert!(!is_apple_host(""));
    }

    #[test]
    fn signature_fields() {
        let subj = "CN=Apple Inc., OU=Digital Security, O=Apple Inc., L=Cupertino, S=California, C=US";
        assert!(check_signature_fields("Valid", subj).is_ok());
        assert!(check_signature_fields("HashMismatch", subj).is_err());
        assert!(check_signature_fields("NotSigned", "").is_err());
        assert!(check_signature_fields("Valid", "CN=Apple Inc., O=Evil Corp, C=US").is_err());
        assert!(check_signature_fields("Valid", "CN=x, O=\"Apple Inc.\", C=US").is_ok());
    }
}
