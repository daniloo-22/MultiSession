import './lib/api'
import { createRoot } from 'react-dom/client'
import { App } from './App'
import './styles/globals.css'

// L'interfaccia non ha il menu contestuale del browser (come la versione Electron), tranne
// che nei campi di testo per copia e incolla.
document.addEventListener('contextmenu', (e) => {
  const target = e.target as HTMLElement | null
  if (!target?.closest('input, textarea, [contenteditable="true"]')) e.preventDefault()
})

// No StrictMode: its double-mounted effects would create every tab twice in dev.
createRoot(document.getElementById('root')!).render(<App />)
