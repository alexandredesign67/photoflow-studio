use pf_core::export::{OutputSharpen, unsharp_luma};
use std::time::Instant;
fn main() {
    let img = image::RgbImage::from_fn(3450, 2300, |x, y| {
        image::Rgb([
            (x * 3 % 256) as u8,
            (y * 5 % 256) as u8,
            ((x ^ y) % 256) as u8,
        ])
    });
    let (r, a) = OutputSharpen::default().strength(3450);
    println!("raio {r} quantidade {a}");
    for _ in 0..3 {
        let mut i = img.clone();
        let t = Instant::now();
        unsharp_luma(&mut i, r, a);
        println!("{:?}", t.elapsed());
    }
}
