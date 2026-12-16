<script lang="ts">
  // A skill's or + menu item's shortcut, to type after / in the message box (shortcuts.svelte.ts):
  // saved when the field is left, or refused, saying why.
  import { aliasOf, setAlias } from './shortcuts.svelte'

  let {
    target,
    label,
    hint,
  }: {
    /** the skill's id, or the + menu item's */
    target: string
    label: string
    hint?: string
  } = $props()

  /** why the shortcut typed isn't saved, while it isn't */
  let problem = $state<string | null>(null)

  async function save(field: HTMLInputElement) {
    problem = await setAlias(target, field.value)
    if (!problem) field.value = aliasOf(target) ?? ''
  }
</script>

<div class="alias-field">
  <label class="field">
    <span>{label}{#if hint}<small>{hint}</small>{/if}</span>
    <span class="alias-field__box">
      <span class="alias-field__slash" aria-hidden="true">/</span>
      <input
        class="input"
        placeholder="None"
        autocomplete="off"
        spellcheck="false"
        value={aliasOf(target) ?? ''}
        onchange={(e) => save(e.currentTarget)}
      />
    </span>
  </label>
  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
</div>

<style>
  .alias-field {
    display: grid;
    gap: 8px;
  }
  .alias-field .problem {
    margin: 0;
    color: var(--del);
    font-size: 13px;
  }
  /* the / it is typed after, inside the field's left edge */
  .alias-field__box {
    position: relative;
    display: block;
    /* not the label's own weight and size: it is inside the label, as a span */
    font-size: 14px;
    font-weight: 400;
  }
  .alias-field__slash {
    position: absolute;
    left: 12px;
    top: 50%;
    transform: translateY(-50%);
    color: var(--ink-muted);
    pointer-events: none;
  }
  .alias-field__box .input {
    width: 100%;
    padding-left: 24px;
  }
</style>
