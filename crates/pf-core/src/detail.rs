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

// ---------------------------------------------------------------- buffers

// Buffers reaproveitados por thread: a exportação processa milhares de fotos e alocar
// dezenas de MB por etapa custa caro (no Windows cada bloco grande vem zerado do sistema).
thread_local! {
    static POOL: std::cell::RefCell<Vec<Vec<f32>>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// Memória máxima guardada por thread.
const POOL_MAX_BYTES: usize = 64 << 20;

/// Buffer de `n` valores com conteúdo indefinido (o chamador escreve tudo antes de ler).
fn take(n: usize) -> Vec<f32> {
    let mut v = POOL.with(|p| p.borrow_mut().pop()).unwrap_or_default();
    v.resize(n, 0.0);
    v
}

fn give(v: Vec<f32>) {
    POOL.with(|p| {
        let mut p = p.borrow_mut();
        let held: usize = p.iter().map(|b| b.capacity() * 4).sum();
        if held + v.capacity() * 4 <= POOL_MAX_BYTES {
            p.push(v);
        }
    });
}

// ---------------------------------------------------------------- filtros básicos
// Sequenciais: o paralelismo vem das faixas (e, na exportação, das várias fotos).

/// Média em caixa (2r+1)² com borda replicada, separável: `dst` = desfoque de `src`.
fn box_blur(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    if r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let norm = 1.0 / (2 * r + 1) as f32;
    let ri = r as isize;
    // Horizontal: soma corrente por linha; 8 linhas intercaladas para o processador
    // executar as somas (que dependem da anterior) em paralelo. Mesma aritmética.
    let mut tmp = take(src.len());
    let wi = w as isize;
    let at = |line: &[f32], i: isize| line[i.clamp(0, wi - 1) as usize];
    let interior = |x: usize| x >= r && x + r + 1 < w;
    const L: usize = 8;
    for (lines, rows) in src.chunks(w * L).zip(tmp.chunks_mut(w * L)) {
        let k = lines.len() / w;
        if k == L {
            let ls: [&[f32]; L] = std::array::from_fn(|j| &lines[j * w..(j + 1) * w]);
            let mut acc: [f32; L] = std::array::from_fn(|j| (-ri..=ri).map(|i| at(ls[j], i)).sum());
            for x in 0..w {
                for j in 0..L {
                    rows[j * w + x] = acc[j] * norm;
                }
                if interior(x) {
                    for j in 0..L {
                        acc[j] += ls[j][x + r + 1] - ls[j][x - r];
                    }
                } else {
                    let xi = x as isize;
                    for j in 0..L {
                        acc[j] += at(ls[j], xi + ri + 1) - at(ls[j], xi - ri);
                    }
                }
            }
        } else {
            for (line, row) in lines.chunks_exact(w).zip(rows.chunks_exact_mut(w)) {
                let mut acc: f32 = (-ri..=ri).map(|i| at(line, i)).sum();
                for (x, o) in row.iter_mut().enumerate() {
                    *o = acc * norm;
                    let xi = x as isize;
                    acc += if interior(x) {
                        line[x + r + 1] - line[x - r]
                    } else {
                        at(line, xi + ri + 1) - at(line, xi - ri)
                    };
                }
            }
        }
    }
    // Vertical: soma corrente por coluna, linha a linha.
    let row = |y: isize| {
        let y = y.clamp(0, h as isize - 1) as usize;
        &tmp[y * w..(y + 1) * w]
    };
    let mut acc = take(w);
    acc.fill(0.0);
    for y in -ri..=ri {
        acc.iter_mut().zip(row(y)).for_each(|(a, v)| *a += v);
    }
    for (y, out) in dst.chunks_exact_mut(w).enumerate() {
        out.iter_mut().zip(&acc).for_each(|(d, a)| *d = a * norm);
        let (add, sub) = (row(y as isize + ri + 1), row(y as isize - ri));
        acc.iter_mut()
            .zip(add.iter().zip(sub))
            .for_each(|(a, (p, m))| *a += p - m);
    }
    give(acc);
    give(tmp);
}

/// Reduz à metade (média 2×2).
fn half(src: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = take(hw * hh);
    for (j, row) in out.chunks_exact_mut(hw).enumerate() {
        let y = j * 2;
        let y1 = (y + 1).min(h - 1);
        let (a, b) = (&src[y * w..(y + 1) * w], &src[y1 * w..(y1 + 1) * w]);
        for (i, o) in row.iter_mut().enumerate() {
            let x = i * 2;
            let x1 = (x + 1).min(w - 1);
            *o = 0.25 * (a[x] + a[x1] + b[x] + b[x1]);
        }
    }
    (out, hw, hh)
}

/// Índices e pesos da ampliação 2× bilinear de uma dimensão (n pixels a partir de hn).
fn double_taps(n: usize, hn: usize) -> Vec<(usize, usize, f32)> {
    (0..n)
        .map(|x| {
            let f = (x as f32 - 0.5) / 2.0;
            let x0 = (f.floor().max(0.0) as usize).min(hn - 1);
            let x1 = (x0 + 1).min(hn - 1);
            (x0, x1, (f - x0 as f32).clamp(0.0, 1.0))
        })
        .collect()
}

/// Amplia de volta (bilinear) para w×h e mistura em `dst`: dst += mix·(ampliado − dst).
fn double_mix(src: &[f32], hw: usize, hh: usize, w: usize, dst: &mut [f32], mix: f32) {
    let cols = double_taps(w, hw);
    let rows = double_taps(dst.len() / w, hh);
    for (row, &(y0, y1, ty)) in dst.chunks_exact_mut(w).zip(&rows) {
        let (r0, r1) = (&src[y0 * hw..(y0 + 1) * hw], &src[y1 * hw..(y1 + 1) * hw]);
        for (o, &(x0, x1, tx)) in row.iter_mut().zip(&cols) {
            let a = r0[x0] + (r0[x1] - r0[x0]) * tx;
            let b = r1[x0] + (r1[x1] - r1[x0]) * tx;
            let s = a + (b - a) * ty;
            *o += mix * (s - *o);
        }
    }
}

/// Raio da caixa para aproximar uma gaussiana com 3 passadas: sigma² ≈ 3·((2r+1)²−1)/12.
fn gauss_radius(sigma: f32) -> usize {
    (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(1.0) as usize
}

/// Gaussiana aproximada por três médias em caixa (sigma em pixels).
fn gauss(src: &[f32], dst: &mut [f32], w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 {
        dst.copy_from_slice(src);
        return;
    }
    let r = gauss_radius(sigma);
    let mut a = take(src.len());
    let mut b = take(src.len());
    box_blur(src, &mut a, w, h, r);
    box_blur(&a, &mut b, w, h, r);
    box_blur(&b, dst, w, h, r);
    give(a);
    give(b);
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
        let mut mi = take(i.len());
        box_blur(i, &mut mi, w, h, r);
        let mut ii = take(i.len());
        ii.iter_mut().zip(i).for_each(|(o, v)| *o = v * v);
        let mut var = take(i.len());
        box_blur(&ii, &mut var, w, h, r);
        var.iter_mut().zip(&mi).for_each(|(v, m)| *v -= m * m);
        give(ii);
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
    fn filter(&self, p: &[f32], eps: f32, out: &mut [f32]) {
        let (w, h, r, n) = (self.w, self.h, self.r, p.len());
        let mut mp = take(n);
        box_blur(p, &mut mp, w, h, r);
        let mut ip = take(n);
        ip.iter_mut()
            .zip(self.i.iter().zip(p))
            .for_each(|(o, (a, b))| *o = a * b);
        let mut mip = take(n);
        box_blur(&ip, &mut mip, w, h, r);
        // a → ip, b → mp.
        for k in 0..n {
            let cov = mip[k] - self.mi[k] * mp[k];
            let a = cov / (self.var[k] + eps);
            ip[k] = a;
            mp[k] -= a * self.mi[k];
        }
        box_blur(&ip, &mut mip, w, h, r); // média de a
        box_blur(&mp, &mut ip, w, h, r); // média de b
        for k in 0..n {
            out[k] = mip[k] * self.i[k] + ip[k];
        }
        give(mp);
        give(ip);
        give(mip);
    }

    fn release(self) {
        give(self.mi);
        give(self.var);
    }
}

// ---------------------------------------------------------------- raios

fn r_lum(scale: f32, nr: &NoiseReduction) -> usize {
    if nr.luminance <= 0.0 {
        return 0;
    }
    (scale * (1.0 + 3.0 * nr.luminance / 100.0))
        .round()
        .max(1.0) as usize
}

/// Raio do ruído de cor, em pixels da meia resolução.
fn r_color(scale: f32, nr: &NoiseReduction) -> usize {
    if nr.color <= 0.0 {
        return 0;
    }
    (scale * (2.0 + 10.0 * nr.color / 100.0) / 2.0)
        .round()
        .max(1.0) as usize
}

fn sharp_sigma(scale: f32, sh: &Sharpening) -> Option<f32> {
    let s = scale * sh.radius;
    (sh.amount > 0.0 && s >= 0.25).then_some(s.max(0.3))
}

/// Linhas de margem que uma faixa precisa acima e abaixo para sair idêntica ao
/// processamento da imagem inteira (soma dos alcances de cada filtro; sempre par).
pub fn halo(scale: f32, sh: &Sharpening, nr: &NoiseReduction) -> usize {
    let lum = 2 * r_lum(scale, nr);
    let color = if nr.color > 0.0 {
        // guia (2r) + suavização (2r) na meia resolução, metade/dobro: em pixels inteiros.
        8 * r_color(scale, nr) + 3
    } else {
        0
    };
    let sharp = sharp_sigma(scale, sh).map_or(0, |s| 3 * gauss_radius(s) + 1);
    let h = lum + color.max(sharp) + 2;
    h + (h & 1)
}

// ---------------------------------------------------------------- aplicação

/// Processa a imagem em faixas de linhas, em paralelo, sem montar a imagem inteira em
/// ponto flutuante. `fill(linha0, buf)` preenche linhas RGB codificadas (0–1); `emit`
/// recebe o pedaço de `out` da faixa (3 valores por pixel) e o resultado das mesmas linhas.
/// A margem de cada faixa garante o mesmo resultado de [`apply`] na imagem inteira.
#[allow(clippy::too_many_arguments)]
pub fn banded<T: Send, H: Send>(
    w: usize,
    h: usize,
    scale: f32,
    sh: &Sharpening,
    nr: &NoiseReduction,
    min_band: usize,
    out: &mut [T],
    fill: impl Fn(usize, &mut [f32]) + Sync,
    emit: impl Fn(&mut [T], &[f32]) -> H + Sync,
) -> Vec<H> {
    let halo = halo(scale, sh, nr);
    let band = (min_band.max(3 * halo).max(2) + 1) & !1;
    out.par_chunks_mut(w * 3 * band)
        .enumerate()
        .map(|(k, dst)| {
            let y0 = k * band;
            let y1 = y0 + dst.len() / (w * 3);
            let a0 = y0.saturating_sub(halo);
            let a1 = (y1 + halo).min(h);
            let mut buf = take((a1 - a0) * w * 3);
            fill(a0, &mut buf);
            apply(&mut buf, w, a1 - a0, scale, sh, nr);
            let r = emit(dst, &buf[(y0 - a0) * w * 3..(y1 - a0) * w * 3]);
            give(buf);
            r
        })
        .collect()
}

/// Aplica redução de ruído e nitidez a uma imagem RGB codificada (0–1, intercalada), numa
/// thread. `scale` = pixels desta imagem por pixel da resolução total (1 = 100%).
/// Para imagens grandes use [`banded`].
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
    let mut y = take(n);
    let mut cb = take(n);
    let mut cr = take(n);
    for (k, p) in rgb.chunks_exact(3).enumerate() {
        let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
        y[k] = l;
        cb[k] = p[2] - l;
        cr[k] = p[0] - l;
    }

    if nr.luminance > 0.0 {
        let t = nr.luminance / 100.0;
        let r = r_lum(scale, nr);
        // Nível de ruído tratado como "liso" (desvio na escala 0–1).
        let sigma = (0.004 + 0.045 * t) * (1.3 - 0.8 * nr.lum_detail / 100.0);
        let eps = sigma * sigma;
        // Filtro guiado com a própria luminância como guia: cov(I, p) = var(I).
        let mut mi = take(n);
        box_blur(&y, &mut mi, w, h, r);
        let mut a = take(n);
        a.iter_mut().zip(y.iter()).for_each(|(o, v)| *o = v * v);
        let mut var = take(n);
        box_blur(&a, &mut var, w, h, r);
        for k in 0..n {
            let v = var[k] - mi[k] * mi[k];
            let ak = v / (v + eps);
            a[k] = ak;
            mi[k] -= ak * mi[k]; // b
        }
        box_blur(&a, &mut var, w, h, r); // média de a
        box_blur(&mi, &mut a, w, h, r); // média de b
        let keep = 0.35 * nr.lum_contrast / 100.0;
        for k in 0..n {
            let s = var[k] * y[k] + a[k];
            y[k] = s + keep * (y[k] - s);
        }
        give(mi);
        give(a);
        give(var);
    }
    if nr.color > 0.0 {
        // O ruído de cor é de baixa frequência: filtra em meia resolução (4× mais rápido)
        // e amplia de volta; a borda da cor continua guiada pela luminância.
        let t = nr.color / 100.0;
        let (gy, hw, hh) = half(&y, w, h);
        let r = r_color(scale, nr);
        let e = 0.004 + 0.06 * (1.0 - nr.color_detail / 100.0);
        let smooth = nr.color_smoothness / 100.0;
        let guide = Guide::new(&gy, hw, hh, r);
        let mix = t.min(1.0).sqrt();
        let mut f = take(hw * hh);
        let mut big = take(hw * hh);
        for ch in [&mut cb, &mut cr] {
            let (small, _, _) = half(ch, w, h);
            guide.filter(&small, e * e, &mut f);
            give(small);
            if smooth > 0.0 {
                box_blur(&f, &mut big, hw, hh, (r * 2).max(1));
                f.iter_mut()
                    .zip(&big)
                    .for_each(|(v, b)| *v += 0.6 * smooth * (b - *v));
            }
            double_mix(&f, hw, hh, w, ch, mix);
        }
        guide.release();
        give(gy);
        give(f);
        give(big);
    }
    if let Some(sigma) = sharp_sigma(scale, sh) {
        let mut blur = take(n);
        gauss(&y, &mut blur, w, h, sigma);
        let k_halo = (1.0 - sh.detail / 100.0) * 25.0;
        let amount = sh.amount / 100.0 * 1.4;
        if sh.masking > 0.0 {
            // Bordas: gradiente da luminância suavizada.
            let t0 = sh.masking / 100.0 * 0.12;
            for k in 0..n {
                let (x, yy) = (k % w, k / w);
                let gx = blur[yy * w + (x + 1).min(w - 1)] - blur[yy * w + x.saturating_sub(1)];
                let gy = blur[(yy + 1).min(h - 1) * w + x] - blur[yy.saturating_sub(1) * w + x];
                let g = (gx * gx + gy * gy).sqrt() / scale.max(0.1);
                let t = ((g - t0 * 0.5) / (t0 * 0.5 + 1e-4)).clamp(0.0, 1.0);
                let m = t * t * (3.0 - 2.0 * t);
                let d = y[k] - blur[k];
                let d = d / (1.0 + d.abs() * k_halo);
                y[k] += amount * m * d;
            }
        } else {
            for k in 0..n {
                let d = y[k] - blur[k];
                let d = d / (1.0 + d.abs() * k_halo);
                y[k] += amount * d;
            }
        }
        give(blur);
    }
    for (k, p) in rgb.chunks_exact_mut(3).enumerate() {
        let (l, b, r) = (y[k], cb[k] + y[k], cr[k] + y[k]);
        let g = (l - 0.2126 * r - 0.0722 * b) / 0.7152;
        p[0] = r;
        p[1] = g;
        p[2] = b;
    }
    give(y);
    give(cb);
    give(cr);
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

    fn cases() -> Vec<(f32, Sharpening, NoiseReduction)> {
        let all = |scale| {
            (
                scale,
                Sharpening {
                    amount: 80.0,
                    masking: 40.0,
                    ..Default::default()
                },
                NoiseReduction {
                    luminance: 70.0,
                    lum_contrast: 30.0,
                    color: 90.0,
                    ..Default::default()
                },
            )
        };
        vec![
            all(1.0),
            all(0.57),
            all(0.2),
            (
                1.0,
                Sharpening {
                    amount: 40.0,
                    radius: 3.0,
                    ..Default::default()
                },
                NoiseReduction::default(),
            ),
            (
                0.8,
                Sharpening::default(),
                NoiseReduction {
                    color: 100.0,
                    color_smoothness: 100.0,
                    ..Default::default()
                },
            ),
        ]
    }

    #[test]
    fn bands_match_whole_image() {
        let (w, h) = (53, 211);
        let src = noisy(w, h);
        for (scale, sh, nr) in cases() {
            let mut whole = src.clone();
            apply(&mut whole, w, h, scale, &sh, &nr);
            for min_band in [2, 8, 40] {
                let mut out = vec![0f32; w * h * 3];
                banded(
                    w,
                    h,
                    scale,
                    &sh,
                    &nr,
                    min_band,
                    &mut out,
                    |row0, buf| buf.copy_from_slice(&src[row0 * w * 3..row0 * w * 3 + buf.len()]),
                    |dst, res| dst.copy_from_slice(res),
                );
                let diff = out
                    .iter()
                    .zip(&whole)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0f32, f32::max);
                assert!(diff < 1e-4, "escala {scale}, faixa {min_band}: {diff}");
            }
        }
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
