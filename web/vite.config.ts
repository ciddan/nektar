import { defineConfig, type ProxyOptions } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'

// In development the page runs on Vite's server and the API calls go to nektar's Python
// server (python3 -m nektar), which talks to flm serve. The Origin is rewritten to the
// Python server's own, so its page-only routes (/web/, /doc/extract) accept the calls.
const SERVER = process.env.NEKTAR_SERVER ?? 'http://127.0.0.1:8790'
const rewriteOrigin: ProxyOptions['configure'] = (proxy) => {
  proxy.on('proxyReq', (req) => {
    if (req.getHeader('origin')) req.setHeader('origin', SERVER)
  })
}

const proxied = ['/v1', '/health', '/profile', '/api', '/web', '/doc', '/flm']

export default defineConfig({
  plugins: [svelte()],
  server: {
    proxy: Object.fromEntries(
      proxied.map((p) => [
        p,
        {
          target: SERVER,
          changeOrigin: true,
          configure: rewriteOrigin,
        },
      ]),
    ),
  },
  build: {
    outDir: '../nektar/static', // served by the Python server; not committed
    emptyOutDir: true,
    target: 'es2023',
  },
})
