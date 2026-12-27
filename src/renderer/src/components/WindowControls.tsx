import { useEffect, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { cn } from '@/lib/utils'

// Pulsanti della finestra disegnati come quelli di Windows 11 (la barra delle schede fa da
// barra del titolo): stessa altezza della barra, stessi toni del tema.

const glyph = 'size-[10px] shrink-0'

function Minimize() {
  return (
    <svg viewBox="0 0 10 10" className={glyph} aria-hidden>
      <path d="M0 5h10" stroke="currentColor" strokeWidth="1" />
    </svg>
  )
}

function Maximize() {
  return (
    <svg viewBox="0 0 10 10" className={glyph} aria-hidden>
      <rect x="0.5" y="0.5" width="9" height="9" rx="1" fill="none" stroke="currentColor" strokeWidth="1" />
    </svg>
  )
}

function Restore() {
  return (
    <svg viewBox="0 0 10 10" className={glyph} aria-hidden>
      <rect x="0.5" y="2.5" width="7" height="7" rx="1" fill="none" stroke="currentColor" strokeWidth="1" />
      <path d="M2.5 2.5V1.5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" fill="none" stroke="currentColor" strokeWidth="1" />
    </svg>
  )
}

function Close() {
  return (
    <svg viewBox="0 0 10 10" className={glyph} aria-hidden>
      <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="currentColor" strokeWidth="1" />
    </svg>
  )
}

const button =
  'flex h-12 w-[46px] items-center justify-center text-foreground transition-colors hover:bg-hover active:bg-active'

export function WindowControls() {
  const [maximized, setMaximized] = useState(false)

  useEffect(() => {
    const win = getCurrentWindow()
    const sync = (): void => void win.isMaximized().then(setMaximized)
    sync()
    const off = win.onResized(sync)
    return () => void off.then((fn) => fn())
  }, [])

  const win = getCurrentWindow()
  return (
    <div className="ml-1 flex shrink-0 self-start">
      <button type="button" aria-label="Riduci a icona" className={button} onClick={() => void win.minimize()}>
        <Minimize />
      </button>
      <button
        type="button"
        aria-label={maximized ? 'Ripristina' : 'Ingrandisci'}
        className={button}
        onClick={() => void win.toggleMaximize()}
      >
        {maximized ? <Restore /> : <Maximize />}
      </button>
      <button
        type="button"
        aria-label="Chiudi"
        className={cn(button, 'hover:bg-[#c42b1c] hover:text-[#ffffff] active:bg-[#c42b1c]/90')}
        onClick={() => void win.close()}
      >
        <Close />
      </button>
    </div>
  )
}

/** Trascinare lo spazio vuoto della barra sposta la finestra; doppio click la ingrandisce. */
export function startWindowDrag(e: React.MouseEvent): void {
  if (e.button !== 0) return
  const target = e.target as HTMLElement
  if (target.closest('button, [role="tab"], a, input, [role="menuitem"]')) return
  const win = getCurrentWindow()
  if (e.detail === 2) void win.toggleMaximize()
  else void win.startDragging()
}
