//! Server di controllo locale per gli assistenti (Claude Code, app desktop di Claude).
//! Ascolta solo su 127.0.0.1, porta casuale, token nuovo a ogni avvio; porta e token vanno in
//! `agent-endpoint.json` nella cartella dati, dove li legge il bridge MCP. Protocollo identico
//! alla versione Electron, quindi funziona anche il vecchio bridge Node.

pub mod tools;

use crate::core::SharedCore;
use crate::{paths, storage};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Response, Server};

const MAX_BODY: usize = 1024 * 1024;

pub struct AgentServer {
    server: Arc<Server>,
}

static RUNNING: Mutex<Option<AgentServer>> = Mutex::new(None);

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("generatore casuale non disponibile");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn set_enabled(core: &SharedCore, enabled: bool) {
    if enabled {
        start(core)
    } else {
        stop()
    }
}

pub fn start(core: &SharedCore) {
    let mut running = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
    if running.is_some() {
        return;
    }
    let server = match Server::http("127.0.0.1:0") {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("[agent] impossibile avviare il server: {e}");
            return;
        }
    };
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let token = random_token();
    let endpoint = json!({ "port": port, "token": token, "pid": std::process::id() });
    if let Err(e) = storage::write_json(&paths::file(paths::AGENT_ENDPOINT_FILE), &endpoint) {
        eprintln!("[agent] impossibile scrivere {}: {e}", paths::AGENT_ENDPOINT_FILE);
    }

    let accept = server.clone();
    let core = core.clone();
    std::thread::spawn(move || {
        for request in accept.incoming_requests() {
            let core = core.clone();
            let token = token.clone();
            std::thread::spawn(move || handle(core, request, port, &token));
        }
    });
    *running = Some(AgentServer { server });
}

pub fn stop() {
    if let Some(running) = RUNNING.lock().unwrap_or_else(|p| p.into_inner()).take() {
        running.server.unblock();
    }
    let _ = std::fs::remove_file(paths::file(paths::AGENT_ENDPOINT_FILE));
}

fn header(request: &tiny_http::Request, name: &str) -> Option<String> {
    request.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

fn handle(core: SharedCore, mut request: tiny_http::Request, port: u16, token: &str) {
    let reply = |request: tiny_http::Request, status: u16, body: Value| {
        let header = Header::from_bytes("content-type", "application/json").unwrap();
        let _ = request.respond(Response::from_string(body.to_string()).with_status_code(status).with_header(header));
    };

    if *request.method() != Method::Post || request.url() != "/call" {
        return reply(request, 404, json!({ "ok": false, "error": "not found" }));
    }
    // I browser mandano sempre Origin nelle POST cross-site; il controllo su Host ferma il DNS rebinding.
    let given = header(&request, "authorization").unwrap_or_default();
    let given = given.strip_prefix("Bearer ").unwrap_or(&given);
    let authorized = header(&request, "origin").is_none()
        && header(&request, "host").as_deref() == Some(format!("127.0.0.1:{port}").as_str())
        && constant_time_eq(given.as_bytes(), token.as_bytes());
    if !authorized {
        return reply(request, 403, json!({ "ok": false, "error": "forbidden" }));
    }

    let mut body = Vec::new();
    let read_ok = request.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut body).is_ok();
    if !read_ok || body.len() > MAX_BODY {
        return reply(request, 200, json!({ "ok": false, "error": "richiesta troppo grande" }));
    }
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return reply(request, 200, json!({ "ok": false, "error": format!("JSON non valido: {e}") })),
    };
    let tool = parsed["tool"].as_str().unwrap_or_default().to_string();
    let args = parsed.get("args").cloned().unwrap_or_else(|| json!({}));

    let result = tauri::async_runtime::block_on(tools::call(&core, &tool, args));
    match result {
        Ok(content) => reply(request, 200, json!({ "ok": true, "content": content })),
        Err(tools::ToolError::Unknown) => reply(request, 404, json!({ "ok": false, "error": format!("tool sconosciuto: {tool}") })),
        Err(tools::ToolError::Message(e)) => reply(request, 200, json!({ "ok": false, "error": e })),
    }
}

use std::io::Read as _;
