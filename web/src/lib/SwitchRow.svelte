<script lang="ts">
  // A chat as Ctrl+Tab's switcher and the quick-open box list it: its title, "this chat" for the
  // open one, the projects it is in, its marks as the sidebar shows them, and when it last
  // changed. What is typed in the box is marked in the title or the projects' names.
  import { chat } from './turn-state.svelte'
  import { when } from './chat-list'
  import { store } from './convs.svelte'
  import type { ConvSummary } from './conv-types'
  import { hasDraft } from './drafts.svelte'
  import Icon from './Icon.svelte'
  import { jobsIn } from './jobs.svelte'
  import { pathName } from './projects.svelte'
  import { marked } from './recent-chats'

  let { c, query = '' }: { c: ConvSummary; query?: string } = $props()

  const path = $derived(pathName(c))
  const open = $derived(c.id === store.cur?.id)
  const answering = $derived(chat.busy && store.answering?.id === c.id)
  const unread = $derived(!!c.unread && !open && !answering)
</script>

<span class="switchrow" class:is-unread={unread}>
  <span class="switchrow__icon"><Icon name="chatb" size="sm" /></span>
  <span class="switchrow__title">
    {#each marked(c.title, query) as piece, i (i)}
      {#if piece.match}<mark>{piece.text}</mark>{:else}{piece.text}{/if}
    {/each}
  </span>
  {#if open}<em class="switchrow__here">this chat</em>{/if}
  <span class="switchrow__gap"></span>
  {#if path}
    <span class="switchrow__path" title="In {path}">
      <Icon name="folder" size="xs" />
      <span>
        {#each marked(path, query) as piece, i (i)}
          {#if piece.match}<mark>{piece.text}</mark>{:else}{piece.text}{/if}
        {/each}
      </span>
    </span>
  {/if}
  {#if hasDraft(c)}<em class="switchrow__draft">Draft</em>{/if}
  {#if jobsIn(c.id).some((j) => !j.landed)}
    <span class="switchrow__making" title="A picture is being made in this chat"
      ><Icon name="image" size="xs" /></span
    >
  {/if}
  {#if unread}<i class="switchrow__unread" title="Something new in this chat"></i>{/if}
  {#if answering}<i class="switchrow__answering" title="Nektar is answering in this chat"></i>{/if}
  <small>{when(c.updated)}</small>
</span>

<style>
  .switchrow {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    width: 100%;
    white-space: nowrap;
  }
  .switchrow__icon {
    display: inline-flex;
    color: var(--ink-muted);
  }
  .switchrow__title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .is-unread .switchrow__title {
    color: var(--ink);
    font-weight: 600;
  }
  .switchrow__here {
    flex: none;
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .switchrow__gap {
    flex: 1;
  }
  .switchrow__path {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: 0 1 auto;
    min-width: 0;
    max-width: 45%;
    color: var(--ink-muted);
    font-size: 12px;
  }
  .switchrow__path span {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .switchrow small {
    flex: none;
    color: var(--ink-muted);
    font-size: 11.5px;
  }
  .switchrow__draft {
    flex: none;
    color: var(--accent-text);
    font-size: 11.5px;
    font-style: normal;
    font-weight: 600;
  }
  .switchrow__making {
    display: inline-flex;
    color: var(--accent-text);
  }
  .switchrow__unread,
  .switchrow__answering {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }
  .switchrow__answering {
    animation: answering 1.2s ease-in-out infinite;
  }
  @keyframes answering {
    50% {
      opacity: 0.3;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .switchrow__answering {
      animation: none;
    }
  }
  mark {
    background: none;
    color: var(--accent-text);
    font-weight: 700;
  }
</style>
