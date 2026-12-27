import { selectRuntime, useAppStore } from '@/store/app-store'

// Comandi per la scheda (webview nativa gestita da Rust), con la stessa forma dei metodi della
// <webview> di Electron usati da toolbar e scorciatoie.
export interface TabHandle {
  loadURL(url: string): void
  reload(): void
  stop(): void
  goBack(): void
  goForward(): void
  canGoBack(): boolean
  canGoForward(): boolean
  focus(): void
}

function handle(tabId: string): TabHandle {
  const runtime = () => selectRuntime(tabId)(useAppStore.getState())
  const tabs = window.api.tabs
  return {
    loadURL: (url) => {
      useAppStore.getState().setRuntime(tabId, { error: null })
      void tabs.navigate(tabId, url)
    },
    reload: () => {
      useAppStore.getState().setRuntime(tabId, { error: null })
      void tabs.reload(tabId)
    },
    stop: () => void tabs.stop(tabId),
    goBack: () => void tabs.back(tabId),
    goForward: () => void tabs.forward(tabId),
    canGoBack: () => runtime().canGoBack,
    canGoForward: () => runtime().canGoForward,
    focus: () => void tabs.focus(tabId)
  }
}

export const webviews = {
  get: (tabId: string | null): TabHandle | undefined =>
    tabId && useAppStore.getState().tabs.some((t) => t.id === tabId) ? handle(tabId) : undefined
}
