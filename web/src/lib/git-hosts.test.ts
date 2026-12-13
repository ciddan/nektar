import { describe, expect, it } from 'vitest'
import { hostsFrom, whyNoMatch } from './git-hosts'

describe('git hosts', () => {
  it('are read one a line, without https:// or a last slash, each once', () => {
    expect(hostsFrom('https://git.lan/\n192.168.1.10:3000, nas.ts.net\n\ngit.lan')).toEqual([
      'git.lan',
      '192.168.1.10:3000',
      'nas.ts.net',
    ])
  })

  it('that can match are names and addresses, with a port or without', () => {
    for (const entry of [
      'git.lan',
      'nas.tail1234.ts.net:443',
      '192.168.1.10:3000',
      '[fd00::1]:3000',
      'fd00::2',
    ]) {
      expect(whyNoMatch(entry), entry).toBeNull()
    }
  })

  it("that can't are said to be, and why", () => {
    expect(whyNoMatch('*.lan')).toMatch(/^wildcards aren't supported/)
    expect(whyNoMatch('http://git.lan')).toBe(
      'only https is cloned: write the host alone, without http://',
    )
    expect(whyNoMatch('me@git.lan')).toMatch(/with no user name/)
    expect(whyNoMatch('git.lan/me/tools')).toBe('write the host alone, without a path')
    expect(whyNoMatch('git.lan:')).toBe('the port is missing after the colon')
    expect(whyNoMatch('git.lan:99999')).toMatch(/^isn't a host name or address/)
    expect(whyNoMatch('git_lan%')).toMatch(/^isn't a host name or address/)
  })
})
