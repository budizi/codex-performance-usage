//! Render the same Win32 drawing functions without showing any windows.
use super::*;
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::Graphics::Gdi::*;

#[test]
fn proof() {
    let Some(dir) = std::env::var_os("CPU_PROOF_DIR") else {
        return;
    };
    let dir = Path::new(&dir);
    let overview = std::env::var_os("CPU_RELEASE_SHOTS").is_some();
    let layouts: &[(i32, i32)] = if overview {
        &[(480, -1)]
    } else {
        &[(480, -1), (480, 1), (355, -1), (240, -1), (72, -1)]
    };
    std::fs::create_dir_all(dir).unwrap();
    for dpi in [96, 120, 144, 192] {
        for dark in [false, true] {
            unsafe {
                let mut stats = sample();
                if overview {
                    stats.used = Some(160208);
                    stats.last_parts = Some([155200, 131680, 5008]);
                } else {
                    stats.used = Some(245000);
                    stats.last_parts = Some([244000, 216000, 1000]);
                }
                let (cw, ch) = paint::detail_size(dpi, 1);
                let gap = (if overview { 20 } else { 12 } * dpi / 96) as i32;
                let (_, bh, _) = paint::size(&stats, dpi, 1000);
                let w = cw * 3 + gap * 4;
                let h = ch + layouts.len() as i32 * (bh + gap) + gap * 2;
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
                info.bmiHeader.biWidth = w;
                info.bmiHeader.biHeight = h;
                info.bmiHeader.biPlanes = 1;
                info.bmiHeader.biBitCount = 32;
                let mut pixels = null_mut();
                let dc = CreateCompatibleDC(null_mut());
                let bitmap =
                    CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
                assert!(!pixels.is_null());
                let old = SelectObject(dc, bitmap);
                let brush = CreateSolidBrush(if dark { 0x00343030 } else { 0x00f3f2f2 });
                FillRect(
                    dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    },
                    brush,
                );
                DeleteObject(brush);
                let mut y = gap;
                for &(dip, hover) in layouts {
                    let (width, _, _) = paint::size(&stats, dpi, dip * dpi as i32 / 96);
                    SetViewportOrgEx(dc, (w - width) / 2, y, null_mut());
                    layer::Layer::render(&paint::Bar {
                        stats: &stats,
                        dpi,
                        width,
                        dark,
                        hover,
                        selected: -1,
                    })
                    .unwrap()
                    .composite(dc);
                    y += bh + gap;
                }
                for i in 0..3 {
                    let offset = if overview {
                        (ch - paint::detail_size(dpi, i).1) / 2
                    } else {
                        0
                    };
                    SetViewportOrgEx(dc, gap + (cw + gap) * i, y + offset, null_mut());
                    paint::detail(dc, &stats, dpi, dark, i);
                }
                GdiFlush();
                let raw = std::slice::from_raw_parts(pixels as *const u8, (w * h * 4) as usize);
                let mut bytes = b"BM".to_vec();
                bytes.extend_from_slice(&((54 + raw.len()) as u32).to_le_bytes());
                bytes.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0]);
                bytes.extend_from_slice(std::slice::from_raw_parts(
                    (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
                    40,
                ));
                bytes.extend_from_slice(raw);
                let name = if dark { "dark" } else { "light" };
                std::fs::write(dir.join(format!("{name}-{dpi}.bmp")), bytes).unwrap();
                SelectObject(dc, old);
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
        }
    }
}
