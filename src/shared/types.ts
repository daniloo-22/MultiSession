/** A workspace grouping accounts and their tabs (e.g. "ChatGPT", "Scuola"). */
export interface Environment {
  id: string
  name: string
  color: string
}

export interface Account {
  id: string
  name: string
  url: string
  color: string
  envId: string
}

export interface SavedTab {
  id: string
  accountId: string
  url: string
  title: string
}

export interface SessionState {
  /** All tabs of every environment, in display order */
  tabs: SavedTab[]
  /** Index of the active tab in `tabs` (kept for older versions) */
  activeIndex: number
  activeEnvId?: string
  /** Last active tab of each environment, so switching back lands where you were */
  activeTabByEnv?: Record<string, string>
}

export type Theme = 'light' | 'dark'

export interface Preferences {
  theme: Theme
  /** Local MCP control server for AI assistants */
  agentAccess: boolean
}

export interface PersistedState {
  environments: Environment[]
  accounts: Account[]
  session: SessionState
  preferences: Preferences
}

export interface LoadedState {
  environments: Environment[]
  accounts: Account[]
  /** null when session-state.json does not exist yet */
  session: SessionState | null
  preferences: Preferences
}

export interface OpenTabRequest {
  /** Tab whose page asked for the new window (window.open, target=_blank) */
  sourceTabId: string
  url: string
  /** ctrl/middle-click: open without switching to it */
  background: boolean
}

export type Shortcut =
  | 'next-tab'
  | 'prev-tab'
  | 'close-tab'
  | 'reload'
  | 'focus-url'
  | 'back'
  | 'forward'

/** Live events of a tab's page, sent by the Rust side. */
export type TabEvent =
  | { tabId: string; kind: 'loading'; loading: boolean }
  | { tabId: string; kind: 'navigated'; url: string; canGoBack: boolean; canGoForward: boolean }
  | { tabId: string; kind: 'history'; canGoBack: boolean; canGoForward: boolean }
  | { tabId: string; kind: 'title'; title: string }
  | { tabId: string; kind: 'failed'; code: number; message: string; url: string }
  | { tabId: string; kind: 'crashed'; url: string }

export interface DownloadNotice {
  filename: string
  path: string
  state: 'completed' | 'cancelled' | 'interrupted' | 'progressing'
}

export const DEFAULT_PREFERENCES: Preferences = { theme: 'light', agentAccess: true }

export interface AgentTabInfo {
  tabId: string
  environment: string
  accountId: string
  accountName: string
  title: string
  url: string
  active: boolean
  loading: boolean
}

/** MCP-shaped content, passed through as-is by the bridge. */
export type AgentContent =
  | { type: 'text'; text: string }
  | { type: 'image'; data: string; mimeType: string }

export type ControlCommand =
  | { id: number; cmd: 'list' | 'accounts' }
  | {
      id: number
      cmd: 'open'
      args: { account: string; environment?: string; url?: string; background: boolean }
    }
  | { id: number; cmd: 'select' | 'close'; args: { tabId: string } }

export interface ControlResult {
  id: number
  ok: boolean
  value?: unknown
  error?: string
}

export const DEFAULT_ENVIRONMENT: Environment = { id: 'principale', name: 'Principale', color: '#b9694e' }

