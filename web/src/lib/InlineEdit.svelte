<script lang="ts">
  // A name edited where it stands: the field has the focus and all of the name is selected. Enter
  // saves it and Escape doesn't, and goes no further: the page's own Escape stops a reply, and the
  // sidebar's puts it away. What leaving the field does is each place's own (`blur`). It ends once,
  // however it does: the field also loses the focus as it goes.
  import { untrack } from 'svelte'

  interface Props {
    /** the name as it is when the edit starts */
    value: string
    onsave: (value: string) => void
    oncancel: () => void
    /** what leaving the field does */
    blur: 'save' | 'cancel'
    label: string
    placeholder?: string
    maxlength?: number
    /** a field of the page's, or one in the sidebar, where a project's name is heavier */
    look?: 'page' | 'list' | 'project'
  }

  let {
    value,
    onsave,
    oncancel,
    blur,
    label,
    placeholder,
    maxlength,
    look = 'list',
  }: Props = $props()

  // what is typed isn't lost to a new name that comes from elsewhere meanwhile
  let draft = $state(untrack(() => value))
  let over = false

  function finish(keep: boolean) {
    if (over) return
    over = true
    if (keep) onsave(draft)
    else oncancel()
  }

  function selectAll(input: HTMLInputElement) {
    input.focus()
    input.select()
  }
</script>

<form
  onsubmit={(event) => {
    event.preventDefault()
    finish(true)
  }}
>
  <input
    class={look === 'page' ? 'input' : `in-list ${look}`}
    aria-label={label}
    {placeholder}
    {maxlength}
    bind:value={draft}
    use:selectAll
    onkeydown={(event) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      finish(false)
    }}
    onblur={() => finish(blur === 'save')}
  />
</form>

<style>
  /* the field stands where the form does */
  form {
    display: contents;
  }
  .in-list {
    flex: 1;
    width: 100%;
    min-width: 0;
    height: 34px;
    padding: 0 8px;
    border: 1.5px solid var(--accent);
    border-radius: 9px;
    outline: 0;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: 13.5px;
  }
  .in-list.project {
    height: 32px;
    font-size: inherit;
    font-weight: 500;
  }
</style>
