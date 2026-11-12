//! Tray icon showing the desktop number, rendered at runtime with GDI.
//!
//! White digits on a colored, rounded square: easy to read on light and dark
//! taskbars. GDI draws the text grayscale-antialiased onto black; the red
//! channel then serves as the text's opacity.

use std::ffi::c_void;

use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, FF_SWISS, FW_BOLD, GdiFlush, HBITMAP, HDC, HFONT, OUT_TT_PRECIS, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, TextOutW, VARIABLE_PITCH,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};
use windows::core::w;

/// Background of the square (RGB).
const BADGE: (u8, u8, u8) = (0x00, 0x5F, 0xB8);

pub fn render(text: &str, size: i32) -> Option<HICON> {
    let size = size.max(16);
    let pixels = pixels(text, size)?;
    unsafe {
        let (color, bits) = dib(size)?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits, pixels.len());
        // The mask is ignored for 32-bit color bitmaps with alpha, but it must exist.
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(mask);
        let _ = DeleteObject(color);
        icon
    }
}

/// BGRA pixels (non-premultiplied alpha, like .ico files), rows top to bottom.
pub fn pixels(text: &str, size: i32) -> Option<Vec<u32>> {
    let n = size as usize;
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut coverage = vec![0u8; n * n];
    // Canvas 3× as large so nothing gets clipped at the edge while measuring;
    // the icon is the middle square.
    let m = 3 * n;
    let origin = size;
    unsafe {
        let (bitmap, bits) = dib(3 * size)?;
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, bitmap);
        let px = std::slice::from_raw_parts_mut(bits, m * m);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));

        // Find the largest font whose digits fit into the square.
        let max_w = size * 84 / 100;
        let max_h = size * 70 / 100;
        let mut em = size + size / 3;
        let (font, bbox) = loop {
            let font = bold_font(em);
            let bbox = draw(dc, font, &wide, origin, origin, px, m);
            px.fill(0);
            let fits = bbox.is_some_and(|(x0, y0, x1, y1)| x1 - x0 <= max_w && y1 - y0 <= max_h);
            if fits || em <= 6 {
                break (font, bbox);
            }
            let _ = DeleteObject(font);
            em -= 1;
        };
        // Center on the pixels actually drawn, not on the line height.
        if let Some((x0, y0, x1, y1)) = bbox {
            let dx = origin + (size - (x1 - x0) + 1) / 2 - (x0 - origin);
            let dy = origin + (size - (y1 - y0) + 1) / 2 - (y0 - origin);
            draw(dc, font, &wide, dx, dy, px, m);
        }
        for y in 0..n {
            for x in 0..n {
                coverage[y * n + x] = (px[(n + y) * m + n + x] & 0xFF) as u8;
            }
        }

        let _ = DeleteObject(font);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap);
    }

    let radius = size as f32 * 0.22;
    let mut out = vec![0u32; n * n];
    for y in 0..n {
        for x in 0..n {
            let text = coverage[y * n + x] as f32 / 255.0;
            let alpha = rounded_rect_coverage(x, y, size as f32, radius);
            let mix = |c: u8| (c as f32 + (255.0 - c as f32) * text).round() as u32;
            let a = (alpha * 255.0).round() as u32;
            out[y * n + x] = (a << 24) | (mix(BADGE.0) << 16) | (mix(BADGE.1) << 8) | mix(BADGE.2);
        }
    }
    Some(out)
}

/// Top-down 32-bit DIB section; returns the bitmap and a pointer to its pixels.
unsafe fn dib(size: i32) -> Option<(HBITMAP, *mut u32)> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    if bits.is_null() {
        let _ = unsafe { DeleteObject(bitmap) };
        return None;
    }
    Some((bitmap, bits as *mut u32))
}

unsafe fn bold_font(em: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -em,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0.into(),
            OUT_TT_PRECIS.0.into(),
            CLIP_DEFAULT_PRECIS.0.into(),
            ANTIALIASED_QUALITY.0.into(),
            (VARIABLE_PITCH.0 | FF_SWISS.0).into(),
            w!("Segoe UI"),
        )
    }
}

/// Draws `text` at (x, y) and returns the pixel bounding box (x0, y0, x1, y1), x1/y1 exclusive.
unsafe fn draw(
    dc: HDC,
    font: HFONT,
    text: &[u16],
    x: i32,
    y: i32,
    px: &[u32],
    n: usize,
) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let old = SelectObject(dc, font);
        let _ = TextOutW(dc, x, y, text);
        SelectObject(dc, old);
        // GDI batches drawing calls; flush before reading the DIB pixels directly.
        let _ = GdiFlush();
    }
    let mut bbox: Option<(i32, i32, i32, i32)> = None;
    for (i, p) in px.iter().enumerate() {
        if p & 0xFF != 0 {
            let (px_x, px_y) = ((i % n) as i32, (i / n) as i32);
            bbox = Some(match bbox {
                None => (px_x, px_y, px_x + 1, px_y + 1),
                Some((x0, y0, x1, y1)) => (x0.min(px_x), y0.min(px_y), x1.max(px_x + 1), y1.max(px_y + 1)),
            });
        }
    }
    bbox
}

/// Fraction of pixel (x, y) that lies inside the rounded square (4×4 supersampling).
fn rounded_rect_coverage(x: usize, y: usize, size: f32, r: f32) -> f32 {
    let mut hits = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let px = x as f32 + (sx as f32 + 0.5) / 4.0;
            let py = y as f32 + (sy as f32 + 0.5) / 4.0;
            let dx = (r - px).max(px - (size - r)).max(0.0);
            let dy = (r - py).max(py - (size - r)).max(0.0);
            if dx * dx + dy * dy <= r * r {
                hits += 1;
            }
        }
    }
    hits as f32 / 16.0
}
