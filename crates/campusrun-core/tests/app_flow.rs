//! 界面后端完整流程（假设备）：选场地 → 就位 → 换场地/改方向自动重新就位 → 出发 →
//! 实时改距离 → 终点常驻 → 停止，连跑两次；插上即自动就位；推送事件。

use campusrun_core::app::App;
use campusrun_core::tracks;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

async fn wait(app: &App, state: &str, secs: u64) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        if app.poll(0)["state"] == state {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("waiting {state}, got {}", app.poll(0)["state"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_flow_with_fake_device() {
    std::env::set_var("CAMPUSRUN_FAKE_DEVICE", "1");
    let dir = std::env::temp_dir().join(format!("campusrun-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pushed: Arc<Mutex<Vec<Value>>> = Arc::default();
    let p2 = pushed.clone();
    let app = App::new(dir.clone(), Box::new(move |v| p2.lock().unwrap().push(v)));
    // 先关掉「插上自动就位」，手动走流程
    assert_eq!(app.save(&json!({"auto_ready": false})).await["ok"], true);
    app.spawn_background();

    assert_eq!(app.track(None, None)["empty"], true);
    assert_eq!(app.prepare(&json!({})).await["ok"], false);
    let lib = app.library();
    assert!(lib["community"].as_array().unwrap().len() >= 150);
    let cid = lib["community"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(app.select_track(&cid).await["ok"], true);
    let t = app.track(None, None);
    assert!(t["length"].as_f64().unwrap() > 200.0);
    assert_eq!(t["points"].as_array().unwrap().len(), 360);
    assert_eq!(app.save(&json!({"interval_s": 0.2, "distance_m": 40.0, "base_pace": 1.0})).await["ok"], true);

    // 起点待命时可以换场地、改方向：自动在新设置下重新就位
    assert_eq!(app.prepare(&json!({})).await["ok"], true);
    assert_eq!(app.prepare(&json!({})).await["ok"], false); // 已在运行
    wait(&app, "ready", 20).await;
    let cid2 = lib["community"][1]["id"].as_str().unwrap().to_string();
    assert_eq!(app.select_track(&cid2).await["ok"], true);
    wait(&app, "ready", 20).await;
    assert_eq!(app.config().track.unwrap().id, cid2);
    let mut cfg = serde_json::to_value(app.config()).unwrap();
    cfg["direction"] = json!("reverse");
    let r = app.save(&cfg).await;
    assert_eq!(r["ok"], true);
    assert_eq!(r["restarted"], true);
    wait(&app, "ready", 20).await;
    app.stop();
    wait(&app, "idle", 20).await;

    for _ in 0..2 {
        assert_eq!(app.prepare(&json!({})).await["ok"], true);
        wait(&app, "ready", 20).await;
        assert_eq!(app.go()["ok"], true);
        wait(&app, "running", 20).await;
        // 跑步中不能换场地
        assert_eq!(app.select_track(&cid).await["ok"], false);
        assert_eq!(app.update(&json!({"distance_m": 60}))["ok"], true);
        assert_eq!(app.update(&json!({"distance_m": 0}))["ok"], false);
        wait(&app, "holding", 60).await;
        assert!(app.poll(0)["progress"]["dist"].as_f64().unwrap() >= 59.0);
        app.stop();
        wait(&app, "idle", 20).await;
    }
    let logs = app.poll(0)["logs"].as_array().unwrap().clone();
    let texts: Vec<&str> = logs.iter().map(|l| l["text"].as_str().unwrap()).collect();
    assert!(texts.contains(&"已连接 iPhone"));
    assert!(texts.contains(&"已恢复手机真实定位"));
    assert!(texts.iter().any(|t| t.starts_with("距离改为 60 m")) || texts.iter().any(|t| t.starts_with("完成 0.06 km")));
    assert!(logs.iter().all(|l| l["t"].as_str().unwrap().len() == 8));

    // 推送：状态变化都推了，日志不重复
    tokio::time::sleep(Duration::from_millis(200)).await;
    let pushed = pushed.lock().unwrap().clone();
    let states: Vec<&str> = pushed.iter().map(|p| p["state"].as_str().unwrap()).collect();
    for s in ["connecting", "ready", "running", "holding", "idle"] {
        assert!(states.contains(&s), "{s} not pushed: {:?}", pushed.iter().map(|p| (p["state"].clone(), p["logs"].as_array().unwrap().iter().map(|l| l["text"].clone()).collect::<Vec<_>>())).collect::<Vec<_>>());
    }
    let mut ids: Vec<u64> = pushed.iter().flat_map(|p| p["logs"].as_array().unwrap().iter().map(|l| l["id"].as_u64().unwrap())).collect();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n);

    assert_eq!(app.save(&json!({"auto_ready": true})).await["ok"], true);
    app.shutdown().await;

    // 设置与场地都已落盘
    let again = App::new(dir.clone(), Box::new(|_| {}));
    assert_eq!(again.config().track.unwrap().id, cid2);
    assert_eq!(again.config().direction, "reverse");
    // 插上即自动就位（假设备一直“插着”）：启动后自动连接并停在起点
    again.spawn_background();
    wait(&again, "ready", 20).await;
    assert!(again.poll(0)["logs"].as_array().unwrap().iter().any(|l| l["text"] == "检测到 iPhone，自动定位到起点"));
    again.stop();
    wait(&again, "idle", 20).await;
    // 用户停止后不会再自动就位（要拔插一次）
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(again.poll(0)["state"], "idle");

    // 导入：社区场地的 id 会换成新的，避免覆盖社区条目
    let code = tracks::to_share_code(&tracks::community()[0]);
    let r = again.import_text(&format!("{code}\n{code}"));
    assert_eq!(r["ids"].as_array().unwrap().len(), 2);
    let r = again.import_text(&serde_json::to_string(&tracks::community()[0]).unwrap());
    assert_ne!(r["ids"][0], json!(tracks::community()[0].id));
    assert_eq!(again.library()["mine"].as_array().unwrap().len(), 3);
    assert!(again.share_code(&cid)["code"].as_str().unwrap().starts_with("CR2:"));
    assert!(again.contribute_url(&cid).unwrap().starts_with("https://github.com/Juwan-Hwang/ios-campusrun/issues/new?template=new-track.yml&title=%E6%96%B0"));
    let _ = std::fs::remove_dir_all(&dir);
}
