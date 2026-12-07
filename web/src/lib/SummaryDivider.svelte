<script lang="ts">
  // Where a conversation was compacted: the messages above it are sent to the model as this
  // summary. It opens to show the summary.
  import Icon from './Icon.svelte'
  import Markdown from './Markdown.svelte'

  let { summary }: { summary: string } = $props()
</script>

<details class="cut">
  <summary title="The model is sent this summary in place of the messages above">
    <span class="cut__line"></span>
    <span class="cut__label">Earlier messages summarized<Icon name="chev" size="xs" /></span>
    <span class="cut__line"></span>
  </summary>
  <div class="cut__text">
    <Markdown text={summary} />
  </div>
</details>

<style>
  .cut summary {
    display: flex;
    align-items: center;
    gap: 12px;
    list-style: none;
    cursor: pointer;
    color: var(--ink-muted);
    font-size: 12.5px;
    font-weight: 600;
  }
  .cut summary::-webkit-details-marker {
    display: none;
  }
  .cut summary:hover {
    color: var(--ink-soft);
  }
  .cut__line {
    flex: 1;
    height: 1px;
    background: var(--line);
  }
  .cut__label {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .cut__label :global(svg) {
    transition: transform 0.15s;
  }
  .cut[open] .cut__label :global(svg) {
    transform: rotate(180deg);
  }
  .cut__text {
    margin-top: 12px;
    padding: 12px 16px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--surface);
    color: var(--ink-soft);
    font-size: 14px;
  }
</style>
