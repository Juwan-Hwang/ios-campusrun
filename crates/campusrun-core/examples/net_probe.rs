//! 手动联网检查（地点搜索、跑道识别、开发者镜像下载）：cargo run -p campusrun-core --example net_probe
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let t = std::time::Instant::now();
    match campusrun_core::osm::search_places("四川大学", 3).await {
        Ok(v) => println!("search ok: {} ({:?})", v.len(), t.elapsed()),
        Err(e) => println!("search err: {e}"),
    }
    let t = std::time::Instant::now();
    match campusrun_core::osm::find_tracks(30.6422974, 104.0648475, 2500).await {
        Ok(v) => println!("tracks ok: {} ({:?})", v.len(), t.elapsed()),
        Err(e) => println!("tracks err: {e} ({:?})", t.elapsed()),
    }
    let url = "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/ddi-27C47/PersonalizedImages/Xcode_iOS_DDI_Personalized/BuildManifest.plist";
    match campusrun_core::net::request("GET", url, &[("User-Agent", campusrun_core::osm::USER_AGENT)], &[]).await {
        Ok(r) => println!("ddi manifest: HTTP {} {} bytes", r.status, r.body.len()),
        Err(e) => println!("ddi err: {e}"),
    }
}
