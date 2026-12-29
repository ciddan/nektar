<script lang="ts">
  // The program Nektar runs for a server: shown, with what it came to on this computer, and where
  // it is set. Settings can't choose a program to run, so that no page can.
  interface Props {
    id: string
    hint: string
    /** the command as it is set, or the one there is without it */
    command: string
    placeholder?: string
    /** what the server made of it: the program it found, or why there is none */
    found: { command?: string | null; command_error?: string | null; config_file?: string | null }
    /** its table in the config file */
    table: string
  }

  let { id, hint, command, placeholder, found, table }: Props = $props()
</script>

<div class="field">
  <label for={id}>Command <small>{hint}</small></label>
  <input
    {id}
    class="input"
    spellcheck="false"
    readonly
    aria-describedby="{id}-where"
    {placeholder}
    value={command}
  />
  {#if found.command_error}
    <small class="serve-problem">{found.command_error}</small>
  {:else if found.command}
    <small class="sub">Runs {found.command}</small>
  {/if}
  <small class="sub" id="{id}-where">
    Set in Nektar's config file{#if found.config_file}, <code>{found.config_file}</code>{/if}, as
    <code>command</code> under <code>[{table}]</code>: Settings can't choose a program to run.
  </small>
</div>
