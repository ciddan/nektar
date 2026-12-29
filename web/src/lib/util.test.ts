import { describe, expect, test } from 'vitest'
import { byteSize, esc, GB, host, latest, pretty, webUrl } from './util'

describe('esc', () => {
  test('escapes what would end text or a quoted attribute', () => {
    expect(esc(`<a href="x" title='y'>&</a>`)).toBe(
      '&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;',
    )
  })

  test('escapes what is escaped already once more', () => {
    expect(esc('&lt;')).toBe('&amp;lt;')
  })

  test('takes anything as its text', () => {
    expect(esc(null)).toBe('null')
    expect(esc(3)).toBe('3')
    expect(esc('')).toBe('')
  })
})

describe('webUrl', () => {
  test('keeps http and https addresses', () => {
    expect(webUrl('https://example.com/a?b=c')).toBe('https://example.com/a?b=c')
    expect(webUrl('HTTP://EXAMPLE.COM')).toBe('HTTP://EXAMPLE.COM')
  })

  test.each([
    'javascript:alert(1)',
    ' javascript:alert(1)',
    'JaVaScRiPt:alert(1)',
    'data:text/html,<script>alert(1)</script>',
    'vbscript:msgbox(1)',
    'file:///etc/passwd',
    '//example.com',
    '/local',
    'https:example.com',
    ' https://example.com',
    '',
    null,
    undefined,
    {},
  ])('links nowhere for %j', (address) => {
    expect(webUrl(address)).toBe('#')
  })
})

test('a model’s id reads as a name', () => {
  expect(pretty('qwen3.6-hauhau:35b-a3b')).toBe('Qwen3.6-Hauhau:35b-A3b')
  expect(pretty('a--b')).toBe('A--B')
  expect(pretty(null)).toBe('')
})

test('an address’s host, without www; none for what is no address', () => {
  expect(host('https://www.example.com/a')).toBe('example.com')
  expect(host('http://sub.example.com:8080')).toBe('sub.example.com')
  expect(host('example.com')).toBe('')
  expect(host('')).toBe('')
})

test('a size is told in the largest unit it fills, each 1024 of the next', () => {
  expect(byteSize(0)).toBe((0).toLocaleString() + ' B')
  expect(byteSize(1023)).toBe((1023).toLocaleString() + ' B')
  const one = (1).toLocaleString(undefined, { minimumFractionDigits: 1 })
  expect(byteSize(1024)).toBe(one + ' KB')
  expect(byteSize(1024 ** 2)).toBe(one + ' MB')
  expect(byteSize(GB)).toBe(one + ' GB')
  expect(byteSize(16 * GB)).toMatch(/^16\D0 GB$/)
})

test('of several requests, only the newest is said to be', () => {
  const requests = latest()
  const first = requests.next()
  const more = requests.same()
  expect([first(), more()]).toEqual([true, true])
  const second = requests.next()
  expect([first(), more(), second()]).toEqual([false, false, true])
})
