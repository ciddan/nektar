// A stand-in for LoraManager, in ComfyUI, as far as Nektar adds LoRAs with it: its LoRAs are the
// files in a folder.
import { readdirSync } from 'node:fs'
import { createServer } from 'node:http'
import { basename, dirname, join } from 'node:path'

export async function fakeLoraManager(root: string) {
  const loras = () =>
    readdirSync(root, { recursive: true, encoding: 'utf8' })
      .filter((path) => path.endsWith('.safetensors'))
      .map((path) => ({
        file_name: basename(path, '.safetensors'),
        file_path: join(root, path),
        folder: dirname(path) === '.' ? '' : dirname(path),
      }))
  const manager = {
    url: '',
    /** what it was told its LoRAs are */
    told: [] as Record<string, unknown>[],
    /** how many previews were replaced */
    previews: 0,
    close: () => {},
  }
  const server = createServer(async (req, res) => {
    let body = ''
    for await (const chunk of req.setEncoding('latin1')) body += chunk
    const { pathname, searchParams } = new URL(req.url ?? '/', 'http://localhost')
    const answers: Record<string, (() => unknown) | undefined> = {
      roots: () => ({ success: true, roots: [root] }),
      folders: () => ({ folders: [...new Set(loras().map((lora) => lora.folder))] }),
      scan: () => ({ status: 'success' }),
      list: () => {
        const search = searchParams.get('search') ?? ''
        const items = loras().filter((lora) => lora.file_name.includes(search))
        return { items, total: items.length, total_pages: 1 }
      },
      'save-metadata': () => {
        manager.told.push(JSON.parse(body))
        return { success: true }
      },
      'replace-preview': () => {
        manager.previews++
        return { success: true }
      },
    }
    const answer = answers[pathname.replace('/api/lm/loras/', '')]
    res.statusCode = answer ? 200 : 404
    res.setHeader('content-type', 'application/json')
    res.end(JSON.stringify(answer?.() ?? {}))
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  if (!address || typeof address === 'string') throw new Error('no address')
  manager.url = `http://127.0.0.1:${address.port}`
  manager.close = () => server.close()
  return manager
}
