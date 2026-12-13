//! PDFs firmados que el usuario ya ha decidido editar: no se vuelve a avisar
//! con ellos. Una ruta por línea en `signed-ok.txt`, junto a `settings.txt`
//! (o `cota-signed-ok.txt` en modo portable).

use std::path::{Path, PathBuf};

fn list_path() -> Option<PathBuf> {
    let settings = visor_core::i18n::settings_path()?;
    let name = if settings.file_name().and_then(|s| s.to_str()) == Some("cota-settings.txt") {
        "cota-signed-ok.txt"
    } else {
        "signed-ok.txt"
    };
    Some(settings.with_file_name(name))
}

/// Forma única de escribir una ruta (absoluta; en Windows sin mayúsculas).
fn key(path: &Path) -> String {
    let p = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = p.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.to_string()
    }
}

/// Ya se dijo que sí a editar este PDF firmado.
pub fn trusted(path: &Path) -> bool {
    let Some(list) = list_path() else { return false };
    let Ok(txt) = std::fs::read_to_string(list) else { return false };
    let k = key(path);
    txt.lines().any(|l| l.trim() == k)
}

/// No volver a avisar con este PDF.
pub fn trust(path: &Path) {
    if trusted(path) {
        return;
    }
    let Some(list) = list_path() else { return };
    let mut txt = std::fs::read_to_string(&list).unwrap_or_default();
    if !txt.is_empty() && !txt.ends_with('\n') {
        txt.push('\n');
    }
    txt.push_str(&key(path));
    txt.push('\n');
    if let Some(dir) = list.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(list, txt);
}
