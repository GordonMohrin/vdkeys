//! Developer tool: switch to desktop N (1-based). `cargo run --example goto -- 3`
fn main() {
    let n: u32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    match winvd::switch_desktop(n - 1) {
        Ok(_) => println!("switched to desktop {n}"),
        Err(e) => println!("error {e:?}"),
    }
}
