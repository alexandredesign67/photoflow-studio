//! Ajustes de cor da revelação (Fase 4b): curva de tons, misturador HSL e correção de cores.
//!
//! - **Curva de tons**: pontos sobre os valores já codificados em sRGB (0–1), como o olho
//!   vê; uma curva geral (RGB) e uma por canal. Interpolação monotônica (Fritsch–Carlson):
//!   a curva nunca "volta" entre dois pontos.
//! - **HSL** e **correção de cores**: no espaço OKLab/OKLCh, em que matiz e luminosidade são
//!   bem separados; mexer na saturação do vermelho não escurece nem muda o laranja.
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- parâmetros

/// Curva de tons. Pontos `[entrada, saída]` em 0–1; lista vazia = sem curva.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToneCurve {
    pub rgb: Vec<[f32; 2]>,
    pub r: Vec<[f32; 2]>,
    pub g: Vec<[f32; 2]>,
    pub b: Vec<[f32; 2]>,
}

/// Faixas do misturador, na ordem: vermelho, laranja, amarelo, verde, azul-piscina, azul,
/// púrpura, magenta. Valores −100…+100.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HslMix {
    pub hue: [f32; 8],
    pub sat: [f32; 8],
    pub lum: [f32; 8],
}

/// Uma roda de cor: matiz 0–360 (como no círculo cromático da tela), intensidade 0–100 e
/// luminância −100…+100.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wheel {
    pub hue: f32,
    pub sat: f32,
    pub lum: f32,
}

/// Correção de cores em três faixas de luminosidade e uma global.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorGrade {
    pub shadows: Wheel,
    pub midtones: Wheel,
    pub highlights: Wheel,
    pub global: Wheel,
    /// Quanto as faixas se sobrepõem: 0–100 (padrão 50).
    pub blending: f32,
    /// Desloca a divisa entre sombras e realces: −100 (mais sombras) … +100 (mais realces).
    pub balance: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        ColorGrade {
            shadows: Wheel::default(),
            midtones: Wheel::default(),
            highlights: Wheel::default(),
            global: Wheel::default(),
            blending: 50.0,
            balance: 0.0,
        }
    }
}

fn clamp(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        default
    }
}

fn sanitize_points(pts: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut v: Vec<[f32; 2]> = pts
        .iter()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .map(|p| [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0)])
        .take(32)
        .collect();
    v.sort_by(|a, b| a[0].total_cmp(&b[0]));
    v.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-3);
    // Só a diagonal (ou menos de 2 pontos) = sem curva.
    if v.len() < 2 || v.iter().all(|p| (p[0] - p[1]).abs() < 1e-4) {
        return Vec::new();
    }
    v
}

impl ToneCurve {
    pub fn sanitized(&self) -> Self {
        ToneCurve {
            rgb: sanitize_points(&self.rgb),
            r: sanitize_points(&self.r),
            g: sanitize_points(&self.g),
            b: sanitize_points(&self.b),
        }
    }
    pub fn is_identity(&self) -> bool {
        [&self.rgb, &self.r, &self.g, &self.b]
            .iter()
            .all(|c| c.is_empty())
    }
}

impl HslMix {
    pub fn sanitized(&self) -> Self {
        let f = |a: &[f32; 8]| a.map(|v| clamp(v, -100.0, 100.0, 0.0));
        HslMix {
            hue: f(&self.hue),
            sat: f(&self.sat),
            lum: f(&self.lum),
        }
    }
    pub fn is_identity(&self) -> bool {
        self.hue
            .iter()
            .chain(&self.sat)
            .chain(&self.lum)
            .all(|v| *v == 0.0)
    }
}

impl Wheel {
    fn sanitized(&self) -> Self {
        Wheel {
            hue: clamp(self.hue, 0.0, 360.0, 0.0),
            sat: clamp(self.sat, 0.0, 100.0, 0.0),
            lum: clamp(self.lum, -100.0, 100.0, 0.0),
        }
    }
    fn is_identity(&self) -> bool {
        self.sat == 0.0 && self.lum == 0.0
    }
}

impl ColorGrade {
    pub fn sanitized(&self) -> Self {
        ColorGrade {
            shadows: self.shadows.sanitized(),
            midtones: self.midtones.sanitized(),
            highlights: self.highlights.sanitized(),
            global: self.global.sanitized(),
            blending: clamp(self.blending, 0.0, 100.0, 50.0),
            balance: clamp(self.balance, -100.0, 100.0, 0.0),
        }
    }
    pub fn is_identity(&self) -> bool {
        [
            &self.shadows,
            &self.midtones,
            &self.highlights,
            &self.global,
        ]
        .iter()
        .all(|w| w.is_identity())
    }
}

// ---------------------------------------------------------------- curva

const CURVE_N: usize = 1024;

/// Tabela da curva monotônica que passa pelos pontos (Fritsch–Carlson).
fn curve_table(pts: &[[f32; 2]]) -> Option<Vec<f32>> {
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len();
    let x: Vec<f32> = pts.iter().map(|p| p[0]).collect();
    let y: Vec<f32> = pts.iter().map(|p| p[1]).collect();
    let d: Vec<f32> = (0..n - 1)
        .map(|i| (y[i + 1] - y[i]) / (x[i + 1] - x[i]).max(1e-6))
        .collect();
    let mut m = vec![0f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..n - 1 {
        m[i] = if d[i - 1] * d[i] <= 0.0 {
            0.0
        } else {
            (d[i - 1] + d[i]) / 2.0
        };
    }
    for i in 0..n - 1 {
        if d[i] == 0.0 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
            continue;
        }
        let a = m[i] / d[i];
        let b = m[i + 1] / d[i];
        let s = a * a + b * b;
        if s > 9.0 {
            let t = 3.0 / s.sqrt();
            m[i] = t * a * d[i];
            m[i + 1] = t * b * d[i];
        }
    }
    Some(
        (0..CURVE_N)
            .map(|k| {
                let t = k as f32 / (CURVE_N - 1) as f32;
                if t <= x[0] {
                    return y[0];
                }
                if t >= x[n - 1] {
                    return y[n - 1];
                }
                let i = x.partition_point(|v| *v <= t).saturating_sub(1).min(n - 2);
                let h = (x[i + 1] - x[i]).max(1e-6);
                let s = (t - x[i]) / h;
                let (s2, s3) = (s * s, s * s * s);
                let v = (2.0 * s3 - 3.0 * s2 + 1.0) * y[i]
                    + (s3 - 2.0 * s2 + s) * h * m[i]
                    + (-2.0 * s3 + 3.0 * s2) * y[i + 1]
                    + (s3 - s2) * h * m[i + 1];
                v.clamp(0.0, 1.0)
            })
            .collect(),
    )
}

#[inline]
fn lookup(t: &[f32], v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0) * (CURVE_N - 1) as f32;
    let i = x as usize;
    let f = x - i as f32;
    let a = t[i];
    let b = t[(i + 1).min(CURVE_N - 1)];
    a + (b - a) * f
}

/// Curva pronta para aplicar: uma tabela por canal (geral já combinada).
pub struct PreparedCurve {
    r: Vec<f32>,
    g: Vec<f32>,
    b: Vec<f32>,
}

impl PreparedCurve {
    pub fn new(c: &ToneCurve) -> Option<Self> {
        if c.is_identity() {
            return None;
        }
        let master = curve_table(&c.rgb);
        let ch = |pts: &[[f32; 2]]| {
            let t = curve_table(pts);
            (0..CURVE_N)
                .map(|k| {
                    let v = k as f32 / (CURVE_N - 1) as f32;
                    let v = master.as_ref().map_or(v, |m| m[k]);
                    t.as_ref().map_or(v, |t| lookup(t, v))
                })
                .collect::<Vec<f32>>()
        };
        Some(PreparedCurve {
            r: ch(&c.r),
            g: ch(&c.g),
            b: ch(&c.b),
        })
    }

    /// Valores codificados (0–1).
    #[inline]
    pub fn apply(&self, r: f32, g: f32, b: f32) -> (f32, f32, f32) {
        (lookup(&self.r, r), lookup(&self.g, g), lookup(&self.b, b))
    }
}

// ---------------------------------------------------------------- OKLab

/// Raiz cúbica rápida (aproximação por bits + 2 iterações de Newton; erro relativo < 1e-6).
#[inline]
fn fast_cbrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits(x.to_bits() / 3 + 709_921_077);
    y = y - (y * y * y - x) / (3.0 * y * y);
    y - (y * y * y - x) / (3.0 * y * y)
}

/// atan2 em graus (0–360), erro < 0,1°.
#[inline]
fn fast_atan2_deg(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (mn, mx) = (ax.min(ay), ax.max(ay));
    let t = mn / mx.max(1e-20);
    let t2 = t * t;
    // Aproximação polinomial de atan em [0, 1].
    let mut r = ((-0.046_496_47 * t2 + 0.159_314_22) * t2 - 0.327_622_76) * t2 * t + t;
    if ay > ax {
        r = std::f32::consts::FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = std::f32::consts::PI - r;
    }
    if y < 0.0 {
        r = -r;
    }
    r.to_degrees().rem_euclid(360.0)
}

/// Seno e cosseno de ângulos pequenos (|x| ≤ 0,6 rad) por série de Taylor.
#[inline]
fn small_sin_cos(x: f32) -> (f32, f32) {
    let x2 = x * x;
    (
        x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0)),
        1.0 - x2 / 2.0 * (1.0 - x2 / 12.0),
    )
}

#[inline]
pub fn linear_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let l = 0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_99 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;
    let (l, m, s) = (fast_cbrt(l), fast_cbrt(m), fast_cbrt(s));
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

#[inline]
pub fn oklab_to_linear(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    (
        (4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3).max(0.0),
        (-1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3).max(0.0),
        (-0.004_196_086 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3).max(0.0),
    )
}

/// Matiz (graus OKLCh) do centro de cada faixa do misturador: vermelho, laranja, amarelo,
/// verde, azul-piscina, azul, púrpura, magenta (cores puras de tela).
const BAND_HUES: [f32; 8] = [29.2, 55.0, 110.0, 142.5, 194.8, 264.1, 293.0, 328.4];

/// Peso de cada faixa para um matiz: interpolação entre as duas faixas vizinhas (soma 1).
fn band_weights(h: f32) -> [f32; 8] {
    let mut w = [0f32; 8];
    for i in 0..8 {
        let a = BAND_HUES[i];
        let b = BAND_HUES[(i + 1) % 8] + if i == 7 { 360.0 } else { 0.0 };
        let hh = if h < a { h + 360.0 } else { h };
        if hh >= a && hh < b {
            let t = (hh - a) / (b - a);
            w[i] = 1.0 - t;
            w[(i + 1) % 8] = t;
            break;
        }
    }
    w
}

/// Direção (a, b) em OKLab do matiz `deg` do círculo cromático da tela (HSV).
fn screen_hue_dir(deg: f32) -> (f32, f32) {
    let h = deg.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    let lin = |v: f32| crate::develop::srgb_to_linear(v);
    let (_, a, b) = linear_to_oklab(lin(r), lin(g), lin(b));
    let n = (a * a + b * b).sqrt().max(1e-6);
    (a / n, b / n)
}

#[inline]
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// HSL + correção de cores prontos para aplicar a um pixel linear.
pub struct PreparedColor {
    hsl: Option<HslMix>,
    grade: Option<GradeTerms>,
}

struct GradeTerms {
    // (da, db, dL) por faixa: sombras, médios, realces, global.
    shadows: (f32, f32, f32),
    midtones: (f32, f32, f32),
    highlights: (f32, f32, f32),
    global: (f32, f32, f32),
    pivot: f32,
    width: f32,
}

fn wheel_terms(w: &Wheel) -> (f32, f32, f32) {
    let (da, db) = screen_hue_dir(w.hue);
    // Intensidade 100 ≈ croma 0,06 (forte, mas sem saturar a cor).
    let k = 0.06 * w.sat / 100.0;
    (da * k, db * k, 0.12 * w.lum / 100.0)
}

impl PreparedColor {
    pub fn new(hsl: &HslMix, grade: &ColorGrade) -> Option<Self> {
        let hsl = (!hsl.is_identity()).then(|| hsl.clone());
        let grade = (!grade.is_identity()).then(|| GradeTerms {
            shadows: wheel_terms(&grade.shadows),
            midtones: wheel_terms(&grade.midtones),
            highlights: wheel_terms(&grade.highlights),
            global: wheel_terms(&grade.global),
            // L do cinza médio em OKLab ≈ 0,57.
            pivot: 0.57 + 0.2 * grade.balance / 100.0,
            width: 0.08 + 0.42 * grade.blending / 100.0,
        });
        if hsl.is_none() && grade.is_none() {
            return None;
        }
        Some(PreparedColor { hsl, grade })
    }

    /// Pixel em RGB linear.
    #[inline]
    pub fn apply(&self, r: f32, g: f32, b: f32) -> (f32, f32, f32) {
        let (mut l, mut a, mut bb) = linear_to_oklab(r, g, b);
        if let Some(h) = &self.hsl {
            let c = (a * a + bb * bb).sqrt();
            if c > 1e-5 {
                let hue = fast_atan2_deg(bb, a);
                let w = band_weights(hue);
                let (mut dh, mut ds, mut dl) = (0.0, 0.0, 0.0);
                for (i, wi) in w.iter().enumerate() {
                    dh += wi * h.hue[i];
                    ds += wi * h.sat[i];
                    dl += wi * h.lum[i];
                }
                // Cinzas quase sem cor não são afetados.
                let colorful = smooth(0.0, 0.05, c);
                // Gira (a, b) pelo deslocamento de matiz (até ±30°) e escala o croma.
                let k = (1.0 + ds / 100.0).max(0.0);
                let (sn, cs) = small_sin_cos((dh / 100.0 * 30.0 * colorful).to_radians());
                let (na, nb) = (a * cs - bb * sn, a * sn + bb * cs);
                if dl != 0.0 {
                    l *= (dl / 100.0 * 0.5 * colorful).exp2();
                }
                a = na * k;
                bb = nb * k;
            }
        }
        if let Some(g) = &self.grade {
            let ws = 1.0 - smooth(g.pivot - g.width, g.pivot, l);
            let wh = smooth(g.pivot, g.pivot + g.width, l);
            let wm = (1.0 - ws - wh).max(0.0);
            // Correção mais fraca perto do preto e do branco puros.
            let ends = smooth(0.0, 0.08, l) * (1.0 - smooth(0.97, 1.0, l));
            let add = |t: (f32, f32, f32), w: f32| (t.0 * w, t.1 * w, t.2 * w);
            let parts = [
                add(g.shadows, ws),
                add(g.midtones, wm),
                add(g.highlights, wh),
                add(g.global, 1.0),
            ];
            for (da, db, dl) in parts {
                a += da * ends;
                bb += db * ends;
                l += dl * ends;
            }
            l = l.max(0.0);
        }
        oklab_to_linear(l, a, bb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_passes_through_points_and_is_monotonic() {
        let t = curve_table(&[[0.0, 0.0], [0.25, 0.15], [0.75, 0.85], [1.0, 1.0]]).unwrap();
        assert!((lookup(&t, 0.25) - 0.15).abs() < 0.01);
        assert!((lookup(&t, 0.75) - 0.85).abs() < 0.01);
        assert!(t.windows(2).all(|w| w[1] >= w[0] - 1e-6));
    }

    #[test]
    fn diagonal_curve_is_identity() {
        let c = ToneCurve {
            rgb: vec![[0.0, 0.0], [0.5, 0.5], [1.0, 1.0]],
            ..Default::default()
        }
        .sanitized();
        assert!(c.is_identity());
    }

    #[test]
    fn fast_trig_is_accurate() {
        for d in (0..360).step_by(7) {
            let r = (d as f32).to_radians();
            let got = fast_atan2_deg(r.sin(), r.cos());
            let diff = (got - d as f32).abs();
            assert!(diff.min(360.0 - diff) < 0.1, "{d} → {got}");
        }
        let (s, c) = small_sin_cos(0.5);
        assert!((s - 0.5f32.sin()).abs() < 1e-4 && (c - 0.5f32.cos()).abs() < 1e-4);
    }

    #[test]
    fn fast_cbrt_is_accurate() {
        for x in [1e-6f32, 0.001, 0.18, 0.5, 1.0, 3.7] {
            assert!((fast_cbrt(x) - x.cbrt()).abs() / x.cbrt() < 1e-5, "{x}");
        }
    }

    #[test]
    fn oklab_roundtrip() {
        for (r, g, b) in [(0.2, 0.5, 0.8), (1.0, 0.0, 0.0), (0.18, 0.18, 0.18)] {
            let (l, a, bb) = linear_to_oklab(r, g, b);
            let (r2, g2, b2) = oklab_to_linear(l, a, bb);
            assert!((r - r2).abs() < 1e-3 && (g - g2).abs() < 1e-3 && (b - b2).abs() < 1e-3);
        }
    }

    #[test]
    fn hsl_red_saturation_leaves_blue_alone() {
        let mut hsl = HslMix::default();
        hsl.sat[0] = -100.0;
        let p = PreparedColor::new(&hsl, &ColorGrade::default()).unwrap();
        let (r, g, b) = p.apply(0.6, 0.05, 0.05);
        assert!(
            (r - g).abs() < 0.05 && (g - b).abs() < 0.05,
            "vermelho vira cinza"
        );
        let (r, g, b) = p.apply(0.02, 0.05, 0.6);
        let (_, a1, b1) = linear_to_oklab(r, g, b);
        let (_, a0, b0) = linear_to_oklab(0.02, 0.05, 0.6);
        assert!(
            (a1 - a0).abs() < 1e-3 && (b1 - b0).abs() < 1e-3,
            "azul intacto"
        );
    }

    #[test]
    fn grading_tints_shadows_not_highlights() {
        let grade = ColorGrade {
            shadows: Wheel {
                hue: 220.0,
                sat: 100.0,
                lum: 0.0,
            },
            ..Default::default()
        };
        let p = PreparedColor::new(&HslMix::default(), &grade).unwrap();
        let (r, _, b) = p.apply(0.03, 0.03, 0.03);
        assert!(b > r * 1.2, "sombra azulada");
        let (r, _, b) = p.apply(0.8, 0.8, 0.8);
        assert!((b - r).abs() < 0.01, "realce neutro");
    }
}
