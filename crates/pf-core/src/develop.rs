//! Motor de revelação do PhotoFlow (não destrutivo).
//!
//! - O original só é lido. Os ajustes são um JSON versionado ([`DevelopParams`]) guardado
//!   no catálogo; a imagem é refeita a partir do arquivo sempre que preciso.
//! - RAW: o LibRaw entrega os dados do sensor já demosaicados, com o balanço de branco da
//!   câmera, em **RGB linear** (primárias sRGB). Os ajustes trabalham nesse espaço linear,
//!   em ponto flutuante, e só no fim a imagem é codificada em sRGB 8 bits.
//! - JPEG/PNG/TIFF: decodificados e convertidos para linear; com os ajustes zerados a
//!   saída reproduz o arquivo.
//! - A edição interativa usa uma "imagem de trabalho" reduzida (lado maior
//!   [`WORKING_SIDE`]) mantida em memória; a exportação em resolução total (Fase 5) usa o
//!   mesmo [`render`] sobre a imagem inteira.
use std::path::Path;

use image::imageops::FilterType;
use image::{Rgb32FImage, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::color::{ColorGrade, HslMix, PreparedColor, PreparedCurve, ToneCurve};
use crate::detail::{NoiseReduction, Sharpening};
use crate::error::{Error, Result};
use crate::formats::Format;
use crate::raw::{Demosaic, RawFile};

/// Versão do formato dos parâmetros (gravada junto com cada edição).
/// 1: tom e cor básicos. 2: curva de tons, HSL, correção de cores, nitidez e ruído.
pub const PARAMS_VERSION: u32 = 2;
/// Lado maior da imagem de trabalho usada na edição interativa.
pub const WORKING_SIDE: u32 = 2048;

/// Exposição base aplicada aos RAW (em EV) para o brilho médio, com os ajustes zerados,
/// ficar próximo do JPEG que a câmera gravou. Medido nas amostras da SL3 com
/// `cargo run --release -p pf-core --example develop_probe` (ver docs/ARQUITETURA.md).
pub const RAW_BASELINE_EV: f32 = 1.5;
/// Contraste base dos RAW (multiplicador em torno do cinza médio, em escala de stops).
/// Os dados lineares do sensor são "planos"; a câmera também aplica uma curva em S.
pub const RAW_BASE_CONTRAST: f32 = 1.25;

/// Ajustes de revelação. Todos os controles valem 0 por padrão (= sem ajuste).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DevelopParams {
    pub version: u32,
    /// Temperatura relativa ao balanço da câmera: −100 (mais frio) … +100 (mais quente).
    pub temp: f32,
    /// Matiz relativo: −100 (mais verde) … +100 (mais magenta).
    pub tint: f32,
    /// Exposição em EV: −5 … +5.
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub curve: ToneCurve,
    pub hsl: HslMix,
    pub grading: ColorGrade,
    pub sharpening: Sharpening,
    pub noise: NoiseReduction,
}

impl Default for DevelopParams {
    fn default() -> Self {
        DevelopParams {
            version: PARAMS_VERSION,
            temp: 0.0,
            tint: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            curve: ToneCurve::default(),
            hsl: HslMix::default(),
            grading: ColorGrade::default(),
            sharpening: Sharpening::default(),
            noise: NoiseReduction::default(),
        }
    }
}

impl DevelopParams {
    /// Valores dentro das faixas válidas (NaN vira 0). Usado antes de gravar ou renderizar.
    pub fn sanitized(&self) -> Self {
        let c = |v: f32, lim: f32| {
            if v.is_finite() {
                v.clamp(-lim, lim)
            } else {
                0.0
            }
        };
        DevelopParams {
            version: PARAMS_VERSION,
            temp: c(self.temp, 100.0),
            tint: c(self.tint, 100.0),
            exposure: c(self.exposure, 5.0),
            contrast: c(self.contrast, 100.0),
            highlights: c(self.highlights, 100.0),
            shadows: c(self.shadows, 100.0),
            whites: c(self.whites, 100.0),
            blacks: c(self.blacks, 100.0),
            vibrance: c(self.vibrance, 100.0),
            saturation: c(self.saturation, 100.0),
            curve: self.curve.sanitized(),
            hsl: self.hsl.sanitized(),
            grading: self.grading.sanitized(),
            sharpening: self.sharpening.sanitized(),
            noise: self.noise.sanitized(),
        }
    }

    pub fn is_default(&self) -> bool {
        self.sanitized() == DevelopParams::default()
    }

    /// Lê o JSON gravado no catálogo; campos ausentes ficam no padrão.
    pub fn from_json(s: &str) -> Result<Self> {
        let p: DevelopParams =
            serde_json::from_str(s).map_err(|e| Error::Other(format!("ajustes inválidos: {e}")))?;
        if p.version > PARAMS_VERSION {
            return Err(Error::Other(format!(
                "ajustes gravados por uma versão mais nova do PhotoFlow (formato {})",
                p.version
            )));
        }
        Ok(p.sanitized())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.sanitized()).unwrap_or_else(|_| "{}".into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Raw,
    Raster,
}

/// Imagem de trabalho: RGB linear (primárias sRGB), 0 = preto, 1 = branco de referência.
pub struct WorkingImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
    pub kind: SourceKind,
    /// Pixels desta imagem por pixel da resolução total (1 = 100%). Usado por nitidez e
    /// redução de ruído, cujos raios são definidos na resolução total.
    pub scale: f32,
}

/// Lê o original e prepara a imagem de trabalho com lado maior até `max_side`
/// (`None` = resolução total, com demosaico AHD nos RAW).
pub fn load_working(path: &Path, format: Format, max_side: Option<u32>) -> Result<WorkingImage> {
    let (img, kind, full_long) = decode_linear_ex(path, format, max_side)?;
    let img = match max_side {
        Some(m) => fit_linear(img, m, FilterType::Triangle),
        None => img,
    };
    let scale = img.width().max(img.height()) as f32 / full_long.max(1) as f32;
    Ok(WorkingImage::from_linear(img, kind).with_scale(scale))
}

/// Decodifica o original em RGB linear. Em RAW, se a saída final precisa de no máximo
/// `need_long` pixels no lado maior e a metade da resolução do sensor já basta, usa a
/// decodificação em meia resolução (sem interpolação, bem mais rápida); senão, AHD.
pub fn decode_linear(
    path: &Path,
    format: Format,
    need_long: Option<u32>,
) -> Result<(Rgb32FImage, SourceKind)> {
    decode_linear_ex(path, format, need_long).map(|(i, k, _)| (i, k))
}

/// Como [`decode_linear`], devolvendo também o lado maior da resolução total do original.
pub fn decode_linear_ex(
    path: &Path,
    format: Format,
    need_long: Option<u32>,
) -> Result<(Rgb32FImage, SourceKind, u32)> {
    if format.is_raw() {
        let mut raw = RawFile::open(path)?;
        let info = raw.info();
        let full_long = info.width.max(info.height);
        let half = need_long.is_some_and(|m| m * 2 <= info.width.max(info.height));
        let rgb = raw.develop_linear(if half {
            Demosaic::HalfSize
        } else {
            Demosaic::Ahd
        })?;
        let data: Vec<f32> = rgb.data.iter().map(|&v| v as f32 / 65535.0).collect();
        let img = Rgb32FImage::from_raw(rgb.width, rgb.height, data)
            .ok_or_else(|| Error::Other("LibRaw: tamanho de imagem inconsistente".into()))?;
        Ok((img, SourceKind::Raw, full_long))
    } else {
        // JPEG: decodificado já reduzido pelo libjpeg-turbo e, se ainda maior que o
        // necessário, reduzido em 8 bits com SIMD antes de ir para o espaço linear.
        if format == Format::Jpeg
            && let Some(dec) = crate::jpeg::decode_file(path, need_long)?
        {
            let img = match need_long {
                Some(n) if dec.image.width().max(dec.image.height()) > n => {
                    let (w, h) = dec.image.dimensions();
                    let s = n as f32 / w.max(h) as f32;
                    let (tw, th) = (
                        ((w as f32 * s).round() as u32).max(1),
                        ((h as f32 * s).round() as u32).max(1),
                    );
                    crate::jpeg::resize_rgb8(&dec.image, tw, th, false)?
                }
                _ => dec.image,
            };
            let lut = srgb8_lut();
            let data: Vec<f32> = img.as_raw().par_iter().map(|v| lut[*v as usize]).collect();
            let lin = Rgb32FImage::from_raw(img.width(), img.height(), data)
                .expect("tamanho consistente");
            return Ok((lin, SourceKind::Raster, dec.full_long));
        }
        // 8 bits → linear por tabela (24 MP: dezenas de ms em vez de centenas).
        let src = crate::previews::open_raster(path)?;
        let img = if matches!(
            src,
            image::DynamicImage::ImageRgb8(_)
                | image::DynamicImage::ImageLuma8(_)
                | image::DynamicImage::ImageRgba8(_)
                | image::DynamicImage::ImageLumaA8(_)
        ) {
            let rgb = src.to_rgb8();
            let lut = srgb8_lut();
            let data: Vec<f32> = rgb.as_raw().par_iter().map(|v| lut[*v as usize]).collect();
            Rgb32FImage::from_raw(rgb.width(), rgb.height(), data).expect("tamanho consistente")
        } else {
            let mut img = src.to_rgb32f();
            img.par_pixels_mut()
                .for_each(|p| p.0 = p.0.map(srgb_to_linear));
            img
        };
        let full_long = img.width().max(img.height());
        Ok((img, SourceKind::Raster, full_long))
    }
}

fn srgb8_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|v| srgb_to_linear(v as f32 / 255.0)))
}

/// Reduz (nunca amplia) para o lado maior caber em `max_side`, em espaço linear.
pub fn fit_linear(img: Rgb32FImage, max_side: u32, filter: FilterType) -> Rgb32FImage {
    let long = img.width().max(img.height());
    if long <= max_side {
        return img;
    }
    let s = max_side as f32 / long as f32;
    let w = ((img.width() as f32 * s).round() as u32).max(1);
    let h = ((img.height() as f32 * s).round() as u32).max(1);
    image::imageops::resize(&img, w, h, filter)
}

impl WorkingImage {
    pub fn from_linear(img: Rgb32FImage, kind: SourceKind) -> Self {
        WorkingImage {
            width: img.width(),
            height: img.height(),
            data: img.into_raw(),
            kind,
            scale: 1.0,
        }
    }

    /// De RGB sRGB 8 bits para linear, por tabela.
    pub fn from_rgb8(img: &RgbImage, kind: SourceKind) -> Self {
        let lut = srgb8_lut();
        WorkingImage {
            width: img.width(),
            height: img.height(),
            data: img.as_raw().par_iter().map(|v| lut[*v as usize]).collect(),
            kind,
            scale: 1.0,
        }
    }

    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale.clamp(0.001, 1.0);
        self
    }
}

/// Resultado de uma revelação: imagem sRGB 8 bits + histograma (256 R, 256 G, 256 B).
pub struct Rendered {
    pub image: RgbImage,
    pub histogram: Vec<u32>,
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const LUT_MIN: f32 = -16.0;
const LUT_MAX: f32 = 8.0;
const LUT_N: usize = 4096;
const MID_GREY: f32 = 0.18;

/// Curva tonal sobre a luminância, em stops a partir do cinza médio.
/// Devolve o ganho (Y'/Y) para cada posição da tabela.
fn tone_lut(p: &DevelopParams, base_contrast: f32) -> Vec<f32> {
    let c = p.contrast / 100.0;
    let h = p.highlights / 100.0;
    let s = p.shadows / 100.0;
    let w = p.whites / 100.0;
    let b = p.blacks / 100.0;
    (0..LUT_N)
        .map(|i| {
            let l0 = LUT_MIN + (LUT_MAX - LUT_MIN) * i as f32 / (LUT_N - 1) as f32;
            let mut l = l0 * base_contrast * (1.0 + 0.45 * c);
            // Realces: do cinza médio até perto do branco.
            l += 1.2 * h * smooth(-0.5, 2.3, l);
            // Sombras: abaixo do cinza médio.
            l += 1.4 * s * (1.0 - smooth(-4.5, 0.3, l));
            // Brancos: só o topo da escala.
            l += 0.8 * w * smooth(0.5, 2.6, l);
            let mut y = MID_GREY * l.exp2();
            // Pretos: desloca o fundo da escala (negativo fecha, positivo abre).
            y += b * 0.012 * (1.0 - smooth(-7.0, -2.0, l));
            let y0 = MID_GREY * l0.exp2();
            y.max(0.0) / y0
        })
        .collect()
}

#[inline]
fn lut_gain(lut: &[f32], y: f32) -> f32 {
    let l = (y.max(1e-7) / MID_GREY).log2();
    let x =
        ((l - LUT_MIN) / (LUT_MAX - LUT_MIN) * (LUT_N - 1) as f32).clamp(0.0, (LUT_N - 1) as f32);
    let i = x as usize;
    let f = x - i as f32;
    let a = lut[i];
    let b = lut[(i + 1).min(LUT_N - 1)];
    a + (b - a) * f
}

const ENC_N: usize = 16384;

fn encode_lut() -> Vec<f32> {
    (0..ENC_N)
        .map(|i| linear_to_srgb(i as f32 / (ENC_N - 1) as f32))
        .collect()
}

pub fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Compressão suave acima de `KNEE` (só RAW): realces fortes chegam ao branco sem corte seco.
const KNEE: f32 = 0.85;
#[inline]
fn shoulder(x: f32) -> f32 {
    if x <= KNEE {
        x
    } else {
        KNEE + (1.0 - KNEE) * (1.0 - (-(x - KNEE) / (1.0 - KNEE)).exp())
    }
}

/// Aplica os ajustes à imagem de trabalho.
pub fn render(img: &WorkingImage, params: &DevelopParams) -> Rendered {
    if img.kind == SourceKind::Raw {
        render_with_base(img, params, RAW_BASELINE_EV, RAW_BASE_CONTRAST)
    } else {
        render_with_base(img, params, 0.0, 1.0)
    }
}

/// [`render`] com exposição e contraste base explícitos (usado na calibração).
#[doc(hidden)]
pub fn render_with_base(
    img: &WorkingImage,
    params: &DevelopParams,
    baseline: f32,
    base_contrast: f32,
) -> Rendered {
    let p = params.sanitized();
    let px = pixel_fn(&p, img.kind == SourceKind::Raw, baseline, base_contrast);
    let w = img.width as usize;
    finish(img.width, img.height, img.scale, &p, |row0, dst| {
        let src = &img.data[row0 * w * 3..row0 * w * 3 + dst.len()];
        for (o, i) in dst.chunks_exact_mut(3).zip(src.chunks_exact(3)) {
            o.copy_from_slice(&px(i));
        }
    })
}

/// Revela uma imagem sRGB de 8 bits (JPEG) por uma tabela 3D: a revelação pixel a pixel
/// é calculada exatamente numa grade de 65³ cores e interpolada (tetraedros) no resto.
/// Mesmo resultado visual de [`render`] (diferença média de ~0,03 nível em 255 e máxima de 3,
/// conferida nos testes) com uma fração do custo, o que importa na exportação em lote.
pub fn render_rgb8(img: &RgbImage, scale: f32, params: &DevelopParams) -> Rendered {
    let p = params.sanitized();
    let lut = Lut3::build(&pixel_fn(&p, false, 0.0, 1.0));
    let w = img.width() as usize;
    let raw = img.as_raw();
    finish(
        img.width(),
        img.height(),
        scale.clamp(0.001, 1.0),
        &p,
        |row0, dst| {
            let src = &raw[row0 * w * 3..row0 * w * 3 + dst.len()];
            for (o, i) in dst.chunks_exact_mut(3).zip(src.chunks_exact(3)) {
                o.copy_from_slice(&lut.apply(i[0], i[1], i[2]));
            }
        },
    )
}

/// Como [`render_rgb8`], sem histograma (exportação). Sem ruído/nitidez de revelação,
/// vai direto da tabela para 8 bits, sem buffer intermediário.
pub fn render_rgb8_image(img: &RgbImage, scale: f32, params: &DevelopParams) -> RgbImage {
    let p = params.sanitized();
    if crate::detail::active(&p.sharpening, &p.noise) {
        return render_rgb8(img, scale, &p).image;
    }
    let lut = Lut3::build(&pixel_fn(&p, false, 0.0, 1.0));
    let w = img.width() as usize;
    let mut out = vec![0u8; img.as_raw().len()];
    out.par_chunks_mut(w * 3 * 16)
        .zip(img.as_raw().par_chunks(w * 3 * 16))
        .for_each(|(dst, src)| {
            for (o, i) in dst.chunks_exact_mut(3).zip(src.chunks_exact(3)) {
                let v = lut.apply(i[0], i[1], i[2]);
                for c in 0..3 {
                    o[c] = (v[c].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        });
    RgbImage::from_raw(img.width(), img.height(), out).expect("tamanho consistente")
}

/// A revelação de um pixel: do linear até o valor codificado (0–1), com curva.
fn pixel_fn(
    p: &DevelopParams,
    raw: bool,
    baseline: f32,
    base_contrast: f32,
) -> impl Fn(&[f32]) -> [f32; 3] + Sync + use<> {
    // Balanço de branco relativo: multiplicadores por canal com luminância preservada.
    let kt = p.temp / 100.0;
    let kn = p.tint / 100.0;
    let (mr, mg, mb) = ((0.35 * kt).exp2(), (-0.30 * kn).exp2(), (-0.35 * kt).exp2());
    let norm = 0.2126 * mr + 0.7152 * mg + 0.0722 * mb;
    let gain = (p.exposure + baseline).exp2() / norm;
    let (mr, mg, mb) = (mr * gain, mg * gain, mb * gain);

    let identity_tone = !raw
        && [p.contrast, p.highlights, p.shadows, p.whites, p.blacks]
            .iter()
            .all(|v| *v == 0.0);
    let lut = tone_lut(p, base_contrast);
    let enc = encode_lut();
    let sat = 1.0 + p.saturation / 100.0;
    let vib = p.vibrance / 100.0;
    let color = PreparedColor::new(&p.hsl, &p.grading);
    let curve = PreparedCurve::new(&p.curve);

    move |i: &[f32]| -> [f32; 3] {
        let (mut r, mut g, mut b) = (i[0] * mr, i[1] * mg, i[2] * mb);
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if !identity_tone {
            let k = lut_gain(&lut, y);
            r *= k;
            g *= k;
            b *= k;
        }
        if sat != 1.0 || vib != 0.0 {
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let s = if mx > 1e-6 { (mx - mn) / mx } else { 0.0 };
            let f = (sat * (1.0 + vib * (1.0 - s))).max(0.0);
            r = (y + (r - y) * f).max(0.0);
            g = (y + (g - y) * f).max(0.0);
            b = (y + (b - y) * f).max(0.0);
        }
        if let Some(c) = &color {
            (r, g, b) = c.apply(r, g, b);
        }
        if raw {
            r = shoulder(r);
            g = shoulder(g);
            b = shoulder(b);
        }
        let e = |v: f32| enc[(v.clamp(0.0, 1.0) * (ENC_N - 1) as f32 + 0.5) as usize];
        let (mut er, mut eg, mut eb) = (e(r), e(g), e(b));
        if let Some(c) = &curve {
            (er, eg, eb) = c.apply(er, eg, eb);
        }
        [er, eg, eb]
    }
}

/// Etapa comum: preenche os valores codificados (em blocos de linhas, em paralelo),
/// aplica ruído/nitidez se ligados, quantiza em 8 bits e monta o histograma.
fn finish(
    width: u32,
    height: u32,
    scale: f32,
    p: &DevelopParams,
    fill: impl Fn(usize, &mut [f32]) + Sync,
) -> Rendered {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; w * h * 3];
    const ROWS: usize = 16;
    let quantize = |dst: &mut [u8], v: &[f32], hist: &mut [u32]| {
        for (o, px) in dst.chunks_exact_mut(3).zip(v.chunks_exact(3)) {
            for c in 0..3 {
                let q = (px[c].clamp(0.0, 1.0) * 255.0).round() as u8;
                o[c] = q;
                hist[256 * c + q as usize] += 1;
            }
        }
    };
    let reduce = |mut a: Vec<u32>, b: Vec<u32>| {
        a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
        a
    };
    let histogram = if crate::detail::active(&p.sharpening, &p.noise) {
        // Ruído/nitidez em faixas com margem: nunca monta a imagem inteira em f32.
        crate::detail::banded(
            w,
            h,
            scale,
            &p.sharpening,
            &p.noise,
            128,
            &mut out,
            &fill,
            |dst, src| {
                let mut hist = vec![0u32; 768];
                quantize(dst, src, &mut hist);
                hist
            },
        )
        .into_iter()
        .fold(vec![0u32; 768], reduce)
    } else {
        out.par_chunks_mut(w * 3 * ROWS)
            .enumerate()
            .map(|(k, dst)| {
                let mut hist = vec![0u32; 768];
                let mut row = vec![0f32; dst.len()];
                fill(k * ROWS, &mut row);
                quantize(dst, &row, &mut hist);
                hist
            })
            .reduce(|| vec![0u32; 768], reduce)
    };
    Rendered {
        image: RgbImage::from_raw(width, height, out).expect("tamanho consistente"),
        histogram,
    }
}

/// Tabela 3D sobre a entrada sRGB 8 bits, com interpolação tetraédrica.
struct Lut3 {
    /// Nós em ordem (b, g, r), 3 valores cada.
    data: Vec<f32>,
    /// Para cada byte de entrada: deslocamento do nó inferior (já multiplicado pelo passo
    /// do eixo) e fração até o próximo nó. Um por eixo.
    pos_r: [(u32, f32); 256],
    pos_g: [(u32, f32); 256],
    pos_b: [(u32, f32); 256],
}

const LUT3_N: usize = 65;
const LUT3_DR: usize = 3;
const LUT3_DG: usize = 3 * LUT3_N;
const LUT3_DB: usize = 3 * LUT3_N * LUT3_N;

impl Lut3 {
    fn build(px: &(impl Fn(&[f32]) -> [f32; 3] + Sync)) -> Self {
        let n = LUT3_N;
        let lin: Vec<f32> = (0..n)
            .map(|k| srgb_to_linear(k as f32 / (n - 1) as f32))
            .collect();
        let mut data = vec![0f32; n * n * n * 3];
        data.par_chunks_mut(LUT3_DB)
            .enumerate()
            .for_each(|(b, plane)| {
                for g in 0..n {
                    for r in 0..n {
                        let v = px(&[lin[r], lin[g], lin[b]]);
                        let k = g * LUT3_DG + r * LUT3_DR;
                        plane[k..k + 3].copy_from_slice(&v);
                    }
                }
            });
        let pos = |step: usize| -> [(u32, f32); 256] {
            std::array::from_fn(|v| {
                let x = v as f32 * (n - 1) as f32 / 255.0;
                let i = (x.floor() as usize).min(n - 2);
                ((i * step) as u32, x - i as f32)
            })
        };
        Lut3 {
            data,
            pos_r: pos(LUT3_DR),
            pos_g: pos(LUT3_DG),
            pos_b: pos(LUT3_DB),
        }
    }

    #[inline]
    fn apply(&self, r: u8, g: u8, b: u8) -> [f32; 3] {
        let (or, fr) = self.pos_r[r as usize];
        let (og, fg) = self.pos_g[g as usize];
        let (ob, fb) = self.pos_b[b as usize];
        let base = (or + og + ob) as usize;
        let (dr, dg, db) = (LUT3_DR, LUT3_DG, LUT3_DB);
        // Tetraedro conforme a ordem das frações: (pesos, segundo e terceiro vértices).
        let (w1, w2, w3, a, bb) = if fr >= fg {
            if fg >= fb {
                (fr, fg, fb, dr, dr + dg)
            } else if fr >= fb {
                (fr, fb, fg, dr, dr + db)
            } else {
                (fb, fr, fg, db, dr + db)
            }
        } else if fb >= fg {
            (fb, fg, fr, db, dg + db)
        } else if fb >= fr {
            (fg, fb, fr, dg, dg + db)
        } else {
            (fg, fr, fb, dg, dr + dg)
        };
        let d = &self.data[base..base + dr + dg + db + 3];
        let c0 = &d[0..3];
        let ca = &d[a..a + 3];
        let cb = &d[bb..bb + 3];
        let c1 = &d[dr + dg + db..dr + dg + db + 3];
        std::array::from_fn(|k| {
            c0[k] + w1 * (ca[k] - c0[k]) + w2 * (cb[k] - ca[k]) + w3 * (c1[k] - cb[k])
        })
    }
}

/// Original em resolução total mantido em memória para o zoom 1:1.
/// JPEG/PNG/TIFF ficam em 8 bits codificados (24 MP ≈ 72 MB); RAW em 16 bits lineares
/// (AHD, ≈ 144 MB). Só a região visível é convertida e revelada.
pub struct FullSource {
    pub width: u32,
    pub height: u32,
    pub kind: SourceKind,
    data: FullData,
}

enum FullData {
    Encoded8(Vec<u8>),
    Linear16(Vec<u16>),
}

/// Margem lida em volta da região para os filtros de ruído e nitidez.
const REGION_MARGIN: u32 = 40;

impl FullSource {
    pub fn load(path: &Path, format: Format) -> Result<Self> {
        if format.is_raw() {
            let rgb = RawFile::open(path)?.develop_linear(Demosaic::Ahd)?;
            Ok(FullSource {
                width: rgb.width,
                height: rgb.height,
                kind: SourceKind::Raw,
                data: FullData::Linear16(rgb.data),
            })
        } else {
            let img = crate::previews::open_raster(path)?.to_rgb8();
            Ok(FullSource {
                width: img.width(),
                height: img.height(),
                kind: SourceKind::Raster,
                data: FullData::Encoded8(img.into_raw()),
            })
        }
    }

    /// Recorte (com borda replicada fora da imagem) convertido para a imagem de trabalho.
    fn crop(&self, x0: i64, y0: i64, w: u32, h: u32) -> WorkingImage {
        let lut8: Vec<f32> = (0..256).map(|v| srgb_to_linear(v as f32 / 255.0)).collect();
        let mut data = vec![0f32; w as usize * h as usize * 3];
        let (fw, fh) = (self.width as i64, self.height as i64);
        data.par_chunks_mut(w as usize * 3)
            .enumerate()
            .for_each(|(row, out)| {
                let sy = (y0 + row as i64).clamp(0, fh - 1) as usize;
                for (col, o) in out.chunks_exact_mut(3).enumerate() {
                    let sx = (x0 + col as i64).clamp(0, fw - 1) as usize;
                    let k = (sy * self.width as usize + sx) * 3;
                    for c in 0..3 {
                        o[c] = match &self.data {
                            FullData::Encoded8(d) => lut8[d[k + c] as usize],
                            FullData::Linear16(d) => d[k + c] as f32 / 65535.0,
                        };
                    }
                }
            });
        WorkingImage {
            width: w,
            height: h,
            data,
            kind: self.kind,
            scale: 1.0,
        }
    }

    /// Revela só a região (x, y, w, h) da foto em 100%. A região é limitada à imagem.
    pub fn render_region(
        &self,
        params: &DevelopParams,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
    ) -> RgbImage {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let w = w.clamp(1, self.width - x).min(4096);
        let h = h.clamp(1, self.height - y).min(4096);
        let m = if crate::detail::active(&params.sharpening, &params.noise) {
            REGION_MARGIN
        } else {
            0
        };
        let work = self.crop(
            x as i64 - m as i64,
            y as i64 - m as i64,
            w + 2 * m,
            h + 2 * m,
        );
        let r = render(&work, params).image;
        if m == 0 {
            r
        } else {
            image::imageops::crop_imm(&r, m, m, w, h).to_image()
        }
    }
}

/// Codifica a revelação em JPEG (para exibir na interface).
pub fn to_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    crate::jpeg::encode(img, quality, 72)
}

/// Grava as prévias de uma foto a partir da revelação e registra no catálogo.
/// As prévias antigas (do JPEG da câmera ou de versões anteriores) são apagadas.
pub fn store_edited_previews(
    cat: &crate::Catalog,
    photo_id: &str,
    version: i64,
    img: &RgbImage,
) -> Result<()> {
    let dir = crate::previews::previews_dir(cat.path());
    let (standard, thumb) = crate::previews::write_edited(&dir, photo_id, version, img)?;
    for old in cat.set_edited_previews(photo_id, version, &standard, &thumb)? {
        // Só apaga caminhos relativos simples dentro da pasta de prévias.
        let rel = Path::new(&old);
        if rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            let _ = std::fs::remove_file(dir.join(rel));
        }
    }
    Ok(())
}

/// Refaz as prévias das fotos editadas (ex.: depois de aplicar um preset a várias fotos).
/// Decodificação e revelação em paralelo; gravação no catálogo em sequência.
/// Devolve os erros por arquivo.
/// Revelação no tamanho da prévia (2048 px). JPEG vai pelo caminho rápido: decodificação
/// reduzida + tabela 3D; os demais formatos, pela revelação normal.
pub fn render_preview(path: &Path, format: Format, params: &DevelopParams) -> Result<RgbImage> {
    if format == Format::Jpeg
        && let Some(dec) = crate::jpeg::decode_file(path, Some(WORKING_SIDE))?
    {
        let (w, h) = dec.image.dimensions();
        let s = (WORKING_SIDE as f32 / w.max(h) as f32).min(1.0);
        let (tw, th) = (
            ((w as f32 * s).round() as u32).max(1),
            ((h as f32 * s).round() as u32).max(1),
        );
        let img = crate::jpeg::resize_rgb8(&dec.image, tw, th, false)?;
        let scale = tw.max(th) as f32 / dec.full_long.max(1) as f32;
        return Ok(render_rgb8_image(&img, scale, params));
    }
    let w = load_working(path, format, Some(WORKING_SIDE))?;
    Ok(render(&w, params).image)
}

pub fn rerender_previews(
    cat: &crate::Catalog,
    photo_ids: &[String],
    threads: usize,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<Vec<(String, String)>> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .build()
        .map_err(|e| Error::Other(e.to_string()))?;
    let mut errors = Vec::new();
    let mut done = 0;
    for chunk in photo_ids.chunks(threads.max(1) * 2) {
        // A exportação tem prioridade: as prévias esperam ela terminar.
        crate::export::yield_to_export(&std::sync::atomic::AtomicBool::new(false));
        let mut jobs = Vec::new();
        for id in chunk {
            match (cat.photo_source(id), cat.current_edit(id)) {
                (Ok(src), Ok(Some(edit))) if !src.missing => jobs.push((src, edit)),
                (Ok(src), _) if src.missing => {
                    errors.push((src.path.display().to_string(), "arquivo ausente".into()))
                }
                (Err(e), _) | (_, Err(e)) => errors.push((id.clone(), e.to_string())),
                _ => {}
            }
        }
        let rendered: Vec<_> = pool.install(|| {
            jobs.par_iter()
                .map(|(src, edit)| {
                    render_preview(&src.path, src.format, &edit.params)
                        .map_err(|e| (src.path.display().to_string(), e.to_string()))
                })
                .collect()
        });
        for ((src, edit), r) in jobs.iter().zip(rendered) {
            match r.and_then(|img| {
                store_edited_previews(cat, &src.id, edit.version, &img)
                    .map_err(|e| (src.path.display().to_string(), e.to_string()))
            }) {
                Ok(()) => {}
                Err(e) => errors.push(e),
            }
        }
        done += chunk.len();
        on_progress(done, photo_ids.len());
    }
    Ok(errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(v: f32, kind: SourceKind) -> WorkingImage {
        WorkingImage {
            width: 4,
            height: 4,
            data: vec![v; 48],
            kind,
            scale: 1.0,
        }
    }

    #[test]
    fn raster_without_adjustments_is_identity() {
        for code in [0u8, 1, 10, 50, 118, 200, 254, 255] {
            let lin = srgb_to_linear(code as f32 / 255.0);
            let r = render(&flat(lin, SourceKind::Raster), &DevelopParams::default());
            assert_eq!(r.image.as_raw()[0], code, "código {code}");
        }
    }

    #[test]
    fn exposure_one_stop_doubles_linear() {
        let p = DevelopParams {
            exposure: 1.0,
            ..Default::default()
        };
        let r = render(&flat(0.1, SourceKind::Raster), &p);
        let want = (linear_to_srgb(0.2) * 255.0).round() as u8;
        assert!(r.image.as_raw()[0].abs_diff(want) <= 1);
    }

    #[test]
    fn controls_move_in_the_right_direction() {
        let base = render(&flat(0.05, SourceKind::Raw), &DevelopParams::default())
            .image
            .as_raw()[0];
        let v = |p: DevelopParams| render(&flat(0.05, SourceKind::Raw), &p).image.as_raw()[0];
        assert!(
            v(DevelopParams {
                shadows: 80.0,
                ..Default::default()
            }) > base
        );
        assert!(
            v(DevelopParams {
                exposure: -1.0,
                ..Default::default()
            }) < base
        );
        let hi = render(&flat(0.4, SourceKind::Raw), &DevelopParams::default())
            .image
            .as_raw()[0];
        let hi2 = render(
            &flat(0.4, SourceKind::Raw),
            &DevelopParams {
                highlights: -80.0,
                ..Default::default()
            },
        )
        .image
        .as_raw()[0];
        assert!(hi2 < hi);
    }

    #[test]
    fn warmer_temperature_raises_red_over_blue() {
        let p = DevelopParams {
            temp: 60.0,
            ..Default::default()
        };
        let r = render(&flat(0.2, SourceKind::Raster), &p);
        let px = &r.image.as_raw()[0..3];
        assert!(px[0] > px[2]);
    }

    #[test]
    fn saturation_minus_100_is_grey() {
        let img = WorkingImage {
            width: 1,
            height: 1,
            data: vec![0.5, 0.1, 0.05],
            kind: SourceKind::Raster,
            scale: 1.0,
        };
        let r = render(
            &img,
            &DevelopParams {
                saturation: -100.0,
                ..Default::default()
            },
        );
        let px = r.image.as_raw();
        assert!(px[0].abs_diff(px[1]) <= 1 && px[1].abs_diff(px[2]) <= 1);
    }

    #[test]
    fn region_matches_full_render_without_detail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        RgbImage::from_fn(40, 30, |x, y| {
            image::Rgb([(x * 6) as u8, (y * 8) as u8, 90])
        })
        .save(&path)
        .unwrap();
        let full = FullSource::load(&path, Format::Png).unwrap();
        let p = DevelopParams {
            exposure: 0.5,
            ..Default::default()
        };
        let whole = render(&load_working(&path, Format::Png, None).unwrap(), &p).image;
        let part = full.render_region(&p, 10, 5, 12, 8);
        assert_eq!(part.dimensions(), (12, 8));
        assert_eq!(part.get_pixel(3, 2), whole.get_pixel(13, 7));
        // Com nitidez a região tem margem e mantém o tamanho pedido.
        let p2 = DevelopParams {
            sharpening: Sharpening {
                amount: 80.0,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(full.render_region(&p2, 0, 0, 20, 10).dimensions(), (20, 10));
    }

    #[test]
    fn lut3_render_matches_exact_render() {
        // Imagem com todas as cores relevantes: gradientes, tons de pele, saturadas, cinzas.
        let img = RgbImage::from_fn(256, 192, |x, y| {
            let h = (x * 7 + y * 13) as u8;
            image::Rgb([x as u8, (y * 4 / 3) as u8, h.wrapping_mul(3) ^ (x as u8)])
        });
        let mut p = DevelopParams {
            exposure: 0.4,
            contrast: 25.0,
            highlights: -40.0,
            shadows: 30.0,
            whites: 10.0,
            blacks: -15.0,
            vibrance: 20.0,
            saturation: -10.0,
            temp: 12.0,
            tint: -6.0,
            ..Default::default()
        };
        p.curve.rgb = vec![[0.0, 0.05], [0.3, 0.25], [0.7, 0.78], [1.0, 0.97]];
        p.curve.b = vec![[0.0, 0.0], [0.5, 0.55], [1.0, 1.0]];
        p.hsl.hue[1] = -15.0;
        p.hsl.sat[5] = -40.0;
        p.hsl.lum[2] = 25.0;
        p.grading.shadows.hue = 210.0;
        p.grading.shadows.sat = 25.0;
        p.grading.highlights.hue = 40.0;
        p.grading.highlights.sat = 20.0;
        let exact = render(&WorkingImage::from_rgb8(&img, SourceKind::Raster), &p).image;
        let fast = render_rgb8(&img, 1.0, &p).image;
        let diffs: Vec<i32> = exact
            .as_raw()
            .iter()
            .zip(fast.as_raw())
            .map(|(a, b)| (*a as i32 - *b as i32).abs())
            .collect();
        let max = *diffs.iter().max().unwrap();
        let mean = diffs.iter().sum::<i32>() as f64 / diffs.len() as f64;
        let over1 = diffs.iter().filter(|d| **d > 1).count() as f64 / diffs.len() as f64;
        assert!(
            max <= 3 && mean < 0.1 && over1 < 0.01,
            "máx {max}, média {mean:.3}, >1 nível {:.2}%",
            over1 * 100.0
        );
    }

    #[test]
    fn histogram_counts_every_pixel() {
        let r = render(&flat(0.3, SourceKind::Raw), &DevelopParams::default());
        assert_eq!(r.histogram[..256].iter().sum::<u32>(), 16);
        assert_eq!(r.histogram.len(), 768);
    }

    #[test]
    fn params_json_roundtrip_and_clamp() {
        let p = DevelopParams::from_json(r#"{"exposure": 9, "contrast": 20}"#).unwrap();
        assert_eq!(p.exposure, 5.0);
        assert_eq!(p.contrast, 20.0);
        assert!(DevelopParams::from_json(r#"{"version": 99}"#).is_err());
        assert!(
            DevelopParams::from_json(&DevelopParams::default().to_json())
                .unwrap()
                .is_default()
        );
    }
}
