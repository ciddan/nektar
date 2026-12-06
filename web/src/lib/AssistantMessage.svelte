<script lang="ts">
  import { chat, regenerate } from './chat.svelte'
  import type { Msg } from './convs.svelte'
  import Icon from './Icon.svelte'
  import Markdown from './Markdown.svelte'
  import { isHtmlPage, splitFences } from './markdown'
  import { openPreview } from './preview.svelte'
  import Reasoning from './Reasoning.svelte'
  import { fmt, host, nf, webUrl } from './util'

  let { msg, last, streaming }: { msg: Msg; last: boolean; streaming: boolean } = $props()

  const waiting = $derived(streaming && !msg.content && !msg.reasoning && !msg.steps?.length)
  const s = $derived(msg.stats)

  let copied = $state(false)
  async function copy() {
    try {
      await navigator.clipboard.writeText(msg.content)
      copied = true
      setTimeout(() => (copied = false), 1300)
    } catch {
      // no clipboard access
    }
  }

  // whole web pages in the reply (finished code blocks), each openable in the side panel
  const pages = $derived(splitFences(msg.content).filter(isHtmlPage))
  const pageName = (k: number) => (pages.length > 1 ? `page-${k + 1}.html` : 'page.html')
  const kilobytes = (text: string) => fmt(new Blob([text]).size / 1024) + ' KB'
</script>

<div class="msg-asst" class:live={streaming}>
  {#if msg.reasoning}
    <Reasoning {msg} {streaming} />
  {/if}

  {#if msg.steps?.length}
    <div class="wsteps">
      {#each msg.steps as step, i (i)}
        <div class="wstep is-{step.state}">
          <Icon name={step.kind === 'open' ? 'link' : 'search'} size="sm" />
          <span>
            {step.kind === 'open' ? 'Reads' : 'Searches'}
            <b>{step.kind === 'open' ? step.title || host(step.url) || step.url : step.q}</b>
          </span>
          <small>
            {#if step.state === 'run'}<span class="dots"><i></i><i></i><i></i></span>
            {:else if step.state === 'err'}{step.err}
            {:else if step.kind === 'search'}{step.results.length} results
            {:else}[{step.results[0]}]{/if}
          </small>
        </div>
      {/each}
    </div>
  {/if}

  {#if waiting}
    <div class="status-line">
      <span class="dots"><i></i><i></i><i></i></span>{chat.phase === 'searching'
        ? 'Searching the web'
        : chat.phase === 'loading'
          ? 'Loading the model'
          : 'Reading the prompt'}
    </div>
  {/if}

  <Markdown text={msg.content} sources={msg.sources} {streaming} />

  {#each pages as page, k (k)}
    <div class="artifact-card">
      <span class="filetag">HTML</span>
      <span class="artifact-card__text"><b>{pageName(k)}</b><small>{kilobytes(page.text)}</small></span>
      <button class="openbtn" onclick={() => openPreview(page.text, pageName(k))}>Open</button>
    </div>
  {/each}

  {#if msg.finish === 'length'}
    <span class="trunc" title="The reply reached the output limit (or the end of the model's context) and was cut off."
      >Cut off</span
    >
  {:else if msg.finish === 'aborted'}
    <p class="muted" style="font-size:13.5px;margin:0">Stopped.</p>
  {:else if msg.finish === 'incomplete'}
    <p class="muted" style="font-size:13.5px;margin:0">The stream ended before the reply was finished.</p>
  {/if}
  {#if msg.error}
    <div class="notice" style="border-color:var(--del);color:var(--del)">{msg.error}</div>
  {/if}

  {#if msg.sources?.length}
    <details class="wsrc">
      <summary><Icon name="link" size="sm" />Sources · {msg.sources.length}<Icon name="chev" size="sm" /></summary>
      <ol>
        {#each msg.sources as src, i (i)}
          <li>
            <a href={webUrl(src.url)} target="_blank" rel="noopener">{src.title || src.url}</a>
            <small>{host(src.url)}</small>
          </li>
        {/each}
      </ol>
    </details>
  {/if}

  {#if !streaming}
    <div class="msg-actions">
      <button class="btn-icon" title="Copy reply" onclick={copy}><Icon name={copied ? 'check' : 'copy'} size="sm" /></button>
      {#if last}
        <button class="btn-icon" title="Write the reply again" onclick={regenerate}><Icon name="retry" size="sm" /></button>
      {/if}
    </div>
    {#if s}
      <div class="msg-stats">
        {#if s.pps}<span><b>{fmt(s.pps)}</b> pp/s</span>{/if}
        {#if s.tps}<span><b>{s.approx ? '~' : ''}{fmt(s.tps)}</b> tok/s</span>{/if}
        {#if s.out != null}<span><b>{s.approx ? '~' : ''}{nf(s.out)}</b> tokens written</span>{/if}
        {#if s.prompt != null}
          <span><b>{nf(s.prompt)}</b> prompt tokens{#if s.cached}&nbsp;({nf(s.cached)} cached){/if}</span>
        {/if}
        {#if s.load}<span>model loaded in <b>{fmt(s.load)} s</b></span>{/if}
        {#if s.ttft != null}<span>first token after <b>{fmt(s.ttft)} s</b></span>{/if}
      </div>
    {/if}
  {/if}
</div>
