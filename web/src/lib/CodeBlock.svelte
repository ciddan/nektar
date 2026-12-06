<script lang="ts">
  let { code, lang }: { code: string; lang: string } = $props()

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
  <pre bind:this={pre}><code>{code}</code></pre>
</div>

<style>
  .codeblock {
    min-width: 0;
    max-width: 100%;
    border-radius: 12px;
    overflow: hidden;
    background: var(--code-bg);
    border: 1px solid var(--line-soft);
  }
  .codehead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 8px 6px 14px;
    font-size: 12px;
    color: #9aa3ab;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
  }
  /* long lines wrap: the block scrolls only up and down */
  pre {
    max-width: 100%;
    max-height: 460px;
    margin: 0;
    padding: 12px 14px;
    overflow-x: hidden;
    overflow-y: auto;
    font: 400 12.5px/1.6 var(--mono);
    color: #e3e7ea;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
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
