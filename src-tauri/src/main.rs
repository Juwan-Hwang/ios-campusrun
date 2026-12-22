//! CampusRun 桌面程序：Tauri 窗口 + campusrun-core 后端；带参数时走命令行。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use campusrun_core::app::App;
use campusrun_core::{cli, config, sim, tracks};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{Emitter, Manager, State, WebviewWindow};

struct Ui {
    app: Arc<App>,
    closing: AtomicBool,
    maxed: AtomicBool,
}

type S<'a> = State<'a, Ui>;

// ---------- 命令（名字与参数和界面里的 api.* 一一对应） ----------
#[tauri::command]
async fn bootstrap(s: S<'_>) -> Result<Value, ()> {
    Ok(s.app.bootstrap())
}
#[tauri::command]
async fn library(s: S<'_>) -> Result<Value, ()> {
    Ok(s.app.library())
}
#[tauri::command]
async fn track(s: S<'_>, direction: Option<String>, lane: Option<f64>) -> Result<Value, ()> {
    Ok(s.app.track(direction, lane.map(|l| l as i64)))
}
#[tauri::command]
async fn select_track(s: S<'_>, id: String) -> Result<Value, ()> {
    Ok(s.app.select_track(&id).await)
}
#[tauri::command]
async fn save_track(s: S<'_>, track: Value, select: Option<bool>) -> Result<Value, ()> {
    Ok(s.app.save_track(track, select.unwrap_or(true)).await)
}
#[tauri::command]
async fn delete_track(s: S<'_>, id: String) -> Result<Value, ()> {
    Ok(s.app.delete_track(&id))
}
#[tauri::command]
async fn share_code(s: S<'_>, id: String) -> Result<Value, ()> {
    Ok(s.app.share_code(&id))
}
#[tauri::command]
async fn import_text(s: S<'_>, text: String) -> Result<Value, ()> {
    Ok(s.app.import_text(&text))
}
#[tauri::command]
async fn search_places(query: String) -> Result<Value, ()> {
    Ok(match campusrun_core::osm::search_places(&query, 8).await {
        Ok(items) => json!({"ok": true, "items": items}),
        Err(e) => json!({"ok": false, "error": e}),
    })
}
#[tauri::command]
async fn find_tracks(lat: f64, lon: f64) -> Result<Value, ()> {
    Ok(match campusrun_core::osm::find_tracks(lat, lon, 2500).await {
        Ok(items) => json!({"ok": true, "items": items}),
        Err(e) => json!({"ok": false, "error": e}),
    })
}
#[tauri::command]
async fn save(s: S<'_>, cfg: Value) -> Result<Value, ()> {
    Ok(s.app.save(&cfg).await)
}
#[tauri::command]
async fn update(s: S<'_>, cfg: Value) -> Result<Value, ()> {
    Ok(s.app.update(&cfg))
}
#[tauri::command]
async fn prepare(s: S<'_>, cfg: Option<Value>) -> Result<Value, ()> {
    Ok(s.app.prepare(&cfg.unwrap_or(Value::Null)).await)
}
#[tauri::command]
async fn start(s: S<'_>, cfg: Option<Value>) -> Result<Value, ()> {
    Ok(s.app.start(&cfg.unwrap_or(Value::Null)).await)
}
#[tauri::command]
async fn go(s: S<'_>) -> Result<Value, ()> {
    Ok(s.app.go())
}
#[tauri::command]
async fn stop(s: S<'_>) -> Result<Value, ()> {
    Ok(s.app.stop())
}
#[tauri::command]
async fn test(s: S<'_>, cfg: Option<Value>) -> Result<Value, ()> {
    Ok(s.app.test(&cfg.unwrap_or(Value::Null)))
}
#[tauri::command]
async fn poll(s: S<'_>, since: Option<u64>) -> Result<Value, ()> {
    Ok(s.app.poll(since.unwrap_or(0)))
}
#[tauri::command]
async fn env_check(s: S<'_>) -> Result<Value, ()> {
    Ok(s.app.env_check())
}
#[tauri::command]
async fn install_driver(s: S<'_>) -> Result<Value, ()> {
    let r = s.app.install_driver().await;
    // 一键安装失败：打开手动安装的页面（Microsoft Store、Apple 官网）
    for u in r["open"].as_array().into_iter().flatten().filter_map(|u| u.as_str()) {
        open_url(u);
    }
    Ok(r)
}
#[tauri::command]
async fn open_repo() -> Result<(), ()> {
    open_url(campusrun_core::REPO_URL);
    Ok(())
}
#[tauri::command]
async fn contribute(s: S<'_>, id: String) -> Result<Value, ()> {
    Ok(match s.app.contribute_url(&id) {
        Ok(url) => {
            open_url(&url);
            json!({"ok": true})
        }
        Err(e) => json!({"ok": false, "error": e}),
    })
}

/// 在主线程上弹系统文件对话框（各平台对话框都要求主线程）
async fn on_main<T: Send + 'static>(w: &WebviewWindow, f: impl FnOnce(&WebviewWindow) -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let w2 = w.clone();
    w.run_on_main_thread(move || {
        let _ = tx.send(f(&w2));
    })
    .ok()?;
    rx.await.ok()
}

#[tauri::command]
async fn export_file(s: S<'_>, w: WebviewWindow, id: String) -> Result<Value, ()> {
    let Some(t) = s.app.get_track(&id) else {
        return Ok(json!({"ok": false, "error": "找不到这个场地"}));
    };
    let name = tracks::export_file_name(&t);
    let picked = on_main(&w, move |w| {
        rfd::FileDialog::new()
            .set_parent(w)
            .set_file_name(&name)
            .add_filter("场地文件 (*.json)", &["json"])
            .save_file()
    })
    .await
    .flatten();
    let Some(path) = picked else {
        return Ok(json!({"ok": false, "cancel": true}));
    };
    Ok(match std::fs::write(&path, tracks::export_json(&t)) {
        Ok(()) => json!({"ok": true, "path": path.to_string_lossy()}),
        Err(e) => json!({"ok": false, "error": format!("写入失败：{e}")}),
    })
}

#[tauri::command]
async fn import_file(s: S<'_>, w: WebviewWindow) -> Result<Value, ()> {
    let picked = on_main(&w, |w| {
        rfd::FileDialog::new()
            .set_parent(w)
            .add_filter("场地文件 (*.json;*.txt)", &["json", "txt"])
            .add_filter("所有文件 (*.*)", &["*"])
            .pick_file()
    })
    .await
    .flatten();
    let Some(path) = picked else {
        return Ok(json!({"ok": false, "cancel": true}));
    };
    match std::fs::read(&path) {
        Ok(b) => Ok(s.app.import_text(&String::from_utf8_lossy(&b))),
        Err(e) => Ok(json!({"ok": false, "error": format!("读取失败：{e}")})),
    }
}

// ---------- 自绘标题栏 ----------
#[tauri::command]
async fn win_minimize(w: WebviewWindow) -> Result<(), ()> {
    let _ = w.minimize();
    Ok(())
}
#[tauri::command]
async fn win_toggle_max(s: S<'_>, w: WebviewWindow) -> Result<bool, ()> {
    let maxed = !s.maxed.load(Ordering::SeqCst);
    let _ = if maxed { w.maximize() } else { w.unmaximize() };
    s.maxed.store(maxed, Ordering::SeqCst);
    Ok(maxed)
}
#[tauri::command]
fn win_drag(w: WebviewWindow) {
    let _ = w.start_dragging();
}
#[tauri::command]
async fn win_close(s: S<'_>, w: WebviewWindow) -> Result<(), ()> {
    close_window(&s, w);
    Ok(())
}

/// 关窗：先让手机恢复真实定位（最多 15 秒），再关。
fn close_window(s: &Ui, w: WebviewWindow) {
    if s.closing.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = s.app.clone();
    tauri::async_runtime::spawn(async move {
        app.shutdown().await;
        let _ = w.destroy();
    });
}

fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::ffi::OsStr::new(url).encode_wide().chain(Some(0)).collect();
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[cfg(target_os = "macos")]
fn hide_traffic_lights(w: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    if let Ok(ptr) = w.ns_window() {
        let win: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
        for b in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
            if let Some(btn) = win.standardWindowButton(b) {
                btn.setHidden(true);
            }
        }
    }
}

fn run_gui() {
    // 运行时：2 个工作线程足够（设备会话有自己的线程），省内存
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .thread_stack_size(1024 * 1024)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let rt: &'static tokio::runtime::Runtime = Box::leak(Box::new(rt));
    tauri::async_runtime::set(rt.handle().clone());

    let dir = config::data_dir();
    let _ = std::fs::create_dir_all(&dir);

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            bootstrap, library, track, select_track, save_track, delete_track, share_code, export_file,
            contribute, import_text, import_file, search_places, find_tracks, save, update, prepare, start,
            go, stop, test, poll, env_check, install_driver, open_repo, win_minimize, win_toggle_max, win_close, win_drag
        ])
        .setup(move |a| {
            let handle = a.handle().clone();
            let app = App::new(dir.clone(), Box::new(move |v| {
                let _ = handle.emit_to("main", "update", v);
            }));
            {
                let _g = rt.enter();
                app.spawn_background();
            }
            a.manage(Ui { app, closing: AtomicBool::new(false), maxed: AtomicBool::new(false) });

            let mut b = tauri::WebviewWindowBuilder::new(a, "main", tauri::WebviewUrl::App("index.html".into()))
                .title("CampusRun")
                .inner_size(1200.0, 780.0)
                .min_inner_size(1000.0, 680.0)
                .center()
                .background_color(tauri::window::Color(0x0A, 0x0B, 0x0D, 0xFF))
                .devtools(std::env::var_os("CAMPUSRUN_DEBUG").is_some());
            #[cfg(target_os = "macos")]
            {
                b = b.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
            }
            #[cfg(not(target_os = "macos"))]
            {
                b = b.decorations(false).shadow(false);
            }
            #[cfg(windows)]
            {
                b = b.browser_accelerator_keys(false);
            }
            let w = b.build()?;
            #[cfg(target_os = "macos")]
            hide_traffic_lights(&w);
            let _ = w;
            Ok(())
        })
        .on_window_event(|w, ev| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                let ui = w.state::<Ui>();
                if ui.closing.load(Ordering::SeqCst) {
                    return;
                }
                api.prevent_close();
                if ui.app.is_busy() {
                    if let Some(wv) = w.app_handle().get_webview_window("main") {
                        let _ = wv.eval("window.__closing && window.__closing()");
                    }
                }
                if let Some(wv) = w.app_handle().get_webview_window("main") {
                    close_window(&ui, wv);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("tauri app")
        .run(|h, ev| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &ev {
                // Cmd+Q 等：先恢复真实定位再退出
                let ui = h.state::<Ui>();
                if code.is_none() && !ui.closing.load(Ordering::SeqCst) {
                    api.prevent_exit();
                    if let Some(wv) = h.get_webview_window("main") {
                        if ui.app.is_busy() {
                            let _ = wv.eval("window.__closing && window.__closing()");
                        }
                        close_window(&ui, wv);
                    }
                }
            }
        });
}

/// 打包冒烟检查：资源与核心逻辑可用
fn selfcheck(out: Option<&str>) -> i32 {
    let mut errors = Vec::new();
    let com = tracks::community();
    if com.len() < 100 {
        errors.push(format!("community tracks: only {}", com.len()));
    }
    let cfg = config::Config { track: com.first().cloned(), ..Default::default() };
    if let Err(e) = cfg.build_track() {
        errors.push(format!("track: {e}"));
    }
    // 离线版：随包的开发者镜像（及驱动）能被找到且校验通过
    let mut notes = Vec::new();
    if std::env::var_os("CAMPUSRUN_EXPECT_OFFLINE").is_some() {
        match campusrun_core::sources::check_bundled_ddi() {
            Ok(d) => notes.push(format!("offline ddi: {}", d.display())),
            Err(e) => errors.push(format!("offline ddi: {e}")),
        }
        #[cfg(windows)]
        match campusrun_core::driver::bundled_msis() {
            Some(m) => notes.push(format!("offline driver: {} msi", m.len())),
            None => errors.push("offline driver: msi missing".into()),
        }
        #[cfg(target_os = "linux")]
        match campusrun_core::driver::linux_bundle() {
            Some(d) => notes.push(format!("offline usbmuxd: {}", d.display())),
            None => errors.push("offline usbmuxd: missing".into()),
        }
    }
    let text = if errors.is_empty() {
        std::iter::once("OK".to_string()).chain(notes).collect::<Vec<_>>().join("\n")
    } else {
        errors.join("\n")
    };
    if let Some(p) = out.filter(|p| !p.is_empty()) {
        let _ = std::fs::write(p, &text);
    }
    println!("{text}");
    i32::from(!errors.is_empty())
}

/// Windows 下的图形程序没有控制台：命令行用法时接到启动它的终端上
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE};
        // 输出已被重定向（管道/文件）时保持原样，否则接到父进程的控制台
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let prog = std::env::args()
        .next()
        .and_then(|p| std::path::Path::new(&p).file_name().map(|f| f.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "CampusRun".into());
    if let Some(i) = argv.iter().position(|a| a == "--selfcheck") {
        attach_console();
        std::process::exit(selfcheck(argv.get(i + 1).map(|s| s.as_str())));
    }
    if argv.is_empty() {
        // WebKitGTK 的 DMA-BUF 渲染器在没有合适 GPU 驱动（虚拟机、NVIDIA 等）时会白屏或多占
        // 约 150 MB 内存；界面是静态页面，用共享内存渲染足够。用户自己设置过就不覆盖。
        #[cfg(target_os = "linux")]
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
        run_gui();
        return;
    }
    attach_console();
    let args = match cli::parse(&prog, &argv) {
        Ok(a) => a,
        Err((code, text)) => {
            if code == 0 {
                print!("{text}");
            } else {
                eprint!("{text}");
            }
            std::process::exit(code);
        }
    };
    if !args.is_cli() {
        run_gui();
        return;
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
    let code = rt.block_on(async {
        if sim::fake_device_enabled() {
            cli::main_cli(&sim::FakeDevice, &args).await
        } else {
            cli::main_cli(&campusrun_core::device::RealDevice, &args).await
        }
    });
    std::process::exit(code);
}
