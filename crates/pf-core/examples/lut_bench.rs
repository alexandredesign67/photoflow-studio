use pf_core::develop::{DevelopParams, render_rgb8, render_rgb8_image};
use std::time::Instant;
fn main() {
    let img = image::RgbImage::from_fn(3450, 2300, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x ^ y) % 256) as u8])
    });
    let small = image::RgbImage::from_fn(8, 8, |x, y| image::Rgb([x as u8, y as u8, 3]));
    let p = DevelopParams {
        exposure: 0.3,
        contrast: 10.0,
        ..Default::default()
    };
    for _ in 0..3 {
        let t = Instant::now();
        let _ = render_rgb8(&small, 1.0, &p);
        let b = t.elapsed();
        let t = Instant::now();
        let _ = render_rgb8(&img, 1.0, &p);
        let h = t.elapsed();
        let t = Instant::now();
        let _ = render_rgb8_image(&img, 1.0, &p);
        println!(
            "só tabela {b:?} | 8 MP com histograma {h:?} | 8 MP direto {:?}",
            t.elapsed()
        );
    }
}
