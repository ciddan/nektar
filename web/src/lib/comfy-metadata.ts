// ComfyUI writes the graph that made a picture into the picture: the "prompt", the API form of
// the graph that ran (each node's type and settings by name, and its links to other nodes), and
// the "workflow", the editor's graph. A picture attached from ComfyUI brings its prompt as a
// document the model can read; the workflow only when there is no prompt, since its settings are
// unnamed lists among the editor's layout.
//
// Where ComfyUI puts them (comfy_api/latest/_ui.py, ImageSaveHelper), as JSON:
// - PNG: a tEXt chunk for each, its keyword the name ("prompt", "workflow");
// - animated PNG: a "comf" chunk for each, the name, a zero byte, then the JSON;
// - WebP: EXIF tags in the first IFD, "prompt:<json>" in Model (0x0110) and "workflow:<json>" in
//   Make (0x010f).
// Other tools write the same PNG chunks compressed (zTXt, iTXt): those are read too.
import { unzlibSync } from 'fflate'

/** a larger picture isn't looked into */
const MAX_BYTES = 64 << 20
/** what is read, the first found */
const NAMES = ['prompt', 'workflow']

export interface ComfyDoc {
  /** `<picture name>.comfyui-prompt.json` or `.comfyui-workflow.json` */
  name: string
  /** the JSON, without spaces between its parts */
  text: string
}

/** The ComfyUI graph in a PNG or WebP picture, as a document; null without one. */
export async function comfyDocument(file: File): Promise<ComfyDoc | null> {
  if (file.size > MAX_BYTES) return null
  const data = new Uint8Array(await file.arrayBuffer())
  const found = isPng(data) ? pngEntries(data) : isWebp(data) ? webpEntries(data) : new Map()
  const stem = file.name.replace(/\.[^.]*$/, '') || 'picture'
  for (const name of NAMES) {
    const text = found.get(name)
    const json = text === undefined ? null : compact(text)
    if (json) return { name: `${stem}.comfyui-${name}.json`, text: json }
  }
  return null
}

/** The JSON again without spaces. Python writes NaN where JSON can't: that is kept as written. */
function compact(text: string): string | null {
  try {
    const value: unknown = JSON.parse(text)
    return value && typeof value === 'object' ? JSON.stringify(value) : null
  } catch {
    return text.trimStart().startsWith('{') ? text.trim() : null
  }
}

const isPng = (data: Uint8Array) =>
  [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a].every((byte, i) => data[i] === byte)

const isWebp = (data: Uint8Array) =>
  ascii(data.subarray(0, 4)) === 'RIFF' && ascii(data.subarray(8, 12)) === 'WEBP'

/** A PNG's chunks: each a length, a type, the data and a checksum. */
function pngEntries(data: Uint8Array): Map<string, string> {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
  const found = new Map<string, string>()
  for (let at = 8; at + 8 <= data.length;) {
    const size = view.getUint32(at)
    const kind = ascii(data.subarray(at + 4, at + 8))
    const body = data.subarray(at + 8, at + 8 + size)
    if (kind === 'IEND' || body.length < size) break
    try {
      const entry = textChunk(kind, body)
      if (entry && !found.has(entry[0])) found.set(...entry)
    } catch {
      // a chunk that doesn't unpack: the others may
    }
    at += 12 + size
  }
  return found
}

/** A text chunk's name and text, if it is one of NAMES. Each starts with the name and a zero. */
function textChunk(kind: string, body: Uint8Array): [string, string] | null {
  if (!['tEXt', 'zTXt', 'iTXt', 'comf'].includes(kind)) return null
  const end = body.indexOf(0)
  const name = latin1(body.subarray(0, Math.max(end, 0)))
  if (end < 1 || !NAMES.includes(name)) return null
  const rest = body.subarray(end + 1)
  switch (kind) {
    case 'zTXt': // the compression method, then zlib
      return [name, latin1(unzlibSync(rest.subarray(1)))]
    case 'iTXt': {
      // compressed or not, the method, a language and a translated name (each ending in a zero),
      // then UTF-8
      const language = rest.indexOf(0, 2)
      const translated = language < 0 ? -1 : rest.indexOf(0, language + 1)
      if (translated < 0) return null
      const text = rest.subarray(translated + 1)
      return [name, utf8(rest[0] ? unzlibSync(text) : text)]
    }
    default: // tEXt, comf
      return [name, latin1(rest)]
  }
}

/** A WebP's chunks: each a type, a little-endian length and the data, padded to an even length. */
function webpEntries(data: Uint8Array): Map<string, string> {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
  for (let at = 12; at + 8 <= data.length;) {
    const size = view.getUint32(at + 4, true)
    if (ascii(data.subarray(at, at + 4)) === 'EXIF')
      return exifEntries(data.subarray(at + 8, at + 8 + size))
    at += 8 + size + (size % 2)
  }
  return new Map()
}

/** The text tags of EXIF's first IFD that read "<name>:<json>". */
function exifEntries(exif: Uint8Array): Map<string, string> {
  const found = new Map<string, string>()
  const tiff = ascii(exif.subarray(0, 6)) === 'Exif\0\0' ? exif.subarray(6) : exif
  const order = ascii(tiff.subarray(0, 2))
  if (order !== 'II' && order !== 'MM') return found
  const little = order === 'II'
  const view = new DataView(tiff.buffer, tiff.byteOffset, tiff.byteLength)
  try {
    const ifd = view.getUint32(4, little)
    const count = view.getUint16(ifd, little)
    for (let i = 0; i < count; i++) {
      const entry = ifd + 2 + i * 12
      const ASCII = 2
      if (view.getUint16(entry + 2, little) !== ASCII) continue
      const size = view.getUint32(entry + 4, little)
      // up to four bytes sit in the entry itself; longer ones where it points
      const start = size <= 4 ? entry + 8 : view.getUint32(entry + 8, little)
      const text = utf8(tiff.subarray(start, start + size)).replace(/\0+$/, '')
      const colon = text.indexOf(':')
      const name = text.slice(0, colon)
      if (colon > 0 && NAMES.includes(name) && !found.has(name))
        found.set(name, text.slice(colon + 1))
    }
  } catch {
    // an IFD that runs past the chunk: what was read stands
  }
  return found
}

const ascii = (bytes: Uint8Array) => String.fromCharCode(...bytes)
const latin1 = (bytes: Uint8Array) => new TextDecoder('latin1').decode(bytes)
const utf8 = (bytes: Uint8Array) => new TextDecoder().decode(bytes)
