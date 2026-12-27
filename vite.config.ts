import { resolve } from 'node:path'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

const here = import.meta.dirname

// Interfaccia di MultiSession (React + Tailwind v4), servita da Tauri.
export default defineConfig({
  root: resolve(here, 'src/renderer'),
  base: './',
  clearScreen: false,
  resolve: {
    alias: {
      '@': resolve(here, 'src/renderer/src'),
      '@shared': resolve(here, 'src/shared')
    }
  },
  plugins: [react(), tailwindcss()],
  server: { port: 5173, strictPort: true },
  build: { outDir: resolve(here, 'dist'), emptyOutDir: true, target: 'es2022' }
})
