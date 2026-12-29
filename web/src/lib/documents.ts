// Documents for the chat, read here in the page: the text of a PDF, Word, OpenDocument,
// PowerPoint, HTML or plain-text file, so the model reads it in the message. A PDF page with no
// text (a scan) comes back as a picture, for a model that reads images; at most SCAN_PAGES.
//
// PDFs go through pdf.js, loaded the first time one is attached, which parses them in a worker
// of its own. Office files are zip archives of XML: fflate unpacks the parts with the text, and
// DOMParser reads them.
import { unzipSync, type UnzipFileInfo } from 'fflate'
// Vite answers a ?url import with the file's URL, which the linter can't see.
// oxlint-disable-next-line import/default
import pdfWorkerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url'
import { errorMessage } from './util'

const MB = 1 << 20
const MAX_BYTES = 80 * MB
/** an Office part's text once unpacked */
const PART_MAX = 64 * MB
/** all of an Office file's unpacked parts together */
const ARCHIVE_MAX = 256 * MB
const SCAN_PAGES = 6
/** the longer side of a scanned page's picture, as for an attached photo */
const SCAN_SIDE = 1280
/** a PDF page with fewer characters than this is read as a scan */
const TEXT_MIN = 20
/** where pdf.js finds its character maps, fonts and decoders (copied there by vite.config.ts) */
const PDFJS_ASSETS = '/pdfjs/'

export interface DocText {
  name: string
  kind: 'pdf' | 'docx' | 'odt' | 'pptx' | 'html' | 'text'
  /** 0 for a file without pages */
  pages: number
  text: string
  /** data: URLs of scanned pages */
  images: string[]
  /** what the reader had to say, e.g. how many pages were scans */
  note: string
}

type Read = Omit<DocText, 'name'>

/** Reads a document's text, or throws an Error saying why it can't. */
export async function readDocument(file: File): Promise<DocText> {
  if (file.size > MAX_BYTES)
    throw new Error(`file too large (${file.size >> 20} MB, at most ${MAX_BYTES >> 20})`)
  const data = new Uint8Array(await file.arrayBuffer())
  const extension = /\.[^./]*$/.exec(file.name.toLowerCase())?.[0] ?? ''
  const read = await readAs(extension, data)
  const text = read.text.replaceAll('\0', '')
  if (!text.trim() && !read.images.length) throw new Error('the file has no text to read')
  return { ...read, text, name: file.name }
}

async function readAs(extension: string, data: Uint8Array): Promise<Read> {
  if (startsWith(data, '%PDF-') || extension === '.pdf') return readPdf(data)
  switch (extension) {
    case '.docx':
      return { ...noPages('docx'), text: readDocx(data) }
    case '.odt':
      return { ...noPages('odt'), text: readOdt(data) }
    case '.pptx':
      return readPptx(data)
    case '.html':
    case '.htm':
    case '.xhtml':
      return { ...noPages('html'), text: htmlText(decode(data)) }
    case '.doc':
    case '.xls':
    case '.ppt':
      throw new Error(`the old ${extension} format cannot be read: save it as ${extension}x or PDF`)
    default:
      return { ...noPages('text'), text: decode(data).trim() }
  }
}

const noPages = (kind: DocText['kind']): Read => ({
  kind,
  pages: 0,
  text: '',
  images: [],
  note: '',
})

function startsWith(data: Uint8Array, prefix: string): boolean {
  return [...prefix].every((c, i) => data[i] === c.charCodeAt(0))
}

/** Text in UTF-8 (a byte-order mark dropped), else Windows-1252. A file with NUL bytes near the
 * start isn't text. */
function decode(data: Uint8Array): string {
  if (data.subarray(0, 65536).includes(0))
    throw new Error('not a readable file (PDF, Word, OpenDocument, PowerPoint or text)')
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(data)
  } catch {
    return new TextDecoder('windows-1252').decode(data)
  }
}

// ------------------------------------------------------------------ PDF

async function readPdf(data: Uint8Array): Promise<Read> {
  const pdfjs = await import('pdfjs-dist')
  pdfjs.GlobalWorkerOptions.workerSrc = pdfWorkerUrl
  const loading = pdfjs.getDocument({
    data,
    cMapUrl: `${PDFJS_ASSETS}cmaps/`,
    standardFontDataUrl: `${PDFJS_ASSETS}standard_fonts/`,
    wasmUrl: `${PDFJS_ASSETS}wasm/`,
    iccUrl: `${PDFJS_ASSETS}iccs/`,
  })
  const pdf = await loading.promise.catch((e: unknown) => {
    throw new Error(`not a readable PDF (${errorMessage(e)})`, {
      cause: e,
    })
  })
  try {
    const parts: string[] = []
    const images: string[] = []
    let scans = 0
    for (let n = 1; n <= pdf.numPages; n++) {
      const page = await pdf.getPage(n)
      const content = await page.getTextContent()
      const text = content.items
        .map((item) => ('str' in item ? item.str + (item.hasEOL ? '\n' : '') : ''))
        .join('')
        .trim()
      if (text.length >= TEXT_MIN) {
        parts.push(`[Page ${n}]\n${text}`)
        continue
      }
      scans++
      if (images.length < SCAN_PAGES) {
        images.push(await pagePicture(page))
        parts.push(`[Page ${n}: a scan, attached as image no. ${images.length}]`)
      } else {
        parts.push(`[Page ${n}: a scan, not attached (over the ${SCAN_PAGES}-image limit)]`)
      }
    }
    const note = scans
      ? `${scans} ${scans === 1 ? 'page' : 'pages'} without text (scans): ` +
        `${images.length} attached as ${images.length === 1 ? 'an image' : 'images'}`
      : ''
    return { kind: 'pdf', pages: pdf.numPages, text: parts.join('\n\n'), images, note }
  } finally {
    await loading.destroy()
  }
}

/** A page as a JPEG data: URL, its longer side SCAN_SIDE. */
async function pagePicture(page: import('pdfjs-dist').PDFPageProxy): Promise<string> {
  const { width, height } = page.getViewport({ scale: 1 })
  const viewport = page.getViewport({ scale: SCAN_SIDE / Math.max(width, height, 1) })
  const canvas = document.createElement('canvas')
  canvas.width = Math.round(viewport.width)
  canvas.height = Math.round(viewport.height)
  await page.render({ canvas, viewport, background: 'white' }).promise
  return canvas.toDataURL('image/jpeg', 0.85)
}

// ------------------------------------------------------------------ Office

/** An Office file's parts, unpacked: only those `wanted`, each within PART_MAX and all within
 * ARCHIVE_MAX. The sizes are the ones the archive declares, which fflate unpacks at most. */
function unpack(data: Uint8Array, wanted: (name: string) => boolean): Record<string, string> {
  let left = ARCHIVE_MAX
  const take = (file: UnzipFileInfo) => {
    if (!wanted(file.name)) return false
    const size = Math.max(file.size, file.originalSize)
    if (size > PART_MAX || size > left)
      throw new Error(`document too large once decompressed (${file.name}: ${size >> 20} MB)`)
    left -= size
    return true
  }
  let parts: Record<string, Uint8Array>
  try {
    parts = unzipSync(data, { filter: take })
  } catch (e) {
    if (e instanceof Error && e.message.startsWith('document too large')) throw e
    throw new Error('not a readable document (a damaged archive)', { cause: e })
  }
  const decoder = new TextDecoder()
  return Object.fromEntries(
    Object.entries(parts).map(([name, bytes]) => [name, decoder.decode(bytes)]),
  )
}

/** An Office XML part. Office XML never has a document type, so one is refused before parsing:
 * no entity it declares is ever expanded. */
function parseXml(text: string): Element {
  if (/<!DOCTYPE|<!ENTITY/i.test(text)) throw new Error('invalid document (a DTD in its XML)')
  const xml = new DOMParser().parseFromString(text, 'application/xml')
  if (xml.getElementsByTagName('parsererror').length)
    throw new Error('not a readable document (its XML is damaged)')
  return xml.documentElement
}

function part(parts: Record<string, string>, name: string): string {
  const text = parts[name]
  if (text === undefined) throw new Error(`not a readable document (it has no ${name})`)
  return text
}

/** The element names that make up an Office XML part's text. */
interface XmlTextTags {
  paragraph: string
  text: string
  tab?: string
  breaks: string[]
  /** a table row and its cells, read onto one line */
  row?: string
  cell?: string
}

/** The paragraphs of an Office XML part in document order, a table row on one line. */
function xmlText(root: Element, tags: XmlTextTags): string {
  const lines: string[] = []
  // The text under `node`, `separator` between its inner paragraphs.
  const collect = (node: Element, separator: string) => {
    let out = ''
    const walker = document.createTreeWalker(node, NodeFilter.SHOW_ELEMENT)
    for (
      let el = walker.currentNode as Element | null;
      el;
      el = walker.nextNode() as Element | null
    ) {
      const name = el.localName
      if (name === tags.text) out += el.textContent ?? ''
      else if (name === tags.tab) out += '\t'
      else if (tags.breaks.includes(name)) out += '\n'
      else if (name === tags.paragraph && el !== node && out) out += separator
    }
    return out
  }
  const walk = (node: Element) => {
    for (const child of node.children) {
      if (child.localName === tags.row) {
        const cells = [...child.children].filter((c) => c.localName === tags.cell)
        lines.push(cells.map((c) => collect(c, ' ').trim()).join(' | '))
      } else if (child.localName === tags.paragraph) {
        lines.push(collect(child, '\n'))
      } else {
        walk(child)
      }
    }
  }
  walk(root)
  return lines
    .filter((line) => line.trim())
    .map((line) => line.trimEnd())
    .join('\n')
}

function readDocx(data: Uint8Array): string {
  const parts = unpack(data, (name) => name === 'word/document.xml')
  return xmlText(parseXml(part(parts, 'word/document.xml')), {
    paragraph: 'p',
    text: 't',
    tab: 'tab',
    breaks: ['br', 'cr'],
    row: 'tr',
    cell: 'tc',
  })
}

function readOdt(data: Uint8Array): string {
  const parts = unpack(data, (name) => name === 'content.xml')
  const root = parseXml(part(parts, 'content.xml'))
  const lines: string[] = []
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT)
  for (
    let el = walker.currentNode as Element | null;
    el;
    el = walker.nextNode() as Element | null
  ) {
    if (el.localName === 'p' || el.localName === 'h') lines.push((el.textContent ?? '').trimEnd())
  }
  return lines.filter((line) => line.trim()).join('\n')
}

function readPptx(data: Uint8Array): Read {
  const slide = /^ppt\/slides\/slide(\d+)\.xml$/
  const parts = unpack(data, (name) => slide.test(name))
  const names = Object.keys(parts).toSorted(
    (a, b) => Number(slide.exec(a)![1]) - Number(slide.exec(b)![1]),
  )
  const slides = names.map((name, i) => {
    const text = xmlText(parseXml(parts[name]!), { paragraph: 'p', text: 't', breaks: ['br'] })
    return `[Slide ${i + 1}]\n${text}`
  })
  return { kind: 'pptx', pages: names.length, text: slides.join('\n\n'), images: [], note: '' }
}

// ------------------------------------------------------------------ HTML

const SKIPPED = new Set(['script', 'style', 'noscript', 'template', 'svg'])
const BLOCKS = new Set([
  'p',
  'div',
  'br',
  'li',
  'tr',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'section',
  'article',
  'pre',
  'table',
])

/** A page's text: no scripts or styles, a line break around each block. */
function htmlText(html: string): string {
  const page = new DOMParser().parseFromString(html, 'text/html')
  let out = ''
  const walk = (node: Node) => {
    for (const child of node.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        out += child.textContent
      } else if (child instanceof Element) {
        const name = child.localName
        if (SKIPPED.has(name)) continue
        const block = BLOCKS.has(name)
        if (block) out += '\n'
        walk(child)
        if (block && name !== 'br') out += '\n'
      }
    }
  }
  walk(page.documentElement)
  return out.replace(/\n\s*\n+/g, '\n\n').trim()
}
