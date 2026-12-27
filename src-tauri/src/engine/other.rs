use super::{EvalOpts, Fetched, Shot};
use crate::core::SharedCore;
use serde_json::Value;
use tauri::Webview;

const UNSUPPORTED: &str = "funzione disponibile solo su Windows e Linux";
pub const REAL_INPUT: bool = false;

pub fn attach(_core: &SharedCore, _tab_id: &str, _wv: &Webview) {}
pub async fn eval(_c: &SharedCore, _t: &str, _wv: &Webview, _e: &str, _o: EvalOpts) -> Result<Value, String> {
    Err(UNSUPPORTED.into())
}
pub async fn screenshot(_wv: &Webview) -> Result<Shot, String> { Err(UNSUPPORTED.into()) }
pub async fn snapshot(_wv: &Webview) -> Result<String, String> { Err(UNSUPPORTED.into()) }
pub async fn click(_wv: &Webview, _x: f64, _y: f64, _n: u32) -> Result<(), String> { Err(UNSUPPORTED.into()) }
pub async fn insert_text(_wv: &Webview, _t: &str) -> Result<(), String> { Err(UNSUPPORTED.into()) }
pub async fn press_key(_wv: &Webview, _k: &str) -> Result<(), String> { Err(UNSUPPORTED.into()) }
pub async fn fetch_in_session(_wv: &Webview, _u: &str) -> Result<Fetched, String> { Err(UNSUPPORTED.into()) }
pub async fn set_unload_bypass(_wv: &Webview, _on: bool) {}
