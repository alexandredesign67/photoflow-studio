//! Manipulação segura de caminhos e escrita atômica sem sobrescrita.
//!
//! Regras:
//! - Originais são abertos somente para leitura.
//! - Toda gravação vai para um arquivo temporário no diretório de destino,
//!   é sincronizada em disco, verificada e só então renomeada.
//! - O renome nunca sobrescreve (`persist_noclobber`); em caso de conflito
//!   é gerado um nome alternativo.

use crate::{Error, Result};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Caminho absoluto, normalizado e existente de um diretório.
pub fn canonical_dir(p: &Path) -> Result<PathBuf> {
    let c = dunce_canonicalize(p)?;
    if !c.is_dir() {
        return Err(Error::InvalidPath(format!(
            "{} não é uma pasta",
            p.display()
        )));
    }
    Ok(c)
}

/// `canonicalize` sem o prefixo `\\?\` no Windows quando não é necessário,
/// para que os caminhos exibidos e gravados no catálogo sejam legíveis.
pub fn dunce_canonicalize(p: &Path) -> Result<PathBuf> {
    let c = std::fs::canonicalize(p).map_err(|e| Error::io(p, e))?;
    #[cfg(windows)]
    {
        let s = c.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            if !rest.starts_with("UNC\\") && rest.len() < 250 {
                return Ok(PathBuf::from(rest));
            }
        }
    }
    Ok(c)
}

/// Garante que `candidate` (já existente) está dentro de `root` após resolver links.
pub fn ensure_within(root: &Path, candidate: &Path) -> Result<PathBuf> {
    let root = dunce_canonicalize(root)?;
    let c = dunce_canonicalize(candidate)?;
    if !c.starts_with(&root) {
        return Err(Error::InvalidPath(format!(
            "{} está fora de {}",
            c.display(),
            root.display()
        )));
    }
    Ok(c)
}

/// Verdadeiro se `a` e `b` são a mesma pasta ou uma contém a outra.
pub fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Nome de arquivo válido em Windows e macOS (sem separadores nem caracteres proibidos).
pub fn sanitize_file_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    if out.is_empty() || WINDOWS_RESERVED.contains(&stem.as_str()) {
        out.insert(0, '_');
    }
    if out.len() > 200 {
        let ext = Path::new(&out)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let keep = 200usize.saturating_sub(ext.len());
        let mut cut = keep;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out = format!("{}{}", &out[..cut], ext);
    }
    out
}

/// Rejeita caminhos relativos com `..`, raiz ou prefixo (para nomes vindos do usuário).
pub fn safe_relative(rel: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(c) => out.push(sanitize_file_name(&c.to_string_lossy())),
            Component::CurDir => {}
            _ => {
                return Err(Error::InvalidPath(format!(
                    "caminho relativo inválido: {}",
                    rel.display()
                )));
            }
        }
    }
    Ok(out)
}

/// Hash BLAKE3 do conteúdo, em streaming (não carrega o arquivo inteiro na memória).
pub fn hash_file(path: &Path) -> Result<String> {
    let f = File::open(path).map_err(|e| Error::io(path, e))?;
    let mut reader = BufReader::with_capacity(1 << 20, f);
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Copia `src` para `dest_dir/file_name` de forma atômica e verificada.
///
/// 1. lê o original (somente leitura) calculando o hash;
/// 2. grava em arquivo temporário no mesmo diretório e faz `fsync`;
/// 3. relê a cópia e compara o hash;
/// 4. renomeia sem sobrescrever; se o nome existir, usa "nome (2).ext", "nome (3).ext"…
///
/// Retorna o caminho final e o hash do conteúdo.
pub fn atomic_copy_verified(
    src: &Path,
    dest_dir: &Path,
    file_name: &str,
) -> Result<(PathBuf, String)> {
    std::fs::create_dir_all(dest_dir).map_err(|e| Error::io(dest_dir, e))?;
    let src_file = File::open(src).map_err(|e| Error::io(src, e))?;
    let src_meta = src_file.metadata().map_err(|e| Error::io(src, e))?;
    let mut reader = BufReader::with_capacity(1 << 20, src_file);

    let mut tmp = tempfile::Builder::new()
        .prefix(".pf-import-")
        .suffix(".part")
        .tempfile_in(dest_dir)
        .map_err(|e| Error::io(dest_dir, e))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).map_err(|e| Error::io(src, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        tmp.write_all(&buf[..n])
            .map_err(|e| Error::io(tmp.path(), e))?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| Error::io(tmp.path(), e))?;
    let src_hash = hasher.finalize().to_hex().to_string();

    let copy_hash = hash_file(tmp.path())?;
    if copy_hash != src_hash {
        return Err(Error::Integrity(format!(
            "a cópia de {} não confere com o original",
            src.display()
        )));
    }
    if let Ok(modified) = src_meta.modified() {
        let _ = tmp.as_file().set_modified(modified);
    }

    let clean = sanitize_file_name(file_name);
    let stem = Path::new(&clean)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "foto".into());
    let ext = Path::new(&clean)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    let mut attempt = 1u32;
    loop {
        let name = if attempt == 1 {
            format!("{stem}{ext}")
        } else {
            format!("{stem} ({attempt}){ext}")
        };
        let target = dest_dir.join(&name);
        match tmp.persist_noclobber(&target) {
            Ok(_) => {
                sync_dir(dest_dir);
                return Ok((target, src_hash));
            }
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists && attempt < 10_000 => {
                tmp = e.file;
                attempt += 1;
            }
            Err(e) => return Err(Error::io(target, e.error)),
        }
    }
}

/// Persiste a entrada de diretório após um rename (POSIX). No Windows não se aplica.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_names_for_both_platforms() {
        assert_eq!(sanitize_file_name("a/b:c?.jpg"), "a_b_c_.jpg");
        assert_eq!(sanitize_file_name("CON.jpg"), "_CON.jpg");
        assert_eq!(sanitize_file_name("foto. "), "foto");
        assert!(safe_relative(Path::new("../x")).is_err());
        assert_eq!(
            safe_relative(Path::new("2026/evento")).unwrap(),
            PathBuf::from("2026/evento")
        );
    }

    #[test]
    fn atomic_copy_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.jpg");
        std::fs::write(&src, b"conteudo-original").unwrap();
        let dest = dir.path().join("dest");
        let (a, ha) = atomic_copy_verified(&src, &dest, "IMG_0001.jpg").unwrap();
        let (b, hb) = atomic_copy_verified(&src, &dest, "IMG_0001.jpg").unwrap();
        assert_eq!(a.file_name().unwrap(), "IMG_0001.jpg");
        assert_eq!(b.file_name().unwrap(), "IMG_0001 (2).jpg");
        assert_eq!(ha, hb);
        assert_eq!(std::fs::read(&src).unwrap(), b"conteudo-original");
        // nenhum temporário sobrando
        let leftovers: Vec<_> = std::fs::read_dir(&dest)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn rejects_escape_from_root() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        assert!(ensure_within(&inner, dir.path()).is_err());
        assert!(ensure_within(dir.path(), &inner).is_ok());
    }
}
