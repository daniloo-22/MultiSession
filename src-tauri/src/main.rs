// Nessuna console su Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `MultiSession.exe --mcp`: server MCP su stdio per Claude, senza aprire finestre.
    if std::env::args().any(|a| a == "--mcp") {
        multisession_lib::mcp::run();
        return;
    }
    multisession_lib::run();
}
