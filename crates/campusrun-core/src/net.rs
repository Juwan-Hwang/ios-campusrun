//! 极简 HTTPS 客户端（OSM 查询、开发者镜像下载）：支持系统代理。
//!
//! 代理来源与 Python 的 urllib 一致：环境变量 `HTTPS_PROXY` / `ALL_PROXY`（及小写，遵守 `NO_PROXY`），
//! 否则 Windows 读「Internet 选项」里的系统代理，macOS 读 `scutil --proxy`。只支持 HTTP 代理（CONNECT）；
//! 代理连不上时直接连接。每次请求都是 `Connection: close`，读到连接关闭为止。
//!
//! 所有连接都有超时：TCP 连接 [`CONNECT_TIMEOUT`]、TLS 握手 [`TLS_TIMEOUT`]，不会无声地卡住；
//! 大文件用 [`download`] 流式读取（每次读有空闲超时），便于显示进度和切换镜像。

use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

/// TCP 连接超时（国内直连被墙的地址常常是连不上而不是立即拒绝，要尽快换下一个源）。
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// TLS 握手超时（SNI 被干扰时会卡在握手）。
pub const TLS_TIMEOUT: Duration = Duration::from_secs(6);

trait Rw: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Rw for T {}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

struct Url {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(url: &str) -> Result<Url, String> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("不支持的地址：{url}"));
    };
    let (auth, path) = match rest.find(['/', '?']) {
        Some(i) if rest.as_bytes()[i] == b'/' => (&rest[..i], rest[i..].to_string()),
        Some(i) => (&rest[..i], format!("/{}", &rest[i..])),
        None => (rest, "/".to_string()),
    };
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_string(), p.parse().map_err(|_| "端口无效".to_string())?)
        }
        _ => (auth.to_string(), if https { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err(format!("地址无效：{url}"));
    }
    Ok(Url { https, host, port, path })
}

// ------------------------------------------------------------------
// 代理
// ------------------------------------------------------------------
fn env_any(names: &[&str]) -> Option<String> {
    names.iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.trim().is_empty()))
}

fn no_proxy(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.starts_with("127.") || host == "::1" {
        return true;
    }
    let Some(list) = env_any(&["NO_PROXY", "no_proxy"]) else { return false };
    list.split(',').map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase()).any(|p| {
        p == "*" || (!p.is_empty() && (host == p || host.ends_with(&format!(".{p}"))))
    })
}

/// "http://user@host:port/" / "host:port" → (host, port)。socks 等其它协议返回 None。
fn parse_proxy(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    let rest = match s.split_once("://") {
        Some((scheme, r)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => r,
        Some(_) => return None,
        None => s,
    };
    let auth = rest.split('/').next()?;
    let auth = auth.rsplit('@').next()?;
    let (h, p) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (auth, 80),
    };
    (!h.is_empty()).then(|| (h.trim_matches(['[', ']']).to_string(), p))
}

#[cfg(windows)]
fn system_proxy(https: bool) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\0".encode_utf16().collect();
    let name = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    unsafe {
        let mut enable: u32 = 0;
        let mut size = 4u32;
        let v = name("ProxyEnable");
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), v.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut enable as *mut u32).cast(), &mut size) != 0
            || enable == 0
        {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let v = name("ProxyServer");
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..len]);
        // "host:port" 或 "http=h:p;https=h:p;socks=h:p"
        if !s.contains('=') {
            return Some(s);
        }
        let want = if https { "https" } else { "http" };
        s.split(';').find_map(|kv| kv.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case(want)).map(|(_, v)| v.to_string()))
    }
}

#[cfg(target_os = "macos")]
fn system_proxy(https: bool) -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/scutil").arg("--proxy").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let p = if https { "HTTPS" } else { "HTTP" };
    let get = |k: &str| {
        text.lines().find_map(|l| {
            let (a, b) = l.split_once(" : ")?;
            (a.trim() == k).then(|| b.trim().to_string())
        })
    };
    if get(&format!("{p}Enable")).as_deref() != Some("1") {
        return None;
    }
    Some(format!("{}:{}", get(&format!("{p}Proxy"))?, get(&format!("{p}Port")).unwrap_or_else(|| "80".into())))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_proxy(_https: bool) -> Option<String> {
    None
}

fn proxy_for(u: &Url) -> Option<(String, u16)> {
    if no_proxy(&u.host) {
        return None;
    }
    let env = if u.https {
        env_any(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"])
    } else {
        env_any(&["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"])
    };
    env.or_else(|| system_proxy(u.https)).and_then(|s| parse_proxy(&s))
}

// ------------------------------------------------------------------
// 连接
// ------------------------------------------------------------------
#[allow(deprecated)] // ring 后端（与 idevice 相同），不引入 aws-lc 的 C 依赖
async fn tls(tcp: TcpStream, host: &str) -> std::io::Result<Box<dyn Rw>> {
    use std::sync::OnceLock;
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let cfg = CFG
        .get_or_init(|| {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            Arc::new(
                rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                    .with_safe_default_protocol_versions()
                    .expect("tls versions")
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(std::io::Error::other)?;
    Ok(Box::new(tokio_rustls::TlsConnector::from(cfg).connect(name, tcp).await?))
}

async fn via_proxy(u: &Url, proxy: &(String, u16)) -> std::io::Result<Box<dyn Rw>> {
    let mut tcp = tcp_connect(&proxy.0, proxy.1).await?;
    if !u.https {
        return Ok(Box::new(tcp));
    }
    let req = format!("CONNECT {h}:{p} HTTP/1.1\r\nHost: {h}:{p}\r\n\r\n", h = u.host, p = u.port);
    tcp.write_all(req.as_bytes()).await?;
    // 逐字节读到空行，不多读隧道里的数据
    let mut head = Vec::with_capacity(128);
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if tcp.read(&mut b).await? == 0 || head.len() > 8192 {
            return Err(std::io::Error::other("proxy closed"));
        }
        head.push(b[0]);
    }
    let line = String::from_utf8_lossy(&head);
    let ok = line.split_whitespace().nth(1).is_some_and(|c| c.starts_with('2'));
    if !ok {
        return Err(std::io::Error::other(format!("proxy: {}", line.lines().next().unwrap_or(""))));
    }
    tls_timeout(tcp, &u.host).await
}

fn timeout_err(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, format!("{what}超时"))
}

async fn tcp_connect(host: &str, port: u16) -> std::io::Result<TcpStream> {
    tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port))).await.map_err(|_| timeout_err("连接"))?
}

async fn tls_timeout(tcp: TcpStream, host: &str) -> std::io::Result<Box<dyn Rw>> {
    tokio::time::timeout(TLS_TIMEOUT, tls(tcp, host)).await.map_err(|_| timeout_err("TLS 握手"))?
}

async fn connect(u: &Url) -> std::io::Result<(Box<dyn Rw>, bool)> {
    if let Some(p) = proxy_for(u) {
        if let Ok(s) = tokio::time::timeout(Duration::from_secs(10), via_proxy(u, &p)).await.unwrap_or_else(|_| Err(timeout_err("代理"))) {
            return Ok((s, true));
        }
    }
    let tcp = tcp_connect(&u.host, u.port).await?;
    let _ = tcp.set_nodelay(true);
    Ok((if u.https { tls_timeout(tcp, &u.host).await? } else { Box::new(tcp) }, false))
}

fn dechunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(b.len());
    loop {
        let i = b.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&b[..i]).ok()?.split(';').next()?.trim();
        let n = usize::from_str_radix(size, 16).ok()?;
        b = &b[i + 2..];
        if n == 0 {
            return Some(out);
        }
        out.extend_from_slice(b.get(..n)?);
        b = b.get(n + 2..).unwrap_or(&[]);
    }
}

async fn once(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, String> {
    let u = parse_url(url)?;
    let (mut s, proxied) = connect(&u).await.map_err(|e| e.to_string())?;
    // 明文 HTTP 走代理时请求行要写完整地址
    let target = if proxied && !u.https { url.to_string() } else { u.path.clone() };
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", if u.port == 443 || u.port == 80 { u.host.clone() } else { format!("{}:{}", u.host, u.port) });
    if !body.is_empty() || method == "POST" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    let mut buf = req.into_bytes();
    buf.extend_from_slice(body);
    s.write_all(&buf).await.map_err(|e| e.to_string())?;
    s.flush().await.map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    // 服务器关连接时 TLS 可能缺 close_notify：已读到的数据仍然有效
    if let Err(e) = s.read_to_end(&mut raw).await {
        if raw.is_empty() {
            return Err(e.to_string());
        }
    }
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("响应不完整")?;
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let status: u16 = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).ok_or("响应无效")?;
    let headers: Vec<(String, String)> =
        lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let mut resp = Response { status, headers, body: raw[end + 4..].to_vec() };
    if resp.header("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
        resp.body = dechunk(&resp.body).ok_or("分块数据无效")?;
    } else if let Some(n) = resp.header("content-length").and_then(|n| n.parse::<usize>().ok()) {
        if resp.body.len() < n {
            return Err("下载不完整".into());
        }
        resp.body.truncate(n);
    }
    Ok(resp)
}

/// 发送请求并跟随重定向（最多 5 次）。
pub async fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, String> {
    let mut url = url.to_string();
    let mut method = method;
    let mut body = body;
    for _ in 0..=5 {
        let r = once(method, &url, headers, body).await?;
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = r.header("location") {
                url = resolve_location(&url, loc)?;
                if !matches!(r.status, 307 | 308) {
                    method = "GET";
                    body = &[];
                }
                continue;
            }
        }
        return Ok(r);
    }
    Err("重定向次数过多".into())
}

// ------------------------------------------------------------------
// 流式下载
// ------------------------------------------------------------------
/// 下载结果：最终地址（跟随重定向后）与服务器声明的长度。
#[derive(Debug, Clone)]
pub struct Downloaded {
    pub final_url: String,
    pub total: Option<u64>,
    pub bytes: u64,
}

fn host_of(url: &str) -> String {
    parse_url(url).map(|u| u.host.to_ascii_lowercase()).unwrap_or_default()
}

fn resolve_location(base: &str, loc: &str) -> Result<String, String> {
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return Ok(loc.to_string());
    }
    let u = parse_url(base)?;
    Ok(format!("{}://{}:{}{}", if u.https { "https" } else { "http" }, u.host, u.port, if loc.starts_with('/') { loc.to_string() } else { format!("/{loc}") }))
}

/// 流式 GET：数据边到边交给 `on_data`（返回 Err 即中止），每次读取最多等 `idle`。
/// 用 HTTP/1.0 请求，服务器不会用分块编码，长度以 Content-Length 或连接关闭为准。
/// `allow_host` 检查每一跳重定向的目标主机（例如只允许 apple.com）。
pub async fn download(
    url: &str,
    headers: &[(&str, &str)],
    idle: Duration,
    allow_host: &(dyn Fn(&str) -> bool + Sync),
    on_start: &mut (dyn FnMut(Option<u64>) + Send),
    on_data: &mut (dyn FnMut(&[u8]) -> Result<(), String> + Send),
) -> Result<Downloaded, String> {
    let mut url = url.to_string();
    for _ in 0..=5 {
        if !allow_host(&host_of(&url)) {
            return Err(format!("不允许的下载地址：{}", host_of(&url)));
        }
        let u = parse_url(&url)?;
        let (mut s, proxied) = connect(&u).await.map_err(|e| e.to_string())?;
        let target = if proxied && !u.https { url.clone() } else { u.path.clone() };
        let host = if u.port == 443 || u.port == 80 { u.host.clone() } else { format!("{}:{}", u.host, u.port) };
        let mut req = format!("GET {target} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\nAccept-Encoding: identity\r\n");
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        let io = async {
            s.write_all(req.as_bytes()).await?;
            s.flush().await
        };
        tokio::time::timeout(idle, io).await.map_err(|_| "发送请求超时".to_string())?.map_err(|e| e.to_string())?;
        // 读响应头
        let mut buf = vec![0u8; 64 * 1024];
        let mut head = Vec::new();
        let end = loop {
            if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if head.len() > 64 * 1024 {
                return Err("响应头过长".into());
            }
            let n = tokio::time::timeout(idle, s.read(&mut buf)).await.map_err(|_| "等待响应超时".to_string())?.map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("连接被关闭".into());
            }
            head.extend_from_slice(&buf[..n]);
        };
        let text = String::from_utf8_lossy(&head[..end]).into_owned();
        let mut lines = text.split("\r\n");
        let status: u16 = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).ok_or("响应无效")?;
        let hdrs: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
        let get = |k: &str| hdrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = get("location").ok_or("重定向缺少地址")?;
            url = resolve_location(&url, loc)?;
            continue;
        }
        if status != 200 {
            return Err(format!("HTTP Error {status}"));
        }
        let chunked = get("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked"));
        let total = if chunked { None } else { get("content-length").and_then(|n| n.parse::<u64>().ok()) };
        on_start(total);
        let mut rest = head[end + 4..].to_vec();
        let mut got: u64 = 0;
        let mut pending = Vec::new(); // 万一服务器仍用分块编码：先收齐再解码
        let mut feed = |data: &[u8], got: &mut u64, pending: &mut Vec<u8>| -> Result<bool, String> {
            if chunked {
                pending.extend_from_slice(data);
                return Ok(false);
            }
            let take = match total {
                Some(t) => (t - *got).min(data.len() as u64) as usize,
                None => data.len(),
            };
            if take > 0 {
                on_data(&data[..take])?;
                *got += take as u64;
            }
            Ok(total.is_some_and(|t| *got >= t))
        };
        let mut done = feed(&rest, &mut got, &mut pending)?;
        rest.clear();
        while !done {
            let n = match tokio::time::timeout(idle, s.read(&mut buf)).await {
                Err(_) => return Err(format!("{} 秒没有收到数据", idle.as_secs())),
                Ok(Ok(n)) => n,
                // 服务器关连接时 TLS 可能缺 close_notify：长度对上就算成功
                Ok(Err(e)) => {
                    if total.is_some_and(|t| got >= t) || (total.is_none() && !chunked && got > 0) {
                        0
                    } else {
                        return Err(e.to_string());
                    }
                }
            };
            if n == 0 {
                break;
            }
            done = feed(&buf[..n], &mut got, &mut pending)?;
        }
        if chunked {
            let body = dechunk(&pending).ok_or("分块数据无效")?;
            on_data(&body)?;
            got = body.len() as u64;
        }
        if let Some(t) = total {
            if got < t {
                return Err(format!("下载不完整（{got}/{t} 字节）"));
            }
        }
        return Ok(Downloaded { final_url: url, total, bytes: got });
    }
    Err("重定向次数过多".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_proxies() {
        let u = parse_url("https://a.b/x?y=1").unwrap();
        assert!(u.https && u.host == "a.b" && u.port == 443 && u.path == "/x?y=1");
        let u = parse_url("http://h:8080?q").unwrap();
        assert!(!u.https && u.port == 8080 && u.path == "/?q");
        assert_eq!(parse_proxy("http://u:p@127.0.0.1:7890/"), Some(("127.0.0.1".into(), 7890)));
        assert_eq!(parse_proxy("127.0.0.1:7890"), Some(("127.0.0.1".into(), 7890)));
        assert_eq!(parse_proxy("socks5://127.0.0.1:7891"), None);
        assert_eq!(dechunk(b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap(), b"abcde");
    }
}
