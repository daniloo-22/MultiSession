//! Linux: WebKitGTK. JavaScript con valore di ritorno (anche Promise) e mondo isolato; non
//! c'è un canale per l'input "vero", quindi gli strumenti usano gli eventi DOM.

use super::{EvalOpts, Fetched, Shot};
use crate::core::SharedCore;
use serde_json::Value;
use std::time::Duration;
use tauri::Webview;
use tokio::sync::oneshot;
use javascriptcore::ValueExt as _;
use webkit2gtk::WebViewExt;

pub const REAL_INPUT: bool = false;
const UNSUPPORTED: &str = "su Linux questa funzione non è disponibile";

pub fn attach(_core: &SharedCore, _tab_id: &str, _wv: &Webview) {}

pub async fn eval(_core: &SharedCore, _tab_id: &str, wv: &Webview, expr: &str, opts: EvalOpts) -> Result<Value, String> {
    let (tx, rx) = oneshot::channel::<Result<Option<String>, String>>();
    // call_async_javascript_function aspetta le Promise e restituisce il valore.
    let body = format!("return await ({expr});");
    // I mondi isolati di WebKitGTK non conservano le variabili tra una chiamata e l'altra
    // (i ref_N di read_page andrebbero persi): qui lo script agente gira nel mondo della pagina.
    let _ = opts;
    let world: Option<String> = None;
    wv.with_webview(move |pw| {
        let view = pw.inner();
        view.call_async_javascript_function(
            &body,
            None,
            world.as_deref(),
            None,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                let _ = tx.send(match result {
                    Ok(value) => Ok(value.to_json(0).map(|s| s.to_string())),
                    Err(e) => Err(e.message().to_string()),
                });
            },
        );
    })
    .map_err(|e| e.to_string())?;
    match tokio::time::timeout(Duration::from_secs(60), rx).await {
        Ok(Ok(Ok(Some(json)))) => Ok(serde_json::from_str(&json).unwrap_or(Value::Null)),
        Ok(Ok(Ok(None))) => Ok(Value::Null),
        Ok(Ok(Err(e))) => Err(e),
        Ok(Err(_)) => Err("la scheda non ha risposto".into()),
        Err(_) => Err("tempo scaduto".into()),
    }
}

pub async fn screenshot(_wv: &Webview) -> Result<Shot, String> {
    Err(format!("{UNSUPPORTED} (screenshot): usa read_page o get_page_text"))
}
pub async fn snapshot(_wv: &Webview) -> Result<String, String> {
    Err(UNSUPPORTED.into())
}
pub async fn click(_wv: &Webview, _x: f64, _y: f64, _n: u32) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}
pub async fn insert_text(_wv: &Webview, _t: &str) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}
pub async fn press_key(_wv: &Webview, _k: &str) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}
pub async fn fetch_in_session(_wv: &Webview, _u: &str) -> Result<Fetched, String> {
    Err(UNSUPPORTED.into())
}
pub async fn set_unload_bypass(_wv: &Webview, _on: bool) {}

/// Avanti/indietro disponibili, letti dalla vista dopo ogni caricamento.
pub fn history(wv: &Webview, done: impl FnOnce(bool, bool) + Send + 'static) {
    let _ = wv.with_webview(move |pw| {
        let view = pw.inner();
        done(view.can_go_back(), view.can_go_forward());
    });
}
