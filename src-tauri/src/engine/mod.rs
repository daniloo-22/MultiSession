//! Il motore web di ogni piattaforma, dietro un'unica interfaccia per gli strumenti agente.
//!
//! - Windows (WebView2): Chrome DevTools Protocol, quindi input reale (mouse e tastiera
//!   affidabili anche con la finestra coperta), screenshot, mondo isolato per lo script agente.
//! - Linux (WebKitGTK): JavaScript con valore di ritorno; l'input passa da eventi DOM.
//! - macOS: solo le funzioni di base (schede, navigazione).

use serde_json::Value;

#[allow(dead_code)]
pub mod keys;

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

#[cfg(target_os = "linux")]
mod gtk;
#[cfg(target_os = "linux")]
pub use gtk::*;

#[cfg(not(any(windows, target_os = "linux")))]
mod other;
#[cfg(not(any(windows, target_os = "linux")))]
pub use other::*;

#[derive(Clone, Copy, Default)]
pub struct EvalOpts {
    /// Mondo isolato: le variabili dello script agente restano invisibili alla pagina.
    pub isolated: bool,
    pub user_gesture: bool,
}

pub struct Shot {
    /// JPEG in base64
    pub data: String,
    pub width: u32,
    pub height: u32,
}

pub struct Fetched {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub disposition: Option<String>,
}

/// Testo da mostrare per il risultato di uno script: le stringhe così come sono.
pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "undefined".into(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}
