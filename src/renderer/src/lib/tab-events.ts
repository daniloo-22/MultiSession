import type { TabEvent } from '@shared/types'
import { useAppStore } from '@/store/app-store'

/** Stato vivo delle schede (caricamento, URL, titolo, errori) dagli eventi del motore. */
export function startTabEvents(): () => void {
  return window.api.onTabEvent((e: TabEvent) => {
    const { updateTab, setRuntime } = useAppStore.getState()
    switch (e.kind) {
      case 'loading':
        return setRuntime(e.tabId, e.loading ? { loading: true, error: null } : { loading: false })
      case 'navigated':
        // Le webmail sono SPA: conta anche l'URL in-page (hash/pushState), non solo i caricamenti.
        updateTab(e.tabId, { url: e.url })
        return setRuntime(e.tabId, { canGoBack: e.canGoBack, canGoForward: e.canGoForward })
      case 'history':
        return setRuntime(e.tabId, { canGoBack: e.canGoBack, canGoForward: e.canGoForward })
      case 'title':
        if (e.title) updateTab(e.tabId, { title: e.title })
        return
      case 'failed':
        // Come un browser: la barra indirizzi (e lo stato salvato) tengono l'URL che ha fallito.
        if (e.url) updateTab(e.tabId, { url: e.url })
        return setRuntime(e.tabId, { loading: false, error: { code: e.code, message: e.message, url: e.url } })
      case 'crashed':
        return setRuntime(e.tabId, {
          loading: false,
          error: { code: 0, message: 'La pagina si è interrotta in modo imprevisto.', url: e.url }
        })
    }
  })
}
