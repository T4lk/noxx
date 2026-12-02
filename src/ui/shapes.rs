//! The cover shapes (shapes.js): the Material 3 outlines (25 in Tauri; the heart
//! is left out at the user's request, so it never shows or morphs in), each resampled once into
//! `K` radii around its centre (a polar profile normalised to a largest radius of 1),
//! so two shapes morph by blending radii. Pure geometry, no GPUI.

use std::f32::consts::{PI, TAU};
use std::sync::LazyLock;

/// Radii per profile; profile[k] is the radius at angle `-PI + TAU * k / K`.
pub const K: usize = 360;
/// Player-bar cover (shapes.js:124-125 `HOLD_MS` / `MORPH_MS`, used by app.js:2517-2520):
/// a new shape every 2 s, morphing into it over the first 1.25 s, then holding.
pub const BAR_HOLD_MS: f32 = 2000.0;
pub const BAR_MORPH_MS: f32 = 1250.0;
/// Player-bar cover turn while playing, rad/s (app.js:2516: 2π per 36 s).
pub const BAR_SPIN: f32 = TAU / 36.0;
/// Now-playing shaped cover (nowplaying.js:233 `HOLD: 4200, MS: 1200`): hold on a
/// plain timer, then morph.
pub const NP_HOLD_MS: u64 = 4200;
pub const NP_MORPH_MS: f32 = 1200.0;

/// The four SVG scallops of riff's m3shapes.js (absolute M / C / L / Z only).
const PATHS: [&str; 4] = [
    "M112.67 465.782C116.243 462.642 118.029 461.072 119.671 459.802C143.425 441.402 176.575 441.402 200.329 459.802C201.971 461.072 203.757 462.642 207.33 465.782C208.526 466.842 209.124 467.362 209.724 467.872C218.136 474.922 228.171 479.772 238.92 481.962C239.688 482.122 240.471 482.262 242.038 482.542C246.719 483.382 249.059 483.792 251.075 484.292C280.234 491.432 300.902 517.412 301.364 547.492C301.396 549.572 301.283 551.952 301.057 556.712C300.982 558.312 300.944 559.102 300.925 559.892C300.665 570.882 303.143 581.762 308.136 591.552C308.493 592.252 308.872 592.952 309.63 594.362C311.894 598.552 313.026 600.642 313.897 602.532C326.503 629.832 319.127 662.232 295.949 681.342C294.347 682.672 292.42 684.062 288.566 686.852C287.276 687.792 286.63 688.252 286.007 688.732C277.27 695.382 270.326 704.112 265.803 714.122C265.48 714.842 265.169 715.572 264.547 717.042C262.69 721.432 261.761 723.622 260.832 725.482C247.393 752.382 217.526 766.802 188.162 760.562C186.132 760.122 183.842 759.482 179.262 758.202C177.728 757.782 176.962 757.562 176.203 757.372C165.569 754.672 154.431 754.672 143.797 757.372C143.038 757.562 142.272 757.782 140.738 758.202C136.158 759.482 133.868 760.122 131.838 760.562C102.474 766.802 72.6071 752.382 59.168 725.482C58.2388 723.622 57.3102 721.432 55.453 717.042C54.8311 715.572 54.5202 714.842 54.1975 714.122C49.6741 704.112 42.7297 695.382 33.993 688.732C33.3696 688.252 32.7244 687.792 31.434 686.852C27.5801 684.062 25.6532 682.672 24.0507 681.342C0.872993 662.232 -6.50347 629.832 6.10269 602.532C6.97419 600.642 8.10619 598.552 10.3703 594.362C11.1283 592.952 11.5074 592.252 11.8636 591.552C16.8568 581.762 19.3353 570.882 19.0745 559.892C19.0559 559.102 19.0182 558.312 18.9426 556.712C18.7168 551.952 18.6039 549.572 18.6359 547.492C19.0982 517.412 39.7665 491.432 68.9252 484.292C70.9411 483.792 73.2814 483.382 77.9618 482.542C79.5289 482.262 80.3125 482.122 81.0795 481.962C91.829 479.772 101.864 474.922 110.276 467.872C110.876 467.362 111.474 466.842 112.67 465.782Z",
    "M1468.26 13.3825C1469.99 11.9525 1470.85 11.2425 1471.64 10.6425C1490.19 -3.5475 1515.81 -3.5475 1534.36 10.6425C1535.15 11.2425 1536.01 11.9525 1537.74 13.3825C1538.51 14.0125 1538.89 14.3325 1539.27 14.6425C1548 21.5825 1558.71 25.5227 1569.82 25.8727C1570.3 25.8827 1570.8 25.8925 1571.79 25.9025C1574.02 25.9325 1575.14 25.9426 1576.12 25.9926C1599.36 27.1826 1618.98 43.8226 1624.17 66.7326C1624.39 67.7026 1624.6 68.8126 1625.02 71.0226C1625.2 72.0126 1625.29 72.5026 1625.39 72.9826C1627.66 83.9826 1633.36 93.9425 1641.64 101.423C1642.01 101.753 1642.38 102.083 1643.14 102.733C1644.83 104.203 1645.67 104.943 1646.39 105.623C1663.44 121.613 1667.89 147.113 1657.29 168.033C1656.84 168.923 1656.29 169.903 1655.2 171.863C1654.71 172.743 1654.47 173.183 1654.24 173.613C1648.99 183.503 1647.01 194.843 1648.6 205.953C1648.67 206.443 1648.75 206.933 1648.91 207.923C1649.27 210.153 1649.45 211.263 1649.57 212.253C1652.45 235.573 1639.64 257.992 1618.21 267.132C1617.3 267.522 1616.25 267.923 1614.17 268.723C1613.24 269.073 1612.77 269.253 1612.32 269.433C1602 273.603 1593.28 281.003 1587.42 290.543C1587.17 290.963 1586.92 291.393 1586.41 292.253C1585.27 294.193 1584.7 295.163 1584.16 296.003C1571.53 315.733 1547.46 324.593 1525.22 317.673C1524.28 317.383 1523.22 317.013 1521.12 316.263C1520.18 315.933 1519.71 315.763 1519.25 315.613C1508.7 312.103 1497.3 312.103 1486.75 315.613C1486.29 315.763 1485.82 315.933 1484.88 316.263C1482.78 317.013 1481.72 317.383 1480.78 317.673C1458.54 324.593 1434.47 315.733 1421.84 296.003C1421.3 295.163 1420.73 294.193 1419.59 292.253C1419.08 291.393 1418.83 290.963 1418.58 290.543C1412.72 281.003 1404 273.603 1393.68 269.433C1393.23 269.253 1392.76 269.073 1391.83 268.723C1389.75 267.923 1388.7 267.522 1387.79 267.132C1366.36 257.992 1353.55 235.573 1356.43 212.253C1356.55 211.263 1356.73 210.153 1357.09 207.923C1357.25 206.933 1357.33 206.443 1357.4 205.953C1358.99 194.843 1357.01 183.503 1351.76 173.613C1351.53 173.183 1351.29 172.743 1350.8 171.863C1349.71 169.903 1349.16 168.923 1348.71 168.033C1338.11 147.113 1342.56 121.613 1359.61 105.623C1360.33 104.943 1361.17 104.203 1362.86 102.733C1363.62 102.083 1363.99 101.753 1364.36 101.423C1372.64 93.9425 1378.34 83.9826 1380.61 72.9826C1380.71 72.5026 1380.8 72.0126 1380.98 71.0226C1381.4 68.8126 1381.61 67.7026 1381.83 66.7326C1387.02 43.8226 1406.64 27.1826 1429.88 25.9926C1430.86 25.9426 1431.98 25.9325 1434.21 25.9025C1435.2 25.8925 1435.7 25.8827 1436.18 25.8727C1447.29 25.5227 1458 21.5825 1466.73 14.6425C1467.11 14.3325 1467.49 14.0125 1468.26 13.3825Z",
    "M1950.7 453.851C1951.24 453.321 1951.51 453.051 1951.74 452.831C1964.25 441.061 1983.75 441.061 1996.26 452.831C1996.49 453.051 1996.76 453.321 1997.3 453.851C1997.63 454.161 1997.79 454.321 1997.94 454.471C2005.95 462.111 2017.28 465.141 2028.03 462.531C2028.24 462.481 2028.46 462.421 2028.9 462.311C2029.63 462.121 2030 462.031 2030.31 461.951C2047.02 458.011 2063.92 467.761 2068.86 484.211C2068.95 484.521 2069.05 484.881 2069.26 485.611C2069.38 486.051 2069.44 486.271 2069.5 486.481C2072.61 497.091 2080.91 505.391 2091.52 508.501C2091.73 508.561 2091.95 508.621 2092.39 508.741C2093.12 508.951 2093.48 509.051 2093.79 509.141C2110.24 514.081 2119.99 530.981 2116.05 547.691C2115.97 548.001 2115.88 548.371 2115.69 549.101C2115.58 549.541 2115.52 549.761 2115.47 549.971C2112.86 560.721 2115.89 572.051 2123.53 580.061C2123.68 580.211 2123.84 580.371 2124.15 580.701C2124.68 581.241 2124.95 581.511 2125.17 581.741C2136.94 594.251 2136.94 613.751 2125.17 626.261C2124.95 626.491 2124.68 626.761 2124.15 627.301C2123.84 627.631 2123.68 627.791 2123.53 627.941C2115.89 635.951 2112.86 647.281 2115.47 658.031C2115.52 658.241 2115.58 658.461 2115.69 658.901C2115.88 659.631 2115.97 660.001 2116.05 660.311C2119.99 677.021 2110.24 693.921 2093.79 698.861C2093.48 698.951 2093.12 699.051 2092.39 699.261C2091.95 699.381 2091.73 699.441 2091.52 699.501C2080.91 702.611 2072.61 710.911 2069.5 721.521C2069.44 721.731 2069.38 721.951 2069.26 722.391C2069.05 723.121 2068.95 723.481 2068.86 723.791C2063.92 740.241 2047.02 749.991 2030.31 746.051C2030 745.971 2029.63 745.881 2028.9 745.691C2028.46 745.581 2028.24 745.521 2028.03 745.471C2017.28 742.861 2005.95 745.891 1997.94 753.531C1997.79 753.681 1997.63 753.841 1997.3 754.151C1996.76 754.681 1996.49 754.951 1996.26 755.171C1983.75 766.941 1964.25 766.941 1951.74 755.171C1951.51 754.951 1951.24 754.681 1950.7 754.151C1950.37 753.841 1950.21 753.681 1950.06 753.531C1942.05 745.891 1930.72 742.861 1919.97 745.471C1919.76 745.521 1919.54 745.581 1919.1 745.691C1918.37 745.881 1918 745.971 1917.69 746.051C1900.98 749.991 1884.08 740.241 1879.14 723.791C1879.05 723.481 1878.95 723.121 1878.74 722.391C1878.62 721.951 1878.56 721.731 1878.5 721.521C1875.39 710.911 1867.09 702.611 1856.48 699.501C1856.27 699.441 1856.05 699.381 1855.61 699.261C1854.88 699.051 1854.52 698.951 1854.21 698.861C1837.76 693.921 1828.01 677.021 1831.95 660.311C1832.03 660.001 1832.12 659.631 1832.31 658.901C1832.42 658.461 1832.48 658.241 1832.53 658.031C1835.14 647.281 1832.11 635.951 1824.47 627.941C1824.32 627.791 1824.16 627.631 1823.85 627.301C1823.32 626.761 1823.05 626.491 1822.83 626.261C1811.06 613.751 1811.06 594.251 1822.83 581.741C1823.05 581.511 1823.32 581.241 1823.85 580.701C1824.16 580.371 1824.32 580.211 1824.47 580.061C1832.11 572.051 1835.14 560.721 1832.53 549.971C1832.48 549.761 1832.42 549.541 1832.31 549.101C1832.12 548.371 1832.03 548.001 1831.95 547.691C1828.01 530.981 1837.76 514.081 1854.21 509.141C1854.52 509.051 1854.88 508.951 1855.61 508.741C1856.05 508.621 1856.27 508.561 1856.48 508.501C1867.09 505.391 1875.39 497.091 1878.5 486.481C1878.56 486.271 1878.62 486.051 1878.74 485.611C1878.95 484.881 1879.05 484.521 1879.14 484.211C1884.08 467.761 1900.98 458.011 1917.69 461.951C1918 462.031 1918.37 462.121 1919.1 462.311C1919.54 462.421 1919.76 462.481 1919.97 462.531C1930.72 465.141 1942.05 462.111 1950.06 454.471C1950.21 454.321 1950.37 454.161 1950.7 453.851Z",
    "M1105.73 470.213C1165.87 444.093 1226.91 505.133 1200.79 565.273L1196.47 575.213C1188.5 593.583 1188.5 614.423 1196.47 632.793L1200.79 642.733C1226.91 702.873 1165.87 763.913 1105.73 737.793L1095.79 733.473C1077.42 725.503 1056.58 725.503 1038.21 733.473L1028.27 737.793C968.128 763.913 907.086 702.873 933.207 642.733L937.526 632.793C945.501 614.423 945.501 593.583 937.526 575.213L933.207 565.273C907.086 505.133 968.128 444.093 1028.27 470.213L1038.21 474.533C1056.58 482.503 1077.42 482.503 1095.79 474.533L1105.73 470.213Z",
];

type Pt = (f64, f64);

/// Flatten an absolute M/L/C/Z path into a closed polyline.
fn svg_polyline(d: &str) -> Vec<Pt> {
    // Tokens: command letters and numbers.
    let mut toks: Vec<Result<char, f64>> = Vec::new();
    let mut num = String::new();
    let flush = |num: &mut String, toks: &mut Vec<Result<char, f64>>| {
        if !num.is_empty() {
            if let Ok(v) = num.parse::<f64>() {
                toks.push(Err(v));
            }
            num.clear();
        }
    };
    for ch in d.chars() {
        match ch {
            'M' | 'L' | 'C' | 'Z' | 'z' => {
                flush(&mut num, &mut toks);
                toks.push(Ok(ch.to_ascii_uppercase()));
            }
            '-' if !num.is_empty() && !num.ends_with('e') => {
                flush(&mut num, &mut toks);
                num.push('-');
            }
            '0'..='9' | '.' | '-' | 'e' => num.push(ch),
            _ => flush(&mut num, &mut toks),
        }
    }
    flush(&mut num, &mut toks);
    let mut out: Vec<Pt> = Vec::new();
    let mut cmd = 'M';
    let mut i = 0;
    let mut cur: Pt = (0.0, 0.0);
    let take = |i: &mut usize, n: usize| -> Option<Vec<f64>> {
        let v: Vec<f64> = toks.get(*i..*i + n)?.iter().filter_map(|t| t.err()).collect();
        (v.len() == n).then(|| {
            *i += n;
            v
        })
    };
    while i < toks.len() {
        if let Ok(c) = toks[i] {
            cmd = c;
            i += 1;
            if c == 'Z' {
                continue;
            }
        }
        match cmd {
            'M' | 'L' => {
                let Some(v) = take(&mut i, 2) else { break };
                cur = (v[0], v[1]);
                out.push(cur);
            }
            'C' => {
                let Some(v) = take(&mut i, 6) else { break };
                let (p0, p1, p2, p3) = (cur, (v[0], v[1]), (v[2], v[3]), (v[4], v[5]));
                for s in 1..=24 {
                    let t = s as f64 / 24.0;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    out.push((a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1));
                }
                cur = p3;
            }
            _ => i += 1,
        }
    }
    out
}

/// A closed polyline from a polar generator (shapes.js polarPath): `N` radii, softened
/// by `soften` passes of a cyclic box blur.
fn polar_polyline(f: impl Fn(f64) -> f64, soften: usize) -> Vec<Pt> {
    const N: usize = 720;
    let tau = std::f64::consts::TAU;
    let mut r: Vec<f64> = (0..N).map(|i| f(i as f64 / N as f64 * tau)).collect();
    for _ in 0..soften {
        let w = 6i64;
        r = (0..N)
            .map(|i| (-w..=w).map(|k| r[((i as i64 + k).rem_euclid(N as i64)) as usize]).sum::<f64>() / (2 * w + 1) as f64)
            .collect();
    }
    (0..N)
        .map(|i| {
            let a = i as f64 / N as f64 * tau;
            (500.0 + a.cos() * r[i] * 300.0, 500.0 + a.sin() * r[i] * 300.0)
        })
        .collect()
}

/// Resample a closed outline into `K` radii around its bounding-box centre,
/// normalised so the largest is 1 (shapes.js build()).
pub fn profile_of(poly: &[Pt]) -> Vec<f32> {
    let n_in = poly.len();
    if n_in < 3 {
        return vec![1.0; K];
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in poly {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    // Cumulative length, closing back to the start.
    let mut cum = vec![0.0f64; n_in + 1];
    for i in 0..n_in {
        let (a, b) = (poly[i], poly[(i + 1) % n_in]);
        cum[i + 1] = cum[i] + ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    }
    let total = cum[n_in];
    const N: usize = 1440;
    let pi = std::f64::consts::PI;
    let mut angles = vec![0.0f64; N];
    let mut radii = vec![0.0f64; N];
    let (mut prev, mut acc, mut seg) = (0.0f64, 0.0f64, 0usize);
    for i in 0..N {
        let l = total * i as f64 / N as f64;
        while seg < n_in - 1 && cum[seg + 1] < l {
            seg += 1;
        }
        let (a, b) = (poly[seg], poly[(seg + 1) % n_in]);
        let len = cum[seg + 1] - cum[seg];
        let f = if len > 0.0 { (l - cum[seg]) / len } else { 0.0 };
        let pt = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
        let ang = (pt.1 - cy).atan2(pt.0 - cx);
        if i == 0 {
            acc = ang;
        } else {
            let mut delta = ang - prev;
            while delta > pi {
                delta -= 2.0 * pi;
            }
            while delta < -pi {
                delta += 2.0 * pi;
            }
            acc += delta;
        }
        prev = ang;
        angles[i] = acc;
        radii[i] = (pt.0 - cx).hypot(pt.1 - cy);
    }
    if angles[N - 1] < angles[0] {
        angles.reverse();
        radii.reverse();
    }
    let start = angles[0];
    let span = 2.0 * pi;
    let mut out = vec![0.0f64; K];
    let mut j = 0usize;
    for (k, o) in out.iter_mut().enumerate() {
        let theta = -pi + span * k as f64 / K as f64;
        let theta = start + (theta - start).rem_euclid(span);
        if theta < angles[j] {
            j = 0;
        }
        while j < N - 1 && angles[j + 1] <= theta {
            j += 1;
        }
        let (a0, r0) = (angles[j], radii[j]);
        let (a1, r1) = if j < N - 1 { (angles[j + 1], radii[j + 1]) } else { (start + span, radii[0]) };
        let f = if a1 > a0 { (theta - a0) / (a1 - a0) } else { 0.0 };
        *o = r0 + (r1 - r0) * f.clamp(0.0, 1.0);
    }
    let max = out.iter().cloned().fold(0.0, f64::max).max(1e-9);
    out.iter().map(|r| (r / max) as f32).collect()
}

fn poly(n: f64, rot: f64) -> impl Fn(f64) -> f64 {
    move |a| {
        let s = std::f64::consts::TAU / n;
        let t = (a - rot).rem_euclid(s) - s / 2.0;
        (std::f64::consts::PI / n).cos() / t.cos()
    }
}
fn star(n: f64, inner: f64) -> impl Fn(f64) -> f64 {
    move |a| {
        let s = std::f64::consts::TAU / n;
        let t = ((a + std::f64::consts::FRAC_PI_2).rem_euclid(s) - s / 2.0).abs() / (s / 2.0);
        inner + (1.0 - inner) * (1.0 - t)
    }
}
fn superellipse(p: f64) -> impl Fn(f64) -> f64 {
    move |a| (a.cos().abs().powf(p) + a.sin().abs().powf(p)).powf(-1.0 / p)
}
fn cookie(n: f64, amp: f64) -> impl Fn(f64) -> f64 {
    move |a| 1.0 + amp * (n * a).cos()
}
fn petals(n: f64, depth: f64) -> impl Fn(f64) -> f64 {
    move |a| 1.0 - depth + depth * ((n * a) / 2.0).cos().abs().powf(0.6)
}

/// Every shape's profile, built once.
pub static PROFILES: LazyLock<Vec<Vec<f32>>> = LazyLock::new(|| {
    let q = std::f64::consts::FRAC_PI_4;
    let up = -std::f64::consts::FRAC_PI_2;
    let mut v: Vec<Vec<f32>> = PATHS.iter().map(|d| profile_of(&svg_polyline(d))).collect();
    let gens: Vec<Vec<Pt>> = vec![
        polar_polyline(|_| 1.0, 0),            // circle
        polar_polyline(superellipse(4.0), 0),  // squircle
        polar_polyline(superellipse(2.6), 0),  // soft square
        polar_polyline(poly(3.0, up), 3),      // rounded triangle
        polar_polyline(poly(4.0, q), 3),       // rounded diamond
        polar_polyline(poly(5.0, up), 3),      // pentagon
        polar_polyline(poly(6.0, up), 3),      // hexagon
        polar_polyline(poly(8.0, up), 2),      // octagon
        polar_polyline(star(5.0, 0.55), 3),    // star
        polar_polyline(star(8.0, 0.72), 2),    // sunny
        polar_polyline(star(12.0, 0.8), 1),    // very sunny
        polar_polyline(star(16.0, 0.86), 1),   // burst
        polar_polyline(cookie(6.0, 0.07), 0),  // 6-bump cookie
        polar_polyline(cookie(9.0, 0.06), 0),  // 9-bump cookie
        polar_polyline(cookie(12.0, 0.05), 0), // 12-bump cookie
        polar_polyline(petals(4.0, 0.35), 2),  // 4-leaf clover
        polar_polyline(petals(8.0, 0.3), 1),   // 8-leaf clover
        polar_polyline(petals(5.0, 0.28), 1),  // flower
        polar_polyline(petals(3.0, 0.3), 2),   // trefoil
        polar_polyline(star(4.0, 0.62), 4),    // soft 4-point star
    ];
    v.extend(gens.iter().map(|p| profile_of(p)));
    v
});

/// Names for the shape picker, in [`PROFILES`] order (the four SVG outlines of
/// riff's m3shapes.js first, then the generated ones as commented in shapes.js:37-60).
pub const NAMES: [&str; 24] = [
    "Soft burst",
    "Scallop",
    "Gear",
    "Puffy square",
    "Circle",
    "Squircle",
    "Soft square",
    "Rounded triangle",
    "Rounded diamond",
    "Pentagon",
    "Hexagon",
    "Octagon",
    "Star",
    "Sunny",
    "Very sunny",
    "Burst",
    "6-bump cookie",
    "9-bump cookie",
    "12-bump cookie",
    "4-leaf clover",
    "8-leaf clover",
    "Flower",
    "Trefoil",
    "Soft 4-point star",
];

pub fn count() -> usize {
    PROFILES.len()
}

/// easeInOutCubic (shapes.js ease).
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// Radius (0..1) at `angle` of the shape `e` of the way from profile `a` to `b`.
pub fn radius_at(a: &[f32], b: &[f32], e: f32, angle: f32) -> f32 {
    let f = (angle + PI) / TAU * K as f32;
    let fl = f.floor();
    let i0 = (fl as i64).rem_euclid(K as i64) as usize;
    let i1 = (i0 + 1) % K;
    let w = f - fl;
    let r0 = a[i0] + (b[i0] - a[i0]) * e;
    let r1 = a[i1] + (b[i1] - a[i1]) * e;
    r0 + (r1 - r0) * w
}

/// The outline as `n` points around (`cx`, `cy`): radius `scale * r(θ)`, turned by `rot`.
pub fn outline(a: &[f32], b: &[f32], e: f32, cx: f32, cy: f32, scale: f32, rot: f32, n: usize) -> Vec<(f32, f32)> {
    (0..n)
        .map(|k| {
            let th = -PI + TAU * k as f32 / n as f32;
            let r = radius_at(a, b, e, th) * scale;
            (cx + (th + rot).cos() * r, cy + (th + rot).sin() * r)
        })
        .collect()
}

/// Picks the next shape: random, never one of the last few shown (shapes.js next()).
pub struct Picker {
    history: Vec<usize>,
    seed: u64,
}

impl Picker {
    pub fn new(seed: u64) -> Self {
        Picker { history: vec![0], seed: seed | 1 }
    }
    pub fn rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.seed;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn next(&mut self, current: usize, total: usize) -> usize {
        if self.history.last() != Some(&current) {
            self.history.push(current);
        }
        let keep = 8.min(2.max(total.saturating_sub(2)));
        let recent: Vec<usize> = self.history.iter().rev().take(keep).cloned().collect();
        let options: Vec<usize> = (0..total).filter(|i| !recent.contains(i)).collect();
        let chosen = if options.is_empty() { 0 } else { options[(self.rand() % options.len() as u64) as usize] };
        self.history.push(chosen);
        if self.history.len() > 10 {
            self.history.remove(0);
        }
        chosen
    }
}

/// The player-bar timeline (app.js:2515-2520 drawCover): the clock only runs while
/// playing; every `BAR_HOLD_MS` a new target is picked and the shape morphs into it
/// over the first `BAR_MORPH_MS`, then holds. Starts on shape 0 (app.js:2479).
pub struct BarMorph {
    pub from: usize,
    pub to: usize,
    clock: f32,
    start: f32,
}

impl BarMorph {
    pub fn new() -> Self {
        BarMorph { from: 0, to: 0, clock: 0.0, start: 0.0 }
    }
    /// Moves the clock `ms` on (0 while paused) and starts the next morph when due.
    pub fn advance(&mut self, ms: f32, picker: &mut Picker) {
        self.clock += ms;
        if self.clock - self.start >= BAR_HOLD_MS {
            self.from = self.to;
            self.to = picker.next(self.from, count());
            self.start = self.clock;
        }
    }
    /// Morphing off: stay on `shape`, or on the shape being morphed into.
    pub fn pin(&mut self, shape: Option<usize>) {
        let keep = shape.filter(|s| *s < count()).unwrap_or(self.to);
        self.from = keep;
        self.to = keep;
    }
    /// Eased 0..1 progress from `from` to `to`.
    pub fn e(&self) -> f32 {
        ease(((self.clock - self.start) / BAR_MORPH_MS).min(1.0))
    }
    pub fn profiles(&self) -> (&'static [f32], &'static [f32]) {
        (&PROFILES[self.from], &PROFILES[self.to])
    }
}

/// Where the now-playing timeline is (nowplaying.js:229-269).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NpPhase {
    /// Not scheduled (paused, hidden, motion off).
    Idle,
    /// Holding until the instant, on a plain timer: no frames.
    Hold(std::time::Instant),
    /// Morphing since the instant, one frame per slot.
    Morph(std::time::Instant),
}

/// What the now-playing timeline needs next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NpNeed {
    Nothing,
    /// One frame at this instant (the end of a hold).
    At(std::time::Instant),
    /// A frame every slot (morphing).
    Frames,
}

/// The now-playing timeline (nowplaying.js:229-269): starts on a random shape, holds
/// `NP_HOLD_MS` while wanted (playing, shown, motion on), then morphs into a new
/// shape over `NP_MORPH_MS`; a morph that has started runs to its end.
pub struct NpMorph {
    pub from: usize,
    pub to: usize,
    pub phase: NpPhase,
    e: f32,
}

impl NpMorph {
    /// `first`: the random start shape (nowplaying.js:265 `kick`).
    pub fn new(first: usize) -> Self {
        NpMorph { from: first, to: first, phase: NpPhase::Idle, e: 0.0 }
    }
    /// Moves the timeline to `now`; `wanted` is nowplaying.js:243 `wanted()`.
    pub fn step(&mut self, now: std::time::Instant, wanted: bool, picker: &mut Picker) -> NpNeed {
        let hold = std::time::Duration::from_millis(NP_HOLD_MS);
        loop {
            match self.phase {
                NpPhase::Idle => {
                    self.e = 0.0;
                    if !wanted {
                        return NpNeed::Nothing;
                    }
                    self.phase = NpPhase::Hold(now + hold);
                }
                NpPhase::Hold(until) => {
                    self.e = 0.0;
                    if !wanted {
                        self.phase = NpPhase::Idle;
                        return NpNeed::Nothing;
                    }
                    if now < until {
                        return NpNeed::At(until);
                    }
                    self.to = picker.next(self.from, count());
                    self.phase = NpPhase::Morph(now);
                }
                NpPhase::Morph(start) => {
                    let p = now.saturating_duration_since(start).as_secs_f32() * 1000.0 / NP_MORPH_MS;
                    if p < 1.0 {
                        self.e = ease(p);
                        return NpNeed::Frames;
                    }
                    self.from = self.to;
                    self.e = 0.0;
                    self.phase = if wanted { NpPhase::Hold(now + hold) } else { NpPhase::Idle };
                    return match self.phase {
                        NpPhase::Hold(until) => NpNeed::At(until),
                        _ => NpNeed::Nothing,
                    };
                }
            }
        }
    }
    /// The cover left the screen: a running morph jumps to its end (Tauri finishes it
    /// unseen) and nothing is scheduled until it is shown again.
    pub fn hide(&mut self) {
        if let NpPhase::Morph(_) = self.phase {
            self.from = self.to;
        }
        self.e = 0.0;
        self.phase = NpPhase::Idle;
    }
    /// Morphing off: stay on `shape`, or on the shape being morphed into.
    pub fn pin(&mut self, shape: Option<usize>) {
        let keep = shape.filter(|s| *s < count()).unwrap_or(self.to);
        self.from = keep;
        self.to = keep;
        self.e = 0.0;
        self.phase = NpPhase::Idle;
    }
    pub fn e(&self) -> f32 {
        self.e
    }
    pub fn profiles(&self) -> (&'static [f32], &'static [f32]) {
        (&PROFILES[self.from], &PROFILES[self.to])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_24_normalised_shapes() {
        // shapes.js has 25; the heart was dropped at the user's request.
        assert_eq!(count(), 24);
        for (i, p) in PROFILES.iter().enumerate() {
            assert_eq!(p.len(), K);
            let max = p.iter().cloned().fold(0.0, f32::max);
            let min = p.iter().cloned().fold(f32::MAX, f32::min);
            assert!((max - 1.0).abs() < 1e-4, "shape {i} max {max}");
            assert!(min > 0.3, "shape {i} min {min}");
            assert!(p.iter().all(|r| r.is_finite()));
        }
    }

    #[test]
    fn circle_is_round_and_squircle_has_corners() {
        let circle = &PROFILES[4];
        assert!(circle.iter().all(|r| (r - 1.0).abs() < 0.01));
        let sq = &PROFILES[5];
        // Corners (45°) stick out further than the sides (0°).
        let at = |deg: f32| radius_at(sq, sq, 0.0, deg.to_radians());
        assert!(at(45.0) > at(0.0) + 0.05, "{} vs {}", at(45.0), at(0.0));
    }

    #[test]
    fn star_tips_sit_either_side_of_the_top() {
        // shapes.js star(): a notch straight up, the tips half a point away.
        let star = &PROFILES[12];
        let up = radius_at(star, star, 0.0, -PI / 2.0);
        let tip = radius_at(star, star, 0.0, -PI / 2.0 + TAU / 10.0);
        assert!(tip > 0.95 && up < 0.7, "{up} {tip}");
    }

    #[test]
    fn svg_scallop_parses_into_a_closed_outline() {
        let pts = svg_polyline(PATHS[3]);
        assert!(pts.len() > 100);
        let p = profile_of(&pts);
        let min = p.iter().cloned().fold(f32::MAX, f32::min);
        assert!(min > 0.6 && min < 0.99, "{min}");
    }

    #[test]
    fn blending_interpolates_radii() {
        let (a, b) = (&PROFILES[4], &PROFILES[12]);
        for k in [0.0f32, 1.0, 2.5] {
            let r = radius_at(a, b, 0.5, k);
            let (ra, rb) = (radius_at(a, a, 0.0, k), radius_at(b, b, 0.0, k));
            assert!((r - (ra + rb) / 2.0).abs() < 1e-5);
        }
        // Wraps around at ±π.
        assert!((radius_at(a, b, 0.3, PI) - radius_at(a, b, 0.3, -PI)).abs() < 1e-3);
    }

    #[test]
    fn ease_is_monotonic_and_pinned() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.5).abs() < 1e-6);
        let mut last = 0.0;
        for i in 0..=100 {
            let v = ease(i as f32 / 100.0);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn pinned_shapes_stay_put() {
        assert_eq!(NAMES.len(), count());
        let mut p = Picker::new(1);
        let mut m = BarMorph::new();
        m.advance(2100.0, &mut p);
        let to = m.to;
        m.pin(None);
        assert_eq!((m.from, m.to), (to, to));
        m.pin(Some(9));
        assert_eq!((m.from, m.to), (9, 9));
        m.pin(Some(99));
        assert_eq!((m.from, m.to), (9, 9), "out of range keeps the current one");
        let mut n = NpMorph::new(2);
        n.pin(Some(4));
        assert_eq!((n.from, n.to, n.e(), n.phase), (4, 4, 0.0, NpPhase::Idle));
    }

    #[test]
    fn outline_of_a_circle() {
        let c = &PROFILES[4];
        let o = outline(c, c, 0.0, 50.0, 50.0, 10.0, 0.0, 360);
        assert_eq!(o.len(), 360);
        assert!(o.iter().all(|p| (((p.0 - 50.0).powi(2) + (p.1 - 50.0).powi(2)).sqrt() - 10.0).abs() < 0.1));
    }

    #[test]
    fn picker_avoids_recent_shapes() {
        let mut p = Picker::new(42);
        let mut cur = 0;
        let mut seen = vec![cur];
        for _ in 0..8 {
            cur = p.next(cur, 24);
            assert!(!seen.iter().rev().take(7).any(|&s| s == cur), "{cur} in {seen:?}");
            seen.push(cur);
        }
    }

    #[test]
    fn bar_morphs_first_then_holds() {
        // app.js:2517-2520: shape 0 for the first 2 s, then a new target every 2 s,
        // reached after 1.25 s and held for the rest.
        let mut p = Picker::new(7);
        let mut m = BarMorph::new();
        m.advance(1000.0, &mut p);
        assert_eq!((m.from, m.to), (0, 0));
        m.advance(1000.0, &mut p);
        let b = m.to;
        assert_eq!(m.from, 0);
        assert_ne!(b, 0);
        assert_eq!(m.e(), 0.0);
        m.advance(625.0, &mut p);
        assert!((m.e() - 0.5).abs() < 1e-5);
        m.advance(625.0, &mut p);
        assert_eq!(m.e(), 1.0);
        m.advance(700.0, &mut p);
        assert_eq!(m.e(), 1.0, "holds");
        m.advance(50.0, &mut p);
        assert_eq!(m.from, b);
        assert_eq!(m.e(), 0.0);
        // Paused: the clock does not move.
        let e = m.e();
        m.advance(0.0, &mut p);
        assert_eq!(m.e(), e);
    }

    #[test]
    fn np_holds_without_frames_then_morphs() {
        use std::time::{Duration, Instant};
        let mut p = Picker::new(3);
        let t0 = Instant::now();
        let mut m = NpMorph::new(5);
        assert_eq!(m.step(t0, false, &mut p), NpNeed::Nothing);
        let hold_end = t0 + Duration::from_millis(NP_HOLD_MS);
        assert_eq!(m.step(t0, true, &mut p), NpNeed::At(hold_end));
        assert_eq!(m.step(t0 + Duration::from_millis(2000), true, &mut p), NpNeed::At(hold_end));
        assert_eq!(m.e(), 0.0);
        assert_eq!(m.step(hold_end, true, &mut p), NpNeed::Frames);
        assert_ne!(m.to, 5);
        let to = m.to;
        assert_eq!(m.step(hold_end + Duration::from_millis(600), false, &mut p), NpNeed::Frames, "a started morph finishes");
        assert!((m.e() - 0.5).abs() < 1e-4);
        assert_eq!(m.step(hold_end + Duration::from_millis(1200), false, &mut p), NpNeed::Nothing);
        assert_eq!((m.from, m.to, m.e()), (to, to, 0.0));
        // Pausing during a hold cancels it; hiding mid-morph lands on the target.
        assert!(matches!(m.step(t0, true, &mut p), NpNeed::At(_)));
        assert_eq!(m.step(t0, false, &mut p), NpNeed::Nothing);
        m.phase = NpPhase::Morph(t0);
        m.to = 1;
        m.hide();
        assert_eq!((m.from, m.phase), (1, NpPhase::Idle));
    }
}
