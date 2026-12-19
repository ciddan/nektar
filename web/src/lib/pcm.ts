// Raw 16-bit little-endian PCM, as Nektar's speech sends it, to the samples Web Audio plays.

/** Samples read from a part of a PCM stream; `left` is a byte of a sample split between this
 * part and the next, to be put before the next. */
export type Read = { samples: Float32Array<ArrayBuffer>; left: number | null }

/** Reads `part`, after the byte `left` over from the part before, if any. */
export function readPcm(part: Uint8Array, left: number | null): Read {
  let bytes = part
  if (left !== null) {
    bytes = new Uint8Array(part.length + 1)
    bytes[0] = left
    bytes.set(part, 1)
  }
  const count = Math.floor(bytes.length / 2)
  const view = new DataView(bytes.buffer, bytes.byteOffset, count * 2)
  const samples = new Float32Array(count)
  for (let i = 0; i < count; i++) samples[i] = view.getInt16(i * 2, true) / 32768
  return { samples, left: bytes.length % 2 ? bytes[bytes.length - 1]! : null }
}
