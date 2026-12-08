//! Detalhe (Fase 4b): redução de ruído e nitidez.
//!
//! Trabalham sobre a imagem já codificada em sRGB (0–1, em ponto flutuante), separada em
//! luminância e cor:
//! - **Ruído de luminância**: filtro guiado (preserva bordas). "Detalhe" protege texturas
//!   finas; "Contraste" devolve parte do contraste local removido.
//! - **Ruído de cor**: a cor é suavizada guiada pela luminância (não borra a cor sobre as
//!   bordas). "Detalhe" mantém pequenos detalhes coloridos; "Suavidade" tira manchas
//!   grandes de cor.
//! - **Nitidez**: máscara de nitidez na luminância. "Detalhe" controla os halos; "Máscara"
//!   restringe às bordas (0 = imagem toda).
//!
//! Os raios são em pixels da **resolução total**. Numa imagem reduzida (edição na tela) o
//! efeito é proporcionalmente menor, como acontece de fato ao ver a foto reduzida; para
//! julgar ruído e nitidez use o zoom 1:1.
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sharpening {
    /// 0–150.
    pub amount: f32,
    /// 0,5–3,0 px.
    pub radius: f32,
    /// 0–100.
    pub detail: f32,
    /// 0–100.
    pub masking: f32,
}

impl Default for Sharpening {
    fn default() -> Self {
        Sharpening {
            amount: 0.0,
            radius: 1.0,
            detail: 25.0,
            masking: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NoiseReduction {
    /// Luminância 0–100.
    pub luminance: f32,
    pub lum_detail: f32,
    pub lum_contrast: f32,
    /// Cor 0–100.
    pub color: f32,
    pub color_detail: f32,
    pub color_smoothness: f32,
}

impl Default for NoiseReduction {
    fn default() -> Self {
        NoiseReduction {
            luminance: 0.0,
            lum_detail: 50.0,
            lum_contrast: 0.0,
            color: 0.0,
            color_detail: 50.0,
            color_smoothness: 50.0,
        }
    }
}

fn c(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl Sharpening {
    pub fn sanitized(&self) -> Self {
        Sharpening {
            amount: c(self.amount, 0.0, 150.0, 0.0),
            radius: c(self.radius, 0.5, 3.0, 1.0),
            detail: c(self.detail, 0.0, 100.0, 25.0),
            masking: c(self.masking, 0.0, 100.0, 0.0),
        }
    }
}

impl NoiseReduction {
    pub fn sanitized(&self) -> Self {
        NoiseReduction {
            luminance: c(self.luminance, 0.0, 100.0, 0.0),
            lum_detail: c(self.lum_detail, 0.0, 100.0, 50.0),
            lum_contrast: c(self.lum_contrast, 0.0, 100.0, 0.0),
            color: c(self.color, 0.0, 100.0, 0.0),
            color_detail: c(self.color_detail, 0.0, 100.0, 50.0),
            color_smoothness: c(self.color_smoothness, 0.0, 100.0, 50.0),
        }
    }
}

/// Se há algo a fazer nesta escala (pixels da imagem / pixels da resolução total).
pub fn active(sh: &Sharpening, nr: &NoiseReduction) -> bool {
    sh.amount > 0.0 || nr.luminance > 0.0 || nr.color > 0.0
}

// ---------------------------------------------------------------- filtros básicos

/// Média em caixa (2r+1)² com borda replicada, separável, em paralelo.
fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    if r == 0 {
        return src.to_vec();
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    let ri = r as isize;
    // Horizontal: soma corrente por linha.
    let mut tmp = vec![0f32; src.len()];
    tmp.par_chunks_mut(w)
        .zip(src.par_chunks(w))
        .for_each(|(row, line)| {
            let at = |i: isize| line[i.clamp(0, w as isize - 1) as usize];
            let mut acc: f32 = (-ri..=ri).map(at).sum();
            for (x, o) in row.iter_mut().enumerate() {
                *o = acc * norm;
                let xi = x as isize;
                acc += at(xi + ri + 1) - at(xi - ri);
            }
        });
    // Vertical: varre as linhas mantendo a soma por coluna; faixas de colunas em paralelo.
    let mut out = vec![0f32; src.len()];
    let strips = rayon::current_num_threads().max(1) * 2;
    let sw = w.div_ceil(strips).max(16);
    let ranges: Vec<(usize, usize)> = (0..w).step_by(sw).map(|x| (x, (x + sw).min(w))).collect();
    let out_ptr = SyncPtr(out.as_mut_ptr());
    ranges.par_iter().for_each(|&(x0, x1)| {
        let n = x1 - x0;
        let row = |y: isize| {
            let y = y.clamp(0, h as isize - 1) as usize;
            &tmp[y * w + x0..y * w + x1]
        };
        let mut acc = vec![0f32; n];
        for y in -ri..=ri {
            acc.iter_mut().zip(row(y)).for_each(|(a, v)| *a += v);
        }
        for y in 0..h {
            // SAFETY: cada faixa escreve só nas suas colunas; as faixas não se sobrepõem.
            let dst = unsafe { std::slice::from_raw_parts_mut(out_ptr.get().add(y * w + x0), n) };
            dst.iter_mut().zip(&acc).for_each(|(d, a)| *d = a * norm);
            let (add, sub) = (row(y as isize + ri + 1), row(y as isize - ri));
            acc.iter_mut()
                .zip(add.iter().zip(sub))
                .for_each(|(a, (p, m))| *a += p - m);
        }
    });
    out
}

#[derive(Clone, Copy)]
struct SyncPtr(*mut f32);
// SAFETY: usado só para escrever em regiões disjuntas a partir de threads diferentes.
unsafe impl Send for SyncPtr {}
unsafe impl Sync for SyncPtr {}
impl SyncPtr {
    fn get(self) -> *mut f32 {
        self.0
    }
}

/// Reduz à metade (média 2×2).
fn half(src: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let out = (0..hw * hh)
        .into_par_iter()
        .map(|k| {
            let (x, y) = ((k % hw) * 2, (k / hw) * 2);
            let x1 = (x + 1).min(w - 1);
            let y1 = (y + 1).min(h - 1);
            0.25 * (src[y * w + x] + src[y * w + x1] + src[y1 * w + x] + src[y1 * w + x1])
        })
        .collect();
    (out, hw, hh)
}

/// Amplia de volta (bilinear) para w×h.
fn double(src: &[f32], hw: usize, hh: usize, w: usize, h: usize) -> Vec<f32> {
    (0..w * h)
        .into_par_iter()
        .map(|k| {
            let fx = ((k % w) as f32 - 0.5) / 2.0;
            let fy = ((k / w) as f32 - 0.5) / 2.0;
            let x0 = (fx.floor().max(0.0) as usize).min(hw - 1);
            let y0 = (fy.floor().max(0.0) as usize).min(hh - 1);
            let (x1, y1) = ((x0 + 1).min(hw - 1), (y0 + 1).min(hh - 1));
            let (tx, ty) = (
                (fx - x0 as f32).clamp(0.0, 1.0),
                (fy - y0 as f32).clamp(0.0, 1.0),
            );
            let a = src[y0 * hw + x0] + (src[y0 * hw + x1] - src[y0 * hw + x0]) * tx;
            let b = src[y1 * hw + x0] + (src[y1 * hw + x1] - src[y1 * hw + x0]) * tx;
            a + (b - a) * ty
        })
        .collect()
}

/// Gaussiana aproximada por três médias em caixa (sigma em pixels).
fn gauss(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return src.to_vec();
    }
    // Raio da caixa para 3 passadas: sigma² ≈ 3·((2r+1)²−1)/12.
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(1.0) as usize;
    let a = box_blur(src, w, h, r);
    let b = box_blur(&a, w, h, r);
    box_blur(&b, w, h, r)
}

fn mul(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.par_iter().zip(b).map(|(x, y)| x * y).collect()
}

/// Estatísticas da guia, reaproveitadas para filtrar vários canais com a mesma guia.
struct Guide<'a> {
    i: &'a [f32],
    mi: Vec<f32>,
    var: Vec<f32>,
    w: usize,
    h: usize,
    r: usize,
}

impl<'a> Guide<'a> {
    fn new(i: &'a [f32], w: usize, h: usize, r: usize) -> Self {
        let mi = box_blur(i, w, h, r);
        let mii = box_blur(&mul(i, i), w, h, r);
        let var = mii.par_iter().zip(&mi).map(|(a, m)| a - m * m).collect();
        Guide {
            i,
            mi,
            var,
            w,
            h,
            r,
        }
    }

    /// Filtro guiado (He et al.): suaviza `p` preservando as bordas da guia.
    fn filter(&self, p: &[f32], eps: f32) -> Vec<f32> {
        let (w, h, r) = (self.w, self.h, self.r);
        let mp = box_blur(p, w, h, r);
        let mip = box_blur(&mul(self.i, p), w, h, r);
        let (a, b): (Vec<f32>, Vec<f32>) = (0..p.len())
            .into_par_iter()
            .map(|k| {
                let cov = mip[k] - self.mi[k] * mp[k];
                let a = cov / (self.var[k] + eps);
                (a, mp[k] - a * self.mi[k])
            })
            .unzip();
        let ma = box_blur(&a, w, h, r);
        let mb = box_blur(&b, w, h, r);
        (0..p.len())
            .into_par_iter()
            .map(|k| ma[k] * self.i[k] + mb[k])
            .collect()
    }
}

// ---------------------------------------------------------------- aplicação

/// Aplica redução de ruído e nitidez a uma imagem RGB codificada (0–1, intercalada).
/// `scale` = pixels desta imagem por pixel da resolução total (1 = 100%).
pub fn apply(
    rgb: &mut [f32],
    w: usize,
    h: usize,
    scale: f32,
    sh: &Sharpening,
    nr: &NoiseReduction,
) {
    if w < 3 || h < 3 || !active(sh, nr) {
        return;
    }
    let n = w * h;
    let mut y: Vec<f32> = rgb
        .par_chunks_exact(3)
        .map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
        .collect();
    let mut cb: Vec<f32> = rgb
        .par_chunks_exact(3)
        .zip(&y)
        .map(|(p, l)| p[2] - l)
        .collect();
    let mut cr: Vec<f32> = rgb
        .par_chunks_exact(3)
        .zip(&y)
        .map(|(p, l)| p[0] - l)
        .collect();
    let px = |full: f32| full * scale;

    if nr.luminance > 0.0 {
        let t = nr.luminance / 100.0;
        let r = px(1.0 + 3.0 * t).round().max(1.0) as usize;
        // Nível de ruído tratado como "liso" (desvio na escala 0–1).
        let sigma = (0.004 + 0.045 * t) * (1.3 - 0.8 * nr.lum_detail / 100.0);
        let f = Guide::new(&y, w, h, r).filter(&y, sigma * sigma);
        let keep = 0.35 * nr.lum_contrast / 100.0;
        y.par_iter_mut()
            .zip(f)
            .for_each(|(v, s)| *v = s + keep * (*v - s));
    }
    if nr.color > 0.0 {
        // O ruído de cor é de baixa frequência: filtra em meia resolução (4× mais rápido)
        // e amplia de volta; a borda da cor continua guiada pela luminância.
        let t = nr.color / 100.0;
        let (gy, hw, hh) = half(&y, w, h);
        let r = (px(2.0 + 10.0 * t) / 2.0).round().max(1.0) as usize;
        let e = 0.004 + 0.06 * (1.0 - nr.color_detail / 100.0);
        let smooth = nr.color_smoothness / 100.0;
        let guide = Guide::new(&gy, hw, hh, r);
        let mix = t.min(1.0).sqrt();
        for ch in [&mut cb, &mut cr] {
            let (small, _, _) = half(ch, w, h);
            let mut f = guide.filter(&small, e * e);
            if smooth > 0.0 {
                let big = box_blur(&f, hw, hh, (r * 2).max(1));
                f.par_iter_mut()
                    .zip(big)
                    .for_each(|(v, b)| *v += 0.6 * smooth * (b - *v));
            }
            let f = double(&f, hw, hh, w, h);
            ch.par_iter_mut()
                .zip(f)
                .for_each(|(v, s)| *v += mix * (s - *v));
        }
    }
    if sh.amount > 0.0 {
        let sigma = px(sh.radius);
        if sigma >= 0.25 {
            let blur = gauss(&y, w, h, sigma.max(0.3));
            let k_halo = (1.0 - sh.detail / 100.0) * 25.0;
            let amount = sh.amount / 100.0 * 1.4;
            let mask: Option<Vec<f32>> = (sh.masking > 0.0).then(|| {
                // Bordas: gradiente da luminância suavizada.
                let t0 = sh.masking / 100.0 * 0.12;
                (0..n)
                    .into_par_iter()
                    .map(|k| {
                        let (x, yy) = (k % w, k / w);
                        let gx =
                            blur[yy * w + (x + 1).min(w - 1)] - blur[yy * w + x.saturating_sub(1)];
                        let gy =
                            blur[(yy + 1).min(h - 1) * w + x] - blur[yy.saturating_sub(1) * w + x];
                        let g = (gx * gx + gy * gy).sqrt() / scale.max(0.1);
                        let t = ((g - t0 * 0.5) / (t0 * 0.5 + 1e-4)).clamp(0.0, 1.0);
                        t * t * (3.0 - 2.0 * t)
                    })
                    .collect()
            });
            y.par_iter_mut().enumerate().for_each(|(k, v)| {
                let d = *v - blur[k];
                let d = d / (1.0 + d.abs() * k_halo);
                let m = mask.as_ref().map_or(1.0, |m| m[k]);
                *v += amount * m * d;
            });
        }
    }
    rgb.par_chunks_exact_mut(3).enumerate().for_each(|(k, p)| {
        let (l, b, r) = (y[k], cb[k] + y[k], cr[k] + y[k]);
        let g = (l - 0.2126 * r - 0.0722 * b) / 0.7152;
        p[0] = r;
        p[1] = g;
        p[2] = b;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noisy(w: usize, h: usize) -> Vec<f32> {
        // Ruído pseudoaleatório determinístico sobre cinza 0,5.
        let mut s = 12345u32;
        (0..w * h * 3)
            .map(|_| {
                s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
                0.5 + ((s >> 16) as f32 / 65535.0 - 0.5) * 0.1
            })
            .collect()
    }

    fn stdev(v: &[f32]) -> f32 {
        let m = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32).sqrt()
    }

    #[test]
    fn noise_reduction_lowers_noise() {
        let (w, h) = (64, 64);
        let mut img = noisy(w, h);
        let before = stdev(&img);
        let nr = NoiseReduction {
            luminance: 60.0,
            color: 60.0,
            ..Default::default()
        };
        apply(&mut img, w, h, 1.0, &Sharpening::default(), &nr);
        assert!(stdev(&img) < before * 0.6, "{} → {}", before, stdev(&img));
    }

    #[test]
    fn sharpening_raises_edge_contrast() {
        let (w, h) = (32, 8);
        let mut img: Vec<f32> = (0..w * h)
            .flat_map(|k| {
                let v = if k % w < 16 { 0.3 } else { 0.7 };
                [v, v, v]
            })
            .collect();
        let sh = Sharpening {
            amount: 100.0,
            ..Default::default()
        };
        apply(&mut img, w, h, 1.0, &sh, &NoiseReduction::default());
        let at = |x: usize| img[(4 * w + x) * 3];
        assert!(at(15) < 0.3 && at(16) > 0.7);
        assert!((at(2) - 0.3).abs() < 1e-4, "área lisa intacta");
    }

    #[test]
    fn zero_settings_do_nothing() {
        let mut img = noisy(8, 8);
        let orig = img.clone();
        apply(
            &mut img,
            8,
            8,
            1.0,
            &Sharpening::default(),
            &NoiseReduction::default(),
        );
        assert_eq!(img, orig);
    }
}
