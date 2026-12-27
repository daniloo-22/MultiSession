//! Le schede: ogni scheda è una webview nativa figlia della finestra principale, nel profilo
//! dell'suo account (WebView2 profile su Windows: cookie, localStorage, IndexedDB e cache
//! separati e persistenti, come le partition `persist:<id>` di Electron).
//!
//! L'interfaccia (React) disegna barra schede e toolbar e comunica dove sta l'area pagine;
//! qui la scheda attiva viene messa in quel rettangolo e le altre restano vive fuori vista.

use crate::core::{now_iso, tab_label, DownloadInfo, Layout, Rect, SharedCore, TabEntry, TabRuntime, WINDOW_LABEL};
use crate::{engine, paths, storage};
use serde_json::json;
use tauri::webview::{DownloadEvent, NewWindowResponse, WebviewBuilder};
use tauri::{LogicalPosition, LogicalSize, Manager, State, Webview, WebviewUrl};

/// Come in Electron: le schede in secondo piano continuano a disegnare e a far girare i timer,
/// così l'assistente può usarle mentre l'utente guarda altro.
#[cfg(windows)]
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion \
--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows";

/// Gli id degli account sono UUID; quelli di altro formato diventano un UUID stabile.
pub fn profile_id(account_id: &str) -> [u8; 16] {
    match uuid::Uuid::parse_str(account_id) {
        Ok(u) => *u.as_bytes(),
        Err(_) => *uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, account_id.as_bytes()).as_bytes(),
    }
}

fn parse_http(url: &str) -> Result<url::Url, String> {
    if !storage::is_http_url(url) {
        return Err("url deve essere http(s)".into());
    }
    url::Url::parse(url).map_err(|e| e.to_string())
}

/// Posizione di una scheda: dentro l'area pagine se è quella attiva e niente la copre,
/// altrimenti fuori dalla parte visibile della finestra (resta viva e disegnata).
fn place(wv: &Webview, rect: &Rect, visible: bool) {
    let (w, h) = (rect.width.max(1.0), rect.height.max(1.0));
    let pos = if visible { LogicalPosition::new(rect.x, rect.y) } else { LogicalPosition::new(-(w + 400.0), rect.y) };
    let size_result = wv.set_size(LogicalSize::new(w, h));
    let pos_result = wv.set_position(pos);
    if std::env::var_os("MULTISESSION_DEBUG").is_some() {
        eprintln!("[layout] {} visible={visible} rect={rect:?} size={size_result:?} pos={pos_result:?}", wv.label());
    }
}

pub fn apply_layout(core: &SharedCore) {
    let (layout, tabs): (Layout, Vec<(String, String)>) = {
        let inner = core.lock();
        (inner.layout.clone(), inner.tabs.iter().map(|(id, t)| (id.clone(), t.label.clone())).collect())
    };
    for (id, label) in tabs {
        if let Some(wv) = core.app.get_webview(&label) {
            let visible = !layout.covered && layout.active.as_deref() == Some(id.as_str());
            place(&wv, &layout.rect, visible);
        }
    }
}

fn record_download_start(core: &SharedCore, tab_id: &str, url: &str, path: &std::path::Path) {
    let info = DownloadInfo {
        id: core.new_download_id(),
        filename: path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
        path: path.to_string_lossy().to_string(),
        url: url.to_string(),
        state: "progressing".into(),
        started_at: now_iso(),
        tab_id: Some(tab_id.to_string()),
    };
    let mut inner = core.lock();
    inner.downloads.push(info);
    if inner.downloads.len() > 50 {
        inner.downloads.remove(0);
    }
}

fn record_download_end(core: &SharedCore, url: &str, path: Option<&std::path::Path>, success: bool) {
    let notice = {
        let mut inner = core.lock();
        let Some(d) = inner.downloads.iter_mut().rev().find(|d| d.url == url && d.state == "progressing") else {
            return;
        };
        if let Some(p) = path {
            d.path = p.to_string_lossy().to_string();
            d.filename = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        }
        d.state = if success { "completed".into() } else { "interrupted".into() };
        json!({ "filename": d.filename, "path": d.path, "state": d.state })
    };
    core.emit_ui("download-done", notice);
}

pub async fn create_tab(core: &SharedCore, tab_id: String, account_id: String, url: String) -> Result<(), String> {
    {
        let mut inner = core.lock();
        if inner.closed_early.remove(&tab_id) || inner.tabs.contains_key(&tab_id) {
            return Ok(());
        }
    }
    let target = parse_http(&url)?;
    let label = tab_label(&tab_id);
    let window = core.app.get_window(WINDOW_LABEL).ok_or("finestra non disponibile")?;

    let mut builder = WebviewBuilder::new(&label, WebviewUrl::External(target))
        .background_color(tauri::window::Color(255, 255, 255, 255));
    // Windows e macOS: un profilo per account nello stesso motore (un solo processo browser).
    // Linux (WebKitGTK) non ha profili: una cartella dati per account.
    #[cfg(not(target_os = "linux"))]
    {
        builder = builder.profile_identifier(profile_id(&account_id)).data_directory(paths::webview_data_dir());
    }
    #[cfg(target_os = "linux")]
    {
        builder = builder.data_directory(paths::webview_data_dir().join(&account_id));
    }

    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(BROWSER_ARGS);
    }

    // window.open e target=_blank diventano una scheda dello stesso account, accanto.
    {
        let (core, tab) = (core.clone(), tab_id.clone());
        builder = builder.on_new_window(move |url, _features| {
            if storage::is_http_url(url.as_str()) {
                core.emit_ui("open-tab", json!({ "sourceTabId": tab, "url": url.as_str(), "background": false }));
            }
            NewWindowResponse::Deny
        });
    }

    // Download direttamente in Download con il nome vero, niente finestra "Salva con nome".
    {
        let (core, tab) = (core.clone(), tab_id.clone());
        builder = builder.on_download(move |_wv, event| {
            match event {
                DownloadEvent::Requested { url, destination } => {
                    let name = destination
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| "download".into());
                    let dir = paths::downloads_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let path = paths::unique_path(&dir, &name);
                    *destination = path.clone();
                    record_download_start(&core, &tab, url.as_str(), &path);
                }
                DownloadEvent::Finished { url, path, success } => {
                    record_download_end(&core, url.as_str(), path.as_deref(), success);
                }
                _ => {}
            }
            true
        });
    }

    // Su Windows lo stato della scheda arriva dagli eventi nativi di WebView2 (engine::attach).
    #[cfg(not(windows))]
    {
        let core_load = core.clone();
        let tab = tab_id.clone();
        builder = builder.on_page_load(move |wv, payload| {
            use tauri::webview::PageLoadEvent;
            let url = payload.url().to_string();
            let loading = matches!(payload.event(), PageLoadEvent::Started);
            core_load.update_runtime(&tab, |r| {
                r.loading = loading;
                r.url = url.clone();
                if !loading {
                    r.commits += 1;
                }
            });
            core_load.emit_tab(&tab, "loading", json!({ "loading": loading }));
            if !loading {
                #[cfg(target_os = "linux")]
                {
                    let (core, tab, url) = (core_load.clone(), tab.clone(), url.clone());
                    engine::history(&wv, move |back, forward| {
                        core.update_runtime(&tab, |r| {
                            r.can_go_back = back;
                            r.can_go_forward = forward;
                        });
                        core.emit_tab(&tab, "navigated", json!({ "url": url, "canGoBack": back, "canGoForward": forward }));
                    });
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = &wv;
                    core_load.emit_tab(&tab, "navigated", json!({ "url": url, "canGoBack": true, "canGoForward": false }));
                }
            }
        });
        let core_title = core.clone();
        let tab = tab_id.clone();
        builder = builder.on_document_title_changed(move |_wv, title| {
            core_title.update_runtime(&tab, |r| r.title = title.clone());
            core_title.emit_tab(&tab, "title", json!({ "title": title }));
        });
    }

    // Registrata prima di aggiungere la webview: gli eventi dei primi istanti la trovano già.
    core.lock().tabs.insert(
        tab_id.clone(),
        TabEntry {
            account_id,
            label: label.clone(),
            runtime: TabRuntime { url: url.clone(), loading: true, ..Default::default() },
        },
    );

    let rect = core.lock().layout.rect.clone();
    let start = LogicalPosition::new(-(rect.width.max(1.0) + 400.0), rect.y);
    let size = LogicalSize::new(rect.width.max(1.0), rect.height.max(1.0));
    let wv = match window.add_child(builder, start, size) {
        Ok(wv) => wv,
        Err(e) => {
            core.lock().tabs.remove(&tab_id);
            return Err(format!("impossibile aprire la scheda: {e}"));
        }
    };
    engine::attach(core, &tab_id, &wv);
    if std::env::var_os("MULTISESSION_DEBUG").is_some() {
        eprintln!("[create_tab] {tab_id} creata");
    }
    apply_layout(core);
    Ok(())
}

pub fn close_tab(core: &SharedCore, tab_id: &str) {
    let entry = {
        let mut inner = core.lock();
        inner.isolated.remove(tab_id);
        let entry = inner.tabs.remove(tab_id);
        if entry.is_none() {
            inner.closed_early.insert(tab_id.to_string());
        }
        entry
    };
    if let Some(entry) = entry {
        if let Some(wv) = core.app.get_webview(&entry.label) {
            let _ = wv.close();
        }
    }
}

// ---- comandi chiamati dall'interfaccia ----

#[tauri::command]
pub async fn tab_create(core: State<'_, SharedCore>, tab_id: String, account_id: String, url: String) -> Result<(), String> {
    create_tab(core.inner(), tab_id, account_id, url).await
}

#[tauri::command]
pub async fn tab_close(core: State<'_, SharedCore>, tab_id: String) -> Result<(), String> {
    close_tab(core.inner(), &tab_id);
    Ok(())
}

#[tauri::command]
pub async fn tabs_layout(
    core: State<'_, SharedCore>,
    rect: Rect,
    active: Option<String>,
    covered: bool,
    seq: u64,
) -> Result<(), String> {
    if std::env::var_os("MULTISESSION_DEBUG").is_some() {
        eprintln!("[tabs_layout] #{seq} rect={rect:?} active={active:?} covered={covered}");
    }
    {
        let mut inner = core.lock();
        if seq < inner.layout.seq {
            return Ok(()); // superato da un layout più recente
        }
        inner.layout = Layout { rect, active, covered, seq };
    }
    apply_layout(core.inner());
    Ok(())
}

fn tab_webview(core: &SharedCore, tab_id: &str) -> Result<Webview, String> {
    core.webview(tab_id).ok_or_else(|| format!("nessuna scheda con id {tab_id}"))
}

#[tauri::command]
pub async fn tab_navigate(core: State<'_, SharedCore>, tab_id: String, url: String) -> Result<(), String> {
    let wv = tab_webview(core.inner(), &tab_id)?;
    wv.navigate(parse_http(&url)?).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tab_reload(core: State<'_, SharedCore>, tab_id: String) -> Result<(), String> {
    tab_webview(core.inner(), &tab_id)?.reload().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tab_stop(core: State<'_, SharedCore>, tab_id: String) -> Result<(), String> {
    tab_webview(core.inner(), &tab_id)?.eval("window.stop()").map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tab_back(core: State<'_, SharedCore>, tab_id: String) -> Result<(), String> {
    tab_webview(core.inner(), &tab_id)?.eval("history.back()").map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tab_forward(core: State<'_, SharedCore>, tab_id: String) -> Result<(), String> {
    tab_webview(core.inner(), &tab_id)?.eval("history.forward()").map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tab_focus(core: State<'_, SharedCore>, tab_id: String) -> Result<(), String> {
    tab_webview(core.inner(), &tab_id)?.set_focus().map_err(|e| e.to_string())
}

/// Immagine della scheda da mostrare al suo posto mentre un menu o un dialog la copre.
#[tauri::command]
pub async fn tab_snapshot(core: State<'_, SharedCore>, tab_id: String) -> Result<Option<String>, String> {
    let wv = tab_webview(core.inner(), &tab_id)?;
    Ok(engine::snapshot(&wv).await.ok())
}

/// Svuota la sessione di un account: con una scheda aperta si cancellano i dati del suo
/// profilo, altrimenti il profilo viene rimosso dal disco.
#[tauri::command]
pub async fn clear_session(core: State<'_, SharedCore>, account_id: String) -> Result<(), String> {
    if account_id.is_empty() || !account_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("id account non valido".into());
    }
    let open = {
        let inner = core.lock();
        inner.tabs.values().find(|t| t.account_id == account_id).map(|t| t.label.clone())
    };
    if let Some(wv) = open.and_then(|label| core.app.get_webview(&label)) {
        return wv.clear_all_browsing_data().map_err(|e| e.to_string());
    }
    // Le schede appena chiuse rilasciano il profilo con un attimo di ritardo.
    #[cfg(not(target_os = "linux"))]
    {
        let id = profile_id(&account_id);
        for attempt in 0..10 {
            match core.app.remove_profile(id).await {
                Ok(()) => return Ok(()),
                Err(_) if attempt < 9 => tokio::time::sleep(std::time::Duration::from_millis(500)).await,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = paths::webview_data_dir().join(&account_id);
        match std::fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

/// Login che restano dopo il riavvio: il motore non salva mai su disco i cookie di sessione
/// (quelli senza scadenza), quindi vengono riscritti come persistenti per 30 giorni, rinnovati
/// finché il sito li aggiorna. Come "Continua da dove avevi interrotto" di Chrome.
pub async fn persist_session_cookies(core: &SharedCore) {
    let labels: Vec<String> = {
        let inner = core.lock();
        let mut seen = std::collections::HashSet::new();
        inner.tabs.values().filter(|t| seen.insert(t.account_id.clone())).map(|t| t.label.clone()).collect()
    };
    for label in labels {
        let Some(wv) = core.app.get_webview(&label) else { continue };
        let cookies = match tokio::task::spawn_blocking(move || wv.cookies().map(|c| (wv, c))).await {
            Ok(Ok(pair)) => pair,
            _ => continue,
        };
        let (wv, cookies) = cookies;
        let until = time::OffsetDateTime::now_utc() + time::Duration::days(30);
        for mut cookie in cookies {
            let session = matches!(cookie.expires(), None | Some(tauri::webview::cookie::Expiration::Session));
            if !session {
                continue;
            }
            cookie.set_expires(until);
            let _ = wv.set_cookie(cookie);
        }
    }
}
