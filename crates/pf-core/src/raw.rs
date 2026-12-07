//! Decodificação RAW via LibRaw (0.21.x, compilado junto, licença CDDL-1.0).
//!
//! - O arquivo é lido para a memória e aberto com `libraw_open_buffer`: funciona igual em
//!   Windows, macOS e Linux, inclusive com acentos no caminho (o `open_file` do LibRaw usa
//!   `char*` no Windows, que quebra com caminhos como "São Paulo").
//! - Somente leitura: o original nunca é aberto para escrita.
//! - Cada `RawFile` é independente; vários podem rodar em paralelo em threads diferentes.
use std::ffi::CStr;
use std::os::raw::c_char;
use std::path::Path;
use std::ptr::NonNull;

use libraw_rs_vendor as sys;

// LibRaw usa ntohs/htonl do winsock no Windows.
#[cfg(windows)]
#[link(name = "ws2_32")]
unsafe extern "C" {}

use crate::error::{Error, Result};

/// Metadados lidos pelo LibRaw.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawInfo {
    pub make: String,
    pub model: String,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    /// Segundos (ex.: 0.0005 = 1/2000).
    pub shutter: Option<f32>,
    pub aperture: Option<f32>,
    pub focal_length: Option<f32>,
    /// Dimensões da imagem revelada, já considerando a orientação.
    pub width: u32,
    pub height: u32,
    /// Orientação do LibRaw: 0 normal, 3 180°, 5 90° anti-horário, 6 90° horário.
    pub flip: i32,
    pub embedded: Vec<EmbeddedInfo>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedInfo {
    pub index: usize,
    pub jpeg: bool,
    pub width: u32,
    pub height: u32,
    pub bytes: u32,
}

/// JPEG embutido no RAW (gerado pela câmera).
pub struct EmbeddedJpeg {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Imagem revelada: RGB intercalado, 16 bits por canal, sRGB.
pub struct Rgb16 {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u16>,
}

/// Qualidade do demosaico.
#[derive(Debug, Clone, Copy)]
pub enum Demosaic {
    /// Metade da resolução, sem interpolação (muito rápido; útil para prévias).
    HalfSize,
    /// AHD: padrão de qualidade do LibRaw.
    Ahd,
    /// DCB: mais lento, menos artefatos em bordas finas.
    Dcb,
}

pub struct RawFile {
    lr: NonNull<sys::libraw_data_t>,
    // O LibRaw lê deste buffer enquanto o arquivo estiver aberto; precisa viver junto.
    _buf: Vec<u8>,
}

// O handle do LibRaw não é compartilhado entre threads; mover de thread é seguro.
unsafe impl Send for RawFile {}

fn check(code: i32, what: &str) -> Result<()> {
    if code == 0 {
        return Ok(());
    }
    // SAFETY: libraw_strerror devolve uma string estática.
    let msg = unsafe { CStr::from_ptr(sys::libraw_strerror(code)) }
        .to_string_lossy()
        .into_owned();
    Err(Error::Other(format!("LibRaw ({what}): {msg}")))
}

fn cstr(s: &[c_char]) -> String {
    let bytes: Vec<u8> = s
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn positive(v: f32) -> Option<f32> {
    (v.is_finite() && v > 0.0).then_some(v)
}

impl RawFile {
    pub fn open(path: &Path) -> Result<Self> {
        let buf = std::fs::read(path).map_err(|e| Error::io(path, e))?;
        Self::from_bytes(buf)
    }

    pub fn from_bytes(buf: Vec<u8>) -> Result<Self> {
        // SAFETY: libraw_init devolve um ponteiro próprio ou nulo.
        let lr = NonNull::new(unsafe { sys::libraw_init(0) })
            .ok_or_else(|| Error::Other("LibRaw: falha ao iniciar".into()))?;
        let me = RawFile { lr, _buf: buf };
        // SAFETY: o buffer pertence a `me` e vive até o `libraw_close` no Drop.
        let code = unsafe {
            sys::libraw_open_buffer(me.lr.as_ptr(), me._buf.as_ptr().cast(), me._buf.len())
        };
        check(code, "abrir")?;
        Ok(me)
    }

    fn data(&self) -> &sys::libraw_data_t {
        // SAFETY: ponteiro válido enquanto `self` existir.
        unsafe { self.lr.as_ref() }
    }

    pub fn info(&self) -> RawInfo {
        let d = self.data();
        let (w, h) = (d.sizes.width as u32, d.sizes.height as u32);
        let rotated = matches!(d.sizes.flip, 5 | 6);
        let list = &d.thumbs_list;
        let n = (list.thumbcount.max(0) as usize).min(list.thumblist.len());
        let embedded = (0..n)
            .map(|i| {
                let t = &list.thumblist[i];
                EmbeddedInfo {
                    index: i,
                    jpeg: t.tformat
                        == sys::LibRaw_internal_thumbnail_formats_LIBRAW_INTERNAL_THUMBNAIL_JPEG,
                    width: t.twidth as u32,
                    height: t.theight as u32,
                    bytes: t.tlength,
                }
            })
            .collect();
        let lens = cstr(&d.lens.Lens);
        RawInfo {
            make: cstr(&d.idata.make),
            model: cstr(&d.idata.model),
            lens: (!lens.is_empty()).then_some(lens),
            iso: positive(d.other.iso_speed).map(|v| v.round() as u32),
            shutter: positive(d.other.shutter),
            aperture: positive(d.other.aperture),
            focal_length: positive(d.other.focal_len),
            width: if rotated { h } else { w },
            height: if rotated { w } else { h },
            flip: d.sizes.flip,
            embedded,
        }
    }

    /// Maior JPEG embutido cujo lado maior não passe de `max_side` (ou o maior de todos).
    /// Rápido: não decodifica o sensor.
    pub fn embedded_jpeg(&mut self, max_side: Option<u32>) -> Result<Option<EmbeddedJpeg>> {
        let info = self.info();
        let pick = info
            .embedded
            .iter()
            .filter(|t| t.jpeg && t.bytes > 0)
            .filter(|t| max_side.is_none_or(|m| t.width.max(t.height) <= m))
            .max_by_key(|t| t.width as u64 * t.height as u64)
            .or_else(|| {
                info.embedded
                    .iter()
                    .filter(|t| t.jpeg && t.bytes > 0)
                    .min_by_key(|t| t.width as u64 * t.height as u64)
            });
        let Some(t) = pick else { return Ok(None) };
        // SAFETY: índice validado contra thumbcount.
        check(
            unsafe { sys::libraw_unpack_thumb_ex(self.lr.as_ptr(), t.index as i32) },
            "miniatura",
        )?;
        let mut err = 0;
        // SAFETY: a imagem devolvida é liberada com libraw_dcraw_clear_mem.
        let img = unsafe { sys::libraw_dcraw_make_mem_thumb(self.lr.as_ptr(), &mut err) };
        check(err, "miniatura")?;
        let img =
            NonNull::new(img).ok_or_else(|| Error::Other("LibRaw: miniatura vazia".into()))?;
        let out = unsafe {
            let p = img.as_ref();
            let r = if p.type_ == sys::LibRaw_image_formats_LIBRAW_IMAGE_JPEG {
                let bytes =
                    std::slice::from_raw_parts(p.data.as_ptr(), p.data_size as usize).to_vec();
                Some(EmbeddedJpeg {
                    width: t.width,
                    height: t.height,
                    data: bytes,
                })
            } else {
                None
            };
            sys::libraw_dcraw_clear_mem(img.as_ptr());
            r
        };
        Ok(out)
    }

    /// Revelação completa pelo pipeline do LibRaw (balanço de branco da câmera, sRGB, 16 bits,
    /// sem brilho automático). Serve para validar a decodificação; o motor de revelação
    /// próprio (Fase 4) parte dos dados do sensor, não desta saída.
    pub fn develop(&mut self, demosaic: Demosaic) -> Result<Rgb16> {
        self.develop_with(demosaic, false)
    }

    /// Como [`develop`](Self::develop), mas com saída **linear** (sem curva gama do sRGB,
    /// sem recuperação de realces): ponto de partida do motor de revelação do PhotoFlow.
    /// Primárias sRGB, balanço de branco da câmera; 65535 = saturação do sensor.
    pub fn develop_linear(&mut self, demosaic: Demosaic) -> Result<Rgb16> {
        self.develop_with(demosaic, true)
    }

    fn develop_with(&mut self, demosaic: Demosaic, linear: bool) -> Result<Rgb16> {
        // SAFETY: parâmetros são campos simples da struct do LibRaw.
        unsafe {
            let p = &mut (*self.lr.as_ptr()).params;
            if linear {
                p.gamm[0] = 1.0;
                p.gamm[1] = 1.0;
                p.highlight = 0;
            }
            p.use_camera_wb = 1;
            p.use_camera_matrix = 1;
            p.output_color = 1; // sRGB
            p.output_bps = 16;
            p.no_auto_bright = 1;
            p.half_size = matches!(demosaic, Demosaic::HalfSize) as i32;
            p.user_qual = match demosaic {
                Demosaic::HalfSize => 0,
                Demosaic::Ahd => 3,
                Demosaic::Dcb => 4,
            };
        }
        check(
            unsafe { sys::libraw_unpack(self.lr.as_ptr()) },
            "descompactar",
        )?;
        check(
            unsafe { sys::libraw_dcraw_process(self.lr.as_ptr()) },
            "processar",
        )?;
        let mut err = 0;
        let img = unsafe { sys::libraw_dcraw_make_mem_image(self.lr.as_ptr(), &mut err) };
        check(err, "gerar imagem")?;
        let img = NonNull::new(img).ok_or_else(|| Error::Other("LibRaw: imagem vazia".into()))?;
        unsafe {
            let p = img.as_ref();
            let r = if p.type_ == sys::LibRaw_image_formats_LIBRAW_IMAGE_BITMAP
                && p.colors == 3
                && p.bits == 16
            {
                let n = p.width as usize * p.height as usize * 3;
                let src = std::slice::from_raw_parts(p.data.as_ptr().cast::<u16>(), n);
                Ok(Rgb16 {
                    width: p.width as u32,
                    height: p.height as u32,
                    data: src.to_vec(),
                })
            } else {
                Err(Error::Other(format!(
                    "LibRaw: formato inesperado ({} cores, {} bits)",
                    p.colors, p.bits
                )))
            };
            sys::libraw_dcraw_clear_mem(img.as_ptr());
            r
        }
    }
}

impl Drop for RawFile {
    fn drop(&mut self) {
        // SAFETY: fecha o handle criado em `from_bytes`, uma única vez.
        unsafe { sys::libraw_close(self.lr.as_ptr()) }
    }
}

/// Versão do LibRaw compilado no app.
pub fn libraw_version() -> String {
    // SAFETY: string estática do LibRaw.
    unsafe { CStr::from_ptr(sys::libraw_version()) }
        .to_string_lossy()
        .into_owned()
}
