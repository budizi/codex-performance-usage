//! GDI painting for the compact harness bar and its three detail cards.
//!
//! This module only paints into a caller-owned (double-buffered) HDC. Window
//! creation, hit testing, mouse state and placement belong to the caller.
//! Context categories come only from the latest request.

use crate::model::Stats;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::DrawTextW;
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, GetStockObject,
    Polygon, RestoreDC, RoundRect, SaveDC, SelectClipRgn, SelectObject, SetBkMode, SetTextColor,
    HDC, HGDIOBJ,
};

// ---------------------------------------------------------------------------
// GDI constants and resources
// ---------------------------------------------------------------------------

const PS_SOLID: i32 = 0;
const TRANSPARENT: i32 = 1;
const STOCK_NULL_BRUSH: i32 = 5;
const STOCK_NULL_PEN: i32 = 8;

const DT_LEFT: u32 = 0x0000;
const DT_RIGHT: u32 = 0x0002;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0800;
const DT_END_ELLIPSIS: u32 = 0x8000;

const FONT_FACE: &str = "Segoe UI";
const FONT_WEIGHT_NORMAL: i32 = 400;
const FONT_WEIGHT_BOLD: i32 = 500;

const BAR_HEIGHT_DIP: f64 = 26.0;
const BAR_MAX_WIDTH_DIP: f64 = 424.0;
const DETAIL_WIDTH_DIP: f64 = 312.0;
const DETAIL_HEIGHT_DIP: f64 = 224.0;

/// One owner for a created GDI object. Stock objects must not be wrapped.
struct Obj(HGDIOBJ);

impl Obj {
    fn new(handle: HGDIOBJ) -> Option<Self> {
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }
}

impl Drop for Obj {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}

/// Selects an object and restores the previous object before the owner drops.
struct Pick {
    dc: HDC,
    old: HGDIOBJ,
}

impl Pick {
    fn new(dc: HDC, object: HGDIOBJ) -> Self {
        let old = unsafe { SelectObject(dc, object) };
        Self { dc, old }
    }
}

impl Drop for Pick {
    fn drop(&mut self) {
        if !self.old.is_null() {
            unsafe {
                SelectObject(self.dc, self.old);
            }
        }
    }
}

fn stock(id: i32) -> HGDIOBJ {
    unsafe { GetStockObject(id) }
}

fn norm_dpi(dpi: u32) -> u32 {
    if dpi == 0 {
        96
    } else {
        dpi.clamp(48, 768)
    }
}

fn px(dip: f64, dpi: u32) -> i32 {
    (dip * dpi as f64 / 96.0).round() as i32
}

fn make_font(dip_size: f64, weight: i32, dpi: u32) -> Option<Obj> {
    font_face(FONT_FACE, dip_size, 0., weight, dpi)
}

fn font_face(family: &str, dip_size: f64, avg_width: f64, weight: i32, dpi: u32) -> Option<Obj> {
    let face: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
    let height = -px(dip_size, dpi).max(1);
    let handle = unsafe {
        CreateFontW(
            height,
            px(avg_width, dpi),
            0,
            0,
            weight,
            0,
            0,
            0,
            1, // DEFAULT_CHARSET
            0,
            0,
            4, // Grayscale antialiasing also works on rotated displays
            0,
            face.as_ptr(),
        )
    };
    Obj::new(handle)
}

fn fill_rect(dc: HDC, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    if let Some(brush) = Obj::new(unsafe { CreateSolidBrush(color) }) {
        unsafe {
            let r = RECT {
                left: x0,
                top: y0,
                right: x1,
                bottom: y1,
            };
            windows_sys::Win32::Graphics::Gdi::FillRect(dc, &r, brush.0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn round_rect(
    dc: HDC,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    radius: i32,
    fill: Option<u32>,
    stroke: Option<(i32, u32)>,
) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let brush = fill.and_then(|c| Obj::new(unsafe { CreateSolidBrush(c) }));
    let pen = stroke.and_then(|(w, c)| Obj::new(unsafe { CreatePen(PS_SOLID, w.max(1), c) }));
    let _b = Pick::new(
        dc,
        brush
            .as_ref()
            .map_or_else(|| stock(STOCK_NULL_BRUSH), |b| b.0),
    );
    let _p = Pick::new(
        dc,
        pen.as_ref().map_or_else(|| stock(STOCK_NULL_PEN), |p| p.0),
    );
    let r = radius.max(0).min((x1 - x0) / 2).min((y1 - y0) / 2);
    unsafe {
        RoundRect(dc, x0, y0, x1, y1, r * 2, r * 2);
    }
}

fn arc_points(cx: f64, cy: f64, rx: f64, ry: f64, start_deg: f64, sweep_deg: f64) -> Vec<POINT> {
    let steps = ((sweep_deg.abs() / 4.0).ceil() as usize).max(2);
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let angle = (start_deg + sweep_deg * i as f64 / steps as f64).to_radians();
        points.push(POINT {
            x: (cx + rx * angle.cos()).round() as i32,
            y: (cy + ry * angle.sin()).round() as i32,
        });
    }
    points
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    dc: HDC,
    font: &Obj,
    text: &str,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: u32,
    flags: u32,
) {
    if text.is_empty() || x1 <= x0 || y1 <= y0 {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut rc = RECT {
        left: x0,
        top: y0,
        right: x1,
        bottom: y1,
    };
    let _font = Pick::new(dc, font.0);
    let old_color = unsafe { SetTextColor(dc, color) };
    let old_mode = unsafe { SetBkMode(dc, TRANSPARENT) };
    unsafe {
        DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut rc, flags);
        SetTextColor(dc, old_color);
        SetBkMode(dc, old_mode);
    }
}

const TEXT_LEFT: u32 = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
const TEXT_RIGHT: u32 = DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;

// ---------------------------------------------------------------------------
// Colours (reference: legacy Interface.cs / HarnessBar.cs)
// ---------------------------------------------------------------------------

const fn cref(rgb: u32) -> u32 {
    ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF)
}

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    card: u32,
    border: u32,
    ink: u32,
    value: u32,
    quiet: u32,
    hair: u32,
    active_fg: u32,
    ring_track: u32,
    amber: u32,
    red: u32,
    cached: u32,
    uncached: u32,
    output: u32,
    unclassified: u32,
    remaining: u32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            bg: cref(0x303034),
            card: cref(0x29292E),
            border: cref(0x3B3B41),
            ink: cref(0xF5F6FA),
            value: cref(0xCFD3D6),
            quiet: cref(0xADB2B8),
            hair: cref(0x46464B),
            active_fg: cref(0xCFD3D6),
            ring_track: cref(0x626369),
            amber: cref(0xF8BE6F),
            red: cref(0xFF898A),
            cached: cref(0x20AA99),
            uncached: cref(0x417FDC),
            output: cref(0xF08B42),
            unclassified: cref(0xE65682),
            remaining: cref(0x515459),
        }
    } else {
        Palette {
            bg: cref(0xF2F2F3),
            card: cref(0xF9FAFB),
            border: cref(0xEAECF0),
            ink: cref(0x101115),
            value: cref(0x61666B),
            quiet: cref(0x81858C),
            hair: cref(0xEAECF0),
            active_fg: cref(0x61666B),
            ring_track: cref(0xD9DCE0),
            amber: cref(0xA95B05),
            red: cref(0xC53542),
            cached: cref(0x20AA99),
            uncached: cref(0x417FDC),
            output: cref(0xF08B42),
            unclassified: cref(0xE65682),
            remaining: cref(0xD2D4D8),
        }
    }
}

// ---------------------------------------------------------------------------
// Icons
// ---------------------------------------------------------------------------

fn snap_icon(x: i32, size: i32, scale: i32) -> i32 {
    // Fix the phase of both vertical edges with respect to the output grid.
    let offset = (size - (size % 2) * scale) / 2;
    ((x + offset + scale / 2) / scale) * scale - offset
}

// Signed distances in drawing pixels. The 16-unit gauge has a 270-degree
// circular stroke and a straight 45-degree needle, both with flat ends.
fn gauge_coverage(x: f64, y: f64, size: f64, stroke: f64) -> f64 {
    let unit = size / 16.;
    let dx = x - 8. * unit;
    let dy = y - 8.5 * unit;
    let radius = (dx * dx + dy * dy).sqrt();
    let inv = std::f64::consts::FRAC_1_SQRT_2;
    let rim = ((radius - 6.5 * unit).abs() - stroke / 2.).max((dy - dx.abs()) * inv);
    let along = (dx - dy) * inv;
    let needle = ((dx + dy).abs() * inv - stroke / 2.)
        .max(-along)
        .max(along - 4.85 * unit);
    let hub = radius - 1.25 * unit;
    (0.5 - rim.min(needle).min(hub)).clamp(0., 1.)
}

// A cylinder built from smooth ellipses. Use the closest point on the
// continuous contour so the sides, ends and bands have equal stroke width.
// The lower halves are clipped at their endpoints, where they meet the sides.
fn database_distance(x: f64, y: f64) -> f64 {
    let dx = (x - 8.).abs();
    let top = 3.83;
    let bottom = 11.79;
    let mut distance = (dx - 6.).hypot(y - y.clamp(top, bottom));
    for (cy, ry, full) in [
        (top, 2.72, true),
        (7.81, 2.98, false),
        (bottom, 3.10, false),
    ] {
        if !full && y < cy {
            continue;
        }
        let dy = (y - cy).abs();
        if dy > ry + distance {
            continue;
        }
        // Minimize squared distance over one quadrant, with a bounded
        // Newton iteration. For interior points start on the flatter side.
        let mut a = (dy * 6.).atan2(dx * ry);
        if dx < 6. - ry * ry / 6. {
            a = a.max((dx * 6. / (36. - ry * ry)).acos());
        }
        for _ in 0..4 {
            let (s, c) = a.sin_cos();
            let f = 6. * dx * s - ry * dy * c - (36. - ry * ry) * s * c;
            let df = 6. * dx * c + ry * dy * s - (36. - ry * ry) * (c * c - s * s);
            if df.abs() < 1e-8 {
                break;
            }
            a = (a - f / df).clamp(0., std::f64::consts::FRAC_PI_2);
        }
        let (s, c) = a.sin_cos();
        distance = distance.min((6. * c - dx).hypot(ry * s - dy));
    }
    distance
}

#[derive(Clone, Copy)]
enum Glyph {
    Gauge,
    Database,
}

#[derive(Default)]
struct IconMask {
    key: (i32, u32),
    alpha: Vec<u8>,
}
thread_local! {
    // Keep at most one size per glyph, on its rendering thread.
    static ICONS: std::cell::RefCell<[IconMask;2]> = Default::default();
}

fn icon_mask(glyph: Glyph, size: i32, dpi: u32) -> Vec<u8> {
    let stroke = dpi as f64 / 96.;
    let unit = size as f64 / 16.;
    let mut alpha = Vec::with_capacity((size * size) as usize);
    for row in 0..size {
        for col in 0..size {
            let x = col as f64 + 0.5;
            let y = row as f64 + 0.5;
            let coverage = match glyph {
                Glyph::Gauge => gauge_coverage(x, y, size as f64, stroke),
                Glyph::Database => {
                    (0.5 + stroke / 2. - unit * database_distance(x / unit, y / unit)).clamp(0., 1.)
                }
            };
            alpha.push((coverage * 255.).round() as u8);
        }
    }
    alpha
}

#[allow(clippy::too_many_arguments)]
fn draw_icon(dc: HDC, glyph: Glyph, x: i32, y: i32, size: i32, color: u32, dpi: u32, surface: u32) {
    use windows_sys::Win32::Graphics::Gdi::{
        StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
    };
    let ink = cref(color);
    let base = cref(surface);
    let pixels = ICONS.with(|icons| {
        let mut icons = icons.borrow_mut();
        let mask = &mut icons[glyph as usize];
        if mask.key != (size, dpi) {
            mask.key = (size, dpi);
            mask.alpha = icon_mask(glyph, size, dpi);
        }
        mask.alpha
            .iter()
            .map(|&a| {
                let a = u32::from(a);
                let mix = |s: u32| {
                    ((((ink >> s) & 255) * a + ((base >> s) & 255) * (255 - a) + 127) / 255) << s
                };
                mix(0) | mix(8) | mix(16)
            })
            .collect::<Vec<u32>>()
    });
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = size;
        info.bmiHeader.biHeight = -size;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        StretchDIBits(
            dc,
            x,
            y,
            size,
            size,
            0,
            0,
            size,
            size,
            pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

fn ring_color(percent: Option<f64>, pal: &Palette) -> u32 {
    match percent {
        Some(v) if v >= 90.0 => pal.red,
        Some(v) if v >= 75.0 => pal.amber,
        _ => pal.quiet,
    }
}

// Flat radial ends avoid overlapping round caps at 95%. Leave a visible
// notch of at least ~1.5 DIP until the measured window is actually full.
fn ring_sweep(v: f64) -> f64 {
    if v >= 100. {
        360.
    } else {
        (v.max(0.) * 3.6).min(344.)
    }
}
fn draw_ring(dc: HDC, x: i32, y: i32, size: i32, percent: Option<f64>, pal: &Palette, dpi: u32) {
    let s = size as f64;
    let stroke = px(2.0, dpi).max(1);
    let cx = x as f64 + s * 0.5;
    let cy = y as f64 + s * 0.5;
    let r = s * (5.5 / 14.0);

    let outer = r + stroke as f64 * 0.5;
    let inner = r - stroke as f64 * 0.5;
    let _pen = Pick::new(dc, stock(STOCK_NULL_PEN));
    let sector = |angle: f64, color| {
        let mut pts = arc_points(cx, cy, outer, outer, -90., angle);
        pts.extend(arc_points(cx, cy, inner, inner, angle - 90., -angle));
        if let Some(brush) = Obj::new(unsafe { CreateSolidBrush(color) }) {
            let _brush = Pick::new(dc, brush.0);
            unsafe {
                Polygon(dc, pts.as_ptr(), pts.len() as i32);
            }
        }
    };
    sector(360., pal.ring_track);
    if let Some(v) = percent.filter(|v| v.is_finite() && *v > 0.) {
        sector(ring_sweep(v), ring_color(Some(v), pal));
    }
}

// ---------------------------------------------------------------------------
// Data formatting
// ---------------------------------------------------------------------------

fn has_any_usage(stats: &Stats) -> bool {
    stats.total.is_some()
        || stats.input.is_some()
        || stats.cached.is_some()
        || stats.output.is_some()
}

fn cumulative_total(stats: &Stats) -> Option<u64> {
    stats.total.or_else(|| match (stats.input, stats.output) {
        (Some(i), Some(o)) => Some(i.saturating_add(o)),
        _ => None,
    })
}

/// (cached input, uncached input), only when the cache split is known.
fn cache_stats(stats: &Stats) -> Option<(u64, u64)> {
    match (stats.input, stats.cached) {
        (Some(input), Some(cached)) if cached <= input => Some((cached, input - cached)),
        _ => None,
    }
}

/// Round half up like Harness. Show enough precision near 100% to distinguish
/// even a single uncached input token from a fully cached prompt.
fn cache_hit(stats: &Stats) -> Option<String> {
    let (cached, uncached) = cache_stats(stats)?;
    let input = u128::from(cached) + u128::from(uncached);
    if input == 0 {
        return None;
    }
    let round = |n: u128| (n + input / 2) / input;
    let pct = round(u128::from(cached) * 100);
    if pct < 100 || uncached == 0 {
        return Some(format!("{pct}%"));
    }
    let mut digits = 1;
    let mut scale = 1000u128;
    while round(u128::from(cached) * scale) == scale {
        digits += 1;
        scale *= 10;
    }
    Some(format!(
        "99.{:0digits$}%",
        round(u128::from(cached) * scale) % (scale / 100)
    ))
}

fn context_percent(stats: &Stats) -> Option<f64> {
    match (stats.used, stats.window) {
        (Some(used), Some(window)) if window > 0 && used <= window => {
            Some(100.0 * used as f64 / window as f64)
        }
        _ => None,
    }
}

fn fmt_pct(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() && v >= 0.0 => {
            if v > 0.0 && v < 0.5 {
                "<1%".to_string()
            } else if (99.5..100.).contains(&v) {
                ">99%".to_string()
            } else {
                format!("{:.0}%", v)
            }
        }
        _ => "—".to_string(),
    }
}

fn compact_count(n: u64) -> String {
    let (value, suffix) = if n >= 1_000_000_000 {
        (n as f64 / 1_000_000_000.0, "B")
    } else if n >= 1_000_000 {
        (n as f64 / 1_000_000.0, "M")
    } else if n >= 1_000 {
        (n as f64 / 1_000.0, "K")
    } else {
        return n.to_string();
    };
    let rounded = (value * 10.0).round() / 10.0;
    if rounded >= 100.0 || (rounded.fract()).abs() < 0.05 {
        format!("{:.0}{}", rounded, suffix)
    } else {
        format!("{:.1}{}", rounded, suffix)
    }
}

fn group_count(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn token_count(n: Option<u64>) -> String {
    match n {
        Some(v) => format!("{} tok", group_count(v)),
        None => "—".to_string(),
    }
}

fn fmt_speed(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() && v > 0.0 => {
            if v >= 1000.0 {
                format!("{:.1}K tok/s", v / 1000.0)
            } else if v >= 10.0 {
                format!("{:.0} tok/s", v)
            } else if v >= 0.1 {
                format!("{:.1} tok/s", v)
            } else {
                "<0.1 tok/s".to_string()
            }
        }
        _ => "—".to_string(),
    }
}

fn fmt_latency(ms: Option<u64>) -> String {
    match ms {
        Some(v) if v < 1000 => format!("{} 毫秒", v),
        Some(v) if v < 60_000 => format!("{:.1} 秒", v as f64 / 1000.0),
        Some(v) => format!("{} 分 {} 秒", v / 60_000, (v / 1000) % 60),
        None => "—".to_string(),
    }
}

fn session_text(stats: &Stats, spaced: bool) -> String {
    let mut out = String::new();
    if let Some(turns) = stats.turns {
        out.push_str(&format!("{}{}", turns, if spaced { " 轮" } else { "轮" }));
    }
    if let Some(steps) = stats.steps {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("{}{}", steps, if spaced { " 步" } else { "步" }));
    }
    if out.is_empty() {
        "会话".to_string()
    } else {
        out
    }
}

// ---------------------------------------------------------------------------
// Compact bottom bar
// ---------------------------------------------------------------------------

/// Per density level: (segment weights in DIP, horizontal padding in DIP).
/// Weights are proportional; the richest level that fits is used. Sizes depend
/// only on DPI and available width, never on changing metric values.
const LEVELS: [([i32; 3], i32); 6] = [
    ([178, 178, 68], 8), // full readouts
    ([160, 164, 66], 8),
    ([162, 124, 64], 8), // short usage label
    ([100, 115, 62], 4), // drop speed
    ([36, 116, 60], 4),  // session icon only
    ([26, 26, 26], 2),   // icons only
];

fn bottom_layout(width: i32, dpi: u32) -> (usize, [i32; 3]) {
    if width <= 0 {
        return (LEVELS.len() - 1, [0, 0, 0]);
    }
    let mut level = LEVELS.len() - 1;
    for (i, (weights, _)) in LEVELS.iter().enumerate() {
        let required: i32 = weights.iter().sum();
        if px(required as f64, dpi) <= width {
            level = i;
            break;
        }
    }
    let weights = LEVELS[level].0;
    let total: i64 = weights.iter().map(|&w| w as i64).sum();
    let mut edges = [0i32; 3];
    let mut cumulative: i64 = 0;
    for i in 0..3 {
        cumulative += weights[i] as i64;
        edges[i] = ((width as i64 * cumulative + total / 2) / total) as i32;
    }
    edges[2] = width;
    (level, edges)
}

fn estimate(v: Option<f64>) -> String {
    match v {
        Some(n) if n > 0. && n < 0.01 => "<0.01%".into(),
        Some(n) => format!("≈{n:.2}%"),
        None => "—".into(),
    }
}
fn limit_text(v: Option<crate::quota::Limit>) -> String {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    let Some(v) = v else {
        return "未提供".into();
    };
    let ticks = (v.reset as u64 + 11644473600) * 10000000;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let pct = if v.used.fract() == 0. {
        format!("{:.0}%", v.used)
    } else {
        format!("{}%", v.used)
    };
    unsafe {
        let mut utc = std::mem::zeroed();
        let mut local = std::mem::zeroed();
        if FileTimeToSystemTime(&file, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
        {
            return format!(
                "{pct} · {:02}/{:02} {:02}:{:02}",
                local.wMonth, local.wDay, local.wHour, local.wMinute
            );
        }
    }
    pct
}
fn bottom_texts(stats: &Stats, level: usize) -> [String; 3] {
    let pct = fmt_pct(context_percent(stats));
    let speed = if let Some(v) = stats.live {
        format!("≈{}", fmt_speed(Some(v)))
    } else {
        fmt_speed(stats.speed)
    };
    let compact = session_text(stats, false);
    let spaced = session_text(stats, true);

    let seg1 = match (level, cumulative_total(stats), cache_hit(stats)) {
        (5.., _, _) => String::new(),
        (0 | 1, Some(total), Some(hit)) => format!("{} tok · 缓存命中 {hit}", compact_count(total)),
        (_, _, Some(hit)) => format!("缓存命中 {hit}"),
        (_, Some(total), None) => format!("{} tok", compact_count(total)),
        _ => "暂无用量".into(),
    };

    let seg0 = match level {
        0..=2 => format!("{} · {}", spaced, speed),
        3 => compact,
        _ => String::new(),
    };

    let seg2 = pct;

    [
        if !stats.complete && level <= 3 {
            "正在统计…".into()
        } else {
            seg0
        },
        seg1,
        seg2,
    ]
}

/// A quota update or a few extra tokens often leave the compact labels
/// unchanged. The detail card still receives the new values independently.
pub fn bar_changed(old: &Stats, new: &Stats, dpi: u32, width: i32) -> bool {
    if old.used != new.used || old.window != new.window {
        return true;
    }
    let (level, _) = bottom_layout(width, dpi);
    bottom_texts(old, level) != bottom_texts(new, level)
        || (level < 3 && (old.live.is_some() != new.live.is_some()))
}

/// Returns physical (width, height, three right edges).
///
/// The width is stable: it is `min(424 DIP, max_width)` and depends only on
/// `max_width` and `dpi`. `stats` is accepted to keep the layout call site
/// symmetrical; missing or changing values never resize the bar.
pub fn size(stats: &Stats, dpi: u32, max_width: i32) -> (i32, i32, [i32; 3]) {
    let _ = stats;
    let dpi = norm_dpi(dpi);
    let height = px(BAR_HEIGHT_DIP, dpi).max(1);
    if max_width <= 0 {
        return (0, height, [0, 0, 0]);
    }
    let width = px(BAR_MAX_WIDTH_DIP, dpi).max(1).min(max_width);
    let (_, edges) = bottom_layout(width, dpi);
    (width, height, edges)
}

// Scale the two calibrated faces and the Han advance together. Keep the
// icons, click targets, strip height and detail cards at their original sizes.
const BAR_TEXT_DIP: f64 = 12.5;
const BAR_TEXT_SCALE: f64 = BAR_TEXT_DIP / 12.;

struct BarFonts {
    latin: Obj,
    han: Option<Obj>,
    dpi: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Unit,
    Han,
}

impl Script {
    fn of(c: u16) -> Self {
        match c {
            0x3000..=0x9fff | 0xff00..=0xffef => Self::Han,
            0x61..=0x7a | 0x2f => Self::Unit,
            _ => Self::Latin,
        }
    }
}

struct Run {
    script: Script,
    start: usize,
    end: usize,
    x: i32,
    advance: i32,
    ink_width: i32,
}

#[derive(Default)]
struct Label {
    chars: Vec<u16>,
    runs: Vec<Run>,
    width: i32,
}

impl BarFonts {
    fn new(dpi: u32) -> Option<Self> {
        Some(Self {
            latin: make_font(BAR_TEXT_DIP, FONT_WEIGHT_NORMAL, dpi)?,
            han: font_face(
                "Microsoft YaHei",
                10.75 * BAR_TEXT_SCALE,
                5.85 * BAR_TEXT_SCALE,
                FONT_WEIGHT_NORMAL,
                dpi,
            ),
            dpi,
        })
    }

    fn face(&self, script: Script) -> &Obj {
        match script {
            Script::Han => self.han.as_ref().unwrap_or(&self.latin),
            _ => &self.latin,
        }
    }

    fn layout(&self, dc: HDC, text: &str) -> Label {
        let mut label = Label::default();
        let gap = px(6., self.dpi);
        // Insert the separator as a separate run, with equal gaps on both sides.
        for (index, part) in text.split(" · ").enumerate() {
            if index > 0 {
                label.width += gap;
                self.append(dc, &mut label, "·");
                label.width += gap;
            }
            self.append(dc, &mut label, part);
        }
        label
    }

    fn append(&self, dc: HDC, label: &mut Label, part: &str) {
        let mut start = label.chars.len();
        label.chars.extend(part.encode_utf16());
        for run in label.chars[start..].chunk_by(|a, b| {
            let s = Script::of(*a);
            s != Script::Han && s == Script::of(*b)
        }) {
            let script = Script::of(run[0]);
            let _font = Pick::new(dc, self.face(script).0);
            let mut size = windows_sys::Win32::Foundation::SIZE { cx: 0, cy: 0 };
            unsafe {
                windows_sys::Win32::Graphics::Gdi::GetTextExtentPoint32W(
                    dc,
                    run.as_ptr(),
                    run.len() as i32,
                    &mut size,
                );
            }
            let advance = if script == Script::Han && self.han.is_some() {
                px(BAR_TEXT_DIP, self.dpi)
            } else {
                size.cx
            };
            label.runs.push(Run {
                script,
                start,
                end: start + run.len(),
                x: label.width,
                advance,
                ink_width: size.cx,
            });
            label.width += advance;
            start += run.len();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        dc: HDC,
        label: &Label,
        origin: i32,
        height: i32,
        fg: u32,
        background_alpha: u8,
        spans: &mut Vec<InkSpan>,
    ) {
        let old_color = unsafe { SetTextColor(dc, fg) };
        let old_mode = unsafe { SetBkMode(dc, TRANSPARENT) };
        for run in &label.runs {
            let _font = Pick::new(dc, self.face(run.script).0);
            let left = origin + run.x;
            let dy = -px(if run.script == Script::Han { 1.0 } else { 1.25 }, self.dpi);
            let mut rc = RECT {
                left: left + (run.advance - run.ink_width) / 2,
                top: dy,
                right: left + run.advance.max(run.ink_width) + px(1., self.dpi),
                bottom: height + dy,
            };
            let chars = &label.chars[run.start..run.end];
            unsafe {
                DrawTextW(
                    dc,
                    chars.as_ptr(),
                    chars.len() as i32,
                    &mut rc,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
            }
            spans.push(InkSpan {
                start: left,
                end: left + run.advance,
                background_alpha,
                ink: cref(fg).to_le_bytes(),
                strength: match run.script {
                    Script::Han => 112,
                    Script::Unit => 104,
                    Script::Latin => 30,
                },
            });
        }
        unsafe {
            SetTextColor(dc, old_color);
            SetBkMode(dc, old_mode);
        }
    }
}

/// Horizontal bounds of a text run in the supersampled surface. The layer
/// applies the weight correction only to the glyphs, never to the icons.
pub(crate) struct InkSpan {
    pub start: i32,
    pub end: i32,
    pub background_alpha: u8,
    pub ink: [u8; 4],
    pub strength: u8,
}

pub struct Bar<'a> {
    pub stats: &'a Stats,
    pub dpi: u32,
    pub width: i32,
    pub dark: bool,
    pub hover: i32,
    pub selected: i32,
}

impl Bar<'_> {
    /// For print clients and the non-layered fallback.
    pub fn opaque(&self, dc: HDC) {
        self.draw_on(dc, palette(self.dark).bg, 1, &mut Vec::new())
    }

    /// Paint over a known background. Keep highlighted sections translucent, with
    /// the same treatment for hover and click-open states.
    pub fn draw_on(&self, dc: HDC, background: u32, scale: i32, spans: &mut Vec<InkSpan>) {
        spans.clear();
        let Self {
            stats,
            dpi,
            width,
            dark,
            hover,
            selected,
        } = *self;
        if dc.is_null() || width <= 0 {
            return;
        }
        let dpi = norm_dpi(dpi);
        let height = px(BAR_HEIGHT_DIP, dpi).max(1) * scale;
        let (level, edges) = bottom_layout(width, dpi);
        let edges = edges.map(|v| v * scale);
        let dpi = dpi * scale as u32;
        let width = width * scale;
        let mut pal = palette(dark);
        // Keep the compact ring neutral. The expanded card still flags high use.
        pal.amber = pal.quiet;
        pal.red = pal.quiet;
        let tint = |base: u32, color: u32, alpha: u32| {
            let channel = |shift: u32| {
                (((base >> shift & 255) * (255 - alpha) + (color >> shift & 255) * alpha + 127)
                    / 255)
                    << shift
            };
            channel(0) | channel(8) | channel(16)
        };
        fill_rect(dc, 0, 0, width, height, background);
        let fonts = match BarFonts::new(dpi) {
            Some(f) => f,
            None => return,
        };
        let texts = bottom_texts(stats, level);
        let percent = context_percent(stats);
        let pad = px(LEVELS[level].1 as f64, dpi);
        let icon_size = px(14.0, dpi).max(1);
        let gap = px(6.0, dpi);

        for i in 0..3 {
            let x0 = if i == 0 { 0 } else { edges[i - 1] };
            let x1 = edges[i];
            if x1 <= x0 {
                continue;
            }

            let active = hover == i as i32 || selected == i as i32;
            let surface = if !active {
                background
            } else if dark {
                tint(background, 0xffffff, 20)
            } else {
                tint(background, cref(0x263148), 15)
            };
            pal.ring_track = if dark {
                tint(surface, 0xffffff, 41)
            } else {
                tint(surface, 0, 31)
            };
            let fg = if active { pal.active_fg } else { pal.quiet };
            let mut text = if level == 5 {
                String::new()
            } else {
                texts[i].clone()
            };
            let mut label = fonts.layout(dc, &text);
            let space = x1 - x0 - icon_size - gap;
            let pad = if i == 1 && level <= 1 {
                ((space - label.width) / 2).clamp(px(4., dpi), pad)
            } else {
                pad
            };
            let allowed = space - 2 * pad;
            if i == 1 && label.width > allowed {
                text = text.replace(" tok · ", " · ");
                label = fonts.layout(dc, &text);
                if label.width > allowed {
                    if let Some((_, hit)) = text.split_once(" · ") {
                        text = hit.to_owned();
                        label = fonts.layout(dc, &text);
                    }
                }
            }
            if label.width > allowed && i == 0 {
                text = text.replace(" 轮", "轮").replace(" 步", "步");
                label = fonts.layout(dc, &text);
            }
            if !text.is_empty() && label.width > allowed {
                text = match i {
                    0 if stats.live.is_some() => format!("≈{}", fmt_speed(stats.live)),
                    0 => session_text(stats, false),
                    1 => text.replace("缓存命中 ", "缓存 "),
                    _ => fmt_pct(percent),
                };
                label = fonts.layout(dc, &text);
            }
            let measured = if label.width <= allowed {
                label.width
            } else {
                0
            };
            let group = icon_size + if measured > 0 { gap + measured } else { 0 };
            let left = (x0 + x1 - group) / 2;
            if active {
                let inset_y = (height - px(22., dpi)) / 2;
                round_rect(
                    dc,
                    (left - pad).max(x0),
                    inset_y,
                    (left + group + pad).min(x1),
                    height - inset_y,
                    px(8., dpi),
                    Some(surface),
                    None,
                );
            }
            let after_icon = left + icon_size + gap;
            let show_icon = x1 - x0 >= icon_size;
            if show_icon {
                // Keep the symmetry axis on a pixel centre or boundary even
                // when a changing label moves by a fraction of a pixel.
                let icon_x = snap_icon(left, icon_size, scale);
                let iy = (height - icon_size) / 2 - px(0.60, dpi);
                match i {
                    0 => draw_icon(dc, Glyph::Gauge, icon_x, iy, icon_size, fg, dpi, surface),
                    1 => draw_icon(dc, Glyph::Database, icon_x, iy, icon_size, fg, dpi, surface),
                    _ => draw_ring(dc, left, iy, icon_size, percent, &pal, dpi),
                }
            }
            if measured > 0 {
                let tx = if show_icon { after_icon } else { left };
                let floor = if !active {
                    1
                } else if dark {
                    20
                } else {
                    15
                };
                fonts.draw(dc, &label, tx, height, fg, floor, spans);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Details
// ---------------------------------------------------------------------------

const DETAIL_PAD_X_DIP: f64 = 15.0;
const DETAIL_HEADER_Y_DIP: f64 = 12.0;
const DETAIL_HEADER_H_DIP: f64 = 22.0;
const DETAIL_RULE_Y_DIP: f64 = 40.0;
const DETAIL_FIELDS_Y_DIP: f64 = 52.0;
const DETAIL_ROW_H_DIP: f64 = 25.0;
const DETAIL_BAR_Y_DIP: f64 = 48.0;
const DETAIL_BAR_H_DIP: f64 = 10.0;
const DETAIL_ROWS_Y_DIP: f64 = 65.0;
const DETAIL_NOTES_Y_DIP: f64 = 194.0;
const DETAIL_LIST_NOTES_Y_DIP: f64 = 194.0;
const DETAIL_NOTE_H_DIP: f64 = 15.0;

#[derive(Clone, Copy, Default)]
struct Breakdown {
    window: u64,
    cached: u64,
    uncached: u64,
    output: u64,
    unclassified: u64,
    remaining: u64,
    has_context: bool,
}

fn breakdown(stats: &Stats) -> Breakdown {
    let window = stats.window.unwrap_or(0);
    if context_percent(stats).is_none() {
        return Breakdown {
            window,
            ..Breakdown::default()
        };
    }
    let used = stats.used.unwrap_or(0).min(window);
    let (parts, unclassified) = match stats.last_parts {
        Some([input, cached, output])
            if cached <= input && input.checked_add(output) == Some(used) =>
        {
            ([cached, input - cached, output], 0)
        }
        _ => ([0, 0, 0], used),
    };
    Breakdown {
        window,
        cached: parts[0],
        uncached: parts[1],
        output: parts[2],
        unclassified,
        remaining: window - used,
        has_context: true,
    }
}

pub fn detail_size(dpi: u32, selected: i32) -> (i32, i32) {
    let dpi = norm_dpi(dpi);
    (
        px(DETAIL_WIDTH_DIP, dpi).max(1),
        px(
            if selected == 1 {
                316.
            } else {
                DETAIL_HEIGHT_DIP
            },
            dpi,
        )
        .max(1),
    )
}

fn detail_header_text(stats: &Stats, selected: i32) -> (String, String) {
    match selected {
        0 => ("会话统计".to_string(), session_text(stats, true)),
        1 => {
            let heading = if !has_any_usage(stats) {
                "—".to_string()
            } else {
                match cumulative_total(stats) {
                    Some(n) => format!("{} tok", group_count(n)),
                    None => "—".to_string(),
                }
            };
            ("用量与额度".to_string(), heading)
        }
        _ => {
            let title = format!("上下文已用 {}", fmt_pct(context_percent(stats)));
            let heading = match (stats.used, stats.window) {
                (Some(used), Some(window)) if window > 0 && used <= window => {
                    format!("{} / {}", compact_count(used), compact_count(window))
                }
                _ => "—".to_string(),
            };
            (title, heading)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_header(
    dc: HDC,
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    selected: i32,
    title: &str,
    heading: &str,
    percent: Option<f64>,
    pal: &Palette,
    bold: &Obj,
    dpi: u32,
) {
    let icon_size = px(14.0, dpi).max(1);
    let iy = y0 + ((y1 - y0) - icon_size) / 2;
    match selected {
        0 => draw_icon(
            dc,
            Glyph::Gauge,
            x0,
            iy,
            icon_size,
            pal.quiet,
            dpi,
            pal.card,
        ),
        1 => draw_icon(
            dc,
            Glyph::Database,
            x0,
            iy,
            icon_size,
            pal.quiet,
            dpi,
            pal.card,
        ),
        _ => draw_ring(dc, x0, iy, icon_size, percent, pal, dpi),
    }
    let title_x = x0 + icon_size + px(6.0, dpi);
    let split = x0 + px(132.0, dpi);
    let split = split.min(x1);
    draw_text(dc, bold, title, title_x, y0, split, y1, pal.ink, TEXT_LEFT);
    draw_text(dc, bold, heading, split, y0, x1, y1, pal.ink, TEXT_RIGHT);
}

#[allow(clippy::too_many_arguments)]
fn draw_field(
    dc: HDC,
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    label: &str,
    value: &str,
    font: &Obj,
    pal: &Palette,
    dpi: u32,
) {
    let split = x0 + (x1 - x0) / 2;
    let label_right = split - px(6.0, dpi);
    draw_text(
        dc,
        font,
        label,
        x0,
        y0,
        label_right,
        y1,
        pal.quiet,
        TEXT_LEFT,
    );
    draw_text(dc, font, value, split, y0, x1, y1, pal.value, TEXT_RIGHT);
}

#[allow(clippy::too_many_arguments)]
fn draw_legend_row(
    dc: HDC,
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    label: &str,
    color: u32,
    count: Option<u64>,
    pct: Option<f64>,
    font: &Obj,
    pal: &Palette,
    dpi: u32,
) {
    let swatch = px(8.0, dpi).max(1);
    let swatch_y = y0 + ((y1 - y0) - swatch) / 2;
    round_rect(
        dc,
        x0,
        swatch_y,
        x0 + swatch,
        swatch_y + swatch,
        px(2.0, dpi),
        Some(color),
        None,
    );

    let label_x = x0 + px(14.0, dpi);
    let label_right = x0 + (x1 - x0) * 48 / 100;
    let pct_w = px(48.0, dpi);
    let pct_left = x1 - pct_w;
    let count_right = pct_left - px(4.0, dpi);

    let label_color = pal.quiet;
    let count_color = if count == Some(0) {
        pal.quiet
    } else {
        pal.value
    };
    let count_text = match count {
        Some(n) => format!("{} tok", compact_count(n)),
        None => "—".to_string(),
    };
    let pct_text = fmt_pct(pct);

    draw_text(
        dc,
        font,
        label,
        label_x,
        y0,
        label_right,
        y1,
        label_color,
        TEXT_LEFT,
    );
    draw_text(
        dc,
        font,
        &count_text,
        label_right,
        y0,
        count_right,
        y1,
        count_color,
        TEXT_RIGHT,
    );
    draw_text(
        dc, font, &pct_text, pct_left, y0, x1, y1, pal.quiet, TEXT_RIGHT,
    );
}

fn draw_bar(dc: HDC, x0: i32, x1: i32, y0: i32, y1: i32, b: &Breakdown, pal: &Palette) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let base = if b.has_context {
        pal.remaining
    } else {
        pal.hair
    };
    let radius = ((y1 - y0) / 2).max(1);
    let saved = unsafe { SaveDC(dc) };
    let region =
        Obj::new(unsafe { CreateRoundRectRgn(x0, y0, x1 + 1, y1 + 1, radius * 2, radius * 2) });
    if let Some(ref rgn) = region {
        unsafe {
            let mut offset = POINT { x: 0, y: 0 };
            windows_sys::Win32::Graphics::Gdi::GetViewportOrgEx(dc, &mut offset);
            windows_sys::Win32::Graphics::Gdi::OffsetRgn(rgn.0, offset.x, offset.y);
            SelectClipRgn(dc, rgn.0);
        }
        fill_rect(dc, x0, y0, x1 + 1, y1 + 1, base);
        if b.has_context && b.window > 0 {
            let denominator = b.window as u128;
            let width = (x1 - x0) as u128;
            let mut cumulative = 0u128;
            let mut previous = x0;
            for (count, color) in [
                (b.cached, pal.cached),
                (b.uncached, pal.uncached),
                (b.output, pal.output),
                (b.unclassified, pal.unclassified),
            ] {
                cumulative += count as u128;
                let edge = x0 + ((width * cumulative + denominator / 2) / denominator) as i32;
                let edge = edge.clamp(previous, x1);
                if edge > previous {
                    fill_rect(dc, previous, y0, edge, y1 + 1, color);
                    previous = edge;
                }
            }
        }
    }
    unsafe {
        RestoreDC(dc, saved);
    }
    drop(region);
}

#[allow(clippy::too_many_arguments)]
fn draw_notes(
    dc: HDC,
    x0: i32,
    x1: i32,
    y_dip: f64,
    notes: &[&str],
    font: &Obj,
    pal: &Palette,
    dpi: u32,
) {
    for (i, text) in notes.iter().enumerate() {
        let y0 = px(y_dip + i as f64 * DETAIL_NOTE_H_DIP, dpi);
        let y1 = px(y_dip + (i as f64 + 1.0) * DETAIL_NOTE_H_DIP, dpi);
        draw_text(dc, font, text, x0, y0, x1, y1, pal.quiet, TEXT_LEFT);
    }
}

fn draw_fields(
    dc: HDC,
    x0: i32,
    x1: i32,
    fields: &[(&str, String)],
    font: &Obj,
    pal: &Palette,
    dpi: u32,
) {
    for (i, (label, value)) in fields.iter().enumerate() {
        let y_dip = DETAIL_FIELDS_Y_DIP + i as f64 * DETAIL_ROW_H_DIP;
        let y0 = px(y_dip, dpi);
        let y1 = px(y_dip + DETAIL_ROW_H_DIP, dpi);
        draw_field(dc, x0, x1, y0, y1, label, value, font, pal, dpi);
    }
}

/// Paints the detail card for `selected` (0 session, 1 tokens, 2 context) into
/// the full `detail_size(dpi,selected)` area of `dc`.
pub fn detail(dc: HDC, stats: &Stats, dpi: u32, dark: bool, selected: i32) {
    if dc.is_null() || !(0..=2).contains(&selected) {
        return;
    }
    let dpi = norm_dpi(dpi);
    let (w, h) = detail_size(dpi, selected);
    if w <= 0 || h <= 0 {
        return;
    }
    if dpi <= 144 {
        use windows_sys::Win32::Graphics::Gdi::{
            CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, SetBrushOrgEx, SetStretchBltMode,
            StretchBlt, HALFTONE, SRCCOPY,
        };
        unsafe {
            let (sw, sh) = detail_size(2 * dpi, selected);
            let mem = CreateCompatibleDC(dc);
            if !mem.is_null() {
                let ok = if let Some(bmp) = Obj::new(CreateCompatibleBitmap(dc, sw, sh)) {
                    let _pick = Pick::new(mem, bmp.0);
                    draw_detail(mem, stats, 2 * dpi, dark, selected);
                    let saved = SaveDC(dc);
                    if saved > 0 {
                        SetStretchBltMode(dc, HALFTONE);
                        SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
                        let copied = StretchBlt(dc, 0, 0, w, h, mem, 0, 0, sw, sh, SRCCOPY) != 0;
                        RestoreDC(dc, saved);
                        copied
                    } else {
                        false
                    }
                } else {
                    false
                };
                DeleteDC(mem);
                if ok {
                    return;
                }
            }
        }
    }
    draw_detail(dc, stats, dpi, dark, selected);
}

fn draw_detail(dc: HDC, stats: &Stats, dpi: u32, dark: bool, selected: i32) {
    let (w, h) = detail_size(dpi, selected);
    let pal = palette(dark);
    let radius = px(12.0, dpi);

    // The rounded corners show the app background; callers can use a window
    // region to make them transparent if their surface differs from `pal.bg`.
    fill_rect(dc, 0, 0, w, h, pal.bg);
    round_rect(
        dc,
        0,
        0,
        w,
        h,
        radius,
        Some(pal.card),
        Some((px(1.0, dpi).max(1), pal.border)),
    );

    let regular = match make_font(12.0, FONT_WEIGHT_NORMAL, dpi) {
        Some(f) => f,
        None => return,
    };
    let bold_opt = make_font(12.0, FONT_WEIGHT_BOLD, dpi);
    let small_opt = make_font(11.0, FONT_WEIGHT_NORMAL, dpi);
    let bold = bold_opt.as_ref().unwrap_or(&regular);
    let small = small_opt.as_ref().unwrap_or(&regular);

    let x0 = px(DETAIL_PAD_X_DIP, dpi);
    let x1 = w - px(DETAIL_PAD_X_DIP, dpi);
    if x1 <= x0 {
        return;
    }

    let percent = context_percent(stats);
    let (title, heading) = detail_header_text(stats, selected);
    let header_y0 = px(DETAIL_HEADER_Y_DIP, dpi);
    let header_y1 = px(DETAIL_HEADER_Y_DIP + DETAIL_HEADER_H_DIP, dpi);
    draw_header(
        dc, x0, x1, header_y0, header_y1, selected, &title, &heading, percent, &pal, bold, dpi,
    );

    let rule_y = px(DETAIL_RULE_Y_DIP, dpi);
    fill_rect(dc, x0, rule_y, x1, rule_y + px(1.0, dpi).max(1), pal.hair);

    match selected {
        0 => {
            let model = stats.model.trim();
            let fields = [
                (
                    "模型",
                    if model.is_empty() {
                        "—".to_string()
                    } else {
                        model.to_string()
                    },
                ),
                if let Some(v) = stats.live {
                    ("实时回复速度", format!("≈{}", fmt_speed(Some(v))))
                } else {
                    ("最近回复速度", fmt_speed(stats.speed))
                },
                ("平均首 Token 延迟", fmt_latency(stats.ttft_ms)),
                (
                    "上下文压缩",
                    stats
                        .compacts
                        .map(|n| format!("{} 次", n))
                        .unwrap_or_else(|| "—".to_string()),
                ),
                (
                    "会话状态",
                    if stats.busy {
                        "进行中".to_string()
                    } else if stats.complete {
                        "空闲".to_string()
                    } else {
                        "—".to_string()
                    },
                ),
            ];
            draw_fields(dc, x0, x1, &fields, &regular, &pal, dpi);
            let notes = [if stats.live.is_some() {
                "根据可见回复文字增长估算。"
            } else {
                "速度取最近一次有计时的已完成回复。"
            }];
            draw_notes(dc, x0, x1, DETAIL_NOTES_Y_DIP, &notes, small, &pal, dpi);
        }
        1 => {
            let split = cache_stats(stats);
            let hit = cache_hit(stats);
            let fields = [
                ("缓存命中", hit.unwrap_or_else(|| "—".into())),
                (
                    "未缓存输入",
                    token_count(split.map(|(_, uncached)| uncached)),
                ),
                ("缓存读取", token_count(split.map(|(cached, _)| cached))),
                ("输出", token_count(stats.output)),
                ("输入合计", token_count(stats.input)),
            ];
            draw_fields(dc, x0, x1, &fields, &regular, &pal, dpi);
            let q = &stats.quota;
            let line = px(185., dpi);
            fill_rect(dc, x0, line, x1, line + px(1., dpi).max(1), pal.hair);
            let rows = [
                ("本聊周耗估算", estimate(q.estimate)),
                ("账号本周已用", limit_text(q.week)),
                ("账号 5 小时已用", limit_text(q.short)),
            ];
            for (i, (label, value)) in rows.iter().enumerate() {
                let top = 194. + i as f64 * 25.;
                draw_field(
                    dc,
                    x0,
                    x1,
                    px(top, dpi),
                    px(top + 25., dpi),
                    label,
                    value,
                    if i == 0 { bold } else { &regular },
                    &pal,
                    dpi,
                );
            }
            let note = if q.steps > 0 {
                format!("{} · 已计入 {} 步", q.note, q.steps)
            } else if q.note.is_empty() {
                "正在读取额度记录".into()
            } else {
                q.note.to_owned()
            };
            draw_notes(
                dc,
                x0,
                x1,
                274.,
                &[&note, "账号用量取自快照，右侧为当地重置时间。"],
                small,
                &pal,
                dpi,
            );
        }
        _ => {
            let b = breakdown(stats);
            let bar_y0 = px(DETAIL_BAR_Y_DIP, dpi);
            let bar_y1 = px(DETAIL_BAR_Y_DIP + DETAIL_BAR_H_DIP, dpi);
            draw_bar(dc, x0, x1, bar_y0, bar_y1, &b, &pal);

            let rows: [(&str, u32, u64); 5] = [
                ("已缓存输入", pal.cached, b.cached),
                ("未缓存输入", pal.uncached, b.uncached),
                ("输出", pal.output, b.output),
                ("未分类", pal.unclassified, b.unclassified),
                ("剩余可用", pal.remaining, b.remaining),
            ];
            for (i, (label, color, count)) in rows.iter().enumerate() {
                let y_dip = DETAIL_ROWS_Y_DIP + i as f64 * DETAIL_ROW_H_DIP;
                let y0 = px(y_dip, dpi);
                let y1 = px(y_dip + DETAIL_ROW_H_DIP, dpi);
                let (count, pct) =
                    if b.has_context && b.window > 0 && (i >= 3 || b.unclassified == 0) {
                        (Some(*count), Some(100.0 * *count as f64 / b.window as f64))
                    } else {
                        (None, None)
                    };
                draw_legend_row(
                    dc, x0, x1, y0, y1, label, *color, count, pct, &regular, &pal, dpi,
                );
            }

            let notes: [&str; 2] = if b.has_context {
                ["按最近一次请求计算，Codex 可能提前压缩。", ""]
            } else if stats
                .used
                .zip(stats.window)
                .is_some_and(|(used, window)| used > window)
            {
                ["用量超出已记录的容量，等待更新。", ""]
            } else if stats.compacts.is_some_and(|n| n > 0) && stats.used.is_none() {
                ["等待下一次请求更新压缩后的占比。", ""]
            } else {
                ["等待当前会话的上下文记录", ""]
            };
            draw_notes(
                dc,
                x0,
                x1,
                DETAIL_LIST_NOTES_Y_DIP,
                &notes,
                small,
                &pal,
                dpi,
            );
        }
    }
}

#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn ring_and_label_do_not_show_full_early() {
        assert_eq!(fmt_pct(Some(94.864)), "95%");
        assert_eq!(ring_sweep(95.), 342.);
        assert_eq!(fmt_pct(Some(99.99)), ">99%");
        assert!(ring_sweep(99.99) <= 344.);
        assert_eq!(fmt_pct(Some(100.)), "100%");
        assert_eq!(ring_sweep(100.), 360.);
    }
    #[test]
    fn skip_identical_readings_but_redraw_ring_and_cache() {
        let a = crate::sample();
        let mut b = a.clone();
        b.quota.estimate = Some(3.4);
        b.total = Some(a.total.unwrap() + 1);
        assert!(!bar_changed(&a, &b, 96, 424));
        b.cached = Some(0);
        assert!(bar_changed(&a, &b, 96, 424));
        assert!(!bar_changed(&a, &b, 96, 78));
        b.used = Some(30000);
        assert!(bar_changed(&a, &b, 96, 78));
    }
    #[test]
    fn oversized_reading_is_unavailable_without_losing_session_stats() {
        let mut s = crate::sample();
        s.used = Some(s.window.unwrap() + 1);
        assert_eq!(context_percent(&s), None);
        assert!(!breakdown(&s).has_context);
        assert_eq!(bottom_texts(&s, 0)[2], "—");
        assert_eq!(bottom_texts(&s, 0)[1], bottom_texts(&crate::sample(), 0)[1]);
    }
    #[test]
    fn cylinder_has_symmetric_continuous_strokes() {
        for (dpi, scale) in [(96, 3), (120, 3), (144, 3), (192, 2)] {
            let raster_dpi = dpi * scale;
            let size = px(14., raster_dpi);
            let mask = icon_mask(Glyph::Database, size, raster_dpi);
            for row in mask.chunks_exact(size as usize) {
                assert!(row
                    .iter()
                    .zip(row.iter().rev())
                    .all(|(a, b)| a.abs_diff(*b) <= 1));
            }
            for x in 0..6 {
                let origin = snap_icon(x, size, scale as i32);
                assert!((origin - x).abs() <= 1);
                assert_eq!((origin * 2 + size) % scale as i32, 0);
            }
        }
        for side in [2., 14.] {
            for i in 0..=100 {
                assert!(database_distance(side, 3.83 + 7.96 * i as f64 / 100.) < 1e-6);
            }
        }
        for y in [1.11, 6.55, 10.79, 14.89] {
            assert!(database_distance(8., y) < 1e-6);
        }
    }
    #[test]
    fn gauge_is_circular_with_a_bottom_opening() {
        for scale in [1., 1.25, 1.5, 2.] {
            let size = 14. * scale;
            let u = size / 16.;
            let at = |deg: f64, r: f64| {
                let a = deg.to_radians();
                gauge_coverage((8. + r * a.cos()) * u, (8.5 + r * a.sin()) * u, size, scale)
            };
            for deg in 136..405 {
                assert!(at(deg as f64, 6.5) > 0.5);
                assert_eq!(at(deg as f64, 8.), 0.);
            }
            assert_eq!(at(90., 6.5), 0.);
            assert!(at(-45., 4.) > 0.99);
        }
    }
    #[test]
    fn compact_readings_keep_usage_and_match_theme() {
        let texts = bottom_texts(&crate::sample(), 0);
        assert!(texts[0].starts_with("12 轮 38 步 · "));
        assert_eq!(texts[1], "548K tok · 缓存命中 86%");
        assert_eq!(texts[2], "22%");
        for (dark, quiet, active) in [(false, 0x81858c, 0x61666b), (true, 0xadb2b8, 0xcfd3d6)] {
            let pal = palette(dark);
            assert_eq!((pal.quiet, pal.active_fg), (cref(quiet), cref(active)));
        }
    }
    #[test]
    fn cache_label_survives_quota_reset_and_narrow_layouts() {
        let mut stats = crate::sample();
        for level in 0..=5 {
            let with = bottom_texts(&stats, level);
            let mut reset = stats.clone();
            reset.quota = Default::default();
            assert_eq!(with, bottom_texts(&reset, level));
            assert!(!with[1].contains("周耗"));
            assert_eq!(with[1].contains("缓存命中 86%"), level < 5);
        }
        stats.cached = None;
        assert_eq!(bottom_texts(&stats, 0)[1], "548K tok");
        stats.total = None;
        stats.input = None;
        assert_eq!(bottom_texts(&stats, 0)[1], "暂无用量");
    }
    #[test]
    fn cache_rate_uses_input_only_and_reserves_full_hit_for_zero_misses() {
        let mut s = crate::sample();
        for (input, cached, want) in [
            (0, 0, None),
            (10, 11, None),
            (10, 0, Some("0%")),
            (8, 5, Some("63%")),
            (200, 199, Some("99.5%")),
            (10000, 9999, Some("99.99%")),
            (10, 10, Some("100%")),
            (u64::MAX, u64::MAX - 1, Some("99.99999999999999999%")),
        ] {
            s.input = Some(input);
            s.cached = Some(cached);
            assert_eq!(cache_hit(&s).as_deref(), want);
        }
    }
    #[test]
    fn recent_request_not_history() {
        let mut s = crate::sample();
        let b = breakdown(&s);
        assert_eq!(
            (b.cached, b.uncached, b.output, b.remaining),
            (46080, 6930, 2615, 202775)
        );
        s.last_parts = None;
        assert_eq!(breakdown(&s).unclassified, 55625);
        s.last_parts = Some([1, 5, 1]);
        assert_eq!(breakdown(&s).unclassified, 55625);
    }
    #[test]
    fn three_click_targets_at_each_density() {
        let s = crate::sample();
        for dpi in [96, 120, 144, 192] {
            for dip in [72, 100, 180, 222, 320, 390, 480, 600] {
                let max = px(dip as f64, dpi);
                let (w, h, e) = size(&s, dpi, max);
                assert!(w <= max && h == px(26., dpi) && e[2] == w);
                assert!(e[0] > 0 && e[0] < e[1] && e[1] < e[2]);
            }
        }
    }
}
