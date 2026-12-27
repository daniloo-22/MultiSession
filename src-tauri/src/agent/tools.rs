//! Gli strumenti che l'assistente chiama tramite MCP. Stessi nomi, argomenti e risposte
//! della versione Electron.

use crate::core::SharedCore;
use crate::engine::{self, EvalOpts, Fetched};
use crate::{paths, storage};
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::Webview;

/// Script agente eseguito dentro le pagine (mondo isolato): elenco elementi, ref_N, testo…
const PAGE_AGENT: &str = include_str!("page_agent.js");
const MAX_BYTES: usize = 200 * 1024 * 1024;

pub enum ToolError {
    Unknown,
    Message(String),
}

impl From<String> for ToolError {
    fn from(s: String) -> Self {
        ToolError::Message(s)
    }
}
impl From<&str> for ToolError {
    fn from(s: &str) -> Self {
        ToolError::Message(s.to_string())
    }
}

type Content = Vec<Value>;
type Res = Result<Content, ToolError>;

fn text(s: impl Into<String>) -> Content {
    vec![json!({ "type": "text", "text": s.into() })]
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn str_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}
fn num_arg(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
}
fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool) == Some(true)
}

fn same_url(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a.as_str().trim_end_matches('/') == b.as_str().trim_end_matches('/'),
        _ => a == b,
    }
}

struct Tab {
    id: String,
    account_name: String,
    wv: Webview,
}

async fn resolve_tab(core: &SharedCore, args: &Value) -> Result<Tab, ToolError> {
    let tabs = core.rpc("list", json!({})).await?;
    let list = tabs.as_array().cloned().unwrap_or_default();
    let wanted = str_arg(args, "tab_id");
    let tab = match &wanted {
        Some(id) => list.iter().find(|t| t["tabId"].as_str() == Some(id.as_str())),
        None => list.iter().find(|t| t["active"].as_bool() == Some(true)),
    };
    let Some(tab) = tab else {
        return Err(match wanted {
            Some(id) => format!("nessuna scheda con id {id}: usa list_tabs").into(),
            None => "nessuna scheda aperta".into(),
        });
    };
    let id = tab["tabId"].as_str().unwrap_or_default().to_string();
    let wv = core.webview(&id).ok_or("la scheda non ha ancora finito di aprirsi, riprova tra poco")?;
    core.agent_activity(&id);
    Ok(Tab { id, account_name: tab["accountName"].as_str().unwrap_or_default().to_string(), wv })
}

fn page_state(core: &SharedCore, tab_id: &str) -> String {
    let r = core.runtime(tab_id).unwrap_or_default();
    format!("URL: {}\nTitolo: {}", r.url, r.title)
}

/// Attende un attimo e poi la fine del caricamento (al massimo 15 s).
async fn settle(core: &SharedCore, tab_id: &str, initial_ms: u64) {
    tokio::time::sleep(Duration::from_millis(initial_ms)).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && core.runtime(tab_id).map(|r| r.loading).unwrap_or(false) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn commits(core: &SharedCore, tab_id: &str) -> u64 {
    core.runtime(tab_id).map(|r| r.commits).unwrap_or(0)
}

/// true quando il frame principale ha completato una navigazione (anche in-page) o è fallito.
async fn wait_commit(core: &SharedCore, tab_id: &str, before: u64, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if commits(core, tab_id) > before {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

async fn run_in_page(core: &SharedCore, tab: &Tab, op: &str, mut args: Value, user_gesture: bool) -> Result<Value, ToolError> {
    args["op"] = json!(op);
    let expr = format!("({PAGE_AGENT})({args})");
    let r = engine::eval(core, &tab.id, &tab.wv, &expr, EvalOpts { isolated: true, user_gesture }).await?;
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Err(e.into());
    }
    Ok(r)
}

async fn eval_main(core: &SharedCore, tab: &Tab, expr: &str) -> Result<Value, ToolError> {
    Ok(engine::eval(core, &tab.id, &tab.wv, expr, EvalOpts { isolated: false, user_gesture: true }).await?)
}

async fn locate(core: &SharedCore, tab: &Tab, ref_id: &str) -> Result<(f64, f64), ToolError> {
    let r = run_in_page(core, tab, "locate", json!({ "ref": ref_id }), false).await?;
    Ok((r["x"].as_f64().unwrap_or(0.0), r["y"].as_f64().unwrap_or(0.0)))
}

pub async fn call(core: &SharedCore, tool: &str, args: Value) -> Res {
    match tool {
        "list_accounts" => Ok(text(pretty(&core.rpc("accounts", json!({})).await?))),
        "list_tabs" => Ok(text(pretty(&core.rpc("list", json!({})).await?))),
        "open_tab" => open_tab(core, &args).await,
        "select_tab" => {
            let tab = resolve_tab(core, &args).await?;
            core.rpc("select", json!({ "tabId": tab.id })).await?;
            Ok(text(format!("Scheda attiva: {} ({})", tab.id, tab.account_name)))
        }
        "close_tab" => {
            let tab = resolve_tab(core, &args).await?;
            core.rpc("close", json!({ "tabId": tab.id })).await?;
            Ok(text(format!("Scheda chiusa: {}", tab.id)))
        }
        "navigate" => navigate(core, &args).await,
        "save_file" => save_file(core, &args).await,
        "list_downloads" => list_downloads(core, &args),
        "get_page_text" => {
            let tab = resolve_tab(core, &args).await?;
            let r = run_in_page(core, &tab, "text", json!({ "maxChars": num_arg(&args, "max_chars") }), false).await?;
            Ok(text(format!(
                "URL: {}\nTitolo: {}\n\n{}",
                r["url"].as_str().unwrap_or_default(),
                r["title"].as_str().unwrap_or_default(),
                r["text"].as_str().unwrap_or_default()
            )))
        }
        "read_page" => {
            let tab = resolve_tab(core, &args).await?;
            let filter = if str_arg(&args, "filter").as_deref() == Some("all") { "all" } else { "interactive" };
            let r = run_in_page(core, &tab, "read", json!({ "filter": filter, "maxChars": num_arg(&args, "max_chars") }), false).await?;
            Ok(text(format!(
                "URL: {}\nTitolo: {}\nViewport: {}\n\n{}",
                r["url"].as_str().unwrap_or_default(),
                r["title"].as_str().unwrap_or_default(),
                r["viewport"],
                r["tree"].as_str().unwrap_or_default()
            )))
        }
        "find" => {
            let tab = resolve_tab(core, &args).await?;
            let query = str_arg(&args, "query").ok_or("specifica query")?;
            let r = run_in_page(core, &tab, "find", json!({ "query": query }), false).await?;
            let matches: Vec<String> =
                r.as_array().map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect()).unwrap_or_default();
            Ok(text(if matches.is_empty() { format!("Nessun elemento corrisponde a \"{query}\"") } else { matches.join("\n") }))
        }
        "click" => click(core, &args).await,
        "type" => type_text(core, &args).await,
        "press_key" => press_key(core, &args).await,
        "scroll" => scroll(core, &args).await,
        "screenshot" => {
            let tab = resolve_tab(core, &args).await?;
            let shot = engine::screenshot(&tab.wv).await.map_err(|e| {
                format!("screenshot non disponibile: {e}. Usa read_page/get_page_text, oppure attiva la scheda con select_tab")
            })?;
            Ok(vec![
                json!({ "type": "image", "data": shot.data, "mimeType": "image/jpeg" }),
                json!({ "type": "text", "text": format!(
                    "{}\nDimensioni: {}×{} (coordinate valide per click/scroll)",
                    page_state(core, &tab.id), shot.width, shot.height
                ) }),
            ])
        }
        "javascript" => {
            let tab = resolve_tab(core, &args).await?;
            let code = str_arg(&args, "code").ok_or("specifica code")?;
            match eval_main(core, &tab, &code).await {
                Ok(v) => Ok(text(engine::value_text(&v))),
                Err(ToolError::Message(e)) => Err(format!("errore nello script: {e}").into()),
                Err(e) => Err(e),
            }
        }
        _ => Err(ToolError::Unknown),
    }
}

async fn open_tab(core: &SharedCore, args: &Value) -> Res {
    let account = str_arg(args, "account").ok_or("specifica account (id o nome)")?;
    let url = str_arg(args, "url");
    if let Some(u) = &url {
        if !storage::is_http_url(u) {
            return Err("url deve essere http(s)".into());
        }
    }
    let tab_id = core
        .rpc(
            "open",
            json!({
                "account": account,
                "environment": str_arg(args, "environment"),
                "url": url,
                "background": flag(args, "background"),
            }),
        )
        .await?;
    let tab_id = tab_id.as_str().ok_or("la scheda non si è aperta")?.to_string();
    let deadline = Instant::now() + Duration::from_secs(10);
    while core.webview(&tab_id).is_none() {
        if Instant::now() > deadline {
            return Err("la nuova scheda non si è aperta in tempo".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    core.agent_activity(&tab_id);
    settle(core, &tab_id, 600).await;
    Ok(text(format!("Scheda aperta: {tab_id}\n{}", page_state(core, &tab_id))))
}

async fn navigate(core: &SharedCore, args: &Value) -> Res {
    let tab = resolve_tab(core, args).await?;
    let target = str_arg(args, "url").ok_or("specifica url, oppure \"back\", \"forward\" o \"reload\"")?;
    let runtime = core.runtime(&tab.id).unwrap_or_default();
    let before = runtime.url.clone();

    core.lock().agent_navigating.insert(tab.id.clone());
    engine::set_unload_bypass(&tab.wv, true).await;
    let result: Result<bool, ToolError> = async {
        let start = commits(core, &tab.id);
        match target.as_str() {
            "back" => {
                if !runtime.can_go_back {
                    return Err("nessuna pagina precedente".into());
                }
                tab.wv.eval("history.back()").map_err(|e| e.to_string())?;
            }
            "forward" => {
                if !runtime.can_go_forward {
                    return Err("nessuna pagina successiva".into());
                }
                tab.wv.eval("history.forward()").map_err(|e| e.to_string())?;
            }
            t if t == "reload" || same_url(&before, t) => tab.wv.reload().map_err(|e| e.to_string())?,
            t => {
                if !storage::is_http_url(t) {
                    return Err("url deve essere http(s)".into());
                }
                tab.wv.navigate(url::Url::parse(t).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            }
        }
        let mut committed = wait_commit(core, &tab.id, start, Duration::from_secs(10)).await;
        settle(core, &tab.id, 300).await;

        // Alcune single-page app ignorano la navigazione verso la propria origine e restano
        // sulla vista vecchia: si riprova come navigazione forzata dall'interno della pagina.
        if !committed && storage::is_http_url(&target) {
            let again = commits(core, &tab.id);
            let _ = tab.wv.eval(&format!("location.assign({})", json!(target)));
            committed = wait_commit(core, &tab.id, again, Duration::from_secs(10)).await;
            settle(core, &tab.id, 300).await;
        }
        Ok(committed)
    }
    .await;
    engine::set_unload_bypass(&tab.wv, false).await;
    core.lock().agent_navigating.remove(&tab.id);

    let committed = result?;
    let now = core.runtime(&tab.id).map(|r| r.url).unwrap_or_default();
    let warning = if !committed && same_url(&now, &before) {
        format!("Attenzione: la pagina è rimasta su {before}, la navigazione è stata ignorata.\n")
    } else {
        String::new()
    };
    Ok(text(format!("{warning}{}", page_state(core, &tab.id))))
}

async fn click(core: &SharedCore, args: &Value) -> Res {
    let tab = resolve_tab(core, args).await?;
    let ref_id = str_arg(args, "ref");
    let (x, y) = match (&ref_id, num_arg(args, "x"), num_arg(args, "y")) {
        (Some(r), _, _) => locate(core, &tab, r).await?,
        (None, Some(x), Some(y)) => (x, y),
        _ => return Err("specifica ref oppure x e y".into()),
    };
    let hit = run_in_page(core, &tab, "hit", json!({ "x": x, "y": y }), false).await?;

    let mut delivered = false;
    if engine::REAL_INPUT {
        run_in_page(core, &tab, "probe-install", json!({}), false).await?;
        engine::click(&tab.wv, x, y, if flag(args, "double") { 2 } else { 1 }).await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        delivered = core.runtime(&tab.id).map(|r| r.loading).unwrap_or(false)
            || run_in_page(core, &tab, "probe-read", json!({}), false)
                .await
                .map(|p| p["pointer"].as_bool() == Some(true))
                .unwrap_or(true);
    }
    // L'input reale non è arrivato alla pagina: eventi DOM.
    let mut note = "";
    if !delivered {
        let target = match &ref_id {
            Some(r) => json!({ "ref": r }),
            None => json!({ "x": x, "y": y }),
        };
        run_in_page(core, &tab, "activate", target, true).await?;
        note = if engine::REAL_INPUT {
            " (simulato nel DOM: il click reale non è arrivato alla pagina)"
        } else {
            " (simulato nel DOM)"
        };
    }
    settle(core, &tab.id, 350).await;
    Ok(text(format!(
        "Click su ({}, {}) → {}{note}.\n{}",
        x.round(),
        y.round(),
        hit["label"].as_str().unwrap_or("?"),
        page_state(core, &tab.id)
    )))
}

async fn insert(core: &SharedCore, tab: &Tab, value: &str) -> Result<(), ToolError> {
    if engine::REAL_INPUT {
        engine::insert_text(&tab.wv, value).await?;
    } else {
        eval_main(core, tab, &format!("document.execCommand('insertText', false, {})", json!(value))).await?;
    }
    Ok(())
}

async fn type_text(core: &SharedCore, args: &Value) -> Res {
    let tab = resolve_tab(core, args).await?;
    let value = args.get("text").and_then(Value::as_str).ok_or("specifica text")?.to_string();
    let _ = tab.wv.set_focus();
    if let Some(r) = str_arg(args, "ref") {
        run_in_page(core, &tab, "focus", json!({ "ref": r }), false).await?;
    }
    if flag(args, "clear") {
        run_in_page(core, &tab, "select-all", json!({}), false).await?;
    }
    insert(core, &tab, &value).await?;
    let count = value.chars().count();
    if !flag(args, "submit") {
        settle(core, &tab.id, 100).await;
        return Ok(text(format!("Testo inserito ({count} caratteri).")));
    }

    // Gli editor ricchi (ProseMirror, stato React) hanno bisogno di un attimo prima dell'Invio.
    tokio::time::sleep(Duration::from_millis(200)).await;
    run_in_page(core, &tab, "probe-install", json!({}), false).await?;
    if engine::REAL_INPUT {
        engine::press_key(&tab.wv, "Enter").await?;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let probe = run_in_page(core, &tab, "probe-read", json!({}), false).await.unwrap_or(json!({ "key": true }));
    let mut note = String::new();
    if probe["key"].as_bool() != Some(true) {
        run_in_page(core, &tab, "dom-enter", json!({}), true).await?;
        note.push_str(" Invio simulato nel DOM: il tasto reale non è arrivato alla pagina.");
    }
    settle(core, &tab.id, 400).await;
    if probe["navigated"].as_bool() != Some(true) {
        if let Ok(left) = run_in_page(core, &tab, "field-text", json!({}), false).await {
            let left = left["text"].as_str().unwrap_or_default();
            let head: String = value.trim().chars().take(40).collect();
            if !left.trim().is_empty() && left.contains(&head) {
                note.push_str(
                    " Attenzione: il testo è ancora nel campo, quindi l'invio probabilmente non è partito: premi il pulsante di invio con click.",
                );
            }
        }
    }
    Ok(text(format!("Testo inserito ({count} caratteri) e Invio premuto.{note}\n{}", page_state(core, &tab.id))))
}

async fn press_key(core: &SharedCore, args: &Value) -> Res {
    let tab = resolve_tab(core, args).await?;
    let keys = str_arg(args, "keys").ok_or("specifica keys, es. \"Enter\" o \"ctrl+a\"")?;
    if !engine::REAL_INPUT {
        return Err("press_key non è disponibile su questa piattaforma: usa type o click".into());
    }
    let _ = tab.wv.set_focus();
    run_in_page(core, &tab, "probe-install", json!({}), false).await?;
    for combo in keys.split_whitespace() {
        engine::press_key(&tab.wv, combo).await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    let probe = run_in_page(core, &tab, "probe-read", json!({}), false).await.unwrap_or(json!({ "key": true }));
    settle(core, &tab.id, 250).await;
    let warning = if probe["key"].as_bool() == Some(true) {
        ""
    } else {
        "Attenzione: i tasti non sono arrivati alla pagina.\n"
    };
    Ok(text(format!("{warning}Tasti premuti: {keys}\n{}", page_state(core, &tab.id))))
}

async fn scroll(core: &SharedCore, args: &Value) -> Res {
    let tab = resolve_tab(core, args).await?;
    let direction = str_arg(args, "direction").unwrap_or_else(|| "down".into());
    let amount = num_arg(args, "amount").unwrap_or(3.0).clamp(1.0, 20.0);
    let (mut x, mut y) = (num_arg(args, "x"), num_arg(args, "y"));
    if let Some(r) = str_arg(args, "ref") {
        let (lx, ly) = locate(core, &tab, &r).await?;
        x = Some(lx);
        y = Some(ly);
    }
    let step = 100.0 * amount;
    let (dx, dy) = match direction.as_str() {
        "left" => (-step, 0.0),
        "right" => (step, 0.0),
        "up" => (0.0, -step),
        _ => (0.0, step),
    };
    let r = run_in_page(core, &tab, "scroll", json!({ "x": x, "y": y, "dx": dx, "dy": dy }), false).await?;
    if r["moved"].as_bool() == Some(true) {
        let top = r["scrollTop"].as_f64().unwrap_or(0.0);
        let max = r["scrollHeight"].as_f64().unwrap_or(0.0) - r["clientHeight"].as_f64().unwrap_or(0.0);
        Ok(text(format!("Scroll {direction}: posizione {top} di {max}.")))
    } else {
        Ok(text(format!("Nessuno spostamento: il contenuto è già al limite ({direction}).")))
    }
}

fn list_downloads(core: &SharedCore, args: &Value) -> Res {
    let limit = num_arg(args, "limit").unwrap_or(10.0).clamp(1.0, 50.0) as usize;
    let list: Vec<Value> =
        core.lock().downloads.iter().rev().take(limit).map(|d| serde_json::to_value(d).unwrap_or_default()).collect();
    if list.is_empty() {
        return Ok(text("Nessun download in questa sessione dell'app."));
    }
    Ok(text(pretty(&Value::Array(list))))
}

// ---- save_file ----

/// Gira nel mondo principale della pagina: gli URL blob: esistono solo nel documento che li ha
/// creati, e le fetch della stessa origine portano esattamente cookie e stato Cloudflare.
const IN_PAGE_FETCH: &str = r#"(async (url, max) => {
  const res = await fetch(url)
  if (!res.ok) return { error: 'HTTP ' + res.status }
  const blob = await res.blob()
  if (blob.size > max) return { error: 'file troppo grande (' + blob.size + ' byte)' }
  const bytes = new Uint8Array(await blob.arrayBuffer())
  let bin = ''
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return { mime: blob.type, data: btoa(bin), disposition: res.headers.get('content-disposition') }
})"#;

async fn fetch_in_page(core: &SharedCore, tab: &Tab, url: &str) -> Result<Fetched, String> {
    let expr = format!("{IN_PAGE_FETCH}({}, {MAX_BYTES})", json!(url));
    let r = engine::eval(core, &tab.id, &tab.wv, &expr, EvalOpts { isolated: false, user_gesture: true }).await?;
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Err(e.to_string());
    }
    let data = r["data"].as_str().ok_or("risposta vuota")?;
    Ok(Fetched {
        bytes: base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())?,
        mime: r["mime"].as_str().unwrap_or_default().split(';').next().unwrap_or_default().to_string(),
        disposition: r["disposition"].as_str().map(str::to_string),
    })
}

async fn download(core: &SharedCore, tab: &Tab, url: &str) -> Result<Fetched, String> {
    if url.starts_with("blob:") || url.starts_with("data:") {
        return fetch_in_page(core, tab, url).await;
    }
    let page = core.runtime(&tab.id).map(|r| r.url).unwrap_or_default();
    let same_origin = match (url::Url::parse(url), url::Url::parse(&page)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    };
    let first = if same_origin { fetch_in_page(core, tab, url).await } else { engine::fetch_in_session(&tab.wv, url).await };
    match first {
        Ok(f) => Ok(f),
        Err(err) => {
            let second =
                if same_origin { engine::fetch_in_session(&tab.wv, url).await } else { fetch_in_page(core, tab, url).await };
            second.map_err(|_| err)
        }
    }
}

fn filename_from_disposition(value: Option<&str>) -> Option<String> {
    let value = value?;
    let lower = value.to_lowercase();
    if let Some(i) = lower.find("filename*=") {
        let raw = value[i + 10..].split(';').next().unwrap_or_default().trim().trim_matches(['"', '\'']);
        let raw = raw.strip_prefix("UTF-8''").or_else(|| raw.strip_prefix("utf-8''")).unwrap_or(raw);
        return Some(percent_encoding::percent_decode_str(raw).decode_utf8_lossy().to_string());
    }
    let i = lower.find("filename=")?;
    let raw = value[i + 9..].split(';').next().unwrap_or_default().trim().trim_matches('"');
    (!raw.is_empty()).then(|| raw.to_string())
}

fn ext_for_mime(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/webp" => ".webp",
        "image/gif" => ".gif",
        "image/svg+xml" => ".svg",
        "image/avif" => ".avif",
        "application/pdf" => ".pdf",
        "video/mp4" => ".mp4",
        "video/webm" => ".webm",
        "audio/mpeg" => ".mp3",
        "application/zip" => ".zip",
        "application/json" => ".json",
        "text/plain" => ".txt",
        "text/csv" => ".csv",
        _ => return None,
    })
}

fn target_path(requested: &str, fetched: &Fetched, url: &str, overwrite: bool) -> Result<PathBuf, String> {
    let full = PathBuf::from(requested);
    if !full.is_absolute() {
        return Err("path deve essere un percorso assoluto, es. C:\\Users\\…\\immagine.png".into());
    }
    let is_dir = requested.ends_with('/') || requested.ends_with('\\') || full.is_dir();
    let dir: PathBuf = if is_dir { full.clone() } else { full.parent().map(Path::to_path_buf).unwrap_or(full.clone()) };
    let mut name = if is_dir { String::new() } else { full.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default() };
    if name.is_empty() {
        let from_url = if url.starts_with("blob:") || url.starts_with("data:") {
            String::new()
        } else {
            url::Url::parse(url)
                .ok()
                .and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_string)))
                .map(|s| percent_encoding::percent_decode_str(&s).decode_utf8_lossy().to_string())
                .unwrap_or_default()
        };
        name = filename_from_disposition(fetched.disposition.as_deref())
            .filter(|n| !n.is_empty())
            .or_else(|| (!from_url.is_empty()).then_some(from_url))
            .unwrap_or_else(|| "download".into());
    }
    let mut name: String =
        name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 0x20 { '_' } else { c }).collect();
    let has_ext = name.rfind('.').map(|i| i > 0 && i < name.len() - 1).unwrap_or(false);
    if !has_ext {
        if let Some(ext) = ext_for_mime(&fetched.mime) {
            name.push_str(ext);
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("impossibile creare la cartella: {e}"))?;
    Ok(if overwrite { dir.join(&name) } else { paths::unique_path(&dir, &name) })
}

async fn save_file(core: &SharedCore, args: &Value) -> Res {
    let tab = resolve_tab(core, args).await?;
    let path = str_arg(args, "path").ok_or("specifica path (file o cartella, percorso assoluto)")?;
    let mut url = str_arg(args, "url");
    if url.is_none() {
        if let Some(r) = str_arg(args, "ref") {
            let source = run_in_page(core, &tab, "source", json!({ "ref": r }), false).await?;
            url = source["url"].as_str().map(str::to_string);
        }
    }
    let url = url.ok_or("specifica url oppure ref di un'immagine, link o media")?;
    let fetched = download(core, &tab, &url).await.map_err(|e| format!("download non riuscito: {e}"))?;
    let target = target_path(&path, &fetched, &url, flag(args, "overwrite")).map_err(|e| format!("download non riuscito: {e}"))?;
    std::fs::write(&target, &fetched.bytes).map_err(|e| format!("download non riuscito: {e}"))?;
    Ok(text(format!(
        "Salvato: {}\nDimensione: {} byte\nTipo: {}",
        target.display(),
        fetched.bytes.len(),
        if fetched.mime.is_empty() { "sconosciuto" } else { &fetched.mime }
    )))
}
