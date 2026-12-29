//! Small, short-lived 32-bit surface for the composer bar. The window manager
//! keeps the last frame. No desktop capture, polling or continuous rendering.
use crate::paint::Bar;
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
};

pub struct Layer {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: SIZE,
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

const BLEND: BLENDFUNCTION = BLENDFUNCTION {
    BlendOp: AC_SRC_OVER as u8,
    BlendFlags: 0,
    SourceConstantAlpha: 255,
    AlphaFormat: AC_SRC_ALPHA as u8,
};

// GDI doesn't preserve alpha. On black, each channel already contains the
// premultiplied ink. White adds (255 - alpha), including antialiased text.
// Reserve one alpha step for hit testing: Windows passes clicks through zero.
fn premultiply(black: &mut [u8], white: &[u8], dark: bool) {
    let hit_plane = if dark { [0, 0, 0, 1] } else { [1, 1, 1, 1] };
    for (b, w) in black
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(white.as_chunks::<4>().0)
    {
        let delta = w[0]
            .saturating_sub(b[0])
            .min(w[1].saturating_sub(b[1]))
            .min(w[2].saturating_sub(b[2]));
        if delta == 255 {
            b.copy_from_slice(&hit_plane)
        } else {
            b[3] = 255 - delta
        }
    }
}

// Reduce premultiplied pixels in place. Keep the original DIB stride so the
// top-left w by h rectangle can be sent directly to UpdateLayeredWindow.
fn reduce<const N: usize>(frame: &mut [u8], width: usize, height: usize) {
    let data = frame.as_chunks_mut::<4>().0;
    let stride = width * N;
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u16; 4];
            for dy in 0..N {
                let start = (y * N + dy) * stride + x * N;
                for sample in &data[start..start + N] {
                    for i in 0..4 {
                        sum[i] += sample[i] as u16;
                    }
                }
            }
            let count = (N * N) as u16;
            data[y * stride + x] = sum.map(|c| ((c + count / 2) / count) as u8);
        }
    }
}

// Downsampling leaves thin stems lighter than Chromium, particularly on CJK
// glyphs. Move partially covered text pixels towards their own opaque ink.
// Account for the hover fill so it cannot become a rectangle around the text.
fn strengthen(frame: &mut [u8], stride: i32, scale: i32, spans: &[crate::paint::InkSpan]) {
    let data = frame.as_chunks_mut::<4>().0;
    for span in spans {
        let column = |v: i32| ((v + scale / 2) / scale).clamp(0, stride / scale) as usize;
        let start = column(span.start);
        let end = column(span.end);
        for row in data.chunks_exact_mut(stride as usize) {
            for pixel in &mut row[start..end] {
                let a = pixel[3];
                if a <= span.background_alpha || a == 255 {
                    continue;
                }
                let amount =
                    (u32::from(a - span.background_alpha) * u32::from(span.strength) + 127) / 255;
                let mix = |from: u8, to: u8| {
                    ((u32::from(from) * (255 - amount) + u32::from(to) * amount + 127) / 255) as u8
                };
                for (c, ink) in pixel[..3].iter_mut().zip(span.ink) {
                    *c = mix(*c, ink);
                }
                pixel[3] = mix(a, 255);
            }
        }
    }
}

impl Layer {
    pub fn render(bar: &Bar<'_>) -> Option<Self> {
        let (w, h, _) = crate::paint::size(bar.stats, bar.dpi, bar.width);
        if w <= 0 || w != bar.width {
            return None;
        }
        unsafe {
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            let scale = if bar.dpi <= 144 {
                3
            } else if bar.dpi <= 240 {
                2
            } else {
                1
            };
            let (sw, sh) = (w * scale, h * scale);
            info.bmiHeader.biWidth = sw;
            info.bmiHeader.biHeight = -2 * sh;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            let result = Self {
                dc,
                bitmap,
                old,
                size: SIZE { cx: w, cy: h },
            };
            if old.is_null() || pixels.is_null() {
                return None;
            }
            let mut spans = Vec::with_capacity(24);
            bar.draw_on(dc, 0, scale, &mut spans);
            if SetViewportOrgEx(dc, 0, sh, null_mut()) == 0 {
                return None;
            }
            bar.draw_on(dc, 0xffffff, scale, &mut spans);
            if SetViewportOrgEx(dc, 0, 0, null_mut()) == 0 || GdiFlush() == 0 {
                return None;
            }
            let bytes = (4 * sw * sh) as usize;
            let frame = std::slice::from_raw_parts_mut(pixels.cast::<u8>(), bytes * 2);
            let (black, white) = frame.split_at_mut(bytes);
            premultiply(black, white, bar.dark);
            match scale {
                3 => reduce::<3>(black, w as usize, h as usize),
                2 => reduce::<2>(black, w as usize, h as usize),
                _ => {}
            }
            strengthen(&mut black[..(sw * h * 4) as usize], sw, scale, &spans);
            Some(result)
        }
    }

    pub unsafe fn present(&self, window: HWND, x: i32, y: i32) -> bool {
        UpdateLayeredWindow(
            window,
            null_mut(),
            &POINT { x, y },
            &self.size,
            self.dc,
            &POINT { x: 0, y: 0 },
            0,
            &BLEND,
            ULW_ALPHA,
        ) != 0
    }

    #[cfg(test)]
    pub unsafe fn composite(&self, dst: HDC) {
        let SIZE { cx: w, cy: h } = self.size;
        assert_ne!(
            GdiAlphaBlend(dst, 0, 0, w, h, self.dc, 0, 0, w, h, BLEND),
            0
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(bar: &Bar<'_>) -> Vec<[u8; 4]> {
        let frame = Layer::render(bar).unwrap();
        unsafe {
            let mut data: BITMAP = zeroed();
            assert_ne!(
                GetObjectW(
                    frame.bitmap,
                    size_of::<BITMAP>() as i32,
                    (&mut data as *mut BITMAP).cast()
                ),
                0
            );
            assert!(!data.bmBits.is_null());
            std::slice::from_raw_parts(
                data.bmBits.cast::<[u8; 4]>(),
                (data.bmWidth * frame.size.cy) as usize,
            )
            .chunks_exact(data.bmWidth as usize)
            .flat_map(|row| row[..frame.size.cx as usize].iter().copied())
            .collect()
        }
    }

    #[test]
    fn resting_background_and_segment_highlights() {
        let stats = crate::sample();
        for dpi in [96, 120, 144, 192] {
            for dark in [false, true] {
                for dip in [72, 222, 320, 390, 424] {
                    let (width, _, edges) = crate::paint::size(&stats, dpi, dip * dpi as i32 / 96);
                    let mut bar = Bar {
                        stats: &stats,
                        dpi,
                        width,
                        dark,
                        hover: -1,
                        selected: -1,
                    };
                    let idle = pixels(&bar);
                    assert!(idle
                        .iter()
                        .all(|p| p[3] > 0 && p[..3].iter().all(|&v| v <= p[3])));
                    assert!(idle.iter().take(width as usize).all(|p| p[3] == 1));
                    assert!(idle.iter().filter(|p| p[3] == 1).count() > idle.len() / 2);
                    assert!(idle.iter().any(|p| p[3] == 255));
                    if dip >= 320 {
                        assert!(idle.iter().any(|p| p[3] > 1 && p[3] < 255));
                    }
                    bar.hover = 1;
                    let hot = pixels(&bar);
                    bar.hover = -1;
                    bar.selected = 1;
                    assert_eq!(hot, pixels(&bar));
                    let mut lit = 0;
                    for (i, (a, b)) in idle.iter().zip(&hot).enumerate() {
                        let x = (i as i32) % width;
                        if x < edges[0] || x >= edges[1] {
                            assert_eq!(a, b);
                        } else if a[3] == 1 && b[3] > 1 {
                            assert!(b[3] <= if dark { 21 } else { 16 });
                            lit += 1;
                        }
                    }
                    assert!(lit > 0);
                }
            }
        }
    }
    #[test]
    fn stroke_correction_preserves_icons_highlight_and_full_ink() {
        let pixels = [
            [24, 24, 24, 62],
            [20, 20, 20, 20],
            [80, 80, 80, 120],
            [180, 180, 180, 255],
            [17, 17, 17, 36],
        ];
        let mut corrected = pixels;
        let span = crate::paint::InkSpan {
            start: 1,
            end: 4,
            background_alpha: 20,
            ink: [180, 180, 180, 0],
            strength: 112,
        };
        strengthen(corrected.as_flattened_mut(), 5, 1, &[span]);
        for i in [0, 1, 3, 4] {
            assert_eq!(corrected[i], pixels[i]);
        }
        assert!(corrected[2][3] > 120 && corrected[2][3] < 255);
        assert!(corrected[2][0] > 80 && corrected[2][0] <= corrected[2][3]);
    }
    #[test]
    fn hit_plane_and_antialiasing() {
        for dark in [false, true] {
            let mut b = [0, 0, 0, 0, 35, 20, 10, 0, 19, 151, 206, 0];
            let w = [255, 255, 255, 0, 162, 147, 137, 0, 19, 151, 206, 0];
            premultiply(&mut b, &w, dark);
            assert_eq!(b[3], 1);
            assert_eq!(&b[4..], &[35, 20, 10, 128, 19, 151, 206, 255]);
        }
    }
}
