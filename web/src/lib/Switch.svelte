<script lang="ts">
  // An on/off switch, for a setting that applies as soon as it is flipped.
  let {
    on,
    label,
    disabled = false,
    onchange,
  }: { on: boolean; label: string; disabled?: boolean; onchange: (on: boolean) => void } = $props()
</script>

<button
  class="switch"
  role="switch"
  aria-checked={on}
  aria-label={label}
  title={label}
  {disabled}
  onclick={() => onchange(!on)}
>
  <i></i>
</button>

<style>
  .switch {
    position: relative;
    flex: none;
    width: 36px;
    height: 20px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--surface-3);
    cursor: pointer;
    transition: background 0.15s;
  }
  .switch i {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--ink-muted);
    transition:
      transform 0.15s,
      background 0.15s;
  }
  .switch[aria-checked='true'] {
    border-color: var(--accent);
    background: var(--accent);
  }
  .switch[aria-checked='true'] i {
    transform: translateX(16px);
    background: var(--surface);
  }
  .switch:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .switch:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
</style>
