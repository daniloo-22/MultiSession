import type { Shortcut } from '@shared/types'

const isMac = window.api.platform === 'darwin'

/** Scorciatoie premute con il focus nell'interfaccia (quelle dentro le pagine arrivano da Rust). */
export function shortcutFor(e: KeyboardEvent): Shortcut | null {
  const mod = isMac ? e.metaKey : e.ctrlKey
  const key = e.key.toLowerCase()
  if (mod && key === 'tab') return e.shiftKey ? 'prev-tab' : 'next-tab'
  if (mod && key === 'pagedown') return 'next-tab'
  if (mod && key === 'pageup') return 'prev-tab'
  if (mod && key === 'w') return 'close-tab'
  if ((mod && key === 'r') || key === 'f5') return 'reload'
  if (mod && key === 'l') return 'focus-url'
  if (e.altKey && key === 'arrowleft') return 'back'
  if (e.altKey && key === 'arrowright') return 'forward'
  return null
}
