//! Windows: WebView2. Tutto ciò che serve agli strumenti agente passa dal Chrome DevTools
//! Protocol (CallDevToolsProtocolMethod): JavaScript con valore di ritorno e mondo isolato,
//! screenshot, mouse e tastiera "veri" (eventi fidati) che arrivano anche con la finestra
//! coperta o la scheda in secondo piano.

use super::{keys, EvalOpts, Fetched, Shot};
use crate::core::SharedCore;
use base64::Engine as _;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::Webview;
use tokio::sync::oneshot;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, CallDevToolsProtocolMethodCompletedHandler,
    DocumentTitleChangedEventHandler, HistoryChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, ProcessFailedEventHandler, ScriptDialogOpeningEventHandler,
    SourceChangedEventHandler,
};
use windows::core::{BOOL, HSTRING, PWSTR};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;

pub const REAL_INPUT: bool = true;

const MAX_BYTES: usize = 200 * 1024 * 1024;

fn core_of(pw: &tauri::webview::PlatformWebview) -> windows::core::Result<ICoreWebView2> {
    unsafe { pw.controller().CoreWebView2() }
}

/// Un metodo del DevTools Protocol sulla scheda. Va chiamato sul thread dell'interfaccia
/// (with_webview); la risposta arriva in un callback.
pub async fn cdp(wv: &Webview, method: &str, params: Value) -> Result<Value, String> {
    let (tx, rx) = oneshot::channel::<Result<String, String>>();
    let method_s = method.to_string();
    let params_s = params.to_string();
    wv.with_webview(move |pw| {
        let core = match core_of(&pw) {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(Err(e.message()));
                return;
            }
        };
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |res, json| {
            let _ = tx.send(match res {
                Ok(()) => Ok(json),
                Err(e) => Err(if json.trim().is_empty() { e.message() } else { json }),
            });
            Ok(())
        }));
        // Se la chiamata fallisce il callback viene rilasciato e il canale si chiude.
        unsafe {
            let _ = core.CallDevToolsProtocolMethod(&HSTRING::from(method_s), &HSTRING::from(params_s), &handler);
        }
    })
    .map_err(|e| e.to_string())?;

    let reply = match tokio::time::timeout(Duration::from_secs(60), rx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => return Err(format!("{method}: la scheda non ha risposto (chiusa o in caricamento)")),
        Err(_) => return Err(format!("{method}: tempo scaduto")),
    };
    match reply {
        Ok(json) => Ok(serde_json::from_str(&json).unwrap_or(Value::Null)),
        Err(raw) => {
            let msg = serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
                .unwrap_or(raw);
            Err(format!("{method}: {msg}"))
        }
    }
}

fn exception_text(ex: &Value) -> String {
    let description = ex.pointer("/exception/description").and_then(Value::as_str);
    let text = ex.get("text").and_then(Value::as_str).unwrap_or("errore");
    description.and_then(|d| d.lines().next()).unwrap_or(text).to_string()
}

/// Contesto del mondo isolato "multisession" per il documento attuale della scheda.
/// Resta lo stesso finché il documento non cambia (le navigazioni in-page lo conservano),
/// così i ref_N di read_page restano validi tra una chiamata e l'altra.
async fn isolated_context(core: &SharedCore, tab_id: &str, wv: &Webview) -> Result<i64, String> {
    let tree = cdp(wv, "Page.getFrameTree", json!({})).await?;
    let frame = &tree["frameTree"]["frame"];
    let frame_id = frame["id"].as_str().ok_or("frame principale non disponibile")?.to_string();
    let loader = frame["loaderId"].as_str().unwrap_or_default().to_string();
    if let Some((cached_loader, ctx)) = core.lock().isolated.get(tab_id) {
        if *cached_loader == loader {
            return Ok(*ctx);
        }
    }
    let r = cdp(
        wv,
        "Page.createIsolatedWorld",
        json!({ "frameId": frame_id, "worldName": "multisession", "grantUniveralAccess": false }),
    )
    .await?;
    let ctx = r["executionContextId"].as_i64().ok_or("mondo isolato non creato")?;
    core.lock().isolated.insert(tab_id.to_string(), (loader, ctx));
    Ok(ctx)
}

pub async fn eval(core: &SharedCore, tab_id: &str, wv: &Webview, expr: &str, opts: EvalOpts) -> Result<Value, String> {
    for attempt in 0..3 {
        let mut params = json!({
            "expression": expr,
            "awaitPromise": true,
            "returnByValue": true,
            "userGesture": opts.user_gesture,
        });
        if opts.isolated {
            params["contextId"] = json!(isolated_context(core, tab_id, wv).await?);
        }
        match cdp(wv, "Runtime.evaluate", params).await {
            Ok(v) => {
                if let Some(ex) = v.get("exceptionDetails") {
                    return Err(exception_text(ex));
                }
                return Ok(v.pointer("/result/value").cloned().unwrap_or(Value::Null));
            }
            // Il documento è cambiato tra la lettura del frame e la chiamata: si riprova.
            Err(e) if attempt < 2 && (e.contains("context") || e.contains("Execution")) => {
                core.lock().isolated.remove(tab_id);
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            Err(e) => return Err(e),
        }
    }
    Err("la pagina non risponde: ricaricala con navigate url=\"reload\"".into())
}

/// Screenshot del viewport in pixel CSS (le coordinate coincidono con quelle di click).
pub async fn screenshot(wv: &Webview) -> Result<Shot, String> {
    let m = cdp(wv, "Page.getLayoutMetrics", json!({})).await?;
    let vv = &m["cssVisualViewport"];
    let (x, y) = (vv["pageX"].as_f64().unwrap_or(0.0), vv["pageY"].as_f64().unwrap_or(0.0));
    let (w, h) = (vv["clientWidth"].as_f64().unwrap_or(0.0), vv["clientHeight"].as_f64().unwrap_or(0.0));
    if w < 1.0 || h < 1.0 {
        return Err("la scheda non ha ancora dimensioni: riprova tra un attimo".into());
    }
    let r = cdp(
        wv,
        "Page.captureScreenshot",
        json!({
            "format": "jpeg",
            "quality": 80,
            "clip": { "x": x, "y": y, "width": w, "height": h, "scale": 1 },
            "captureBeyondViewport": false
        }),
    )
    .await?;
    let data = r["data"].as_str().ok_or("screenshot vuoto")?.to_string();
    Ok(Shot { data, width: w.round() as u32, height: h.round() as u32 })
}

/// Immagine della scheda a piena risoluzione, mostrata al suo posto mentre un menu la copre.
pub async fn snapshot(wv: &Webview) -> Result<String, String> {
    let r = cdp(wv, "Page.captureScreenshot", json!({ "format": "jpeg", "quality": 85 })).await?;
    Ok(format!("data:image/jpeg;base64,{}", r["data"].as_str().unwrap_or_default()))
}

pub async fn click(wv: &Webview, x: f64, y: f64, count: u32) -> Result<(), String> {
    cdp(wv, "Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y })).await?;
    for i in 1..=count.max(1) {
        let base = json!({ "x": x, "y": y, "button": "left", "clickCount": i });
        let mut down = base.clone();
        down["type"] = json!("mousePressed");
        down["buttons"] = json!(1);
        let mut up = base;
        up["type"] = json!("mouseReleased");
        up["buttons"] = json!(0);
        cdp(wv, "Input.dispatchMouseEvent", down).await?;
        cdp(wv, "Input.dispatchMouseEvent", up).await?;
    }
    Ok(())
}

pub async fn insert_text(wv: &Webview, text: &str) -> Result<(), String> {
    cdp(wv, "Input.insertText", json!({ "text": text })).await.map(|_| ())
}

pub async fn press_key(wv: &Webview, combo: &str) -> Result<(), String> {
    let k = keys::parse(combo)?;
    let mut down = json!({
        "type": if k.text.is_empty() { "rawKeyDown" } else { "keyDown" },
        "key": k.key,
        "code": k.code,
        "windowsVirtualKeyCode": k.vk,
        "nativeVirtualKeyCode": k.vk,
        "modifiers": k.cdp_modifiers(),
    });
    if !k.text.is_empty() {
        down["text"] = json!(k.text);
        down["unmodifiedText"] = json!(k.text);
    }
    cdp(wv, "Input.dispatchKeyEvent", down).await?;
    cdp(
        wv,
        "Input.dispatchKeyEvent",
        json!({
            "type": "keyUp",
            "key": k.key,
            "code": k.code,
            "windowsVirtualKeyCode": k.vk,
            "nativeVirtualKeyCode": k.vk,
            "modifiers": k.cdp_modifiers(),
        }),
    )
    .await
    .map(|_| ())
}

/// Scarica un URL con i cookie della sessione dell'account e senza i limiti CORS della
/// pagina (come session.fetch di Electron): Network.loadNetworkResource + IO.read.
pub async fn fetch_in_session(wv: &Webview, url: &str) -> Result<Fetched, String> {
    let tree = cdp(wv, "Page.getFrameTree", json!({})).await?;
    let frame_id = tree["frameTree"]["frame"]["id"].as_str().unwrap_or_default().to_string();
    let r = cdp(
        wv,
        "Network.loadNetworkResource",
        json!({
            "frameId": frame_id,
            "url": url,
            "options": { "disableCache": false, "includeCredentials": true }
        }),
    )
    .await?;
    let res = &r["resource"];
    if res["success"].as_bool() != Some(true) {
        let status = res["httpStatusCode"].as_f64().map(|s| format!("HTTP {s}"));
        let net = res["netErrorName"].as_str().map(str::to_string);
        return Err(status.or(net).unwrap_or_else(|| "richiesta fallita".into()));
    }
    let status = res["httpStatusCode"].as_f64().unwrap_or(200.0);
    if status >= 400.0 {
        return Err(format!("HTTP {status}"));
    }
    let handle = res["stream"].as_str().ok_or("risposta senza contenuto")?.to_string();
    let header = |name: &str| -> Option<String> {
        res["headers"].as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|(_, v)| v.as_str()).map(str::to_string)
    };
    let mime = header("content-type").unwrap_or_default().split(';').next().unwrap_or_default().trim().to_string();
    let disposition = header("content-disposition");

    let mut bytes = Vec::new();
    loop {
        let chunk = cdp(wv, "IO.read", json!({ "handle": handle, "size": 1 << 20 })).await?;
        let data = chunk["data"].as_str().unwrap_or_default();
        if chunk["base64Encoded"].as_bool() == Some(true) {
            bytes.extend(base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())?);
        } else {
            bytes.extend_from_slice(data.as_bytes());
        }
        if bytes.len() > MAX_BYTES {
            let _ = cdp(wv, "IO.close", json!({ "handle": handle })).await;
            return Err(format!("file troppo grande (oltre {MAX_BYTES} byte)"));
        }
        if chunk["eof"].as_bool() != Some(false) {
            break;
        }
    }
    let _ = cdp(wv, "IO.close", json!({ "handle": handle })).await;
    Ok(Fetched { bytes, mime, disposition })
}

/// Mentre l'assistente naviga, la richiesta "Vuoi uscire dalla pagina?" viene accettata
/// da sola: i dialog predefiniti si spengono e ScriptDialogOpening risponde al loro posto.
pub async fn set_unload_bypass(wv: &Webview, on: bool) {
    let _ = wv.with_webview(move |pw| unsafe {
        if let Ok(settings) = core_of(&pw).and_then(|c| c.Settings()) {
            let _ = settings.SetAreDefaultScriptDialogsEnabled(!on);
        }
    });
}

fn web_error_message(status: i32) -> &'static str {
    match status {
        1..=5 => "Il certificato di sicurezza del sito non è valido.",
        6 | 12 => "Impossibile raggiungere il server.",
        7 => "Il server non ha risposto in tempo.",
        8 => "Il server ha inviato una risposta non valida.",
        9 | 10 | 11 => "La connessione si è interrotta. Controlla la rete e riprova.",
        13 => "Indirizzo non trovato: controlla di averlo scritto bene.",
        15 => "Troppi reindirizzamenti.",
        17 | 18 => "Il sito richiede credenziali di accesso.",
        _ => "Si è verificato un errore imprevisto durante il caricamento.",
    }
}

fn source(core: &ICoreWebView2) -> String {
    unsafe {
        let mut p = PWSTR::null();
        if core.Source(&mut p).is_ok() {
            take_pwstr(p)
        } else {
            String::new()
        }
    }
}

fn history(core: &ICoreWebView2) -> (bool, bool) {
    unsafe {
        let mut back = BOOL::default();
        let mut forward = BOOL::default();
        let _ = core.CanGoBack(&mut back);
        let _ = core.CanGoForward(&mut forward);
        (back.as_bool(), forward.as_bool())
    }
}

fn pressed(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}

/// Scorciatoie premute mentre il focus è dentro una pagina: non arrivano all'interfaccia,
/// quindi vengono intercettate qui (come before-input-event in Electron).
fn shortcut_for(vk: u32, system: bool) -> Option<&'static str> {
    let ctrl = pressed(0x11);
    let shift = pressed(0x10);
    let alt = system || pressed(0x12);
    match vk {
        0x09 if ctrl => Some(if shift { "prev-tab" } else { "next-tab" }),
        0x22 if ctrl => Some("next-tab"),
        0x21 if ctrl => Some("prev-tab"),
        0x57 if ctrl => Some("close-tab"),
        0x52 if ctrl => Some("reload"),
        0x74 => Some("reload"),
        0x4C if ctrl => Some("focus-url"),
        0x25 if alt => Some("back"),
        0x27 if alt => Some("forward"),
        _ => None,
    }
}

/// Collega gli eventi nativi di WebView2 allo stato della scheda e all'interfaccia.
pub fn attach(core: &SharedCore, tab_id: &str, wv: &Webview) {
    let core = core.clone();
    let tab_id = tab_id.to_string();
    let _ = wv.with_webview(move |pw| unsafe {
        let Ok(wv2) = core_of(&pw) else { return };
        let controller = pw.controller();
        let mut token = 0i64;

        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, _| {
                    core.update_runtime(&tab, |r| r.loading = true);
                    core.emit_tab(&tab, "loading", json!({ "loading": true }));
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(sender) = sender else { return Ok(()) };
                    let url = source(&sender);
                    let (back, forward) = history(&sender);
                    core.update_runtime(&tab, |r| {
                        r.url = url.clone();
                        r.can_go_back = back;
                        r.can_go_forward = forward;
                        r.commits += 1;
                    });
                    core.emit_tab(&tab, "navigated", json!({ "url": url, "canGoBack": back, "canGoForward": forward }));
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(sender) = sender else { return Ok(()) };
                    let (back, forward) = history(&sender);
                    core.update_runtime(&tab, |r| {
                        r.can_go_back = back;
                        r.can_go_forward = forward;
                    });
                    core.emit_tab(&tab, "history", json!({ "canGoBack": back, "canGoForward": forward }));
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    let (Some(sender), Some(args)) = (sender, args) else { return Ok(()) };
                    let mut ok = BOOL::default();
                    let _ = args.IsSuccess(&mut ok);
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    let _ = args.WebErrorStatus(&mut status);
                    let url = source(&sender);
                    core.update_runtime(&tab, |r| r.loading = false);
                    core.emit_tab(&tab, "loading", json!({ "loading": false }));
                    if !ok.as_bool() && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        core.update_runtime(&tab, |r| r.commits += 1);
                        core.emit_tab(
                            &tab,
                            "failed",
                            json!({ "code": status.0, "message": web_error_message(status.0), "url": url }),
                        );
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(sender) = sender else { return Ok(()) };
                    let mut p = PWSTR::null();
                    let title = if sender.DocumentTitle(&mut p).is_ok() { take_pwstr(p) } else { String::new() };
                    core.update_runtime(&tab, |r| r.title = title.clone());
                    core.emit_tab(&tab, "title", json!({ "title": title }));
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |sender, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    let _ = args.ProcessFailedKind(&mut kind);
                    if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                        || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                    {
                        let url = sender.map(|s| source(&s)).unwrap_or_default();
                        core.update_runtime(&tab, |r| r.loading = false);
                        core.emit_tab(&tab, "crashed", json!({ "url": url }));
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let (core, tab) = (core.clone(), tab_id.clone());
            let _ = wv2.add_ScriptDialogOpening(
                &ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
                    let _ = args.Kind(&mut kind);
                    if kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD && core.lock().agent_navigating.contains(&tab) {
                        let _ = args.Accept();
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
        {
            let core = core.clone();
            let _ = controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    let _ = args.KeyEventKind(&mut kind);
                    let system = kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && !system {
                        return Ok(());
                    }
                    let mut vk = 0u32;
                    let _ = args.VirtualKey(&mut vk);
                    if let Some(shortcut) = shortcut_for(vk, system) {
                        let _ = args.SetHandled(true);
                        core.emit_ui("shortcut", shortcut.to_string());
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
    });
}
