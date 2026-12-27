//! MultiSession in Rust (Tauri 2). L'interfaccia è la stessa della versione Electron
//! (React + Tailwind, stessi colori e componenti); finestra, schede, salvataggio dello stato
//! e controllo da parte di Claude sono in Rust.

pub mod agent;
pub mod core;
pub mod engine;
pub mod mcp;
pub mod paths;
pub mod storage;
pub mod tabs;

use crate::core::{ControlResult, Core, SharedCore, UI_LABEL, WINDOW_LABEL};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::webview::WebviewBuilder;
use tauri::window::{Color, WindowBuilder};
use tauri::{LogicalPosition, LogicalSize, Manager, State, WebviewUrl, WindowEvent};

static CLOSING: AtomicBool = AtomicBool::new(false);
static WINDOW_SAVE_GEN: AtomicU64 = AtomicU64::new(0);

/// Toni di --color-background (chiaro/scuro): niente lampo bianco all'avvio.
fn background(theme: &str) -> Color {
    if theme == "dark" {
        Color(0x26, 0x26, 0x24, 255)
    } else {
        Color(0xfa, 0xf9, 0xf5, 255)
    }
}

#[tauri::command]
fn load_state() -> storage::LoadedState {
    storage::load_state()
}

#[tauri::command]
fn save_state(core: State<'_, SharedCore>, state: storage::PersistedState) -> Result<(), String> {
    agent::set_enabled(core.inner(), state.preferences.agent_access);
    let changed = core.lock().theme != state.preferences.theme;
    if changed {
        core.lock().theme = state.preferences.theme.clone();
        if let Some(window) = core.app.get_window(WINDOW_LABEL) {
            let _ = window.set_background_color(Some(background(&state.preferences.theme)));
        }
    }
    storage::save_state(&state).map_err(|e| format!("salvataggio stato fallito: {e}"))
}

#[tauri::command]
fn control_result(core: State<'_, SharedCore>, result: ControlResult) {
    core.rpc_result(result);
}

/// Solo i file scaricati dall'app: l'interfaccia non può aprire percorsi arbitrari.
#[tauri::command]
fn show_in_folder(core: State<'_, SharedCore>, path: String) {
    if !core.lock().downloads.iter().any(|d| d.path == path) {
        return;
    }
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(&path).spawn();
    #[cfg(target_os = "linux")]
    if let Some(dir) = std::path::Path::new(&path).parent() {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

/// Chiamato dall'interfaccia dopo aver salvato l'ultimo stato, alla chiusura della finestra.
#[tauri::command]
async fn app_quit(core: State<'_, SharedCore>) -> Result<(), String> {
    quit(core.inner().clone()).await;
    Ok(())
}

async fn quit(core: SharedCore) {
    if CLOSING.swap(true, Ordering::SeqCst) {
        return;
    }
    save_window_state(&core);
    let _ = tokio::time::timeout(Duration::from_secs(3), tabs::persist_session_cookies(&core)).await;
    agent::stop();
    core.app.exit(0);
}

fn save_window_state(core: &SharedCore) {
    let Some(window) = core.app.get_window(WINDOW_LABEL) else { return };
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let mut state = storage::load_window_state();
    // Da massimizzata si tengono le dimensioni normali salvate prima.
    if !maximized {
        let scale = window.scale_factor().unwrap_or(1.0);
        if let (Ok(pos), Ok(size)) = (window.outer_position(), window.outer_size()) {
            let pos = pos.to_logical::<f64>(scale);
            let size = size.to_logical::<f64>(scale);
            state = Some(storage::WindowState {
                bounds: storage::Bounds { x: pos.x, y: pos.y, width: size.width, height: size.height },
                maximized: false,
            });
        }
    }
    if let Some(mut state) = state {
        state.maximized = maximized;
        storage::save_window_state(&state);
    }
}

fn schedule_window_save(core: &SharedCore) {
    let gen = WINDOW_SAVE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let core = core.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if WINDOW_SAVE_GEN.load(Ordering::SeqCst) == gen {
            save_window_state(&core);
        }
    });
}

/// La posizione salvata vale solo se cade ancora su un monitor collegato.
fn on_screen(window: &tauri::Window, b: &storage::Bounds) -> bool {
    window.available_monitors().unwrap_or_default().iter().any(|m| {
        let scale = m.scale_factor();
        let pos = m.position().to_logical::<f64>(scale);
        let size = m.size().to_logical::<f64>(scale);
        b.x < pos.x + size.width && b.x + b.width > pos.x && b.y < pos.y + size.height && b.y + b.height > pos.y
    })
}

fn create_window(app: &tauri::App, core: &SharedCore, theme: &str) -> tauri::Result<()> {
    let saved = storage::load_window_state();
    let (width, height) = saved.map(|s| (s.bounds.width, s.bounds.height)).unwrap_or((1280.0, 820.0));

    let builder = WindowBuilder::new(app, WINDOW_LABEL)
        .title("MultiSession")
        .inner_size(width.max(640.0), height.max(420.0))
        .min_inner_size(640.0, 420.0)
        .background_color(background(theme))
        .visible(false);
    // Nessuna barra del titolo di sistema: la barra delle schede fa da barra del titolo,
    // con i pulsanti della finestra disegnati dall'interfaccia.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false).shadow(true);
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);

    let window = builder.build()?;
    // Mai più grande dello schermo (barra delle applicazioni esclusa).
    let mut too_big = false;
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let area = monitor.work_area().size.to_logical::<f64>(scale);
        if width > area.width || height > area.height {
            too_big = true;
            let w = width.min(area.width * 0.92).max(640.0);
            let h = height.min(area.height * 0.92).max(420.0);
            let _ = window.set_size(LogicalSize::new(w, h));
        }
    }
    match saved {
        Some(s) if !too_big && on_screen(&window, &s.bounds) => {
            let _ = window.set_position(LogicalPosition::new(s.bounds.x, s.bounds.y));
        }
        _ => {
            let _ = window.center();
        }
    }

    let scale = window.scale_factor().unwrap_or(1.0);
    let size = window.inner_size()?.to_logical::<f64>(scale);
    let ui = WebviewBuilder::new(UI_LABEL, WebviewUrl::App("index.html".into()))
        .background_color(background(theme))
        .auto_resize();
    window.add_child(ui, LogicalPosition::new(0.0, 0.0), LogicalSize::new(size.width, size.height))?;

    if saved.map(|s| s.maximized).unwrap_or(false) {
        let _ = window.maximize();
    }
    let _ = window.show();

    let core_events = core.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => schedule_window_save(&core_events),
        WindowEvent::CloseRequested { api, .. } => {
            if CLOSING.load(Ordering::SeqCst) {
                return;
            }
            // L'interfaccia salva l'ultimo stato e poi chiama app_quit; se non risponde si
            // chiude comunque (lo stato è già su disco a meno degli ultimi 400 ms).
            api.prevent_close();
            core_events.emit_ui("flush-state", ());
            let core = core_events.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                quit(core).await;
            });
        }
        _ => {}
    });
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        // Due istanze si sovrascriverebbero a vicenda i file di stato.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_window(WINDOW_LABEL) {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .invoke_handler(tauri::generate_handler![
            load_state,
            save_state,
            control_result,
            show_in_folder,
            app_quit,
            tabs::tab_create,
            tabs::tab_close,
            tabs::tabs_layout,
            tabs::tab_navigate,
            tabs::tab_reload,
            tabs::tab_stop,
            tabs::tab_back,
            tabs::tab_forward,
            tabs::tab_focus,
            tabs::tab_snapshot,
            tabs::clear_session,
        ])
        .setup(|app| {
            let _ = std::fs::create_dir_all(paths::user_data_dir());
            let core = Core::new(app.handle().clone());
            app.manage(core.clone());

            let loaded = storage::load_state();
            core.lock().theme = loaded.preferences.theme.clone();
            create_window(app, &core, &loaded.preferences.theme)?;
            agent::set_enabled(&core, loaded.preferences.agent_access);

            // Cookie di sessione resi persistenti a intervalli (e alla chiusura).
            let cookies = core.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    tabs::persist_session_cookies(&cookies).await;
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("errore all'avvio di MultiSession")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                agent::stop();
            }
        });
}
