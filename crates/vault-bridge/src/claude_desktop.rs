//! Conecta el servidor MCP de la bóveda con la app de escritorio de Claude.
//!
//! La app de Claude lee sus servidores MCP locales de `claude_desktop_config.json`.
//! Aquí se añade (o actualiza) solo la entrada `roblox-vault`; el resto del archivo
//! (otros servidores, preferencias) se conserva tal cual.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const SERVER_NAME: &str = "roblox-vault";
const CONFIG_FILE: &str = "claude_desktop_config.json";
const BACKUP_SUFFIX: &str = ".bak-roblox-vault";

/// Devuelve el contenido nuevo del archivo con la entrada `roblox-vault` puesta.
/// `existing` = contenido actual (None o vacío si no existe). Si el archivo actual
/// no es JSON válido o no es un objeto, devuelve error y NO se debe sobrescribir.
pub fn merge_config(existing: Option<&str>, command: &str, vault_root: &str) -> Result<String, String> {
    let mut root: Value = match existing.map(str::trim) {
        None | Some("") => Value::Object(Map::new()),
        Some(text) => serde_json::from_str(text)
            .map_err(|e| format!("el archivo de configuración de Claude no es JSON válido ({e}); no se tocó"))?,
    };
    let obj = root.as_object_mut().ok_or("el archivo de configuración de Claude no es un objeto JSON; no se tocó")?;
    let servers = obj.entry("mcpServers").or_insert_with(|| Value::Object(Map::new()));
    let servers = servers.as_object_mut().ok_or("\"mcpServers\" no es un objeto; no se tocó")?;
    servers.insert(SERVER_NAME.into(), json!({
        "command": command,
        "args": [],
        "env": { "ROBLOX_VAULT_HOME": vault_root }
    }));
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

/// ¿El contenido ya tiene la entrada apuntando a este ejecutable?
pub fn is_configured(text: &str, command: &str) -> bool {
    serde_json::from_str::<Value>(text).ok()
        .and_then(|v| v.get("mcpServers")?.get(SERVER_NAME)?.get("command")?.as_str().map(|c| same_path(c, command)))
        .unwrap_or(false)
}

fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\")) } else { a == b }
}

/// Posibles ubicaciones del archivo: instalación normal y versión de la Microsoft Store (MSIX).
pub fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(a) = std::env::var_os("APPDATA") {
        out.push(Path::new(&a).join("Claude").join(CONFIG_FILE));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        // versión actual de la tienda: %LOCALAPPDATA%\Claude-Data\claude_<id>\claude_desktop_config.json
        if let Ok(rd) = std::fs::read_dir(Path::new(&l).join("Claude-Data")) {
            for entry in rd.flatten() {
                if entry.path().is_dir() && entry.file_name().to_string_lossy().to_lowercase().starts_with("claude") {
                    out.insert(0, entry.path().join(CONFIG_FILE));
                }
            }
        }
        if let Ok(rd) = std::fs::read_dir(Path::new(&l).join("Packages")) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if name.starts_with("claude_") || name.starts_with("anthropic") {
                    out.push(entry.path().join("LocalCache").join("Roaming").join("Claude").join(CONFIG_FILE));
                }
            }
        }
    }
    if let Some(h) = std::env::var_os("HOME") {
        out.push(Path::new(&h).join("Library").join("Application Support").join("Claude").join(CONFIG_FILE));
    }
    out
}

/// Archivos donde conviene escribir: los que ya existen o cuya carpeta de Claude existe.
/// Si no hay ninguno, el primero de la lista (instalación normal).
pub fn target_paths(candidates: &[PathBuf]) -> Vec<PathBuf> {
    let found: Vec<PathBuf> = candidates.iter()
        .filter(|p| p.exists() || p.parent().map_or(false, |d| d.is_dir()))
        .cloned().collect();
    if found.is_empty() { candidates.iter().take(1).cloned().collect() } else { found }
}

#[derive(Debug, Default)]
pub struct ConnectReport { pub written: Vec<String>, pub backups: Vec<String> }

/// Escribe la entrada en cada archivo destino. Antes de modificar un archivo existente
/// guarda una copia `claude_desktop_config.json.bak-roblox-vault`.
pub fn connect(targets: &[PathBuf], command: &str, vault_root: &str) -> Result<ConnectReport, String> {
    let mut rep = ConnectReport::default();
    for path in targets {
        let existing = std::fs::read_to_string(path).ok();
        let merged = merge_config(existing.as_deref(), command, vault_root)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?; }
        if let Some(old) = &existing {
            let bak = PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.display()));
            std::fs::write(&bak, old).map_err(|e| format!("{}: {e}", bak.display()))?;
            rep.backups.push(bak.display().to_string());
        }
        std::fs::write(path, merged).map_err(|e| format!("{}: {e}", path.display()))?;
        rep.written.push(path.display().to_string());
    }
    Ok(rep)
}

/// Estado para la interfaz: (ruta, configurado)
pub fn status(candidates: &[PathBuf], command: &str) -> Vec<(String, bool)> {
    candidates.iter().filter(|p| p.exists())
        .map(|p| (p.display().to_string(), std::fs::read_to_string(p).map_or(false, |t| is_configured(&t, command))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crea_desde_cero() {
        let out = merge_config(None, "C:\\RV\\vault-mcp.exe", "C:\\data").unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["mcpServers"]["roblox-vault"]["command"], "C:\\RV\\vault-mcp.exe");
        assert_eq!(v["mcpServers"]["roblox-vault"]["env"]["ROBLOX_VAULT_HOME"], "C:\\data");
        assert!(is_configured(&out, "C:\\RV\\vault-mcp.exe"));
    }

    #[test]
    fn conserva_otros_servidores_y_preferencias() {
        let old = r#"{"mcpServers":{"blender":{"command":"uvx","args":["blender-mcp"]}},"preferences":{"x":1}}"#;
        let out = merge_config(Some(old), "vault-mcp", "/d").unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["mcpServers"]["blender"]["command"], "uvx");
        assert_eq!(v["preferences"]["x"], 1);
        assert_eq!(v["mcpServers"]["roblox-vault"]["command"], "vault-mcp");
    }

    #[test]
    fn actualiza_entrada_vieja() {
        let old = r#"{"mcpServers":{"roblox-vault":{"command":"viejo.exe"}}}"#;
        assert!(!is_configured(old, "nuevo.exe"));
        let out = merge_config(Some(old), "nuevo.exe", "/d").unwrap();
        assert!(is_configured(&out, "nuevo.exe"));
    }

    #[test]
    fn no_toca_json_roto() {
        assert!(merge_config(Some("{ esto no es json"), "a", "b").is_err());
        assert!(merge_config(Some("[1,2]"), "a", "b").is_err());
        assert!(merge_config(Some(r#"{"mcpServers": 5}"#), "a", "b").is_err());
    }

    #[test]
    fn escribe_con_copia_de_seguridad() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Claude").join(CONFIG_FILE);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, r#"{"mcpServers":{"meshy":{"command":"m"}}}"#).unwrap();
        let rep = connect(&[p.clone()], "vault-mcp.exe", "/d").unwrap();
        assert_eq!(rep.written.len(), 1);
        assert_eq!(rep.backups.len(), 1);
        let bak = std::fs::read_to_string(&rep.backups[0]).unwrap();
        assert!(bak.contains("meshy") && !bak.contains("roblox-vault"));
        let now = std::fs::read_to_string(&p).unwrap();
        assert!(now.contains("meshy") && is_configured(&now, "vault-mcp.exe"));
        assert_eq!(status(&[p], "vault-mcp.exe")[0].1, true);
    }

    #[test]
    fn archivo_roto_no_se_sobrescribe() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(CONFIG_FILE);
        std::fs::write(&p, "{ roto").unwrap();
        assert!(connect(&[p.clone()], "a", "b").is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ roto");
    }

    #[test]
    fn elige_destinos() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("A").join(CONFIG_FILE);
        let b = d.path().join("B").join(CONFIG_FILE);
        // ninguna carpeta existe: usa la primera
        assert_eq!(target_paths(&[a.clone(), b.clone()]), vec![a.clone()]);
        // existe la carpeta de B: solo B
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        assert_eq!(target_paths(&[a.clone(), b.clone()]), vec![b]);
    }
}
