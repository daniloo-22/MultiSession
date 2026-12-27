//! Stato salvato su disco: stessi file e stesso formato della versione Electron.
//! Scritture atomiche (file temporaneo + rename).

use crate::paths;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    pub url: String,
    pub color: String,
    #[serde(default)]
    pub env_id: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SavedTab {
    pub id: String,
    pub account_id: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    pub tabs: Vec<SavedTab>,
    #[serde(default)]
    pub active_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_env_id: Option<String>,
    #[serde(default)]
    pub active_tab_by_env: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub theme: String,
    pub agent_access: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences { theme: "light".into(), agent_access: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PersistedState {
    pub environments: Vec<Environment>,
    pub accounts: Vec<Account>,
    pub session: SessionState,
    pub preferences: Preferences,
}

#[derive(Serialize, Clone, Debug)]
pub struct LoadedState {
    pub environments: Vec<Environment>,
    pub accounts: Vec<Account>,
    pub session: Option<SessionState>,
    pub preferences: Preferences,
}

pub fn default_environment() -> Environment {
    Environment { id: "principale".into(), name: "Principale".into(), color: "#b9694e".into() }
}

pub fn is_http_url(value: &str) -> bool {
    url::Url::parse(value).map(|u| u.scheme() == "http" || u.scheme() == "https").unwrap_or(false)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(err) => {
            eprintln!("[storage] file illeggibile, ignorato: {} ({err})", path.display());
            None
        }
    }
}

pub fn write_json<T: Serialize>(path: &Path, data: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("json")
    ));
    let text = serde_json::to_string_pretty(data).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Elementi validi di un array JSON: quelli malformati vengono scartati uno per uno.
fn parse_list<T: DeserializeOwned>(raw: Option<Value>) -> Vec<T> {
    match raw {
        Some(Value::Array(items)) => items.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
        _ => Vec::new(),
    }
}

fn sanitize_environments(list: Vec<Environment>) -> Vec<Environment> {
    if list.is_empty() {
        vec![default_environment()]
    } else {
        list
    }
}

/// Account di prima degli ambienti (o di un ambiente eliminato) finiscono nel primo.
fn sanitize_accounts(list: Vec<Account>, environments: &[Environment]) -> Vec<Account> {
    let known: HashSet<&str> = environments.iter().map(|e| e.id.as_str()).collect();
    list.into_iter()
        .filter(|a| is_http_url(&a.url))
        .map(|mut a| {
            if !known.contains(a.env_id.as_str()) {
                a.env_id = environments[0].id.clone();
            }
            a
        })
        .collect()
}

fn sanitize_session(raw: Option<SessionState>, accounts: &[Account]) -> Option<SessionState> {
    let raw = raw?;
    let known: HashSet<&str> = accounts.iter().map(|a| a.id.as_str()).collect();
    let tabs: Vec<SavedTab> =
        raw.tabs.into_iter().filter(|t| known.contains(t.account_id.as_str()) && is_http_url(&t.url)).collect();
    let tab_ids: HashSet<&str> = tabs.iter().map(|t| t.id.as_str()).collect();
    let active_tab_by_env =
        raw.active_tab_by_env.into_iter().filter(|(_, tab)| tab_ids.contains(tab.as_str())).collect();
    let active_index = raw.active_index.min(tabs.len().saturating_sub(1));
    Some(SessionState { tabs, active_index, active_env_id: raw.active_env_id, active_tab_by_env })
}

pub fn load_state() -> LoadedState {
    let environments = sanitize_environments(parse_list(read_json(&paths::file("environments.json"))));
    let accounts = sanitize_accounts(parse_list(read_json(&paths::file("accounts.json"))), &environments);
    let session = sanitize_session(
        read_json::<Value>(&paths::file("session-state.json")).and_then(|v| serde_json::from_value(v).ok()),
        &accounts,
    );
    let mut preferences = Preferences::default();
    if let Some(Value::Object(saved)) = read_json::<Value>(&paths::file("preferences.json")) {
        if let Some(Value::String(theme)) = saved.get("theme") {
            preferences.theme = if theme == "dark" { "dark".into() } else { "light".into() };
        }
        if let Some(Value::Bool(agent)) = saved.get("agentAccess") {
            preferences.agent_access = *agent;
        }
    }
    LoadedState { environments, accounts, session, preferences }
}

pub fn save_state(state: &PersistedState) -> std::io::Result<()> {
    let environments = sanitize_environments(state.environments.clone());
    let accounts = sanitize_accounts(state.accounts.clone(), &environments);
    let session = sanitize_session(Some(state.session.clone()), &accounts).unwrap_or_default();
    write_json(&paths::file("environments.json"), &environments)?;
    write_json(&paths::file("accounts.json"), &accounts)?;
    write_json(&paths::file("session-state.json"), &session)?;
    write_json(&paths::file("preferences.json"), &state.preferences)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct WindowState {
    pub bounds: Bounds,
    #[serde(default)]
    pub maximized: bool,
}

pub fn load_window_state() -> Option<WindowState> {
    read_json(&paths::file("window-state.json"))
}

pub fn save_window_state(state: &WindowState) {
    if let Err(err) = write_json(&paths::file("window-state.json"), state) {
        eprintln!("[window-state] salvataggio fallito: {err}");
    }
}
