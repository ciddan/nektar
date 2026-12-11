// Pictures are made here a chunk at a time, as ComfyUI and other tools write them: only the
// chunks comfyDocument reads, with no picture in them.
import { zlibSync } from 'fflate'
import { describe, expect, test } from 'vitest'
import { comfyDocument } from './comfy-metadata'

/** bytes of their own, which a File takes */
type Bytes = Uint8Array<ArrayBuffer>

const bytes = (text: string): Bytes => new TextEncoder().encode(text)

function joined(...parts: (Uint8Array | number[])[]): Bytes {
  const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0))
  let at = 0
  for (const part of parts) {
    out.set(part, at)
    at += part.length
  }
  return out
}

const uint32 = (n: number, little = false) => {
  const out = new Uint8Array(4)
  new DataView(out.buffer).setUint32(0, n, little)
  return out
}

const uint16 = (n: number, little = false) => {
  const out = new Uint8Array(2)
  new DataView(out.buffer).setUint16(0, n, little)
  return out
}

/** A PNG chunk: its length, its type, the data, and a checksum nothing here reads. */
const chunk = (kind: string, body: Uint8Array) =>
  joined(uint32(body.length), bytes(kind), body, [0, 0, 0, 0])

const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]
const png = (...chunks: Uint8Array[]) =>
  joined(PNG, chunk('IHDR', new Uint8Array(13)), ...chunks, chunk('IEND', new Uint8Array()))

const tEXt = (name: string, text: string) => chunk('tEXt', joined(bytes(name), [0], bytes(text)))

const file = (data: Bytes, name = 'ComfyUI_00001_.png') => new File([data], name)

const GRAPH = '{"3": {"class_type": "KSampler", "inputs": {"seed": 7}}}'
const COMPACT = '{"3":{"class_type":"KSampler","inputs":{"seed":7}}}'

describe('a PNG’s graph', () => {
  test('is its prompt, named after the picture, without spaces', async () => {
    expect(await comfyDocument(file(png(tEXt('prompt', GRAPH))))).toEqual({
      name: 'ComfyUI_00001_.comfyui-prompt.json',
      text: COMPACT,
    })
  })

  test('is its workflow only when it has no prompt', async () => {
    const both = png(tEXt('workflow', '{"nodes": []}'), tEXt('prompt', GRAPH))
    expect((await comfyDocument(file(both)))?.name).toBe('ComfyUI_00001_.comfyui-prompt.json')
    const one = png(tEXt('workflow', '{"nodes": []}'))
    expect(await comfyDocument(file(one, 'a.b.png'))).toEqual({
      name: 'a.b.comfyui-workflow.json',
      text: '{"nodes":[]}',
    })
  })

  test('is read from a compressed chunk too', async () => {
    const zTXt = chunk('zTXt', joined(bytes('prompt'), [0, 0], zlibSync(bytes(GRAPH))))
    expect((await comfyDocument(file(png(zTXt))))?.text).toBe(COMPACT)
  })

  test('is read from an international chunk, compressed or not', async () => {
    const graph = '{"1": {"inputs": {"text": "blåbär"}}}'
    // not compressed, method 0, no language, no translated name
    const plain = chunk('iTXt', joined(bytes('prompt'), [0, 0, 0, 0, 0], bytes(graph)))
    expect((await comfyDocument(file(png(plain))))?.text).toBe('{"1":{"inputs":{"text":"blåbär"}}}')
    const packed = chunk(
      'iTXt',
      joined(
        bytes('prompt'),
        [0, 1, 0],
        bytes('en'),
        [0],
        bytes('Prompt'),
        [0],
        zlibSync(bytes(graph)),
      ),
    )
    expect((await comfyDocument(file(png(packed))))?.text).toBe(
      '{"1":{"inputs":{"text":"blåbär"}}}',
    )
  })

  test('is read from an animated PNG’s own chunk', async () => {
    const comf = chunk('comf', joined(bytes('prompt'), [0], bytes(GRAPH)))
    expect((await comfyDocument(file(png(comf))))?.text).toBe(COMPACT)
  })

  test('keeps what Python wrote where JSON has no word for it', async () => {
    const graph = '  {"3": {"inputs": {"cfg": NaN}}}\n'
    expect((await comfyDocument(file(png(tEXt('prompt', graph)))))?.text).toBe(graph.trim())
  })

  test('is the first of its name', async () => {
    const twice = png(tEXt('prompt', GRAPH), tEXt('prompt', '{"other": {}}'))
    expect((await comfyDocument(file(twice)))?.text).toBe(COMPACT)
  })

  test('is none when the picture has no graph', async () => {
    expect(await comfyDocument(file(png()))).toBeNull()
    expect(await comfyDocument(file(png(tEXt('Software', 'Something else'))))).toBeNull()
    // text under the name that is no graph
    expect(await comfyDocument(file(png(tEXt('prompt', 'a cat'))))).toBeNull()
    expect(await comfyDocument(file(png(tEXt('prompt', '"a cat"'))))).toBeNull()
    expect(await comfyDocument(file(png(tEXt('prompt', '7'))))).toBeNull()
  })

  test('survives a chunk that doesn’t unpack, and one cut short', async () => {
    const broken = chunk('zTXt', joined(bytes('prompt'), [0, 0], bytes('not zlib')))
    expect((await comfyDocument(file(png(broken, tEXt('workflow', '{"nodes": []}')))))?.text).toBe(
      '{"nodes":[]}',
    )
    const whole = png(tEXt('prompt', GRAPH))
    expect(await comfyDocument(file(whole.subarray(0, whole.length - 30)))).toBeNull()
    expect(await comfyDocument(file(joined(PNG)))).toBeNull()
    // a length that runs far past the file
    expect(await comfyDocument(file(joined(PNG, uint32(0xffffffff), bytes('tEXt'))))).toBeNull()
  })
})

/** An EXIF block of text tags, as ComfyUI writes a WebP's: Make and Model in the first IFD. */
function exif(tags: [number, string][], little: boolean, header = true): Bytes {
  const entries: Uint8Array[] = []
  const texts: Uint8Array[] = []
  // the texts follow the IFD: its count, its entries, and the offset of the next IFD
  let at = 8 + 2 + tags.length * 12 + 4
  for (const [tag, text] of tags) {
    const value = joined(bytes(text), [0])
    const inline = value.length <= 4
    entries.push(
      joined(
        uint16(tag, little),
        uint16(2, little),
        uint32(value.length, little),
        inline ? joined(value, new Uint8Array(4 - value.length)) : uint32(at, little),
      ),
    )
    if (!inline) {
      texts.push(value)
      at += value.length
    }
  }
  const tiff = joined(
    bytes(little ? 'II' : 'MM'),
    uint16(42, little),
    uint32(8, little),
    uint16(tags.length, little),
    ...entries,
    uint32(0, little),
    ...texts,
  )
  return header ? joined(bytes('Exif\0\0'), tiff) : tiff
}

/** A WebP: RIFF, a length, WEBP, then chunks, each padded to an even length. */
function webp(...chunks: [string, Uint8Array][]): Bytes {
  const body = joined(
    ...chunks.map(([kind, data]) =>
      joined(bytes(kind), uint32(data.length, true), data, data.length % 2 ? [0] : []),
    ),
  )
  return joined(bytes('RIFF'), uint32(4 + body.length, true), bytes('WEBP'), body)
}

describe('a WebP’s graph', () => {
  const MAKE = 0x010f
  const MODEL = 0x0110

  test.each([
    ['little-endian', true],
    ['big-endian', false],
  ])('is in its EXIF tags, %s', async (_name, little) => {
    const tags = exif(
      [
        [MODEL, 'prompt:' + GRAPH],
        [MAKE, 'workflow:{"nodes": []}'],
      ],
      little,
    )
    // an odd-sized chunk before it, which is padded
    const picture = webp(['VP8X', new Uint8Array(9)], ['EXIF', tags])
    expect(await comfyDocument(file(picture, 'out.webp'))).toEqual({
      name: 'out.comfyui-prompt.json',
      text: COMPACT,
    })
  })

  test('is read without the Exif header some tools leave out', async () => {
    const picture = webp(['EXIF', exif([[MAKE, 'workflow:{"nodes": []}']], true, false)])
    expect((await comfyDocument(file(picture, 'out.webp')))?.name).toBe('out.comfyui-workflow.json')
  })

  test('is none in a camera’s tags, in no tags, or in tags cut short', async () => {
    const camera = webp([
      'EXIF',
      exif(
        [
          [MAKE, 'Canon'],
          [MODEL, 'EOS'],
        ],
        true,
      ),
    ])
    expect(await comfyDocument(file(camera, 'out.webp'))).toBeNull()
    expect(await comfyDocument(file(webp(['VP8 ', new Uint8Array(10)]), 'out.webp'))).toBeNull()
    const whole = exif([[MODEL, 'prompt:' + GRAPH]], true)
    const cut = webp(['EXIF', whole.subarray(0, 20)])
    expect(await comfyDocument(file(cut, 'out.webp'))).toBeNull()
    const garbage = webp(['EXIF', bytes('not tiff at all')])
    expect(await comfyDocument(file(garbage, 'out.webp'))).toBeNull()
  })
})

test('a picture of another kind, or one too large to look into, has none', async () => {
  expect(await comfyDocument(file(bytes('GIF89a'), 'a.gif'))).toBeNull()
  expect(await comfyDocument(file(new Uint8Array(), 'empty.png'))).toBeNull()
  const large = { size: (64 << 20) + 1, name: 'large.png' } as File
  expect(await comfyDocument(large)).toBeNull()
})

test('a picture without a name is called picture', async () => {
  expect((await comfyDocument(file(png(tEXt('prompt', GRAPH)), '.png')))?.name).toBe(
    'picture.comfyui-prompt.json',
  )
})
