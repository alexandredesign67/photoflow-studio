//! Importar e exportar presets.
//!
//! - **Lightroom / Camera Raw** (`.xmp`, processo 2012 em diante) e **Lightroom antigo**
//!   (`.lrtemplate`): os ajustes que o PhotoFlow tem são convertidos para os controles
//!   equivalentes. O motor é outro, então o resultado é **parecido, não idêntico**. O que
//!   o PhotoFlow não tem (textura, claridade, desembaçar, vinheta, granulação, perfis,
//!   lente, máscaras, recorte…) é listado em `ignored`, nunca descartado em silêncio.
//! - **PhotoFlow** (`.pfpreset`): JSON com os ajustes exatos, para levar presets de um
//!   computador para outro.
use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::develop::DevelopParams;
use crate::error::{Error, Result};

/// Um preset lido de arquivo, ainda não gravado no catálogo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedPreset {
    pub name: String,
    pub group: String,
    pub params: DevelopParams,
    /// Ajustes do arquivo que o PhotoFlow não tem (em português, para mostrar).
    pub ignored: Vec<String>,
    /// "Lightroom" ou "PhotoFlow".
    pub source: String,
}

/// Tamanho máximo de um arquivo de preset (presets reais têm poucos KB).
const MAX_BYTES: u64 = 4 << 20;

/// Lê um arquivo de preset (pelo conteúdo, não só pela extensão).
pub fn read_preset_file(path: &Path) -> Result<ImportedPreset> {
    let len = std::fs::metadata(path)
        .map_err(|e| Error::io(path, e))?
        .len();
    if len > MAX_BYTES {
        return Err(Error::Other(
            "arquivo grande demais para ser um preset".into(),
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Preset".into());
    let t = text.trim_start();
    if t.starts_with('{') {
        parse_photoflow(text)
    } else if t.starts_with('<') {
        parse_lightroom_xmp(text, &stem)
    } else if t.starts_with("s") || t.contains("settings") {
        parse_lrtemplate(text, &stem)
    } else {
        Err(Error::Other("formato de preset não reconhecido".into()))
    }
}

// ---------------------------------------------------------------- PhotoFlow

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PfPresetFile {
    photoflow_preset: u32,
    name: String,
    #[serde(default)]
    group: String,
    params: serde_json::Value,
}

/// Conteúdo de um arquivo `.pfpreset`.
pub fn photoflow_preset_json(name: &str, group: &str, params: &DevelopParams) -> String {
    let f = PfPresetFile {
        photoflow_preset: 1,
        name: name.into(),
        group: group.into(),
        params: serde_json::from_str(&params.to_json()).unwrap_or_default(),
    };
    serde_json::to_string_pretty(&f).unwrap_or_default()
}

pub fn parse_photoflow(text: &str) -> Result<ImportedPreset> {
    let f: PfPresetFile = serde_json::from_str(text)
        .map_err(|e| Error::Other(format!("preset do PhotoFlow inválido: {e}")))?;
    if f.photoflow_preset != 1 {
        return Err(Error::Other(
            "preset de uma versão mais nova do PhotoFlow".into(),
        ));
    }
    let params = DevelopParams::from_json(&f.params.to_string())?;
    Ok(ImportedPreset {
        name: f.name,
        group: f.group,
        params,
        ignored: Vec::new(),
        source: "PhotoFlow".into(),
    })
}

// ---------------------------------------------------------------- Lightroom: leitura

#[derive(Debug, Clone)]
enum V {
    Text(String),
    List(Vec<String>),
}

type Settings = HashMap<String, V>;

const CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

pub fn parse_lightroom_xmp(text: &str, fallback_name: &str) -> Result<ImportedPreset> {
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            ..Default::default()
        },
    )
    .map_err(|e| Error::Other(format!("XMP inválido: {e}")))?;
    let mut s = Settings::new();
    let mut found = false;
    for node in doc.descendants().filter(|n| n.is_element()) {
        // Atributos crs:Xxx="valor".
        for a in node.attributes() {
            if a.namespace() == Some(CRS) {
                s.insert(a.name().to_string(), V::Text(a.value().to_string()));
                found = true;
            }
        }
        // Elementos crs:Xxx com texto, rdf:Seq (listas) ou rdf:Alt (nome traduzido).
        if node.tag_name().namespace() == Some(CRS) {
            found = true;
            let key = node.tag_name().name().to_string();
            let lis: Vec<roxmltree::Node> = node
                .descendants()
                .filter(|n| n.tag_name().namespace() == Some(RDF) && n.tag_name().name() == "li")
                .collect();
            let is_seq = node
                .children()
                .any(|c| c.tag_name().namespace() == Some(RDF) && c.tag_name().name() == "Seq");
            let is_alt = node
                .children()
                .any(|c| c.tag_name().namespace() == Some(RDF) && c.tag_name().name() == "Alt");
            if is_alt {
                let pick = lis
                    .iter()
                    .find(|l| {
                        l.attributes()
                            .any(|a| a.name() == "lang" && a.value() == "x-default")
                    })
                    .or(lis.first());
                if let Some(t) = pick.and_then(|l| l.text()) {
                    s.insert(key, V::Text(t.trim().to_string()));
                }
            } else if is_seq || !lis.is_empty() {
                // Listas de máscaras etc. contam como "presente" mesmo sem texto.
                let items: Vec<String> = lis
                    .iter()
                    .map(|l| l.text().unwrap_or("").trim().to_string())
                    .collect();
                s.insert(key, V::List(items));
            } else if let Some(t) = node.text().filter(|t| !t.trim().is_empty()) {
                s.insert(key, V::Text(t.trim().to_string()));
            } else if node.has_children() {
                s.insert(key, V::List(vec!["…".into()]));
            }
        }
    }
    if !found {
        return Err(Error::Other(
            "este XMP não tem ajustes do Lightroom/Camera Raw (não é um preset?)".into(),
        ));
    }
    Ok(from_adobe(&s, fallback_name))
}

// .lrtemplate é uma tabela Lua: s = { title = "...", value = { settings = { ... } } }
#[derive(Debug, Clone)]
enum Lua {
    Str(String),
    Num(f64),
    Bool(bool),
    Table(Vec<(Option<String>, Lua)>),
}

struct LuaParser<'a> {
    s: &'a [u8],
    i: usize,
    depth: usize,
}

impl LuaParser<'_> {
    fn ws(&mut self) {
        loop {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.s[self.i..].starts_with(b"--") {
                while self.i < self.s.len() && self.s[self.i] != b'\n' {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }
    fn err<T>(&self, m: &str) -> Result<T> {
        Err(Error::Other(format!(
            "lrtemplate inválido ({m}, posição {})",
            self.i
        )))
    }
    fn ident(&mut self) -> Option<String> {
        let st = self.i;
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_')
        {
            self.i += 1;
        }
        (self.i > st).then(|| String::from_utf8_lossy(&self.s[st..self.i]).to_string())
    }
    fn string(&mut self) -> Result<String> {
        // "..." ou '...' com escapes, ou [[...]] / [=[...]=].
        if self.s[self.i] == b'[' {
            let mut eq = 0;
            let mut j = self.i + 1;
            while j < self.s.len() && self.s[j] == b'=' {
                eq += 1;
                j += 1;
            }
            if j >= self.s.len() || self.s[j] != b'[' {
                return self.err("string");
            }
            let close = format!("]{}]", "=".repeat(eq));
            let body = &self.s[j + 1..];
            let Some(end) = body
                .windows(close.len())
                .position(|w| w == close.as_bytes())
            else {
                return self.err("string sem fim");
            };
            self.i = j + 1 + end + close.len();
            return Ok(String::from_utf8_lossy(&body[..end]).to_string());
        }
        let q = self.s[self.i];
        self.i += 1;
        let mut out = Vec::new();
        while self.i < self.s.len() && self.s[self.i] != q {
            let c = self.s[self.i];
            if c == b'\\' && self.i + 1 < self.s.len() {
                self.i += 1;
                out.push(match self.s[self.i] {
                    b'n' => b'\n',
                    b't' => b'\t',
                    o => o,
                });
            } else {
                out.push(c);
            }
            self.i += 1;
        }
        if self.i >= self.s.len() {
            return self.err("string sem fim");
        }
        self.i += 1;
        Ok(String::from_utf8_lossy(&out).to_string())
    }
    fn value(&mut self) -> Result<Lua> {
        self.ws();
        if self.i >= self.s.len() {
            return self.err("fim inesperado");
        }
        match self.s[self.i] {
            b'{' => {
                self.depth += 1;
                if self.depth > 64 {
                    return self.err("aninhamento demais");
                }
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.i >= self.s.len() {
                        return self.err("tabela sem fim");
                    }
                    if self.s[self.i] == b'}' {
                        self.i += 1;
                        break;
                    }
                    // chave = valor | ["chave"] = valor | valor
                    let save = self.i;
                    let mut key = None;
                    if self.s[self.i] == b'['
                        && self
                            .s
                            .get(self.i + 1)
                            .is_some_and(|c| *c == b'"' || *c == b'\'')
                    {
                        self.i += 1;
                        let k = self.string()?;
                        self.ws();
                        if self.s.get(self.i) != Some(&b']') {
                            return self.err("chave");
                        }
                        self.i += 1;
                        self.ws();
                        if self.s.get(self.i) == Some(&b'=') {
                            self.i += 1;
                            key = Some(k);
                        } else {
                            return self.err("=");
                        }
                    } else if let Some(id) = self.ident() {
                        self.ws();
                        if self.s.get(self.i) == Some(&b'=')
                            && self.s.get(self.i + 1) != Some(&b'=')
                        {
                            self.i += 1;
                            key = Some(id);
                        } else {
                            self.i = save;
                        }
                    }
                    let v = self.value()?;
                    items.push((key, v));
                    self.ws();
                    if matches!(self.s.get(self.i), Some(b',') | Some(b';')) {
                        self.i += 1;
                    }
                }
                self.depth -= 1;
                Ok(Lua::Table(items))
            }
            b'"' | b'\'' | b'[' => Ok(Lua::Str(self.string()?)),
            c if c == b'-' || c == b'+' || c == b'.' || c.is_ascii_digit() => {
                let st = self.i;
                self.i += 1;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_alphanumeric()
                        || matches!(self.s[self.i], b'.' | b'-' | b'+'))
                {
                    self.i += 1;
                }
                let t = String::from_utf8_lossy(&self.s[st..self.i]).to_string();
                t.parse::<f64>()
                    .map(Lua::Num)
                    .or_else(|_| self.err("número"))
            }
            _ => match self.ident().as_deref() {
                Some("true") => Ok(Lua::Bool(true)),
                Some("false") => Ok(Lua::Bool(false)),
                Some("nil") => Ok(Lua::Str(String::new())),
                _ => self.err("valor"),
            },
        }
    }
}

fn lua_get<'a>(t: &'a Lua, key: &str) -> Option<&'a Lua> {
    match t {
        Lua::Table(items) => items
            .iter()
            .find(|(k, _)| k.as_deref() == Some(key))
            .map(|(_, v)| v),
        _ => None,
    }
}

fn lua_text(v: &Lua) -> String {
    match v {
        Lua::Str(s) => s.clone(),
        Lua::Num(n) => n.to_string(),
        Lua::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        Lua::Table(_) => String::new(),
    }
}

pub fn parse_lrtemplate(text: &str, fallback_name: &str) -> Result<ImportedPreset> {
    let start = text
        .find('{')
        .ok_or_else(|| Error::Other("lrtemplate sem tabela".into()))?;
    let mut p = LuaParser {
        s: text.as_bytes(),
        i: start,
        depth: 0,
    };
    let root = p.value()?;
    let settings = lua_get(&root, "value")
        .and_then(|v| lua_get(v, "settings"))
        .or_else(|| lua_get(&root, "settings"))
        .ok_or_else(|| Error::Other("lrtemplate sem ajustes de revelação".into()))?;
    let mut s = Settings::new();
    if let Lua::Table(items) = settings {
        for (k, v) in items {
            let Some(k) = k else { continue };
            let val = match v {
                Lua::Table(list) => {
                    // Curvas vêm como lista plana: x0, y0, x1, y1…
                    let nums: Vec<String> = list.iter().map(|(_, v)| lua_text(v)).collect();
                    if k.starts_with("ToneCurve") {
                        V::List(nums.chunks(2).map(|c| c.join(", ")).collect())
                    } else {
                        V::List(nums)
                    }
                }
                other => V::Text(lua_text(other)),
            };
            s.insert(k.clone(), val);
        }
    }
    let title = lua_get(&root, "title")
        .map(lua_text)
        .filter(|t| !t.is_empty());
    if let Some(t) = title {
        s.entry("Name".into()).or_insert(V::Text(t));
    }
    Ok(from_adobe(&s, fallback_name))
}

// ---------------------------------------------------------------- Lightroom: conversão

fn num(s: &Settings, k: &str) -> Option<f32> {
    match s.get(k)? {
        V::Text(t) => t
            .trim()
            .trim_start_matches('+')
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite()),
        V::List(_) => None,
    }
}

fn text<'a>(s: &'a Settings, k: &str) -> Option<&'a str> {
    match s.get(k)? {
        V::Text(t) => Some(t.as_str()),
        V::List(_) => None,
    }
}

fn truthy(s: &Settings, k: &str) -> bool {
    text(s, k).is_some_and(|t| matches!(t.to_ascii_lowercase().as_str(), "true" | "1"))
}

fn curve(s: &Settings, k: &str) -> Vec<[f32; 2]> {
    let Some(V::List(items)) = s.get(k) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|it| {
            let mut p = it.split(',').map(|v| v.trim().parse::<f32>().ok());
            match (p.next().flatten(), p.next().flatten()) {
                (Some(x), Some(y)) => Some([x / 255.0, y / 255.0]),
                _ => None,
            }
        })
        .collect()
}

const BANDS: [&str; 8] = [
    "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
];

fn from_adobe(s: &Settings, fallback_name: &str) -> ImportedPreset {
    let mut p = DevelopParams::default();
    let mut ignored: Vec<String> = Vec::new();
    let mut note = |m: &str| {
        if !ignored.iter().any(|x| x == m) {
            ignored.push(m.to_string());
        }
    };
    let set = |dst: &mut f32, key: &str| {
        if let Some(v) = num(s, key) {
            *dst = v;
        }
    };

    // Processo antigo (2003/2010): só exposição tem equivalente direto.
    let pv2012 = s.contains_key("Exposure2012")
        || s.contains_key("Contrast2012")
        || s.contains_key("Highlights2012")
        || text(s, "ProcessVersion").is_some_and(|v| {
            v.split('.')
                .next()
                .and_then(|m| m.parse::<u32>().ok())
                .is_some_and(|m| m >= 6)
        });
    if pv2012 {
        set(&mut p.exposure, "Exposure2012");
        set(&mut p.contrast, "Contrast2012");
        set(&mut p.highlights, "Highlights2012");
        set(&mut p.shadows, "Shadows2012");
        set(&mut p.whites, "Whites2012");
        set(&mut p.blacks, "Blacks2012");
    } else {
        set(&mut p.exposure, "Exposure");
        if [
            "Contrast",
            "Brightness",
            "FillLight",
            "HighlightRecovery",
            "Shadows",
        ]
        .iter()
        .any(|k| num(s, k).is_some())
        {
            note("Controles de tom do processo antigo (Lightroom 3 ou anterior)");
        }
    }
    set(&mut p.vibrance, "Vibrance");
    set(&mut p.saturation, "Saturation");

    // Balanço de branco: o incremental (JPEG) é relativo, como no PhotoFlow.
    set(&mut p.temp, "IncrementalTemperature");
    set(&mut p.tint, "IncrementalTint");
    if num(s, "Temperature").is_some() && num(s, "IncrementalTemperature").is_none() {
        note("Balanço de branco em Kelvin (só existe no RAW do Lightroom)");
    }

    // Curva de pontos.
    p.curve.rgb = curve(s, "ToneCurvePV2012");
    p.curve.r = curve(s, "ToneCurvePV2012Red");
    p.curve.g = curve(s, "ToneCurvePV2012Green");
    p.curve.b = curve(s, "ToneCurvePV2012Blue");
    if !pv2012 && p.curve.rgb.is_empty() {
        p.curve.rgb = curve(s, "ToneCurve");
    }
    if [
        "ParametricShadows",
        "ParametricDarks",
        "ParametricLights",
        "ParametricHighlights",
    ]
    .iter()
    .any(|k| num(s, k).is_some_and(|v| v != 0.0))
    {
        note("Curva paramétrica (regiões)");
    }

    // HSL.
    for (i, b) in BANDS.iter().enumerate() {
        set(&mut p.hsl.hue[i], &format!("HueAdjustment{b}"));
        set(&mut p.hsl.sat[i], &format!("SaturationAdjustment{b}"));
        set(&mut p.hsl.lum[i], &format!("LuminanceAdjustment{b}"));
    }
    if truthy(s, "ConvertToGrayscale") {
        p.saturation = -100.0;
        p.vibrance = 0.0;
        note("Preto e branco convertido como saturação −100 (o misturador P&B não foi importado)");
    }

    // Correção de cores (e a divisão de tons antiga, que usa as mesmas chaves).
    let g = &mut p.grading;
    set(&mut g.shadows.hue, "SplitToningShadowHue");
    set(&mut g.shadows.sat, "SplitToningShadowSaturation");
    set(&mut g.highlights.hue, "SplitToningHighlightHue");
    set(&mut g.highlights.sat, "SplitToningHighlightSaturation");
    set(&mut g.balance, "SplitToningBalance");
    set(&mut g.midtones.hue, "ColorGradeMidtoneHue");
    set(&mut g.midtones.sat, "ColorGradeMidtoneSat");
    set(&mut g.global.hue, "ColorGradeGlobalHue");
    set(&mut g.global.sat, "ColorGradeGlobalSat");
    set(&mut g.shadows.lum, "ColorGradeShadowLum");
    set(&mut g.midtones.lum, "ColorGradeMidtoneLum");
    set(&mut g.highlights.lum, "ColorGradeHighlightLum");
    set(&mut g.global.lum, "ColorGradeGlobalLum");
    set(&mut g.blending, "ColorGradeBlending");

    // Detalhe.
    set(&mut p.sharpening.amount, "Sharpness");
    set(&mut p.sharpening.radius, "SharpenRadius");
    set(&mut p.sharpening.detail, "SharpenDetail");
    set(&mut p.sharpening.masking, "SharpenEdgeMasking");
    set(&mut p.noise.luminance, "LuminanceSmoothing");
    set(&mut p.noise.lum_detail, "LuminanceNoiseReductionDetail");
    set(&mut p.noise.lum_contrast, "LuminanceNoiseReductionContrast");
    set(&mut p.noise.color, "ColorNoiseReduction");
    set(&mut p.noise.color_detail, "ColorNoiseReductionDetail");
    set(
        &mut p.noise.color_smoothness,
        "ColorNoiseReductionSmoothness",
    );

    // O que o PhotoFlow ainda não tem: só avisa se o preset mexe de fato.
    let nonzero = |k: &str| num(s, k).is_some_and(|v| v != 0.0);
    for (k, label) in [
        ("Clarity2012", "Claridade"),
        ("Texture", "Textura"),
        ("Dehaze", "Desembaçar"),
        ("PostCropVignetteAmount", "Vinheta"),
        ("VignetteAmount", "Vinheta da lente"),
        ("GrainAmount", "Granulação"),
        ("DefringePurpleAmount", "Remover franjas"),
        ("DefringeGreenAmount", "Remover franjas"),
        ("ShadowTint", "Calibração de cor"),
        ("RedHue", "Calibração de cor"),
        ("RedSaturation", "Calibração de cor"),
        ("GreenHue", "Calibração de cor"),
        ("GreenSaturation", "Calibração de cor"),
        ("BlueHue", "Calibração de cor"),
        ("BlueSaturation", "Calibração de cor"),
        ("PerspectiveVertical", "Transformar/perspectiva"),
        ("PerspectiveHorizontal", "Transformar/perspectiva"),
        ("PerspectiveRotate", "Transformar/perspectiva"),
        ("CropAngle", "Endireitar"),
    ] {
        if nonzero(k) {
            note(label);
        }
    }
    if truthy(s, "LensProfileEnable") {
        note("Correção de perfil de lente");
    }
    if truthy(s, "AutoLateralCA") {
        note("Remover aberração cromática");
    }
    if truthy(s, "HasCrop") {
        note("Recorte");
    }
    if s.contains_key("Look") || text(s, "LookName").is_some_and(|v| !v.is_empty()) {
        note("Perfil criativo (Look)");
    }
    if let Some(cp) = text(s, "CameraProfile").filter(|c| !c.is_empty() && *c != "Embedded") {
        note(&format!("Perfil de câmera \"{cp}\""));
    }
    for k in [
        "MaskGroupBasedCorrections",
        "GradientBasedCorrections",
        "CircularGradientBasedCorrections",
        "PaintBasedCorrections",
        "RetouchAreas",
    ] {
        if matches!(s.get(k), Some(V::List(l)) if !l.is_empty()) {
            note("Máscaras e ajustes locais");
        }
    }

    let name = text(s, "Name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(fallback_name)
        .chars()
        .take(100)
        .collect();
    let group = text(s, "Group")
        .map(|g| g.trim().chars().take(100).collect())
        .unwrap_or_default();
    ImportedPreset {
        name,
        group,
        params: p.sanitized(),
        ignored,
        source: "Lightroom".into(),
    }
}

// ---------------------------------------------------------------- catálogo

/// Resultado da importação de um arquivo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetImportResult {
    pub file: String,
    pub ok: bool,
    pub name: String,
    pub group: String,
    pub source: String,
    pub ignored: Vec<String>,
    pub error: Option<String>,
}

/// Importa arquivos de preset para o catálogo. Um arquivo com erro não impede os outros.
/// Nome repetido no mesmo grupo ganha " (2)", " (3)"… para nada ser sobrescrito.
pub fn import_into_catalog(
    catalog: &crate::Catalog,
    paths: &[std::path::PathBuf],
) -> Result<Vec<PresetImportResult>> {
    let mut taken: std::collections::HashSet<(String, String)> = catalog
        .list_presets()?
        .into_iter()
        .map(|p| (p.group_name.to_lowercase(), p.name.to_lowercase()))
        .collect();
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let file = path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let r = read_preset_file(path).and_then(|p| {
            let base: String = p.name.trim().chars().take(90).collect();
            let base = if base.is_empty() {
                "Preset".to_string()
            } else {
                base
            };
            let gkey = p.group.trim().to_lowercase();
            let mut name = base.clone();
            let mut n = 2;
            while taken.contains(&(gkey.clone(), name.to_lowercase())) {
                name = format!("{base} ({n})");
                n += 1;
            }
            let row = catalog.create_preset(&name, &p.group, &p.params)?;
            taken.insert((gkey, name.to_lowercase()));
            Ok((row, p))
        });
        out.push(match r {
            Ok((row, p)) => PresetImportResult {
                file,
                ok: true,
                name: row.name,
                group: row.group_name,
                source: p.source,
                ignored: p.ignored,
                error: None,
            },
            Err(e) => PresetImportResult {
                file,
                ok: false,
                name: String::new(),
                group: String::new(),
                source: String::new(),
                ignored: Vec::new(),
                error: Some(e.to_string()),
            },
        });
    }
    Ok(out)
}

/// Grava um preset do catálogo como `.pfpreset` (escrita atômica: arquivo temporário na
/// mesma pasta e troca de nome no fim; o destino foi confirmado pela janela de salvar).
pub fn export_from_catalog(catalog: &crate::Catalog, id: &str, dest: &Path) -> Result<()> {
    let p = catalog.preset(id)?;
    let json = photoflow_preset_json(&p.name, &p.group_name, &p.params);
    let dir = dest
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = tempfile::Builder::new()
        .prefix(".pf-preset-")
        .suffix(".part")
        .tempfile_in(dir)
        .map_err(|e| Error::io(dir, e))?;
    std::io::Write::write_all(&mut tmp.as_file(), json.as_bytes())
        .map_err(|e| Error::io(tmp.path(), e))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| Error::io(tmp.path(), e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o644))
            .map_err(|e| Error::io(tmp.path(), e))?;
    }
    tmp.persist(dest)
        .map_err(|e| Error::Other(format!("{}: {}", dest.display(), e.error)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   crs:PresetType="Normal"
   crs:Version="15.0"
   crs:ProcessVersion="11.0"
   crs:Exposure2012="+0.50"
   crs:Contrast2012="+20"
   crs:Highlights2012="-40"
   crs:Shadows2012="+35"
   crs:Vibrance="+15"
   crs:Clarity2012="+10"
   crs:Texture="0"
   crs:HueAdjustmentOrange="-5"
   crs:SaturationAdjustmentBlue="-30"
   crs:SplitToningShadowHue="220"
   crs:SplitToningShadowSaturation="15"
   crs:ColorGradeBlending="60"
   crs:Sharpness="40"
   crs:LuminanceSmoothing="20"
   crs:IncrementalTemperature="+8"
   crs:HasSettings="True">
   <crs:Name>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">Futebol Noturno</rdf:li>
    </rdf:Alt>
   </crs:Name>
   <crs:Group>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">Esportes</rdf:li>
    </rdf:Alt>
   </crs:Group>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>64, 52</rdf:li>
     <rdf:li>192, 204</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn lightroom_xmp_is_converted() {
        let p = parse_lightroom_xmp(XMP, "arquivo").unwrap();
        assert_eq!(p.name, "Futebol Noturno");
        assert_eq!(p.group, "Esportes");
        let d = &p.params;
        assert_eq!(
            (d.exposure, d.contrast, d.highlights, d.shadows),
            (0.5, 20.0, -40.0, 35.0)
        );
        assert_eq!(d.vibrance, 15.0);
        assert_eq!(d.temp, 8.0);
        assert_eq!(d.hsl.hue[1], -5.0);
        assert_eq!(d.hsl.sat[5], -30.0);
        assert_eq!(
            (d.grading.shadows.hue, d.grading.shadows.sat),
            (220.0, 15.0)
        );
        assert_eq!(d.grading.blending, 60.0);
        assert_eq!(d.sharpening.amount, 40.0);
        assert_eq!(d.noise.luminance, 20.0);
        assert_eq!(d.curve.rgb.len(), 4);
        assert!((d.curve.rgb[1][1] - 52.0 / 255.0).abs() < 1e-4);
        assert_eq!(
            p.ignored,
            vec!["Claridade".to_string()],
            "textura 0 não é aviso"
        );
    }

    #[test]
    fn lrtemplate_is_converted() {
        let t = r#"s = {
	id = "6A0B",
	internalName = "Quente",
	title = "Quente suave",
	type = "Develop",
	value = {
		settings = {
			Exposure2012 = -0.3,
			ProcessVersion = "10.0",
			Saturation = 10,
			Dehaze = 12,
			ToneCurvePV2012 = { 0, 10, 128, 140, 255, 250, },
			HasCrop = false,
		},
		uuid = "6A0B",
	},
	version = 0,
}
"#;
        let p = parse_lrtemplate(t, "arquivo").unwrap();
        assert_eq!(p.name, "Quente suave");
        assert_eq!(p.params.exposure, -0.3);
        assert_eq!(p.params.saturation, 10.0);
        assert_eq!(p.params.curve.rgb.len(), 3);
        assert_eq!(p.ignored, vec!["Desembaçar".to_string()]);
    }

    #[test]
    fn photoflow_roundtrip() {
        let mut params = DevelopParams {
            exposure: 0.7,
            ..Default::default()
        };
        params.hsl.sat[0] = 25.0;
        let json = photoflow_preset_json("Meu", "Grupo", &params);
        let back = parse_photoflow(&json).unwrap();
        assert_eq!((back.name.as_str(), back.group.as_str()), ("Meu", "Grupo"));
        assert_eq!(back.params, params.sanitized());
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(parse_lightroom_xmp("<a><b/></a>", "x").is_err());
        assert!(parse_lightroom_xmp("não é xml", "x").is_err());
        assert!(parse_lrtemplate("s = { title = ", "x").is_err());
        assert!(parse_photoflow("{\"x\":1}").is_err());
    }
}
