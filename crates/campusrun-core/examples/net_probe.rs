//! 手动联网检查：cargo run -p campusrun-core --example net_probe [--full]
//! 地点搜索、跑道识别、每个开发者镜像源（小文件全部校验；--full 时每个源再下一遍 Image.dmg）、
//! 卫星图各个源、iTunes 官方下载地址的重定向（只允许 apple.com）。
use campusrun_core::sources::{self, FetchEvent, Meter};
use std::time::{Duration, Instant};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let full = std::env::args().any(|a| a == "--full");
    let t = Instant::now();
    match campusrun_core::osm::search_places("四川大学", 3).await {
        Ok(v) => println!("search ok: {} ({:?}) last-good={:?}", v.len(), t.elapsed(), sources::last_good("geocode")),
        Err(e) => println!("search err: {e}"),
    }
    let t = Instant::now();
    match campusrun_core::osm::find_tracks(30.6422974, 104.0648475, 2500).await {
        Ok(v) => println!("tracks ok: {} ({:?})", v.len(), t.elapsed()),
        Err(e) => println!("tracks err: {e} ({:?})", t.elapsed()),
    }

    let dir = std::env::temp_dir().join("campusrun-net-probe");
    let _ = std::fs::remove_dir_all(&dir);
    let kind = "Xcode_iOS_DDI_Personalized";
    for src in sources::ddi_sources() {
        let names: &[&str] = if full { &["Image.dmg.trustcache", "BuildManifest.plist", "Image.dmg"] } else { &["Image.dmg.trustcache", "BuildManifest.plist"] };
        for name in names {
            let f = sources::ddi_file(kind, name).unwrap();
            let t = Instant::now();
            let mut m = Meter::new(f.size);
            let r = sources::fetch_one(std::slice::from_ref(&src), kind, name, &dir.join(&src.id).join(name), f.size, f.sha256, &mut m, Instant::now(), &|e| {
                if let FetchEvent::Log(l) = e {
                    eprintln!("    {l}");
                }
            })
            .await;
            let secs = t.elapsed().as_secs_f64();
            match r {
                Ok(_) => println!("ddi {:<14} {:<22} OK  {:>9} B  {:>6.2}s  {}/s", src.id, name, f.size, secs, sources::human_bytes(f.size as f64 / secs)),
                Err(e) => println!("ddi {:<14} {:<22} ERR {e} ({secs:.1}s)", src.id, name),
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);

    let tiles = [
        ("esri", "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/17/53660/103203"),
        ("esri-services", "https://services.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/17/53660/103203"),
        ("esri-clarity", "https://clarity.maptiles.arcgis.com/arcgis/rest/services/World_Imagery/MapServer/tile/17/53660/103203"),
        ("eox", "https://tiles.maps.eox.at/wmts/1.0.0/s2cloudless-2023_3857/default/g/17/53660/103203.jpg"),
    ];
    for (id, url) in tiles {
        let t = Instant::now();
        let mut n = 0usize;
        let r = campusrun_core::net::download(url, &[("User-Agent", campusrun_core::osm::USER_AGENT)], Duration::from_secs(10), &|_| true, &mut |_| {}, &mut |d| {
            n += d.len();
            Ok(())
        })
        .await;
        match r {
            Ok(d) => println!("tile {id:<14} OK {n} B ({:?}) via {}", t.elapsed(), d.final_url),
            Err(e) => println!("tile {id:<14} ERR {e}"),
        }
    }

    // iTunes：只看重定向链与长度，不下载全文
    let t = Instant::now();
    let mut len = None;
    let hosts = std::sync::Mutex::new(Vec::<String>::new());
    let r = campusrun_core::net::download(
        campusrun_core::driver::ITUNES_URL,
        &[("User-Agent", campusrun_core::osm::USER_AGENT)],
        Duration::from_secs(15),
        &|h: &str| {
            hosts.lock().unwrap().push(h.to_string());
            campusrun_core::driver::is_apple_host(h)
        },
        &mut |l| len = l,
        &mut |_| Err("stop".into()),
    )
    .await;
    println!("itunes: {:?} hosts={:?} length={len:?} ({:?})", r.map(|d| d.final_url), hosts.lock().unwrap(), t.elapsed());
}
