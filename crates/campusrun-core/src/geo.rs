//! 几何：局部切平面投影（WGS-84 椭球的子午圈/卯酉圈曲率半径）与解析的标准跑道路径。
//!
//! 跑道是「两条直道 + 两个半圆」，按弧长 s 精确参数化：任意 s 都能直接算出位置和单位切向，
//! 不经过折线采样，所以一圈长度、分道外扩、终点位置都是精确值。操场只有百米量级，
//! 在中心点的切平面里计算、最后一次性换算成经纬度，数值上稳定（误差远小于 1 mm）。

use std::f64::consts::PI;

pub type LatLon = (f64, f64);

/// WGS-84 椭球
const WGS84_A: f64 = 6378137.0;
const WGS84_F: f64 = 1.0 / 298.257223563;

/// 以 (lat0, lon0) 为原点的局部平面坐标（米）：x 向东、y 向北。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Enu {
    pub lat0: f64,
    pub lon0: f64,
    /// 每度纬度对应的米数（子午圈曲率半径 M）
    pub m_lat: f64,
    /// 每度经度对应的米数（N·cosφ）
    pub m_lon: f64,
}

impl Enu {
    pub fn new(lat0: f64, lon0: f64) -> Enu {
        let e2 = WGS84_F * (2.0 - WGS84_F);
        let (s, c) = lat0.to_radians().sin_cos();
        let w = (1.0 - e2 * s * s).sqrt();
        let m = WGS84_A * (1.0 - e2) / (w * w * w);
        let n = WGS84_A / w;
        Enu { lat0, lon0, m_lat: m * PI / 180.0, m_lon: (n * c).max(1e-3) * PI / 180.0 }
    }
    #[inline]
    pub fn to_xy(&self, lat: f64, lon: f64) -> (f64, f64) {
        ((lon - self.lon0) * self.m_lon, (lat - self.lat0) * self.m_lat)
    }
    #[inline]
    pub fn to_ll(&self, x: f64, y: f64) -> LatLon {
        (self.lat0 + y / self.m_lat, self.lon0 + x / self.m_lon)
    }
}

/// 椭球面上两点距离（Vincenty 反解，毫米级精度），用于校验与测试。
pub fn geodesic_m(a: LatLon, b: LatLon) -> f64 {
    let f = WGS84_F;
    let bb = WGS84_A * (1.0 - f);
    let l = (b.1 - a.1).to_radians();
    let u1 = ((1.0 - f) * a.0.to_radians().tan()).atan();
    let u2 = ((1.0 - f) * b.0.to_radians().tan()).atan();
    let (s1, c1) = u1.sin_cos();
    let (s2, c2) = u2.sin_cos();
    let mut lam = l;
    let (mut sin_sig, mut cos_sig, mut sig, mut cos2a, mut cos2sm);
    let mut iter = 0;
    loop {
        let (sl, cl) = lam.sin_cos();
        sin_sig = ((c2 * sl).powi(2) + (c1 * s2 - s1 * c2 * cl).powi(2)).sqrt();
        if sin_sig == 0.0 {
            return 0.0;
        }
        cos_sig = s1 * s2 + c1 * c2 * cl;
        sig = sin_sig.atan2(cos_sig);
        let sin_a = c1 * c2 * sl / sin_sig;
        cos2a = 1.0 - sin_a * sin_a;
        cos2sm = if cos2a != 0.0 { cos_sig - 2.0 * s1 * s2 / cos2a } else { 0.0 };
        let c = f / 16.0 * cos2a * (4.0 + f * (4.0 - 3.0 * cos2a));
        let prev = lam;
        lam = l + (1.0 - c) * f * sin_a * (sig + c * sin_sig * (cos2sm + c * cos_sig * (-1.0 + 2.0 * cos2sm * cos2sm)));
        iter += 1;
        if (lam - prev).abs() < 1e-13 || iter > 200 {
            break;
        }
    }
    let u_sq = cos2a * (WGS84_A * WGS84_A - bb * bb) / (bb * bb);
    let ka = 1.0 + u_sq / 16384.0 * (4096.0 + u_sq * (-768.0 + u_sq * (320.0 - 175.0 * u_sq)));
    let kb = u_sq / 1024.0 * (256.0 + u_sq * (-128.0 + u_sq * (74.0 - 47.0 * u_sq)));
    let ds = kb
        * sin_sig
        * (cos2sm
            + kb / 4.0
                * (cos_sig * (-1.0 + 2.0 * cos2sm * cos2sm)
                    - kb / 6.0 * cos2sm * (-3.0 + 4.0 * sin_sig * sin_sig) * (-3.0 + 4.0 * cos2sm * cos2sm)));
    bb * ka * (sig - ds)
}

/// 标准跑道（某一道的计量线），按弧长参数化的闭合路径。
///
/// 局部坐标里 u 沿直道方向（heading），v 垂直向左。起点在 v = -r 的直道起端，
/// 正向沿 +u 前进（从上往下看逆时针）；反向时从同一起点往相反方向跑。
#[derive(Debug, Clone)]
pub struct TrackPath {
    pub enu: Enu,
    /// 直道方向单位向量（东、北分量）
    ux: f64,
    uy: f64,
    pub straight: f64,
    pub radius: f64,
    pub length: f64,
    pub reverse: bool,
}

/// 路径上某点：局部坐标 (x, y)、单位切向 (tx, ty)，以及经纬度
#[derive(Debug, Clone, Copy)]
pub struct At {
    pub x: f64,
    pub y: f64,
    pub tx: f64,
    pub ty: f64,
}

impl TrackPath {
    /// center 为 WGS-84；heading 度；straight、radius 米（radius 已包含分道外扩）
    pub fn new(center: LatLon, heading_deg: f64, straight: f64, radius: f64, reverse: bool) -> Result<TrackPath, String> {
        if !(center.0.is_finite() && center.1.is_finite() && heading_deg.is_finite()) || !(-90.0..=90.0).contains(&center.0) {
            return Err("场地中心坐标无效".into());
        }
        if !(straight >= 0.0 && radius > 0.0 && straight.is_finite() && radius.is_finite()) {
            return Err("场地尺寸无效".into());
        }
        let (s, c) = heading_deg.to_radians().sin_cos();
        Ok(TrackPath {
            enu: Enu::new(center.0, center.1),
            ux: s,
            uy: c,
            straight,
            radius,
            length: 2.0 * straight + 2.0 * PI * radius,
            reverse,
        })
    }

    /// 弧长 s（米，可超过一圈）处的位置与切向（局部坐标）。
    pub fn at(&self, s: f64) -> At {
        let p = self.length;
        let mut s = s.rem_euclid(p);
        if self.reverse {
            s = (p - s).rem_euclid(p);
        }
        let (l, r) = (self.straight, self.radius);
        let arc = PI * r;
        // 局部 (u, v) 与切向 (du, dv)
        let (u, v, du, dv) = if s < l {
            (-l / 2.0 + s, -r, 1.0, 0.0)
        } else if s < l + arc {
            let a = -PI / 2.0 + (s - l) / r;
            let (sa, ca) = a.sin_cos();
            (l / 2.0 + r * ca, r * sa, -sa, ca)
        } else if s < 2.0 * l + arc {
            (l / 2.0 - (s - l - arc), r, -1.0, 0.0)
        } else {
            let a = PI / 2.0 + (s - 2.0 * l - arc) / r;
            let (sa, ca) = a.sin_cos();
            (-l / 2.0 + r * ca, r * sa, -sa, ca)
        };
        let (du, dv) = if self.reverse { (-du, -dv) } else { (du, dv) };
        // (u, v) → 东/北：u 方向 (ux, uy)，v 方向 (-uy, ux)
        let (vx, vy) = (-self.uy, self.ux);
        At {
            x: u * self.ux + v * vx,
            y: u * self.uy + v * vy,
            tx: du * self.ux + dv * vx,
            ty: du * self.uy + dv * vy,
        }
    }

    /// 弧长 s 处的经纬度
    pub fn latlon(&self, s: f64) -> LatLon {
        let a = self.at(s);
        self.enu.to_ll(a.x, a.y)
    }

    /// 在 s 处向行进方向右侧偏移 off 米（负数为左侧），返回 (经纬度, 局部坐标)
    pub fn offset(&self, s: f64, off: f64) -> (LatLon, (f64, f64)) {
        let a = self.at(s);
        let (x, y) = (a.x + a.ty * off, a.y - a.tx * off);
        (self.enu.to_ll(x, y), (x, y))
    }

    /// 按弧长均匀取 n 个点（局部坐标），用于界面绘制
    pub fn sample(&self, n: usize) -> Vec<(f64, f64)> {
        (0..n).map(|i| {
            let a = self.at(self.length * i as f64 / n as f64);
            (a.x, a.y)
        }).collect()
    }
}
