<script lang="ts" generics="T">
  // Asks before something is done that can't be taken back, or not easily: a dialog about one thing,
  // which `ask` opens and Cancel, first in it, has the focus of. What `onconfirm` throws is said in
  // it, and it stays open; done, it closes.
  import { tick, type Snippet } from 'svelte'
  import Dialog, { type DialogIds, type DialogProps } from './Dialog.svelte'
  import Icon from './Icon.svelte'
  import { errorMessage } from './util'

  interface Props extends Omit<DialogProps, 'title' | 'oncancel'> {
    /** its heading; none when what it holds has one, of the id it is given */
    title?: (of: T) => string
    children: Snippet<[T, DialogIds]>
    /** what the button that does it says, and what it says while it is done */
    go: string
    going?: string
    icon?: string
    cancel?: string
    /** the button's red: its text, all of it, or its text once pointed at */
    danger: 'text' | 'solid' | 'hover'
    /** it can be done now: what has to be known first is, and nothing is in the way */
    ready?: boolean
    /** does it, and says `false` when the dialog has to stay */
    onconfirm: (of: T) => unknown
    /** what it asks about; null while closed */
    of?: T | null
    /** why it couldn't be done */
    problem?: string
  }

  let {
    title,
    children: body,
    go,
    going = go,
    icon,
    cancel = 'Cancel',
    danger,
    ready = true,
    busy = false,
    onconfirm,
    onclose,
    of = $bindable(null),
    problem = $bindable(''),
    ...frame
  }: Props = $props()

  let dialog: Dialog

  export async function ask(about: T) {
    of = about
    problem = ''
    // what it asks shows once it has something to ask about
    await tick()
    dialog.open()
  }

  export const close = () => dialog.close()

  async function confirm() {
    const asked = of
    if (asked === null || busy || !ready) return
    problem = ''
    try {
      // (closed meanwhile, or about something else by now: not this one's to close)
      if ((await onconfirm(asked)) !== false && of === asked) dialog.close()
    } catch (error) {
      if (of === asked) problem = errorMessage(error)
    }
  }
</script>

<Dialog
  {...frame}
  bind:this={dialog}
  title={of === null ? undefined : title?.(of)}
  {busy}
  onclose={() => {
    of = null
    onclose?.()
  }}
>
  {#snippet children(ids)}
    {#if of !== null}{@render body(of, ids)}{/if}
    {#if problem}<p class="notice problem-said" role="alert">{problem}</p>{/if}
  {/snippet}
  {#snippet actions()}
    <form method="dialog"><button class="sbtn" disabled={busy}>{cancel}</button></form>
    <button
      class="sbtn {danger === 'text' ? 'sbtn--danger' : `sbtn--danger-${danger}`}"
      disabled={busy || !ready}
      onclick={confirm}
      >{#if icon}<Icon name={icon} size="sm" />{/if}{busy ? going : go}</button
    >
  {/snippet}
</Dialog>

<style>
  /* the server's own words, in the lines it wrote them in */
  .problem-said {
    white-space: pre-wrap;
  }
</style>
