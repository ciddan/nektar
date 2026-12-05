import { cpSync, createReadStream, existsSync, statSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join, normalize, resolve, sep } from 'node:path'
import { defineConfig, type Plugin, type ProxyOptions } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'

// In development the page runs on Vite's server and the API calls go to nektar's server
// (python3 -m nektar, or cargo run -p nektar-server), which talks to flm serve. The Origin is
// rewritten to the server's own, so its page-only routes (/web/, /flm/) accept the calls.
const SERVER = process.env.NEKTAR_SERVER ?? 'http://127.0.0.1:8790'
const rewriteOrigin: ProxyOptions['configure'] = (proxy) => {
  proxy.on('proxyReq', (req) => {
    if (req.getHeader('origin')) req.setHeader('origin', SERVER)
  })
}

const proxied = ['/v1', '/health', '/profile', '/api', '/web', '/flm']

/** What pdf.js loads as it needs it, at /pdfjs/: character maps for some fonts' text, the
 * standard fonts, colour profiles, and decoders for some kinds of scanned images. */
function pdfjsAssets(): Plugin {
  const pdfjs = dirname(createRequire(import.meta.url).resolve('pdfjs-dist/package.json'))
  const folders = ['cmaps', 'standard_fonts', 'iccs', 'wasm']
  let outDir = ''
  return {
    name: 'pdfjs-assets',
    configResolved(config) {
      outDir = resolve(config.root, config.build.outDir)
    },
    writeBundle() {
      for (const folder of folders) {
        cpSync(join(pdfjs, folder), join(outDir, 'pdfjs', folder), { recursive: true })
      }
    },
    configureServer(server) {
      server.middlewares.use('/pdfjs', (req, res, next) => {
        const path = normalize(join(pdfjs, decodeURIComponent((req.url ?? '').split('?')[0]!)))
        const inside = folders.some((folder) => path.startsWith(join(pdfjs, folder) + sep))
        if (!inside || !existsSync(path) || !statSync(path).isFile()) return next()
        if (path.endsWith('.wasm')) res.setHeader('Content-Type', 'application/wasm')
        createReadStream(path).pipe(res)
      })
    },
  }
}

export default defineConfig({
  plugins: [svelte(), pdfjsAssets()],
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
    outDir: '../nektar/static', // served by nektar's server; not committed
    emptyOutDir: true,
    target: 'es2023',
  },
})
