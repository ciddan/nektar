<script lang="ts">
  // Settings' Web search card: where the chat's searches go, what answered the last one, and a
  // switch for SearXNG's engines and DuckDuckGo each.
  // Settings loads where searches go as it opens.
  import Icon from './Icon.svelte'
  import LimitField from './LimitField.svelte'
  import { type SafeSearch, settings } from './settings.svelte'
  import Switch from './Switch.svelte'
  import { setNamedOnly, turnProvider, webProviders, webSearchText } from './web-providers.svelte'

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
  /** the image engines Settings lists, by their groups, in order */
  const imageGroups = $derived.by(() => {
    const groups: { name: string; engines: NonNullable<typeof searx>['imageEngines'] }[] = []
    for (const engine of searx?.imageEngines ?? []) {
      const group = groups.find((g) => g.name === engine.group)
      if (group) group.engines.push(engine)
      else groups.push({ name: engine.group, engines: [engine] })
    }
    return groups
  })
  const safeSearches: { value: SafeSearch; label: string }[] = [
    { value: 'off', label: 'Off' },
    { value: 'moderate', label: 'Moderate' },
    { value: 'strict', label: 'Strict' },
  ]

  const using = $derived(status ? webSearchText(status) : '')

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
      ? last.unresponsive.filter(
          (u) => !searx?.engines.some((e) => e.name === u.name) && !searx?.imageEngines.some((e) => e.name === u.name),
        )
      : [],
  )
</script>

{#snippet engineRow(engine: { name: string; on: boolean; named: boolean })}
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
    {#if engine.on}
      <button
        class="named"
        aria-pressed={engine.named}
        aria-label={`Only when asked for: ${engine.name}`}
        title={engine.named
          ? 'Asked only when you ask the model for it by name'
          : 'Asked in every search. Press to have it asked only when you ask for it by name'}
        disabled={webProviders.busy}
        onclick={() => setNamedOnly(`searxng/${engine.name}`, !engine.named)}>Only when asked for</button
      >
    {/if}
  </li>
{/snippet}

{#if status}
  <div class="card form" id="web-search">
    <h2 class="h2">Web search</h2>
    <p class="sub" style="margin:0">
      Where the chat's web searches go. SearXNG asks every engine left on at once; DuckDuckGo is asked
      directly when SearXNG doesn't answer. Turn off any that refuse searches from this address. One marked
      “Only when asked for” is left out until you ask the model to search with it.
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

    {#if searx?.answers}
      <section class="provider" aria-labelledby="image-engines">
        <header>
          <b id="image-engines">Image engines</b>
          <small>For the model's searches for pictures, through SearXNG</small>
        </header>
        {#if imageGroups.length}
          <ul>
            {#each imageGroups as group (group.name)}
              <li class="group"><span class="group-name">{group.name}</span></li>
              {#each group.engines as engine (engine.name)}
                {@render engineRow(engine)}
              {/each}
            {/each}
          </ul>
        {:else}
          <p class="note">SearXNG has none of its image engines loaded.</p>
        {/if}
        <LimitField
          id="image-results"
          limit="imageResults"
          label="Image results"
          hint={({ most }) => `a search, unless you ask for fewer; up to ${most}`}
        />
        <LimitField
          id="image-views"
          limit="codeViews"
          label="Pictures the model looks at"
          hint={({ most }) => `an answer, up to ${most}; the same as Running code's`}
        />
        <div class="field">
          <span>Safe search <small>what an image search lets through</small></span>
          <div class="seg" role="group" aria-label="Safe search for images">
            {#each safeSearches as safe (safe.value)}
              <button
                aria-pressed={settings.imageSafeSearch === safe.value}
                onclick={() => (settings.imageSafeSearch = safe.value)}>{safe.label}</button
              >
            {/each}
          </div>
        </div>
      </section>
    {/if}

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

    <LimitField
      id="web-rounds"
      limit="webRounds"
      label="Rounds of searches and pages"
      hint={({ most }) => `an answer, up to ${most}; one round may make several at once`}
    />

    <div class="grid2">
      <LimitField
        id="web-results"
        limit="webResults"
        label="Results of a search"
        hint={({ most }) => `a page of them, up to ${most}`}
      />
      <LimitField
        id="web-page-chars"
        limit="webPageChars"
        label="Page the model reads"
        hint={({ least, most }) => `characters, ${least} to ${most}`}
      />
      <LimitField
        id="web-text-chars"
        limit="webTextChars"
        label="Text file the model reads"
        hint={({ least, most }) => `characters, ${least} to ${most}`}
      />
    </div>
    <small class="sub">
      How much of what it finds the model is given: more lets it read further into a page or a file, and fills its
      context faster.
    </small>

    <div class="grid2">
      <LimitField
        id="maps"
        limit="maps"
        label="Maps in one answer"
        hint={({ most }) => `up to ${most}`}
      />
      <LimitField
        id="map-places"
        limit="mapPlaces"
        label="Places on a map"
        hint={({ most }) => `up to ${most}`}
      />
    </div>
    <small class="sub">Places are looked up one a second, so a map of many takes a while.</small>
  </div>
{/if}

<style>
  .provider {
    display: flex;
    flex-direction: column;
    min-width: 0;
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
  /* columns shared by the rows: the switches, the names, what the last search got, then whether
     it's asked only by name */
  ul {
    display: grid;
    grid-template-columns: auto max-content minmax(0, 1fr) auto;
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
  li.group:first-child {
    border-top: 0;
    padding-top: 0;
  }
  /* an image engines' group, as a heading */
  li.group:has(.group-name) {
    min-height: 0;
    padding: 6px 0 2px;
  }
  .group-name {
    color: var(--ink-soft);
    font-size: 12.5px;
    font-weight: 600;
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
  .named {
    padding: 2px 9px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: none;
    color: var(--ink-muted);
    font-size: 11.5px;
    white-space: nowrap;
    cursor: pointer;
  }
  .named:hover {
    color: var(--ink);
  }
  .named[aria-pressed='true'] {
    border-color: transparent;
    background: var(--accent-tint);
    color: var(--accent-text);
    font-weight: 600;
  }
  /* on a phone the names wrap, and what the last search got goes under them */
  @media (max-width: 600px) {
    ul {
      grid-template-columns: auto minmax(0, 1fr) auto;
    }
    li > small {
      grid-row: 2;
      grid-column: 2 / -1;
      padding-bottom: 6px;
    }
    li > small:empty {
      display: none;
    }
  }
  .failed {
    color: var(--warn-text) !important;
  }
  .note {
    margin: 0;
    color: var(--ink-muted);
    font-size: 12.5px;
  }
</style>
