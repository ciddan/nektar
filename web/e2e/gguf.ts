// Small GGUF files for the llama.cpp tests: a header with string values, and no tensors.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

function u32(n: number) {
  const bytes = Buffer.alloc(4)
  bytes.writeUInt32LE(n)
  return bytes
}

function u64(n: number) {
  const bytes = Buffer.alloc(8)
  bytes.writeBigUInt64LE(BigInt(n))
  return bytes
}

/** A GGUF string: its length, then its bytes. */
function ggufText(text: string) {
  const bytes = Buffer.from(text)
  return [u64(bytes.length), bytes]
}

/** A GGUF file's start: a header with these string values and no tensors. */
function writeGguf(path: string, pairs: Record<string, string>, padding = 0) {
  const entries = Object.entries(pairs)
  const parts: Buffer[] = [Buffer.from('GGUF'), u32(3), u64(0), u64(entries.length)]
  for (const [key, value] of entries) parts.push(...ggufText(key), u32(8), ...ggufText(value))
  // where a model's tensors would be; only the header is read
  parts.push(Buffer.alloc(padding))
  writeFileSync(path, Buffer.concat(parts))
}

/** A folder with a model the stand-in router lists, its projector, and one it doesn't. */
export function ggufFolder(dir: string) {
  mkdirSync(dir, { recursive: true })
  writeGguf(join(dir, 'gemma-4-26B-A4B-it-Q4_K_M.gguf'), {
    'general.architecture': 'gemma4',
    'general.name': 'Gemma 4 26B A4B',
    'general.basename': 'gemma-4',
    'general.size_label': '26B-A4B',
  })
  writeGguf(join(dir, 'mmproj-gemma-4-BF16.gguf'), {
    'general.architecture': 'clip',
    'general.type': 'mmproj',
  })
  writeGguf(join(dir, 'Tiny-Coder.gguf'), { 'general.architecture': 'llama' })
  return dir
}

/** An MTP draft for the folder's Gemma, for speculative decoding. */
export function addDraft(dir: string) {
  const path = join(dir, 'mtp-gemma-4-26B-A4B-it.gguf')
  writeGguf(path, { 'general.architecture': 'gemma4-assistant' })
  return path
}

/** A repository for the stand-in Hugging Face in `root`: unsloth/tiny-GGUF, with two
 * quantizations of a model, its projector, an MTP draft and a README. */
export function hfRepo(root: string) {
  const repo = join(root, 'unsloth', 'tiny-GGUF')
  mkdirSync(join(repo, 'MTP'), { recursive: true })
  const model = { 'general.architecture': 'llama', 'general.name': 'Tiny' }
  writeGguf(join(repo, 'tiny-Q4_K_M.gguf'), model, 64 * 1024)
  writeGguf(join(repo, 'tiny-Q8_0.gguf'), model, 128 * 1024)
  writeGguf(join(repo, 'mmproj-BF16.gguf'), {
    'general.architecture': 'clip',
    'general.type': 'mmproj',
  })
  writeGguf(join(repo, 'MTP', 'mtp-tiny.gguf'), { 'general.architecture': 'llama-assistant' })
  writeFileSync(join(repo, 'README.md'), '# tiny\n')
  return repo
}
