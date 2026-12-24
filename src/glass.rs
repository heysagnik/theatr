//! Drawing for the pill: springs, theme, anti-aliased
//! shapes from distance fields, GDI text, the glass material and PNG output.
use std::collections::HashMap;
use std::f32::consts::{PI, SQRT_2, TAU};
use std::sync::Once;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Straight (not premultiplied) RGBA.
pub type Colour = [u8; 4];

pub fn alpha(c: Colour, a: u8) -> Colour {
    [c[0], c[1], c[2], a]
}

/// Critically damped spring. Retargeting keeps position and velocity.
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    omega: f32,
    rest: f32,
}

impl Spring {
    pub fn new(value: f32, response: f32, rest: f32) -> Self {
        Spring { value, target: value, velocity: 0.0, omega: TAU / response, rest }
    }

    pub fn step(&mut self, dt: f32) {
        let (x, v, w) = (self.value - self.target, self.velocity, self.omega);
        let decay = (-w * dt).exp();
        self.value = self.target + (x + (v + w * x) * dt) * decay;
        self.velocity = (v - w * (v + w * x) * dt) * decay;
        if (self.value - self.target).abs() < self.rest && self.velocity.abs() < self.rest * 12.0 {
            self.snap();
        }
    }

    pub fn snap(&mut self) {
        (self.value, self.velocity) = (self.target, 0.0);
    }

    pub fn moving(&self) -> bool {
        self.value != self.target || self.velocity != 0.0
    }
}

// --------------------------------------------------------------- system settings

fn personalize(name: PCWSTR) -> bool {
    let (mut value, mut size) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        );
    }
    value != 0
}

pub fn motion_allowed() -> bool {
    let mut flag = 1i32;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut flag as *mut i32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    flag != 0
}

#[derive(Clone, PartialEq)]
pub struct Theme {
    pub light: bool,
    pub glass: bool,
    pub tint: [u8; 3],
    pub cover: f32,
    pub ink: Colour,
    pub muted: Colour,
    pub line: Colour,
    pub chip: Colour,
    pub chip_hover: Colour,
    pub accent: Colour,
    pub ring: Colour,
    pub warn: Colour,
    pub danger: Colour,
}

impl Theme {
    pub fn of(light: bool, glass: bool) -> Theme {
        let pick = |a: Colour, b: Colour| if light { a } else { b };
        Theme {
            light,
            glass,
            // near-solid and neutral: only a trace of the wallpaper comes through
            tint: if light { [249, 249, 250] } else { [30, 30, 32] },
            cover: if light { 0.95 } else { 0.96 },
            ink: pick([29, 29, 31, 255], [242, 242, 244, 255]),
            muted: pick([90, 90, 96, 255], [174, 174, 182, 255]),
            line: pick([0, 0, 0, 28], [255, 255, 255, 28]),
            chip: pick([0, 0, 0, 16], [255, 255, 255, 24]),
            chip_hover: pick([0, 0, 0, 28], [255, 255, 255, 40]),
            accent: pick([29, 95, 214, 255], [92, 156, 255, 255]),
            ring: pick([29, 95, 214, 255], [10, 132, 255, 255]),
            warn: pick([180, 83, 9, 255], [255, 159, 10, 255]),
            danger: pick([196, 36, 28, 255], [255, 122, 114, 255]),
        }
    }

    /// Follows the Windows settings; VOICE_MATERIAL=glass|solid overrides.
    pub fn system() -> Theme {
        if let Some(c) = high_contrast() {
            return Theme::contrast(c);
        }
        let glass = match std::env::var("VOICE_MATERIAL").as_deref() {
            Ok("glass") => true,
            Ok("solid") => false,
            _ => personalize(w!("EnableTransparency")),
        };
        Theme::of(personalize(w!("AppsUseLightTheme")), glass)
    }

    /// Solid, in the person's own system colours.
    fn contrast(c: Contrast) -> Theme {
        let solid = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let (ink, mark) = (solid(c.text), solid(c.highlight));
        let light = c.back.iter().map(|&v| v as u32).sum::<u32>() > 382;
        Theme {
            tint: c.back,
            cover: 1.0,
            ink,
            muted: ink,
            line: ink,
            chip: alpha(ink, 24),
            chip_hover: alpha(mark, 110),
            accent: mark,
            ring: mark,
            warn: ink,
            danger: ink,
            ..Theme::of(light, false)
        }
    }
}

/// The colours of a Windows contrast theme.
#[derive(Clone, Copy)]
pub struct Contrast {
    pub back: [u8; 3],
    pub text: [u8; 3],
    pub highlight: [u8; 3],
    pub highlight_text: [u8; 3],
}

pub fn high_contrast() -> Option<Contrast> {
    let mut info = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some(&mut info as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    if (info.dwFlags.0 & HCF_HIGHCONTRASTON.0) == 0 {
        return None;
    }
    let colour = |which| {
        let v = unsafe { GetSysColor(which) };
        [v as u8, (v >> 8) as u8, (v >> 16) as u8]
    };
    Some(Contrast {
        back: colour(COLOR_WINDOW),
        text: colour(COLOR_WINDOWTEXT),
        highlight: colour(COLOR_HIGHLIGHT),
        highlight_text: colour(COLOR_HIGHLIGHTTEXT),
    })
}

// ---------------------------------------------------------------------- canvas

/// Premultiplied RGBA pixels.
#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

fn mul(a: u8, b: u8) -> u8 {
    ((a as u32 * b as u32 + 127) / 255) as u8
}

fn over(dst: &mut [u8; 4], src: [u8; 4]) {
    let keep = 255 - src[3];
    for i in 0..4 {
        dst[i] = src[i].saturating_add(mul(dst[i], keep));
    }
}

/// Distance to a rounded rectangle, negative inside.
pub fn round_rect(x: f32, y: f32, r: [f32; 4], radius: f32) -> f32 {
    let radius = radius.min((r[2] - r[0]) / 2.0).min((r[3] - r[1]) / 2.0).max(0.0);
    let qx = (x - (r[0] + r[2]) / 2.0).abs() - (r[2] - r[0]) / 2.0 + radius;
    let qy = (y - (r[1] + r[3]) / 2.0).abs() - (r[3] - r[1]) / 2.0 + radius;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

pub fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, px: vec![[0; 4]; w * h] }
    }

    pub fn blend(&mut self, i: usize, c: Colour, cover: f32) {
        let a = (c[3] as f32 * cover + 0.5) as u8;
        if a > 0 {
            over(&mut self.px[i], [mul(c[0], a), mul(c[1], a), mul(c[2], a), a]);
        }
    }

    /// Fill where `distance` is negative, looking only inside `bounds`.
    pub fn fill(&mut self, bounds: [f32; 4], c: Colour, distance: impl Fn(f32, f32) -> f32) {
        let x0 = (bounds[0] - 1.0).floor().max(0.0) as usize;
        let y0 = (bounds[1] - 1.0).floor().max(0.0) as usize;
        let x1 = ((bounds[2] + 1.0).ceil().max(0.0) as usize).min(self.w);
        let y1 = ((bounds[3] + 1.0).ceil().max(0.0) as usize).min(self.h);
        for y in y0..y1 {
            for x in x0..x1 {
                let cover = coverage(distance(x as f32 + 0.5, y as f32 + 0.5));
                if cover > 0.0 {
                    self.blend(y * self.w + x, c, cover);
                }
            }
        }
    }

    pub fn rect(&mut self, r: [f32; 4], radius: f32, c: Colour) {
        self.fill(r, c, |x, y| round_rect(x, y, r, radius));
    }

    pub fn disc(&mut self, cx: f32, cy: f32, radius: f32, c: Colour) {
        self.rect([cx - radius, cy - radius, cx + radius, cy + radius], radius, c);
    }

    /// Connected line segments with round caps and joins.
    pub fn stroke(&mut self, points: &[(f32, f32)], width: f32, c: Colour) {
        let r = width / 2.0;
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &(x, y) in points {
            b = [b[0].min(x - r), b[1].min(y - r), b[2].max(x + r), b[3].max(y + r)];
        }
        self.fill(b, c, |x, y| {
            points.windows(2).fold(f32::MAX, |best, s| {
                let ((ax, ay), (bx, by)) = (s[0], s[1]);
                let (dx, dy) = (bx - ax, by - ay);
                let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
                best.min((x - ax - dx * t).hypot(y - ay - dy * t) - r)
            })
        });
    }

    /// Like PIL's arc: `outer` radius, width inward, degrees clockwise from 3 o'clock.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, outer: f32, width: f32, from: f32, sweep: f32, c: Colour) {
        let mid = outer - width / 2.0;
        let (from, sweep) = (from.to_radians(), sweep.to_radians());
        self.fill([cx - outer, cy - outer, cx + outer, cy + outer], c, |x, y| {
            let (dx, dy) = (x - cx, y - cy);
            let length = dx.hypot(dy);
            let ring = (length - mid).abs() - width / 2.0;
            if sweep >= TAU - 0.001 {
                return ring;
            }
            let at = (dy.atan2(dx) - from).rem_euclid(TAU);
            let inside = if at <= sweep { at.min(sweep - at) } else { -(at - sweep).min(TAU - at) };
            ring.max(-inside.clamp(-PI / 2.0, PI / 2.0).sin() * length)
        });
    }

    pub fn over(&mut self, src: &Canvas, x: i32, y: i32) {
        for sy in 0..src.h {
            let ty = y + sy as i32;
            if ty < 0 || ty >= self.h as i32 {
                continue;
            }
            for sx in 0..src.w {
                let tx = x + sx as i32;
                let s = src.px[sy * src.w + sx];
                if s[3] > 0 && tx >= 0 && tx < self.w as i32 {
                    over(&mut self.px[ty as usize * self.w + tx as usize], s);
                }
            }
        }
    }

    /// The same picture scaled by `k` about `(ox, oy)`, on a canvas of the same size.
    pub fn scaled(&self, k: f32, ox: f32, oy: f32) -> Canvas {
        let mut out = Canvas::new(self.w, self.h);
        let (w, h) = (self.w as isize, self.h as isize);
        let at = |x: isize, y: isize, i: usize| {
            if x < 0 || y < 0 || x >= w || y >= h {
                0.0
            } else {
                self.px[(y * w + x) as usize][i] as f32
            }
        };
        for (n, p) in out.px.iter_mut().enumerate() {
            let sx = ox + ((n % self.w) as f32 + 0.5 - ox) / k - 0.5;
            let sy = oy + ((n / self.w) as f32 + 0.5 - oy) / k - 0.5;
            let (x, y, tx, ty) = (sx.floor() as isize, sy.floor() as isize, sx - sx.floor(), sy - sy.floor());
            for (i, v) in p.iter_mut().enumerate() {
                let top = at(x, y, i) * (1.0 - tx) + at(x + 1, y, i) * tx;
                let low = at(x, y + 1, i) * (1.0 - tx) + at(x + 1, y + 1, i) * tx;
                *v = (top * (1.0 - ty) + low * ty + 0.5) as u8;
            }
        }
        out
    }

    /// Soft arrival: blur by `sigma`, then scale the whole layer by `opacity`.
    pub fn soften(&mut self, sigma: f32, opacity: f32) {
        blur(&mut self.px, self.w, self.h, sigma);
        let a = (opacity * 255.0) as u8;
        for p in &mut self.px {
            *p = p.map(|v| mul(v, a));
        }
    }
}

/// Three box blurs, close to a Gaussian.
fn blur(px: &mut [[u8; 4]], w: usize, h: usize, sigma: f32) {
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as isize;
    if r < 1 {
        return;
    }
    let mut out = px.to_vec();
    let pass = |src: &[[u8; 4]], dst: &mut [[u8; 4]], lines: usize, len: usize, step: usize, next: usize| {
        let n = (2 * r + 1) as u32;
        for line in 0..lines {
            let at = |i: isize| src[line * next + i.clamp(0, len as isize - 1) as usize * step];
            let mut sum = [0u32; 4];
            for i in -r..=r {
                let p = at(i);
                (0..4).for_each(|c| sum[c] += p[c] as u32);
            }
            for i in 0..len as isize {
                dst[line * next + i as usize * step] = sum.map(|s| ((s + n / 2) / n) as u8);
                let (add, drop) = (at(i + r + 1), at(i - r));
                (0..4).for_each(|c| sum[c] = sum[c] + add[c] as u32 - drop[c] as u32);
            }
        }
    };
    for _ in 0..3 {
        pass(px, &mut out, h, w, 1, w);
        pass(&out, px, w, h, w, 1);
    }
}

// -------------------------------------------------------------------- material

/// A dark hairline, a tight contact shadow and a wide soft one; nothing under
/// the glass. Returns the image and its margin around the capsule.
pub fn shadow(w: usize, h: usize, radius: f32, scale: f32, light: bool) -> (Canvas, i32) {
    let pad = (16.0 * scale * 2.5) as usize;
    let mut out = Canvas::new(w + 2 * pad, h + 2 * pad);
    let strength = if light { 0.6 } else { 1.0 };
    let p = pad as f32;
    let body = [p, p, p + w as f32, p + h as f32];
    let line = (scale * 0.8).round().max(1.0);
    // blurring a box gives, along each axis, the difference of two S curves
    let edge = |d: f32, sigma: f32| 0.5 + 0.5 * (d / (sigma * SQRT_2) * 1.128).tanh();
    let soft = |x: f32, y: f32, sigma: f32, offset: f32| {
        (edge(x - body[0], sigma) - edge(x - body[2], sigma))
            * (edge(y - body[1] - offset, sigma) - edge(y - body[3] - offset, sigma))
    };
    for y in 0..out.h {
        for x in 0..out.w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let inside = round_rect(fx, fy, body, radius);
            let hole = 1.0 - coverage(inside);
            if hole <= 0.0 {
                continue;
            }
            let wide = soft(fx, fy, 16.0 * scale, 12.0 * scale) * 0.36 * strength;
            let tight = soft(fx, fy, 4.0 * scale, 2.0 * scale) * 0.22 * strength;
            let a = (1.0 - (1.0 - wide) * (1.0 - tight)).max(coverage(inside - line) * 0.28 * strength);
            // squared, as the Python version's paste through its own alpha does
            out.px[y * out.w + x] = [0, 0, 0, ((a * hole).powi(2) * 255.0 + 0.5) as u8];
        }
    }
    (out, pad as i32)
}

/// The capsule: blurred backdrop, tint, lit top edge and a faint rim.
pub fn surface(backdrop: Option<&Canvas>, w: usize, h: usize, radius: f32, theme: &Theme, scale: f32) -> Canvas {
    let small = backdrop.filter(|_| theme.glass).map(|b| {
        let (sw, sh) = ((w / 4).max(1), (h / 4).max(1));
        let mut small = Canvas::new(sw, sh);
        for y in 0..sh {
            for x in 0..sw {
                let (mut sum, mut n) = ([0u32; 4], 0);
                for by in y * b.h / sh..((y + 1) * b.h / sh).max(y * b.h / sh + 1).min(b.h) {
                    for bx in x * b.w / sw..((x + 1) * b.w / sw).max(x * b.w / sw + 1).min(b.w) {
                        let p = b.px[by * b.w + bx];
                        (0..4).for_each(|c| sum[c] += p[c] as u32);
                        n += 1;
                    }
                }
                small.px[y * sw + x] = sum.map(|s| (s / n.max(1)) as u8);
            }
        }
        // sigma is in small pixels, as in the Python version
        blur(&mut small.px, sw, sh, 6.0 * scale);
        small
    });
    let mut out = Canvas::new(w, h);
    let edge = (scale * 0.8).round().max(1.0);
    let whole = [0.0, 0.0, w as f32, h as f32];
    let inner = [edge, edge, w as f32 - edge, h as f32 - edge];
    let tint = theme.tint.map(|v| v as f32);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let shape = coverage(round_rect(fx, fy, whole, radius));
            if shape <= 0.0 {
                continue;
            }
            let mut c = tint;
            if let Some(s) = &small {
                let sx = (fx * s.w as f32 / w as f32 - 0.5).clamp(0.0, (s.w - 1) as f32);
                let sy = (fy * s.h as f32 / h as f32 - 0.5).clamp(0.0, (s.h - 1) as f32);
                let (ix, iy, tx, ty) = (sx as usize, sy as usize, sx.fract(), sy.fract());
                let (jx, jy) = ((ix + 1).min(s.w - 1), (iy + 1).min(s.h - 1));
                let mut b = [0.0f32; 3];
                for (i, v) in b.iter_mut().enumerate() {
                    let p = |x: usize, y: usize| s.px[y * s.w + x][i] as f32;
                    *v = (p(ix, iy) * (1.0 - tx) + p(jx, iy) * tx) * (1.0 - ty)
                        + (p(ix, jy) * (1.0 - tx) + p(jx, jy) * tx) * ty;
                }
                let grey = 0.299 * b[0] + 0.587 * b[1] + 0.114 * b[2];
                for i in 0..3 {
                    let rich = (grey + (b[i] - grey) * 1.2).clamp(0.0, 255.0);
                    c[i] = rich + (tint[i] - rich) * theme.cover;
                }
            }
            let rim = (shape - coverage(round_rect(fx, fy, inner, (radius - edge).max(1.0)))).max(0.0);
            if rim > 0.0 {
                let ramp = 255.0 * y as f32 / h as f32;
                let top = rim * ((110.0 - ramp).max(0.0) * 2.0 / 255.0);
                let white = [
                    rim * if theme.light { 60.0 } else { 14.0 } / 255.0,
                    top * if theme.light { 160.0 } else { 40.0 } / 255.0,
                ];
                for k in white {
                    c = c.map(|v| v + (255.0 - v) * k);
                }
            }
            let a = (shape * 255.0 + 0.5) as u8;
            out.px[y * w + x] = [mul(c[0] as u8, a), mul(c[1] as u8, a), mul(c[2] as u8, a), a];
        }
    }
    out
}

/// Target highlight: a thin rounded line over a faint tint, with a dark
/// hairline outside it so it reads on light and dark pages alike.
pub fn ring(w: usize, h: usize, radius: f32, colour: Colour, scale: f32) -> (Canvas, i32) {
    let pad = (4.0 * scale).ceil() as usize;
    let mut out = Canvas::new(w + 2 * pad, h + 2 * pad);
    let line = (2.0 * scale).round().max(2.0);
    let p = pad as f32;
    let r = [p, p, p + w as f32, p + h as f32];
    for y in 0..out.h {
        for x in 0..out.w {
            let d = round_rect(x as f32 + 0.5, y as f32 + 0.5, r, radius);
            let at = y * out.w + x;
            out.blend(at, [0, 0, 0, 255], 0.28 * coverage((d - scale).max(-d)));
            out.blend(at, colour, 0.10 * coverage(d + line));
            out.blend(at, colour, coverage(d.max(-d - line)));
        }
    }
    (out, pad as i32)
}

// ------------------------------------------------------------------------- GDI

/// A top-down 32-bit bitmap selected into its own device context.
struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: usize,
    h: usize,
}

impl Dib {
    fn new(w: usize, h: usize) -> Option<Dib> {
        let header = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc, bitmap.into());
            Some(Dib { dc, bitmap, old, bits: bits as *mut u8, w, h })
        }
    }

    fn bytes(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, self.w * self.h * 4) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Show a canvas as the whole layered window, with per-pixel alpha.
pub fn paint(window: HWND, image: &Canvas, x: i32, y: i32, opacity: u8) {
    let Some(mut dib) = Dib::new(image.w, image.h) else { return };
    for (out, p) in dib.bytes().as_chunks_mut::<4>().0.iter_mut().zip(&image.px) {
        out.copy_from_slice(&[p[2], p[1], p[0], p[3]]);
    }
    let position = POINT { x, y };
    let size = SIZE { cx: image.w as i32, cy: image.h as i32 };
    let origin = POINT::default();
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: opacity, AlphaFormat: 1 };
    unsafe {
        let _ = UpdateLayeredWindow(
            window,
            None,
            Some(&position),
            Some(&size),
            Some(dib.dc),
            Some(&origin),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
    }
}

/// What is on screen in this rectangle. Our own windows are excluded by Windows.
pub fn capture(x: i32, y: i32, w: usize, h: usize) -> Option<Canvas> {
    let mut dib = Dib::new(w, h)?;
    unsafe {
        let screen = GetDC(None);
        let done = BitBlt(dib.dc, 0, 0, w as i32, h as i32, Some(screen), x, y, SRCCOPY);
        ReleaseDC(None, screen);
        done.ok()?;
    }
    let mut out = Canvas::new(w, h);
    for (p, b) in out.px.iter_mut().zip(dib.bytes().as_chunks::<4>().0) {
        *p = [b[2], b[1], b[0], 255];
    }
    Some(out)
}

// ----------------------------------------------------------------------- fonts
// Inter (OFL) and Lucide (ISC), cut down to what is used; licences sit beside them.

pub const FONT_TEXT: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
pub const FONT_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
pub const FONT_ICONS: &[u8] = include_bytes!("../assets/fonts/lucide.ttf");

/// The icons in the Lucide subset; a new one must be added to the file too.
pub mod lucide {
    pub const CHEVRON_DOWN: &str = "\u{e06d}";
    pub const MIC: &str = "\u{e118}";
    pub const MIC_OFF: &str = "\u{e119}";
    pub const SEARCH: &str = "\u{e151}";
    pub const SQUARE: &str = "\u{e167}";
}

/// Make the bundled fonts known to GDI, for this process only.
fn register_fonts() {
    static DONE: Once = Once::new();
    DONE.call_once(|| {
        for data in [FONT_TEXT, FONT_SEMIBOLD, FONT_ICONS] {
            let mut count = 0u32; // written by Windows
            unsafe {
                AddFontMemResourceEx(data.as_ptr().cast(), data.len() as u32, None, &raw mut count);
            }
        }
    });
}

// ------------------------------------------------------------------------ type

/// GDI text in the bundled fonts: white on black gives the coverage.
pub struct Type {
    dc: HDC,
    fonts: HashMap<(i32, i32), HFONT>,
}

/// The "weight" that stands for the icon font.
const ICONS: i32 = 0;

impl Type {
    pub fn new() -> Type {
        register_fonts();
        Type { dc: unsafe { CreateCompatibleDC(None) }, fonts: HashMap::new() }
    }

    fn font(&mut self, px: i32, weight: i32) -> HFONT {
        *self.fonts.entry((px, weight)).or_insert_with(|| unsafe {
            let (face, weight) = match weight {
                ICONS => (w!("lucide"), 400),
                600.. => (w!("Inter SemiBold"), 600),
                _ => (w!("Inter"), 400),
            };
            CreateFontW(
                -px,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                face,
            )
        })
    }

    /// A Lucide icon `px` square, centred on (cx, cy).
    pub fn icon(&mut self, canvas: &mut Canvas, glyph: &str, px: i32, cx: f32, cy: f32, c: Colour) {
        let width = self.width(glyph, px, ICONS);
        self.draw(canvas, glyph, px, ICONS, cx - width / 2.0, cy, c);
    }

    fn size(&mut self, text: &str, px: i32, weight: i32) -> (i32, i32) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let font = self.font(px, weight);
        let mut size = SIZE::default();
        unsafe {
            SelectObject(self.dc, font.into());
            let _ = GetTextExtentPoint32W(self.dc, &wide, &mut size);
        }
        (size.cx, size.cy)
    }

    pub fn width(&mut self, text: &str, px: i32, weight: i32) -> f32 {
        self.size(text, px, weight).0 as f32
    }

    /// Trim to width. `newest` drops the start, so the latest words stay.
    pub fn fit(&mut self, text: &str, px: i32, weight: i32, width: f32, newest: bool) -> String {
        if self.width(text, px, weight) <= width {
            return text.to_string();
        }
        let mut kept: Vec<char> = text.chars().collect();
        while !kept.is_empty() {
            if newest {
                kept.remove(0);
            } else {
                kept.pop();
            }
            let trial: String = kept.iter().collect();
            if self.width(&format!("…{trial}"), px, weight) <= width {
                break;
            }
        }
        let trial: String = kept.iter().collect();
        if newest {
            format!("…{trial}")
        } else {
            format!("{}…", trial.trim_end())
        }
    }

    /// Draw with the left edge at `x`, vertically centred on `cy`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, canvas: &mut Canvas, text: &str, px: i32, weight: i32, x: f32, cy: f32, c: Colour) {
        let (tw, th) = self.size(text, px, weight);
        if tw <= 0 {
            return;
        }
        let font = self.font(px, weight);
        let Some(mut dib) = Dib::new(tw as usize + 4, th as usize) else { return };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            SelectObject(dib.dc, font.into());
            SetBkMode(dib.dc, TRANSPARENT);
            SetTextColor(dib.dc, COLORREF(0xFFFFFF));
            let _ = TextOutW(dib.dc, 2, 0, &wide);
            let _ = GdiFlush();
        }
        let (left, top) = (x.round() as i32 - 2, (cy - th as f32 / 2.0).round() as i32);
        let w = dib.w;
        for (i, b) in dib.bytes().as_chunks::<4>().0.iter().enumerate() {
            let (tx, ty) = (left + (i % w) as i32, top + (i / w) as i32);
            if b[1] > 0 && tx >= 0 && ty >= 0 && (tx as usize) < canvas.w && (ty as usize) < canvas.h {
                canvas.blend(ty as usize * canvas.w + tx as usize, c, b[1] as f32 / 255.0);
            }
        }
    }
}

// --------------------------------------------------------------------- marks
// The animated ones, laid out on a 24-unit square of `size` pixels.

fn units(cx: f32, cy: f32, size: f32) -> impl Fn(f32, f32) -> (f32, f32) {
    let unit = size / 24.0;
    move |x, y| (cx + (x - 12.0) * unit, cy + (y - 12.0) * unit)
}

/// Five bars. They move while you speak and rest small otherwise.
pub fn waveform(c: &mut Canvas, cx: f32, cy: f32, size: f32, colour: Colour, phase: f64, live: bool) {
    let (at, k) = (units(cx, cy, size), size / 24.0);
    for (i, height) in [9.0f32, 16.0, 20.0, 14.0, 8.0].into_iter().enumerate() {
        let h = if live {
            let period = 0.5 + i as f64 * 0.07;
            let turns = ((phase - i as f64 * 0.09) / period).rem_euclid(1.0) as f32;
            height * (0.35 + 0.65 * (0.5 - 0.5 * (TAU * turns).cos()))
        } else {
            height * 0.45
        };
        let x = 2.0 + i as f32 * 4.4;
        let (a, b) = (at(x, 12.0 - h / 2.0), at(x + 2.5, 12.0 + h / 2.0));
        c.rect([a.0, a.1, b.0, b.1], 1.25 * k, colour);
    }
}

pub fn spinner(c: &mut Canvas, cx: f32, cy: f32, size: f32, colour: Colour, track: Colour, phase: f64) {
    let k = size / 24.0;
    c.arc(cx, cy, 11.2 * k, 2.6 * k, 0.0, 360.0, track);
    let end = (phase / 0.8).rem_euclid(1.0) as f32 * 360.0;
    c.arc(cx, cy, 11.2 * k, 2.6 * k, end - 90.0, 90.0, colour);
}

/// A tick that draws itself onto a filled circle.
pub fn check(c: &mut Canvas, cx: f32, cy: f32, size: f32, disc: Colour, tick: Colour, progress: f32) {
    let (at, k) = (units(cx, cy, size), size / 24.0);
    c.disc(cx, cy, 12.0 * k, disc);
    if progress <= 0.0 {
        return;
    }
    let (a, b, d) = ((6.5, 12.5), (10.2, 16.2), (17.5, 8.2));
    let mix = |p: (f32, f32), q: (f32, f32), t: f32| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
    let first = mix(a, b, (progress / 0.33).min(1.0));
    let mut points = vec![at(a.0, a.1), at(first.0, first.1)];
    if progress > 0.33 {
        let next = mix(b, d, ((progress - 0.33) / 0.67).min(1.0));
        points.push(at(next.0, next.1));
    }
    c.stroke(&points, 2.6 * k, tick);
}

/// Time remaining as a ring around a stop square.
pub fn countdown(c: &mut Canvas, cx: f32, cy: f32, size: f32, colour: Colour, track: Colour, left: f32) {
    let k = size / 24.0;
    c.arc(cx, cy, 11.3 * k, 2.7 * k, 0.0, 360.0, track);
    if left > 0.0 {
        c.arc(cx, cy, 11.3 * k, 2.7 * k, -90.0 + 360.0 * (1.0 - left), 360.0 * left, colour);
    }
    c.rect([cx - 3.4 * k, cy - 3.4 * k, cx + 3.4 * k, cy + 3.4 * k], 1.3 * k, colour);
}

// ------------------------------------------------------------------------- PNG

/// An opaque-background PNG with uncompressed data, so no codec is needed.
pub fn save_png(path: &std::path::Path, image: &Canvas) -> std::io::Result<()> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let mut crc = !0u32;
        for &b in &out[start..] {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        out.extend((!crc).to_be_bytes());
    }
    let mut raw = Vec::with_capacity((image.w * 4 + 1) * image.h);
    for row in image.px.chunks(image.w) {
        raw.push(0);
        row.iter().for_each(|p| raw.extend(p));
    }
    let mut data = vec![0x78, 0x01];
    let blocks = raw.chunks(65535).count();
    for (i, block) in raw.chunks(65535).enumerate() {
        data.push((i + 1 == blocks) as u8);
        data.extend((block.len() as u16).to_le_bytes());
        data.extend((!(block.len() as u16)).to_le_bytes());
        data.extend(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &x| {
        let a = (a + x as u32) % 65521;
        (a, (b + a) % 65521)
    });
    data.extend(((b << 16) | a).to_be_bytes());
    let mut header = Vec::new();
    header.extend((image.w as u32).to_be_bytes());
    header.extend((image.h as u32).to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_settles_on_its_target() {
        let mut s = Spring::new(0.0, 0.34, 0.3);
        s.target = 100.0;
        for _ in 0..200 {
            s.step(0.014);
        }
        assert!(!s.moving() && s.value == 100.0);
    }

    #[test]
    fn rounded_rectangle_distance() {
        let r = [0.0, 0.0, 100.0, 48.0];
        assert!(round_rect(50.0, 24.0, r, 24.0) < 0.0);
        assert!(round_rect(1.0, 1.0, r, 24.0) > 0.0);
    }

    #[test]
    #[ignore = "writes a picture of the highlight to THEATR_PREVIEW"]
    fn preview_highlight() {
        let mut page = Canvas::new(520, 130);
        page.rect([0.0, 0.0, 260.0, 130.0], 0.0, [243, 243, 243, 255]);
        page.rect([260.0, 0.0, 520.0, 130.0], 0.0, [32, 32, 32, 255]);
        for (x, button, colour) in
            [(70.0, [255, 255, 255, 255], [0, 95, 184, 255]), (330.0, [55, 55, 55, 255], [255, 159, 10, 255])]
        {
            page.rect([x, 45.0, x + 120.0, 81.0], 5.0, button);
            let (ring, pad) = ring(126, 42, 7.0, colour, 1.0);
            page.over(&ring, x as i32 - 3 - pad, 42 - pad);
        }
        save_png(std::path::Path::new(&std::env::var("THEATR_PREVIEW").unwrap()), &page).unwrap();
    }
}
