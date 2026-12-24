//! The app icon for the tray and the eframe window: the renders made by
//! assets/render_icon.py, read straight out of the embedded .ico files.
use std::collections::HashMap;
use std::sync::Mutex;

use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

const NORMAL: &[u8] = include_bytes!("../assets/theatr.ico");
const PAUSED: &[u8] = include_bytes!("../assets/theatr-paused.ico");

/// Straight-alpha RGBA, `size` x `size`, top row first.
pub fn rgba(size: u32) -> Vec<u8> {
    render(size, false)
}

/// The images of an .ico of 32-bit bitmaps, smallest first: (size, BGRA rows bottom-up).
fn images(ico: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    ico[6..6 + 16 * count].chunks_exact(16).map(move |e| {
        let size = if e[0] == 0 { 256 } else { e[0] as u32 };
        let start = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize + 40;
        (size, &ico[start..start + (size * size * 4) as usize])
    })
}

/// The hand-made image of this size if there is one, else the next larger one
/// (or the largest) area-averaged to fit.
fn render(size: u32, paused: bool) -> Vec<u8> {
    let ico = if paused { PAUSED } else { NORMAL };
    let (from, bgra) = images(ico)
        .find(|&(s, _)| s >= size)
        .or_else(|| images(ico).last())
        .unwrap_or_default();
    // in units of 1/size of a source pixel, so the overlaps are whole numbers
    let overlap = |out: u32, src: u32| {
        u64::from(((out + 1) * from).min((src + 1) * size).saturating_sub((out * from).max(src * size)))
    };
    let span = |out: u32| out * from / size..((out + 1) * from).div_ceil(size);
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut colour, mut alpha) = ([0u64; 3], 0u64);
            for sy in span(y) {
                for sx in span(x) {
                    let p = &bgra[(((from - 1 - sy) * from + sx) * 4) as usize..][..4];
                    let a = overlap(x, sx) * overlap(y, sy) * u64::from(p[3]);
                    alpha += a;
                    for c in 0..3 {
                        colour[c] += a * u64::from(p[2 - c]);
                    }
                }
            }
            let round = |v: u64, by: u64| ((v + by / 2) / by.max(1)) as u8;
            rgba.extend(colour.map(|c| round(c, alpha)));
            rgba.push(round(alpha, u64::from(from * from)));
        }
    }
    rgba
}

/// An icon of `size` pixels; `paused` is silver-grey with a pause sign. Icons are
/// cached and shared for the life of the process: do not DestroyIcon them.
/// Returns a null handle if Windows refuses to create one.
pub fn hicon(size: i32, paused: bool) -> HICON {
    static CACHE: Mutex<Option<HashMap<(i32, bool), usize>>> = Mutex::new(None);
    let size = size.clamp(8, 256);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(&handle) = cache.get(&(size, paused)) {
        return HICON(handle as *mut _);
    }
    let icon = create(size, paused);
    if !icon.is_invalid() {
        cache.insert((size, paused), icon.0 as usize);
    }
    icon
}

fn create(size: i32, paused: bool) -> HICON {
    let mut bgra = render(size as u32, paused);
    bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    // the alpha channel does the masking; rows of a 1-bit bitmap are word aligned
    let mask = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
    unsafe {
        let colour = CreateBitmap(size, size, 1, 32, Some(bgra.as_ptr() as *const _));
        let mask = CreateBitmap(size, size, 1, 1, Some(mask.as_ptr() as *const _));
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: colour, ..Default::default() };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(colour.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_every_size_and_paused_differs() {
        for size in [16, 20, 24, 32, 40, 48, 64, 128, 256, 300] {
            let px = rgba(size);
            assert_eq!(px.len(), (size * size * 4) as usize);
            assert_eq!(px[3], 0, "corner is transparent at {size}");
            assert!(px.chunks(4).any(|p| p[3] == 255), "solid tile at {size}");
            assert_ne!(px, render(size, true));
        }
        assert!(!hicon(16, false).is_invalid() && !hicon(40, true).is_invalid());
        assert_eq!(hicon(16, false), hicon(16, false));
    }
}
