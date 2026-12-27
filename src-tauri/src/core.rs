//! Stato condiviso del processo: schede aperte, stato vivo di ogni scheda, RPC verso
//! l'interfaccia (che possiede l'elenco schede, come nella versione Electron), download.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Webview};
use tokio::sync::oneshot;

pub const UI_LABEL: &str = "ui";
pub const WINDOW_LABEL: &str = "main";

#[derive(Clone, Debug, Default)]
pub struct TabRuntime {
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Cresce a ogni navigazione completata (anche in-page) o fallita del frame principale.
    pub commits: u64,
}

#[derive(Clone, Debug)]
pub struct TabEntry {
    pub account_id: String,
    pub label: String,
    pub runtime: TabRuntime,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub rect: Rect,
    pub active: Option<String>,
    /// Un menu o un dialog dell'interfaccia copre l'area pagine: la scheda attiva va nascosta.
    pub covered: bool,
    /// Numero progressivo dell'interfaccia: i comandi asincroni possono arrivare in disordine.
    pub seq: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadInfo {
    pub id: u64,
    pub filename: String,
    pub path: String,
    pub url: String,
    pub state: String,
    pub started_at: String,
    pub tab_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ControlResult {
    pub id: u64,
    pub ok: bool,
    pub value: Option<Value>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Inner {
    pub tabs: HashMap<String, TabEntry>,
    pub layout: Layout,
    pub downloads: Vec<DownloadInfo>,
    pub agent_navigating: HashSet<String>,
    /// Mondo isolato dello script agente per scheda: (loaderId del documento, executionContextId).
    pub isolated: HashMap<String, (String, i64)>,
    pub theme: String,
    /// Schede chiuse prima che la loro creazione arrivasse (comandi in disordine).
    pub closed_early: HashSet<String>,
}

pub struct Core {
    pub app: AppHandle,
    pub inner: Mutex<Inner>,
    next_rpc: AtomicU64,
    next_download: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
}

pub type SharedCore = Arc<Core>;

pub fn tab_label(tab_id: &str) -> String {
    let clean: String =
        tab_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("tab-{clean}")
}

impl Core {
    pub fn new(app: AppHandle) -> SharedCore {
        Arc::new(Core {
            app,
            inner: Mutex::new(Inner::default()),
            next_rpc: AtomicU64::new(1),
            next_download: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
        })
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn webview(&self, tab_id: &str) -> Option<Webview> {
        let label = self.lock().tabs.get(tab_id)?.label.clone();
        self.app.get_webview(&label)
    }

    pub fn tab_for_label(&self, label: &str) -> Option<String> {
        self.lock().tabs.iter().find(|(_, t)| t.label == label).map(|(id, _)| id.clone())
    }

    pub fn runtime(&self, tab_id: &str) -> Option<TabRuntime> {
        self.lock().tabs.get(tab_id).map(|t| t.runtime.clone())
    }

    pub fn update_runtime(&self, tab_id: &str, f: impl FnOnce(&mut TabRuntime)) {
        if let Some(t) = self.lock().tabs.get_mut(tab_id) {
            f(&mut t.runtime);
        }
    }

    /// Evento di una scheda verso l'interfaccia (caricamento, URL, titolo, errori).
    pub fn emit_tab(&self, tab_id: &str, kind: &str, mut payload: Value) {
        if let Value::Object(map) = &mut payload {
            map.insert("tabId".into(), json!(tab_id));
            map.insert("kind".into(), json!(kind));
        }
        let _ = self.app.emit_to(UI_LABEL, "tab-event", payload);
    }

    pub fn emit_ui<S: Serialize + Clone>(&self, event: &str, payload: S) {
        let _ = self.app.emit_to(UI_LABEL, event, payload);
    }

    pub fn agent_activity(&self, tab_id: &str) {
        self.emit_ui("agent-activity", tab_id.to_string());
    }

    /// Richiesta/risposta verso l'interfaccia, che possiede l'elenco delle schede.
    pub async fn rpc(&self, cmd: &str, args: Value) -> Result<Value, String> {
        let id = self.next_rpc.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.emit_ui("control-command", json!({ "id": id, "cmd": cmd, "args": args }));
        match tokio::time::timeout(Duration::from_secs(10), rx).await {
            Ok(Ok(result)) => result,
            _ => {
                self.pending.lock().unwrap().remove(&id);
                Err("l'interfaccia non ha risposto".into())
            }
        }
    }

    pub fn rpc_result(&self, result: ControlResult) {
        if let Some(tx) = self.pending.lock().unwrap().remove(&result.id) {
            let _ = tx.send(if result.ok {
                Ok(result.value.unwrap_or(Value::Null))
            } else {
                Err(result.error.unwrap_or_else(|| "errore nell'interfaccia".into()))
            });
        }
    }

    pub fn new_download_id(&self) -> u64 {
        self.next_download.fetch_add(1, Ordering::Relaxed)
    }
}

pub fn now_iso() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}
