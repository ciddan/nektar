import { describe, expect, it } from 'vitest'

import { readPcm } from './pcm'

describe('readPcm', () => {
  it('reads little-endian samples to between -1 and 1', () => {
    const { samples, left } = readPcm(new Uint8Array([0x00, 0x00, 0xff, 0x7f, 0x00, 0x80]), null)
    expect(Array.from(samples)).toEqual([0, 32767 / 32768, -1])
    expect(left).toBeNull()
  })

  it('carries a sample split between parts to the next', () => {
    const first = readPcm(new Uint8Array([0x00, 0x40, 0x00]), null)
    expect(Array.from(first.samples)).toEqual([0.5])
    expect(first.left).toBe(0x00)
    const second = readPcm(new Uint8Array([0xc0]), first.left)
    expect(Array.from(second.samples)).toEqual([-0.5])
    expect(second.left).toBeNull()
  })

  it('reads a part of a larger buffer where it is', () => {
    const buffer = new Uint8Array([0x11, 0x00, 0x40, 0x22])
    const { samples, left } = readPcm(buffer.subarray(1, 3), null)
    expect(Array.from(samples)).toEqual([0.5])
    expect(left).toBeNull()
  })
})
