//! Cartelle dell'app. Sono le stesse della versione Electron (`%APPDATA%\MultiSession` su
//! Windows), così la versione Rust ritrova ambienti, account e schede già configurati.

use std::path::PathBuf;

pub const APP_NAME: &str = "MultiSession";
pub const AGENT_ENDPOINT_FILE: &str = "agent-endpoint.json";

/// `MULTISESSION_USER_DATA` fa usare una cartella dati separata (test, seconda configurazione).
pub fn user_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MULTISESSION_USER_DATA") {
        return PathBuf::from(dir);
    }
    dirs::config_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
        .join(APP_NAME)
}

/// Dati del motore web (WebView2 su Windows): un profilo isolato per account.
pub fn webview_data_dir() -> PathBuf {
    user_data_dir().join("WebView2")
}

pub fn file(name: &str) -> PathBuf {
    user_data_dir().join(name)
}

pub fn downloads_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
}

/// "nome.png" → "nome (1).png" … finché il percorso è libero.
pub fn unique_path(dir: &std::path::Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match filename.rfind('.') {
        Some(i) if i > 0 => (&filename[..i], &filename[i..]),
        _ => (filename, ""),
    };
    let mut i = 1;
    loop {
        let candidate = dir.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}
