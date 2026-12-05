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
