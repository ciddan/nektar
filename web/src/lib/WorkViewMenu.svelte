<script lang="ts">
  // The top bar's menu for how replies show their work, in every chat: in one panel above the
  // answer, or between the text (settings.workView). On a phone it is in the chat's settings
  // sheet (ChatSheet.svelte).
  import { dismissable } from './dismissable'
  import Icon from './Icon.svelte'
  import { settings, WORK_VIEWS } from './settings.svelte'

  let open = $state(false)
</script>

<span class="popwrap">
  <button
    class="btn-icon"
    title="How replies show their work"
    aria-haspopup="menu"
    aria-expanded={open}
    use:dismissable={{ open, close: () => (open = false) }}
    onclick={() => (open = !open)}
  >
    <Icon name="layers" />
  </button>
  <div class="pop" class:open role="menu" aria-label="Show the work">
    <p class="pop-head">Show the work</p>
    {#each WORK_VIEWS as choice (choice.view)}
      <button
        role="menuitemradio"
        aria-checked={settings.workView === choice.view}
        onclick={() => {
          settings.workView = choice.view
          open = false
        }}
      >
        <span class="choice">
          <b>{choice.label}</b>
          <span class="hint">{choice.hint}</span>
        </span>
        {#if settings.workView === choice.view}<Icon name="check" size="sm" />{/if}
      </button>
    {/each}
  </div>
</span>

<style>
  /* the button is near the bar's left: the menu opens rightward from it */
  .pop {
    left: 0;
    right: auto;
  }
  .pop-head {
    margin: 4px 12px 6px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink-muted);
  }
  .choice {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-right: auto;
  }
  .choice b {
    font-weight: 600;
    color: var(--ink);
  }
  .hint {
    font-size: 12px;
    color: var(--ink-muted);
  }
</style>
