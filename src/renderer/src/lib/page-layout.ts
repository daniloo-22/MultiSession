import { useEffect, useRef, useState, type RefObject } from 'react'
import { selectRuntime, useAppStore } from '@/store/app-store'

// Le pagine sono webview native sopra l'interfaccia: menu, tooltip, dialog e avvisi che
// cadono sull'area pagine resterebbero sotto. Quando uno di questi è aperto la scheda attiva
// viene nascosta e al suo posto si mostra un'immagine della pagina.

/** Qualcosa dell'interfaccia sta sopra l'area pagine (portali Radix o avvisi). */
function overlayOpen(): boolean {
  for (const el of Array.from(document.body.children)) {
    if (el.id === 'root' || el.tagName === 'SCRIPT') continue
    return true
  }
  return document.querySelector('[data-covers-pages]') !== null
}

function useOverlay(): boolean {
  const [open, setOpen] = useState(false)
  useEffect(() => {
    const update = (): void => setOpen(overlayOpen())
    const observer = new MutationObserver(update)
    observer.observe(document.body, { childList: true, subtree: true })
    update()
    return () => observer.disconnect()
  }, [])
  return open
}

/**
 * Dice a Rust dove sta l'area pagine e quale scheda mostrare; restituisce l'immagine da
 * mostrare al posto della scheda attiva mentre qualcosa la copre.
 */
export function usePageLayout(area: RefObject<HTMLElement | null>): string | null {
  const hydrated = useAppStore((s) => s.hydrated)
  const activeTabId = useAppStore((s) => s.activeTabId)
  const hasError = useAppStore((s) => Boolean(selectRuntime(s.activeTabId)(s).error))
  const overlay = useOverlay()
  const [rect, setRect] = useState({ x: 0, y: 0, width: 0, height: 0 })
  const [snapshot, setSnapshot] = useState<string | null>(null)
  const [covered, setCovered] = useState(false)
  const request = useRef(0)

  useEffect(() => {
    const el = area.current
    if (!el) return
    const measure = (): void => {
      const r = el.getBoundingClientRect()
      setRect((old) =>
        old.x === r.x && old.y === r.y && old.width === r.width && old.height === r.height
          ? old
          : { x: r.x, y: r.y, width: r.width, height: r.height }
      )
    }
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    window.addEventListener('resize', measure)
    measure()
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', measure)
    }
  }, [area, hydrated])

  // Prima si prende l'immagine, poi si nasconde la pagina: nessun lampo.
  useEffect(() => {
    const id = ++request.current
    if (!overlay || !activeTabId || hasError) {
      setCovered(false)
      const t = setTimeout(() => request.current === id && setSnapshot(null), 120)
      return () => clearTimeout(t)
    }
    void window.api.tabs.snapshot(activeTabId).then((image) => {
      if (request.current !== id) return
      setSnapshot(image)
      setCovered(true)
    })
    return undefined
  }, [overlay, activeTabId, hasError])

  useEffect(() => {
    if (rect.width < 1 || rect.height < 1) return // area pagine non ancora misurata
    void window.api.tabs.layout(rect, activeTabId, covered || hasError)
  }, [rect, activeTabId, covered, hasError])

  return covered ? snapshot : null
}
