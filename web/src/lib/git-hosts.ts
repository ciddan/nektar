// The user's own git hosts, as Settings takes them (SandboxCard.svelte): those the server may
// clone the sandbox's repositories from besides GitHub and GitLab (repos.rs). Each is `host` or
// `host:port`, a name or an address; the server matches it exactly, so an entry it can't read
// is said to be one here rather than saved to match nothing.

/** The hosts as written, one a line (or apart by commas or spaces): each without `https://` or
 * a path's last slash, and each once. */
export function hostsFrom(text: string): string[] {
  const hosts = text
    .split(/[\s,]+/)
    .map((h) => h.replace(/^https:\/\//i, '').replace(/\/+$/, ''))
    .filter(Boolean)
  return [...new Set(hosts)]
}

/** Why an entry can never match a URL to clone, or null when it can. */
export function whyNoMatch(entry: string): string | null {
  if (entry.includes('*')) return "wildcards aren't supported: list each host on its own"
  const scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(entry)
  if (scheme) return `only https is cloned: write the host alone, without ${scheme[1]}://`
  if (entry.includes('@'))
    return 'write the host alone, with no user name: only public repositories are cloned'
  if (entry.includes('/')) return 'write the host alone, without a path'
  if (entry.endsWith(':')) return 'the port is missing after the colon'
  // an address of IPv6's may be written without its brackets
  const host =
    entry.includes(':') && !entry.startsWith('[') && entry.split(':').length > 2
      ? `[${entry}]`
      : entry
  try {
    const url = new URL('https://' + host)
    if (url.pathname !== '/' || url.search || url.hash) return "isn't a host name or address"
  } catch {
    return "isn't a host name or address, or its port isn't a number up to 65535"
  }
  return null
}
