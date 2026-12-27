"""Prova end-to-end di MultiSession: avvia l'app vera con una cartella dati temporanea e una
pagina di prova locale, poi usa gli strumenti per Claude tramite `MultiSession --mcp`.

    python scripts/e2e.py path/to/MultiSession(.exe)
"""
import base64, functools, http.server, json, os, subprocess, sys, tempfile, threading, time
from pathlib import Path

exe = sys.argv[1]
here = Path(__file__).resolve().parent
out = Path('e2e-out').resolve(); out.mkdir(exist_ok=True)
data = Path(tempfile.mkdtemp(prefix='multisession-e2e-'))
downloads_check = []

handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(here / 'e2e-site'))
server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler)
port = server.server_address[1]
threading.Thread(target=server.serve_forever, daemon=True).start()
base = f'http://127.0.0.1:{port}'
# Seconda origine (porta diversa): come le immagini di ChatGPT su un altro dominio.
other = http.server.ThreadingHTTPServer(('127.0.0.1', 0), handler)
threading.Thread(target=other.serve_forever, daemon=True).start()
other_base = f'http://127.0.0.1:{other.server_address[1]}'

(data / 'accounts.json').write_text(json.dumps([
    {'id': '11111111-1111-4111-8111-111111111111', 'name': 'Prova', 'url': f'{base}/index.html', 'color': '#b9694e', 'envId': 'principale'},
    {'id': '22222222-2222-4222-8222-222222222222', 'name': 'Altro', 'url': f'{base}/second.html', 'color': '#4e7ab9', 'envId': 'principale'},
]))
env = dict(os.environ, MULTISESSION_USER_DATA=str(data))

app_log = open(out / 'app.log', 'w', encoding='utf-8')
app = subprocess.Popen([exe], env=dict(env, MULTISESSION_DEBUG='1'), stdout=app_log, stderr=subprocess.STDOUT)
endpoint = data / 'agent-endpoint.json'
for _ in range(120):
    if endpoint.exists():
        break
    time.sleep(0.5)
else:
    print('ERRORE: l\'app non ha avviato il server per Claude'); app.kill(); sys.exit(1)
time.sleep(6)  # caricamento delle pagine

mcp = subprocess.Popen([exe, '--mcp'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, text=True, encoding='utf-8')
seq = 0
def rpc(method, params=None):
    global seq
    seq += 1
    mcp.stdin.write(json.dumps({'jsonrpc': '2.0', 'id': seq, 'method': method, 'params': params or {}}) + '\n')
    mcp.stdin.flush()
    return json.loads(mcp.stdout.readline())

failures = []
log = []
def call(name, **args):
    res = rpc('tools/call', {'name': name, 'arguments': args})['result']
    texts = []
    for c in res.get('content', []):
        if c['type'] == 'text':
            texts.append(c['text'])
        else:
            path = out / f'{name}-{seq}.jpg'
            path.write_bytes(base64.b64decode(c['data']))
            texts.append(f'[immagine salvata in {path}]')
    text = '\n'.join(texts)
    log.append(f'--- {name} {json.dumps(args, ensure_ascii=False)}{" (ERRORE)" if res.get("isError") else ""}\n{text}')
    return text, bool(res.get('isError'))

def check(label, cond, detail=''):
    print(('OK   ' if cond else 'FAIL ') + label + ('' if cond else f'  -> {detail[:400]}'))
    if not cond:
        failures.append(label)

info = rpc('initialize', {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': 'e2e', 'version': '1'}})
check('initialize via --mcp', info.get('result', {}).get('serverInfo', {}).get('name') == 'multisession', str(info))
tools = rpc('tools/list')['result']['tools']
check('17 strumenti', len(tools) == 17, str(len(tools)))

t, e = call('list_tabs'); tabs = json.loads(t) if not e else []
check('due schede aperte all\'avvio', len(tabs) == 2, t)
t, e = call('get_page_text'); check('get_page_text', 'Benvenuto nella prova' in t and 'è' in t, t)
for _ in range(40):  # la finestra e la scheda attiva finiscono di prendere posto
    t, e = call('read_page')
    if 'textbox' in t:
        break
    time.sleep(0.5)
check('read_page con ref', 'textbox "Scrivi qui"' in t and 'button "Invia"' in t, t)
def ref_of(tree, needle):
    for line in tree.splitlines():
        if needle in line:
            return line.rsplit('[', 1)[1].rstrip(']')
box, btn = ref_of(t, 'textbox "Scrivi qui"'), ref_of(t, 'button "Invia"')
t, e = call('type', text='ciao mondo', ref=box); check('type (input reale)', not e and '10 caratteri' in t, t)
t, e = call('click', ref=btn); check('click con mouse reale', not e and 'simulato' not in t, t)
t, e = call('find', query='cliccato'); check('il click ha agito sulla pagina', 'cliccato ciao mondo' in t, t)
t, e = call('press_key', keys='ArrowDown'); check('press_key reale', not e and 'non sono arrivati' not in t, t)
t, e = call('find', query='tasto'); check('il tasto è arrivato alla pagina', 'tasto ArrowDown' in t, t)
t, e = call('type', text='Z', ref=box, clear=True); t2, _ = call('javascript', code="document.getElementById('q').value")
check('type con clear sostituisce il testo', t2.strip() == 'Z', t2)
t, e = call('screenshot'); check('screenshot', not e and 'immagine salvata' in t and 'Dimensioni' in t, t)
t, e = call('click', x=60, y=60); check('click per coordinate', not e, t)
t, e = call('scroll', direction='down', amount=5); check('scroll', 'posizione' in t, t)
t, e = call('javascript', code='document.title + " " + (40 + 2)'); check('javascript', t.strip() == 'Pagina di prova 42', t)
t, e = call('javascript', code='nonEsiste()'); check('javascript errore reale', e and 'nonEsiste' in t, t)
t, e = call('navigate', url=f'{base}/second.html'); check('navigate', 'Seconda pagina' in t, t)
t, e = call('navigate', url='back'); check('navigate back', 'Pagina di prova' in t, t)
t, e = call('read_page'); new_tab_link = ref_of(t, 'link "Apri in nuova"'); download_link = ref_of(t, 'link "Scarica il file"')
t, e = call('click', ref=new_tab_link); time.sleep(2)
t, e = call('list_tabs'); check('target=_blank apre una scheda dello stesso account', len(json.loads(t)) == 3 if not e else False, t)
t, e = call('select_tab', tab_id=tabs[0]['tabId']); check('select_tab', not e, t)
t, e = call('click', tab_id=tabs[0]['tabId'], ref=download_link); time.sleep(3)
t, e = call('list_downloads'); check('download dalla pagina in Download', 'file' in t and 'completed' in t, t)
for d in (json.loads(t) if t.startswith('[') else []):
    downloads_check.append(d.get('path'))
t, e = call('save_file', url=f'{base}/file.txt', path=str(out) + os.sep); check('save_file', 'Salvato' in t, t)
t, e = call('save_file', url=f'{other_base}/file.txt', path=str(out / 'altra-origine.txt'))
check('save_file da un\'altra origine (sessione della scheda)', 'Salvato' in t and (out / 'altra-origine.txt').exists(), t)
t, e = call('open_tab', account='Altro', background=True); check('open_tab', 'Scheda aperta' in t and 'Seconda pagina' in t, t)
t, e = call('get_page_text', tab_id=tabs[1]['tabId']); check('scheda in background leggibile', 'Sei arrivato' in t, t)
t, e = call('screenshot', tab_id=tabs[1]['tabId']); check('screenshot di una scheda in background', not e, t)
# Bozza non salvata: l'assistente naviga senza restare bloccato su "Vuoi uscire?".
call('select_tab', tab_id=tabs[0]['tabId'])
call('type', tab_id=tabs[0]['tabId'], text='bozza', ref=ref_of(call('read_page', tab_id=tabs[0]['tabId'])[0], 'textbox'), clear=True)
t, e = call('navigate', tab_id=tabs[0]['tabId'], url=f'{base}/second.html')
check('navigate salta "Vuoi uscire?"', 'Seconda pagina' in t and 'ignorata' not in t, t)

# Immagine dell'intera finestra, per vedere l'interfaccia su Windows.
if os.name == 'nt':
    subprocess.run(['powershell', '-NoProfile', '-Command',
        'Add-Type -AssemblyName System.Windows.Forms,System.Drawing;'
        '$b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds;'
        '$i=New-Object System.Drawing.Bitmap $b.Width,$b.Height;'
        '$g=[System.Drawing.Graphics]::FromImage($i);$g.CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size);'
        f'$i.Save("{(out / "desktop.jpg").resolve()}",[System.Drawing.Imaging.ImageFormat]::Jpeg)'], check=False)

# Con E2E_PRINT_IMAGES le immagini finiscono anche nel log (per vederle senza scaricare gli artifact).
if os.environ.get('E2E_PRINT_IMAGES'):
    for img in sorted(out.glob('*.jpg')):
        print(f'=====IMG {img.name}=====')
        print(base64.b64encode(img.read_bytes()).decode())
        print('=====END=====')

(out / 'log.txt').write_text('\n'.join(log), encoding='utf-8')
mcp.stdin.close()
app.kill()
app_log.close()
if failures:
    print('--- log dell\'app ---')
    print((out / 'app.log').read_text(encoding='utf-8', errors='replace')[-6000:])
for p in downloads_check:
    try:
        os.remove(p)
    except Exception:
        pass
print(f'\n{len(failures)} prove fallite' if failures else '\nTutte le prove passate')
sys.exit(1 if failures else 0)
