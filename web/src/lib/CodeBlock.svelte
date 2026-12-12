<script lang="ts">
  // A code block with Copy, highlighted when its language is one highlight.ts knows. Its look is
  // in markdown.css, shared with the blocks markdown.ts writes itself (in lists, and reasoning).
  import { untrack } from 'svelte'
  import { highlighterLoaded, highlightCode } from './highlighting.svelte'

  let { code, lang }: { code: string; lang: string } = $props()

  // Highlighting a long block takes milliseconds, too long to redo for every piece of a reply
  // being written: while the code grows it is highlighted at most every PAUSE ms, and the text
  // written since shows plain after the highlighted part. Any other change is highlighted at once.
  const PAUSE = 150
  /** highlight.js's HTML (escaped text in spans) for `code` as it was, or null: plain text */
  let highlighted: { html: string | null; code: string } = $state({ html: null, code: '' })
  let lastRun = 0
  $effect(() => {
    const current = code
    const language = lang
    // a block waiting for its turn is highlighted again when highlight.ts arrives
    void highlighterLoaded()
    const run = () => {
      highlighted = { html: highlightCode(current, language), code: current }
      lastRun = performance.now()
    }
    const wait = PAUSE - (performance.now() - lastRun)
    const grows = current.startsWith(untrack(() => highlighted.code))
    if (wait <= 0 || !grows) return run()
    const timer = setTimeout(run, wait)
    return () => clearTimeout(timer)
  })
  const upToDate = $derived(highlighted.html !== null && code.startsWith(highlighted.code))

  let pre: HTMLPreElement | undefined = $state()
  let copied = $state(false)

  // While the block grows, keep it scrolled to its end, but only if the reader was there:
  // checked before each update, applied after it.
  let followEnd = true
  $effect.pre(() => {
    void code
    if (pre) followEnd = pre.scrollHeight - pre.scrollTop - pre.clientHeight < 24
  })
  $effect(() => {
    void code
    if (pre && followEnd) pre.scrollTop = pre.scrollHeight
  })

  async function copy() {
    try {
      await navigator.clipboard.writeText(code)
      copied = true
      setTimeout(() => (copied = false), 1200)
    } catch {
      // no clipboard access: nothing to report
    }
  }
</script>

<div class="codeblock">
  <div class="codehead">
    <span>{lang || 'code'}</span>
    <button class="sbtn sbtn--xs" onclick={copy}>{copied ? 'Copied' : 'Copy'}</button>
  </div>
  <pre bind:this={pre}><code
      >{#if upToDate}{@html highlighted.html}{code.slice(highlighted.code.length)}{:else}{code}{/if}</code
    ></pre>
</div>

<style>
  /* a small button on the dark code background, in both themes */
  .sbtn--xs {
    height: 26px;
    padding: 0 9px;
    font-size: 12px;
    border-color: rgba(255, 255, 255, 0.12);
    background: transparent;
    color: #cfd5da;
  }
  .sbtn--xs:hover {
    background: var(--surface-2);
    color: var(--ink);
  }
</style>
