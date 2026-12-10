<script lang="ts">
  // Settings' Web search card: where the chat's searches go, what answered the last one, and a
  // switch for SearXNG's engines and DuckDuckGo each.
  import { onMount } from 'svelte'
  import Icon from './Icon.svelte'
  import Switch from './Switch.svelte'
  import { loadWebProviders, turnProvider, webProviders } from './web-providers.svelte'

  onMount(() => void loadWebProviders())

  const status = $derived(webProviders.status)
  const searx = $derived(status?.searxng ?? null)
  /** SearXNG's engines: those it has on itself first, then those it has off */
  const engines = $derived(searx?.engines.filter((e) => e.default) ?? [])
  const offInSearx = $derived(searx?.engines.filter((e) => !e.default) ?? [])
  /** of those SearXNG has off, how many Settings turned on */
  const turnedOn = $derived(offInSearx.filter((e) => e.on).length)
  /** the engines SearXNG has off are a long list: folded away until asked for */
  let showOff = $state(false)
  const last = $derived(status?.last ?? null)

  const using = $derived.by(() => {
    if (!status) return ''
    if (status.using === 'searxng') {
      const on = searx?.engines.filter((e) => e.on).length ?? 0
      return `Searches go to SearXNG, which asks ${on} ${on === 1 ? 'engine' : 'engines'}`
    }
    if (status.using === 'duckduckgo') return 'Searches go to DuckDuckGo'
    return 'Web search is off: nothing that answers is turned on'
  })

  const searxState = $derived.by(() => {
    if (!searx) return 'Not set up'
    return searx.answers ? `Answers at ${searx.address}` : `Doesn't answer at ${searx.address}`
  })

  /** What the last search got from `engine`, for its row; '' when it wasn't asked. */
  function lastOf(engine: string, provider: 'searxng' | 'duckduckgo') {
    if (last?.provider !== provider) return ''
    const failed = last.unresponsive.find((u) => u.name === engine)
    if (failed) return `Didn't answer the last search${failed.reason ? `: ${failed.reason}` : ''}`
    const found = last.engines[engine]
    if (found === undefined) return ''
    return `${found} ${found === 1 ? 'result' : 'results'} in the last search`
  }

  const duckduckgoNote = $derived.by(() => {
    const paused = status?.duckduckgo.paused
    if (paused) return `Left alone for ${Math.ceil(paused / 60)} min after its bot check`
    return lastOf('duckduckgo', 'duckduckgo')
  })

  /** SearXNG's engines that didn't answer the last search and aren't in its list, as its own
   * failures name them */
  const otherFailures = $derived(
    last?.provider === 'searxng'
      ? last.unresponsive.filter((u) => !searx?.engines.some((e) => e.name === u.name))
      : [],
  )
</script>

{#snippet engineRow(engine: { name: string; on: boolean })}
  {@const note = lastOf(engine.name, 'searxng')}
  <li class:off={!engine.on}>
    <Switch
      on={engine.on}
      label={`${engine.on ? 'Turn off' : 'Turn on'} ${engine.name}`}
      disabled={webProviders.busy}
      onchange={(on) => turnProvider(`searxng/${engine.name}`, on)}
    />
    <span><b>{engine.name}</b></span>
    <small class:failed={note.startsWith("Didn't")}>{note}</small>
  </li>
{/snippet}

{#if status}
  <div class="card form" id="web-search">
    <h2 class="h2">Web search</h2>
    <p class="sub" style="margin:0">
      Where the chat's web searches go. SearXNG asks every engine left on at once; DuckDuckGo is asked
      directly when SearXNG doesn't answer. Turn off any that refuse searches from this address.
    </p>
    <div class="row">
      <span class="status" data-ok={String(status.using !== null)}><i></i>{using}</span>
    </div>
    {#if webProviders.error}<p class="serve-problem">{webProviders.error}</p>{/if}

    <section class="provider" class:in-use={status.using === 'searxng'}>
      <header>
        <b>SearXNG</b>
        {#if status.using === 'searxng'}<em>In use</em>{/if}
        <small>{searxState}</small>
      </header>
      {#if !searx}
        <p class="note">Start Nektar with <code>--searx</code> and a SearXNG address to search through it.</p>
      {:else if searx.answers}
        <ul>
          {#each engines as engine (engine.name)}
            {@render engineRow(engine)}
          {/each}
          {#if offInSearx.length}
            <li class="group">
              <button aria-expanded={showOff} onclick={() => (showOff = !showOff)}>
                <Icon name="chev" size="sm" />
                Off in SearXNG's own settings · {offInSearx.length}
                {#if turnedOn}<small>{turnedOn} turned on here</small>{/if}
              </button>
              {#if showOff}<p>Turn one on to have Nektar ask it anyway.</p>{/if}
            </li>
            {#if showOff}
              {#each offInSearx as engine (engine.name)}
                {@render engineRow(engine)}
              {/each}
            {/if}
          {/if}
        </ul>
        {#each otherFailures as failure (failure.name)}
          <p class="note failed">{failure.name} didn't answer the last search: {failure.reason}</p>
        {/each}
      {/if}
    </section>

    <section class="provider" class:in-use={status.using === 'duckduckgo'}>
      <ul>
        <li class:off={!status.duckduckgo.on}>
          <Switch
            on={status.duckduckgo.on}
            label={`${status.duckduckgo.on ? 'Turn off' : 'Turn on'} DuckDuckGo`}
            disabled={webProviders.busy}
            onchange={(on) => turnProvider('duckduckgo', on)}
          />
          <span>
            <b>DuckDuckGo</b>
            {#if status.using === 'duckduckgo'}<em>In use</em>{/if}
            <small>{searx ? "Asked directly when SearXNG doesn't answer" : 'Asked directly for every search'}</small>
          </span>
          <small class:failed={!!status.duckduckgo.paused || duckduckgoNote.startsWith("Didn't")}>{duckduckgoNote}</small>
        </li>
      </ul>
    </section>
  </div>
{/if}

<style>
  .provider {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--surface-2);
  }
  .provider.in-use {
    border-color: var(--accent);
  }
  header,
  li > span {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 10px;
  }
  header small,
  li > span small {
    color: var(--ink-muted);
    font-size: 12px;
  }
  em {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--accent-tint);
    color: var(--accent-text);
    font-size: 11px;
    font-style: normal;
    font-weight: 700;
  }
  /* columns shared by the rows: the switches, the names, then what the last search got */
  ul {
    display: grid;
    grid-template-columns: auto max-content minmax(0, 1fr);
    column-gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    grid-column: 1 / -1;
    grid-template-columns: subgrid;
    align-items: center;
    min-height: 34px;
  }
  li + li {
    border-top: 1px solid var(--line-soft);
  }
  /* a heading across the columns, before the engines SearXNG has off itself */
  li.group {
    display: block;
    padding: 8px 0 4px;
    border-top: 1px solid var(--line-soft);
  }
  li.group button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 6px 4px 0;
    border: 0;
    background: none;
    color: var(--ink-soft);
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
  }
  li.group button:hover {
    color: var(--ink);
  }
  li.group button[aria-expanded='false'] :global(.ic) {
    transform: rotate(-90deg);
  }
  li.group small {
    color: var(--accent-text);
    font-weight: 600;
  }
  li.group p {
    margin: 2px 0 4px;
    color: var(--ink-muted);
    font-size: 12px;
  }
  li.group + li {
    border-top: 0;
  }
  /* the switch first, its name beside it, then what the last search got */
  li > span {
    min-width: 0;
    font-size: 13.5px;
  }
  li > span b {
    font-weight: 500;
  }
  li > small {
    color: var(--ink-muted);
    font-size: 12px;
  }
  li.off b {
    color: var(--ink-muted);
    text-decoration: line-through;
  }
  .failed {
    color: var(--warn-text) !important;
  }
  .note {
    margin: 0;
    color: var(--ink-muted);
    font-size: 12.5px;
  }
  .serve-problem {
    margin: 0;
    padding: 8px 12px;
    border-radius: 10px;
    background: var(--warn-tint);
    color: var(--warn-text);
    font-size: 13px;
  }
</style>
