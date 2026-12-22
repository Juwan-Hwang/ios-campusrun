//! CampusRun 核心库：轨迹与配速模型、场地库与分享码、OSM 查询、运行引擎、iPhone 会话、命令行。

pub mod app;
pub mod cli;
pub mod clock;
pub mod config;
#[cfg(feature = "device")]
pub mod device;
pub mod driver;
pub mod geo;
pub mod model;
pub mod net;
pub mod osm;
pub mod py;
pub mod sim;
pub mod sources;
pub mod tracks;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_URL: &str = "https://github.com/Juwan-Hwang/ios-campusrun";
