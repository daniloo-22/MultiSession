import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type {
  ControlCommand,
  ControlResult,
  DownloadNotice,
  LoadedState,
  OpenTabRequest,
  PersistedState,
  Shortcut,
  TabEvent
} from '@shared/types'

// Ponte verso il processo Rust: stessa forma della `window.api` del preload di Electron,
// così i componenti dell'interfaccia restano quelli di prima.

function subscribe<T>(event: string, listener: (payload: T) => void): () => void {
  let off: UnlistenFn | undefined
  let cancelled = false
  void listen<T>(event, (e) => listener(e.payload)).then((fn) => {
    if (cancelled) fn()
    else off = fn
  })
  return () => {
    cancelled = true
    off?.()
  }
}

const ua = navigator.userAgent
const platform = /Windows/i.test(ua) ? 'win32' : /Mac/i.test(ua) ? 'darwin' : 'linux'

export interface Rect {
  x: number
  y: number
  width: number
  height: number
}

const report = (what: string) => (err: unknown) => console.error(`[api] ${what}`, err)

// I comandi verso Rust sono asincroni e possono essere eseguiti in disordine: il layout porta
// un numero progressivo e Rust scarta quelli superati.
let layoutSeq = 0

const api = {
  platform,
  loadState: (): Promise<LoadedState> => invoke('load_state'),
  saveState: (state: PersistedState): Promise<void> => invoke<void>('save_state', { state }).catch(report('save_state')),
  clearSession: (accountId: string): Promise<void> => invoke('clear_session', { accountId }),
  quit: (): Promise<void> => invoke('app_quit'),
  onFlushState: (listener: () => void) => subscribe('flush-state', listener),

  onOpenTab: (listener: (req: OpenTabRequest) => void) => subscribe('open-tab', listener),
  onShortcut: (listener: (shortcut: Shortcut) => void) => subscribe('shortcut', listener),
  onTabEvent: (listener: (event: TabEvent) => void) => subscribe('tab-event', listener),

  onControlCommand: (listener: (command: ControlCommand) => void) => subscribe('control-command', listener),
  sendControlResult: (result: ControlResult): void => void invoke('control_result', { result }).catch(report('control_result')),
  onAgentActivity: (listener: (tabId: string) => void) => subscribe('agent-activity', listener),

  onDownloadDone: (listener: (notice: DownloadNotice) => void) => subscribe('download-done', listener),
  showInFolder: (path: string): void => void invoke('show_in_folder', { path }),

  tabs: {
    create: (tabId: string, accountId: string, url: string): Promise<void> =>
      invoke('tab_create', { tabId, accountId, url }),
    close: (tabId: string): Promise<void> => invoke<void>('tab_close', { tabId }).catch(report('tab_close')),
    layout: (rect: Rect, active: string | null, covered: boolean): Promise<void> =>
      invoke<void>('tabs_layout', { rect, active, covered, seq: ++layoutSeq }).catch(report('tabs_layout')),
    navigate: (tabId: string, url: string): Promise<void> =>
      invoke<void>('tab_navigate', { tabId, url }).catch(report('tab_navigate')),
    reload: (tabId: string): Promise<void> => invoke<void>('tab_reload', { tabId }).catch(report('tab_reload')),
    stop: (tabId: string): Promise<void> => invoke<void>('tab_stop', { tabId }).catch(report('tab_stop')),
    back: (tabId: string): Promise<void> => invoke<void>('tab_back', { tabId }).catch(report('tab_back')),
    forward: (tabId: string): Promise<void> => invoke<void>('tab_forward', { tabId }).catch(report('tab_forward')),
    focus: (tabId: string): Promise<void> => invoke<void>('tab_focus', { tabId }).catch(report('tab_focus')),
    snapshot: (tabId: string): Promise<string | null> => invoke<string | null>('tab_snapshot', { tabId }).catch(() => null)
  }
}

export type MultiSessionApi = typeof api

declare global {
  interface Window {
    api: MultiSessionApi
  }
}

window.api = api
