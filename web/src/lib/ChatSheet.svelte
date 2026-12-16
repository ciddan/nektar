<script lang="ts">
  // The open chat's settings on a phone, in a sheet from the top bar's button: the model, the
  // system prompt, how full the context is, how replies show their work, and export. The model and the prompt open their
  // lists in the sheet itself.
  import type { Snippet } from 'svelte'
  import { compactNow } from './chat.svelte'
  import { contextUse } from './context.svelte'
  import type { Conv } from './convs.svelte'
  import { modelName } from './engine.svelte'
  import { exportJson, exportMarkdown } from './export'
  import Icon from './Icon.svelte'
  import ModelMenu from './ModelMenu.svelte'
  import PromptMenu from './PromptMenu.svelte'
  import { findPrompt, promptName, promptPreview } from './prompts.svelte'
  import { settings, WORK_VIEWS } from './settings.svelte'
  import Sheet from './Sheet.svelte'
  import { nf } from './util'

  let {
    conv,
    stats,
    onclose,
  }: {
    conv: Conv
    /** the reply's tokens and speed, as the top bar shows them on a wider screen */
    stats: Snippet
    onclose: () => void
  } = $props()

  /** the sheet's settings, or one of its lists */
  let list = $state<'model' | 'prompt' | null>(null)
  let error = $state('')

  const use = $derived(contextUse(conv))
  const model = $derived(settings.model ? modelName(settings.model) : 'Choose a model')
  const prompt = $derived(findPrompt(conv.promptId))

  function summarize() {
    void compactNow()
    onclose()
  }

  /** Writes the file; its pictures come from the server, which may fail. */
  async function save(write: () => Promise<void>) {
    error = ''
    try {
      await write()
      onclose()
    } catch {
      error = 'Couldn’t export the conversation.'
    }
  }
</script>

<Sheet label={list === 'model' ? 'Model' : list === 'prompt' ? 'System prompt' : 'Chat settings'} {onclose}>
  {#if list}
    <div class="sheet-head">
      <button class="btn-icon back" aria-label="Back" onclick={() => (list = null)}>
        <Icon name="chev" />
      </button>
      <h2>{list === 'model' ? 'Model' : 'System prompt'}</h2>
    </div>
    {#if list === 'model'}
      <ModelMenu open sheet onpick={onclose} />
    {:else}
      <PromptMenu sheet {onclose} />
    {/if}
  {:else}
    <h2 class="sect">Model</h2>
    <button class="setting" onclick={() => (list = 'model')}>
      <span class="menu__icon">{model[0]}</span>
      <span class="menu__text">
        <b>{model}</b>
        {#if use.size}<small>context {nf(use.size)} tokens</small>{/if}
      </span>
      <span class="turn"><Icon name="chev" size="sm" /></span>
    </button>

    <h2 class="sect">System prompt</h2>
    <button class="setting" onclick={() => (list = 'prompt')}>
      <span class="menu__icon"><Icon name="list" size="sm" /></span>
      <span class="menu__text">
        <b>{prompt ? promptName(prompt) : conv.promptId ? 'Prompt deleted' : 'None'}</b>
        {#if prompt}<small>{promptPreview(prompt)}</small>{/if}
      </span>
      <span class="turn"><Icon name="chev" size="sm" /></span>
    </button>

    {#if use.size}
      <h2 class="sect">Context</h2>
      <div class="context" class:full={use.full}>
        <p class="context__nums">
          <span>About <b>{nf(use.used)}</b> of {nf(use.size)} tokens</span>
          <span>{Math.round(use.share * 100)}%</span>
        </p>
        <span class="context__bar"><i style:width="{use.share * 100}%"></i></span>
        <button class="sbtn" disabled={!use.possible} onclick={summarize}>Summarize earlier messages</button>
        <p class="stats">{@render stats()}</p>
      </div>
    {/if}

    <h2 class="sect">Show the work</h2>
    <div class="work-view">
      <div class="seg" role="group" aria-label="Show the work">
        {#each WORK_VIEWS as choice (choice.view)}
          <button aria-pressed={settings.workView === choice.view} onclick={() => (settings.workView = choice.view)}
            >{choice.label}</button
          >
        {/each}
      </div>
      <p class="muted">{WORK_VIEWS.find((c) => c.view === settings.workView)?.hint}. In every chat.</p>
    </div>

    <h2 class="sect">Export</h2>
    <div class="exports">
      <button class="sbtn" onclick={() => save(() => exportMarkdown(conv))}>
        <Icon name="file" size="sm" />Markdown (.md)
      </button>
      <button class="sbtn" onclick={() => save(() => exportJson(conv, settings.model))}>
        <Icon name="file" size="sm" />JSON (.json)
      </button>
    </div>
    {#if error}<p class="notice" role="alert">{error}</p>{/if}
  {/if}
</Sheet>

<style>
  h2 {
    margin: 0;
  }
  .sect {
    padding: 12px 12px 4px;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--ink-muted);
  }
  .sect:not(:first-of-type) {
    margin-top: 6px;
    border-top: 1px solid var(--line);
  }
  /* a setting that opens its list */
  .setting {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 56px;
    padding: 8px 12px;
    border: 0;
    border-radius: 11px;
    background: transparent;
    text-align: left;
    cursor: pointer;
  }
  .setting:hover {
    background: var(--surface-2);
  }
  .setting :is(b, small) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .turn {
    display: grid;
    color: var(--ink-muted);
    rotate: -90deg;
  }

  /* a list's heading, with the way back */
  .sheet-head {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 4px 6px;
  }
  .sheet-head h2 {
    font-size: 16px;
    font-weight: 700;
  }
  .back {
    width: 40px;
    height: 40px;
    rotate: 90deg;
  }

  .context {
    padding: 2px 12px 0;
  }
  .context p {
    margin: 0;
  }
  .context__nums {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    font-size: 13.5px;
    color: var(--ink-muted);
    font-variant-numeric: tabular-nums;
  }
  .context__nums b {
    color: var(--ink-soft);
  }
  .full .context__nums b {
    color: var(--warn-text);
  }
  .context__bar {
    display: block;
    height: 8px;
    margin: 8px 0 12px;
    border-radius: 4px;
    background: var(--line);
    overflow: hidden;
  }
  .context__bar i {
    display: block;
    height: 100%;
    border-radius: 4px;
    background: var(--ink-muted);
  }
  .full .context__bar i {
    background: var(--warn-text);
  }
  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    padding-top: 10px;
    font-size: 12.5px;
    color: var(--ink-muted);
    font-variant-numeric: tabular-nums;
  }
  .stats:not(:has(*)) {
    display: none;
  }
  .stats :global(b) {
    color: var(--ink-soft);
    font-weight: 600;
  }
  .work-view {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 2px 12px 0;
  }
  .work-view p {
    margin: 0;
    font-size: 12.5px;
  }
  .exports {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding: 2px 12px 0;
  }
  .sbtn {
    height: 40px;
  }
  .notice {
    margin: 10px 12px 0;
  }
</style>
