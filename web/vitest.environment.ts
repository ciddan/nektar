// What the unit tests run in: Node, with Svelte's modules compiled and loaded as for the page and
// not as for a server, whose state is plain values and whose effects never run. There is no
// document: what a module needs of one, its test stands in for.
import type { Environment } from 'vitest/runtime'

export default {
  name: 'page-modules',
  viteEnvironment: 'client',
  setup: () => ({ teardown() {} }),
} satisfies Environment
