import { useEffect } from 'react'
import { RotateCw, TriangleAlert } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'
import { webviews } from '@/lib/webviews'
import { selectRuntime, useAppStore, type Tab } from '@/store/app-store'

export function WebviewPane({ tab, active, snapshot }: { tab: Tab; active: boolean; snapshot: string | null }) {
  const error = useAppStore((s) => selectRuntime(tab.id)(s).error)

  // La pagina è una webview nativa creata da Rust sopra quest'area: qui si crea una volta e
  // non si tocca più. Riordinare le schede non la ricarica.
  useEffect(() => {
    const { setRuntime } = useAppStore.getState()
    const initialUrl = useAppStore.getState().tabs.find((t) => t.id === tab.id)?.url ?? tab.url
    setRuntime(tab.id, { loading: true })
    window.api.tabs.create(tab.id, tab.accountId, initialUrl).catch((err: unknown) =>
      setRuntime(tab.id, {
        loading: false,
        error: { code: 0, message: String(err), url: initialUrl }
      })
    )
    return () => void window.api.tabs.close(tab.id)
  }, [tab.id, tab.accountId])

  useEffect(() => {
    if (active) webviews.get(tab.id)?.focus()
  }, [active, tab.id])

  const retry = (): void => {
    const handle = webviews.get(tab.id)
    if (!handle || !error) return
    if (error.url) handle.loadURL(error.url)
    else handle.reload()
  }

  return (
    <div
      aria-hidden={!active}
      className={cn('absolute inset-0 bg-background', active ? 'z-10' : 'pointer-events-none z-0')}
    >
      {/* Mentre un menu o un dialog copre l'area pagine, la pagina viva viene nascosta e qui
          resta la sua immagine: a vista non cambia niente. */}
      {active && snapshot && !error && (
        <img src={snapshot} alt="" draggable={false} className="absolute inset-0 h-full w-full object-fill" />
      )}
      {error && (
        <div className="absolute inset-0 z-10 flex items-center justify-center bg-background p-8">
          <div className="flex max-w-md flex-col items-center gap-5 text-center">
            <div className="flex size-11 items-center justify-center rounded-full bg-hover">
              <TriangleAlert className="size-5 text-muted-foreground" />
            </div>
            <div className="flex flex-col gap-2">
              <h2 className="text-base font-medium">Pagina non disponibile</h2>
              <p className="text-sm leading-relaxed text-muted-foreground">{error.message}</p>
              {error.url && (
                <p className="truncate text-xs text-muted-foreground/80 select-text">{error.url}</p>
              )}
            </div>
            <Button variant="outline" onClick={retry}>
              <RotateCw />
              Riprova
            </Button>
            {error.code !== 0 && (
              <span className="text-xs text-muted-foreground/70">Codice errore {error.code}</span>
            )}
          </div>
        </div>
      )}
    </div>
  )
}
