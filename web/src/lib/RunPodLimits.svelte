<script lang="ts">
  // Settings' "RunPod": when Nektar gives up on a pod or a training, and how much is asked for at
  // once. Folded away, as the defaults mostly do.
  import NumberField from './NumberField.svelte'
  import { countIn } from './numbers'
  import { saveRunPodLimits } from './runpod.svelte'
  import type { RunPodLimits } from './server-types'

  let { limits, locked }: { limits: RunPodLimits; locked: boolean } = $props()

  /** why the last change was refused: said here, as the card's own place for it is far up */
  let problem = $state('')

  type Limit = { name: keyof RunPodLimits; label: string; unit: string }
  const groups: { title: string; limits: Limit[] }[] = [
    {
      title: 'A new pod',
      limits: [
        { name: 'gpu_wait_minutes', label: 'Wait for a free GPU', unit: 'minutes' },
        { name: 'judged_minutes', label: 'Give up if too slow from', unit: 'minutes' },
        { name: 'ready_minutes', label: 'Longest to get ready', unit: 'minutes' },
        { name: 'pods_tried', label: 'Pods to try', unit: 'for each approval' },
      ],
    },
    {
      title: 'While it trains, and after',
      limits: [
        { name: 'stuck_minutes', label: 'Give up without progress after', unit: 'minutes' },
        { name: 'fetch_minutes', label: 'Time to fetch files as it ends', unit: 'minutes' },
        { name: 'cap_notice_hours', label: 'Remind you before the cap', unit: 'hours' },
      ],
    },
    {
      title: 'With Nektar off, RunPod stops the pod',
      limits: [
        { name: 'off_minutes', label: 'Once all should be trained', unit: 'minutes on' },
        { name: 'off_unknown_minutes', label: 'While its speed is unknown', unit: 'minutes on' },
      ],
    },
    {
      title: 'What is asked for',
      limits: [
        { name: 'trainings_asked', label: 'Trainings in one request', unit: 'at most' },
        { name: 'file_mb', label: 'A file of a training set', unit: 'MB at most' },
        { name: 'set_mb', label: 'A whole training set', unit: 'MB at most' },
      ],
    },
  ]

  /** what is typed; the last problem goes as something is */
  function read(text: string) {
    problem = ''
    return countIn(text)
  }
</script>

<details class="limits">
  <summary>Limits</summary>
  <div class="limits__groups">
    <p class="sub">A change holds for the pod there is too.</p>
    {#if problem}<p class="serve-problem" role="alert">{problem}</p>{/if}
    {#each groups as group (group.title)}
      <div class="limits__group" role="group" aria-label={group.title}>
        <h3>{group.title}</h3>
        <div class="grid2">
          {#each group.limits as { name, label, unit } (name)}
            <NumberField
              id="runpod-{name}"
              {label}
              hint={unit}
              value={limits[name]}
              {read}
              save={async (n) => {
                problem = await saveRunPodLimits({ ...limits, [name]: n })
              }}
              after="saved"
              min={1}
              disabled={locked}
            />
          {/each}
        </div>
      </div>
    {/each}
  </div>
</details>

<style>
  .limits > summary {
    width: fit-content;
    cursor: pointer;
    color: var(--ink-soft);
    font-size: 13px;
  }
  .limits__groups {
    display: grid;
    gap: 16px;
    margin-top: 12px;
  }
  .limits p {
    margin: 0;
  }
  .limits__group {
    display: grid;
    gap: 8px;
  }
  .limits h3 {
    margin: 0;
    color: var(--ink-soft);
    font-size: 13px;
    font-weight: 600;
  }
</style>
