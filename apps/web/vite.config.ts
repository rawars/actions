import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { fileURLToPath, URL } from 'node:url'
export default defineConfig({ plugins: [react(), tailwindcss()], server: { port: 5175, strictPort: true, proxy: { '/api': 'http://127.0.0.1:3001' } }, resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } } })
