//! Developer tool: probes winvd read-only and renders icon previews.
//! `cargo run --example probe -- <output-dir>`

#[allow(dead_code)]
#[path = "../src/icon.rs"]
mod icon;

use std::io::Write;

fn main() {
    let count = winvd::get_desktop_count();
    println!("Desktops: {count:?}");
    match winvd::get_current_desktop() {
        Ok(d) => println!("Current: index {:?}, name {:?}", d.get_index(), d.get_name()),
        Err(e) => println!("Current: error {e:?}"),
    }
    if let Ok(desktops) = winvd::get_desktops() {
        for d in desktops {
            println!("  {:?} {:?}", d.get_index(), d.get_name());
        }
    }

    let Some(dir) = std::env::args().nth(1) else { return };
    // Preview: numbers 1–10 per size on a light and a dark taskbar, magnified 8×.
    let sizes = [16, 20, 24, 32];
    let labels: Vec<String> = (1..=10).map(|n| n.to_string()).collect();
    let scale = 8;
    let cell = 40;
    let width = labels.len() * cell * scale;
    let height = sizes.len() * 2 * cell * scale;
    let mut img = vec![[0u8; 3]; width * height];
    for (row, &size) in sizes.iter().enumerate() {
        for (theme, bg) in [[0xF3, 0xF3, 0xF3], [0x20, 0x20, 0x20]].into_iter().enumerate() {
            let y0 = (row * 2 + theme) * cell;
            for (col, label) in labels.iter().enumerate() {
                let px = icon::pixels(label, size).expect("render");
                let x0 = col * cell;
                for y in 0..cell {
                    for x in 0..cell {
                        let (ox, oy) = (x as i32 - 4, y as i32 - 4);
                        let mut c = bg;
                        if ox >= 0
                            && oy >= 0
                            && (ox as usize) < size as usize
                            && (oy as usize) < size as usize
                        {
                            let p = px[oy as usize * size as usize + ox as usize];
                            let a = (p >> 24) as f32 / 255.0;
                            let src = [(p >> 16) as u8, (p >> 8) as u8, p as u8];
                            for i in 0..3 {
                                c[i] = (src[i] as f32 * a + bg[i] as f32 * (1.0 - a)).round() as u8;
                            }
                        }
                        for sy in 0..scale {
                            for sx in 0..scale {
                                img[((y0 + y) * scale + sy) * width + (x0 + x) * scale + sx] = c;
                            }
                        }
                    }
                }
            }
        }
    }
    // Write PPM; the test script converts it to PNG.
    let path = std::path::Path::new(&dir).join("icons.ppm");
    let mut f = std::fs::File::create(&path).unwrap();
    write!(f, "P6\n{width} {height}\n255\n").unwrap();
    for p in img {
        f.write_all(&p).unwrap();
    }
    println!("Preview: {}", path.display());
}
