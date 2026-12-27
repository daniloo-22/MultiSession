# MultiSession

Mini browser desktop a schede: ogni account vive in una sessione isolata e persistente, così puoi
tenere aperte più caselle webmail dello stesso provider senza login/logout. Gli account sono
raggruppati in ambienti e Claude può leggere e usare le schede tramite MCP.

Questa è la versione in Rust ([Tauri 2](https://tauri.app)): stessa interfaccia della versione
Electron (React + Tailwind v4 + shadcn/ui, stessi colori, stesse finestre), ma finestra, schede,
salvataggio e strumenti per Claude sono in Rust e le pagine usano il motore web di sistema
(WebView2 su Windows). L'installer pesa pochi MB invece di ~100 e l'app parte e consuma molto meno.

## Requisiti

- Node.js 22 o superiore
- Rust stabile (`rustup`)
- Windows 10/11 con WebView2 (già presente su Windows 11; l'installer lo scarica se manca)

## Avvio e build

```bash
npm install
npm run dev      # interfaccia con ricarica automatica + app Rust
npm run build    # installer in src-tauri/target/release/bundle/nsis/
```

| Comando             | Cosa fa                                              |
| ------------------- | ---------------------------------------------------- |
| `npm run dev`       | Avvia l'app in sviluppo (Vite + Tauri)               |
| `npm run build`     | Compila l'app e crea l'installer NSIS                |
| `npm run typecheck` | Controllo dei tipi dell'interfaccia                  |

Ogni push sul ramo `rust-tauri` fa partire la GitHub Action "Windows (build e prova)": compila
l'installer, avvia l'app vera e prova tutti gli strumenti per Claude su una pagina locale
([scripts/e2e.py](scripts/e2e.py)). L'installer si scarica dagli artifact della run.

## Dove finiscono i dati

Stessa cartella e stessi file della versione Electron (`%APPDATA%\MultiSession` su Windows), quindi
ambienti, account e schede già configurati si ritrovano. I login invece vanno rifatti una volta:
il motore è diverso.

| File / cartella       | Contenuto                                                                 |
| --------------------- | ------------------------------------------------------------------------- |
| `environments.json`   | Ambienti: id, nome, colore                                                |
| `accounts.json`       | Account: id, nome, URL di partenza, colore, ambiente                      |
| `session-state.json`  | Schede aperte, ambiente attivo e ultima scheda di ogni ambiente           |
| `preferences.json`    | Tema chiaro/scuro e accesso assistente                                    |
| `window-state.json`   | Posizione, dimensione e stato massimizzato della finestra                 |
| `WebView2/`           | Un profilo WebView2 per account: cookie, localStorage, IndexedDB, cache   |

Scritture atomiche (file temporaneo + rename), autosave dopo ~400 ms e salvataggio finale alla
chiusura. I cookie di sessione vengono riscritti come persistenti (30 giorni) così i login come
quello di Libero Mail restano dopo il riavvio.

## Collegare Claude (MCP)

Con l'accesso attivo (icona robot nella barra strumenti) l'app apre un server solo su `127.0.0.1`,
porta casuale e token nuovo a ogni avvio, scritti in `agent-endpoint.json`. Il server MCP è lo
stesso eseguibile con `--mcp`: non serve più Node.

```bash
claude mcp add multisession --scope user -- "%LOCALAPPDATA%\MultiSession\MultiSession.exe" --mcp
```

(il percorso è quello dell'installazione di default; se l'hai installata altrove usa quel percorso).

Per la chat dell'app desktop di Claude, in `claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "multisession": {
      "command": "C:\\Users\\Danil\\AppData\\Local\\MultiSession\\MultiSession.exe",
      "args": ["--mcp"]
    }
  }
}
```

Strumenti: `list_accounts`, `list_tabs`, `open_tab`, `select_tab`, `close_tab`, `navigate`,
`get_page_text`, `read_page`, `find`, `click`, `type`, `press_key`, `scroll`, `screenshot`,
`javascript`, `save_file`, `list_downloads`. Stessi nomi, argomenti e risposte della versione
Electron. Su Windows mouse, tastiera e screenshot passano dal DevTools Protocol di WebView2:
eventi veri che arrivano anche alle schede in background e con la finestra coperta.

Attenzione: con l'accesso attivo qualsiasi programma che gira col tuo utente può leggere il token
e comandare le schede. Spegni l'accesso quando non ti serve.

`MULTISESSION_USER_DATA=<cartella>` fa usare all'app (e a `--mcp`) una cartella dati separata.

## Scorciatoie

| Tasto                          | Azione                    |
| ------------------------------ | ------------------------- |
| `Ctrl+Tab` / `Ctrl+Shift+Tab`  | Scheda successiva / precedente |
| `Ctrl+PagGiù` / `Ctrl+PagSu`   | Scheda successiva / precedente |
| `Ctrl+W`                       | Chiudi scheda             |
| `Ctrl+R` / `F5`                | Ricarica                  |
| `Ctrl+L`                       | Vai alla barra indirizzi  |
| `Alt+←` / `Alt+→`              | Indietro / avanti         |
| Click centrale sulla scheda    | Chiudi scheda             |
| Click destro sulla scheda      | Menu della scheda         |

## Struttura

```
src/renderer/   interfaccia React (invariata, tranne il ponte verso Rust in lib/api.ts)
src/shared/     tipi condivisi
src-tauri/src/
  lib.rs        finestra, comandi, salvataggio stato e finestra
  tabs.rs       schede: webview native per account, layout, download, popup → scheda
  engine/       motore di ogni piattaforma (win.rs: WebView2 + DevTools Protocol)
  agent/        server locale per Claude e strumenti (page_agent.js gira nelle pagine)
  mcp.rs        server MCP su stdio (`MultiSession.exe --mcp`)
  storage.rs    file JSON di stato
```

## Note tecniche

- Le pagine sono webview native sopra l'interfaccia. Quando un menu, un tooltip, un dialog o un
  avviso cade sull'area pagine, la scheda attiva viene sostituita per un attimo da una sua
  immagine, così l'interfaccia resta sopra senza che a vista cambi niente.
- `window.open` e `target=_blank` aprono una scheda dello stesso account accanto a quella di origine.
- I download vanno subito in Download col nome vero, senza "Salva con nome".
- Login Google: Google può bloccare l'accesso dai browser incorporati.
