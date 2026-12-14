<!-- How much the chosen model reasons: the levels it really has, Off where thinking turns off, and
  its default. A model that always thinks says so; one that doesn't shows nothing. -->
<script lang="ts">
  import { chosenChoice, levelChoices } from './reasoning'
  import type { Reasoning, ReasoningCaps } from './server-types'

  let {
    caps,
    level,
    label = 'Reasoning',
    onchoose,
  }: {
    caps: ReasoningCaps | undefined
    level: Reasoning
    label?: string
    onchoose: (level: Reasoning) => void
  } = $props()

  const choices = $derived(levelChoices(caps))
  const chosen = $derived(chosenChoice(level, caps))
</script>

{#if caps?.kind === 'always'}
  <div class="seg" role="group" aria-label={label}>
    <button disabled aria-pressed="true">Always on</button>
  </div>
{:else if choices.length}
  <div class="seg" role="group" aria-label={label}>
    {#each choices as choice (choice.level)}
      <button aria-pressed={chosen === choice.level} onclick={() => onchoose(choice.level)}
        >{choice.label}</button
      >
    {/each}
  </div>
{/if}

<style>
  .seg {
    flex-wrap: wrap;
    max-width: 100%;
  }
  /* in the composer's menu too, whose buttons fill a row */
  .seg button {
    width: auto;
    justify-content: center;
    padding: 0 10px;
    border-radius: 8px;
    white-space: nowrap;
  }
  .seg button:disabled {
    cursor: default;
  }
</style>
