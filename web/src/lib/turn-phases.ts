// What the page says and shows of each phase of a turn, in one table: a new phase is a type error
// here until it has its words.
import type { Phase } from './turn-state.svelte'

/** What the Monitor counts a phase as (monitor/Overview.svelte). */
export type PhaseActivity =
  | 'idle'
  | 'loading'
  | 'reading'
  | 'thinking'
  | 'writing'
  | 'searching'
  | 'running'
  | 'generating'
  | 'error'

interface PhaseWords {
  /** what the model does now, under the reply being written */
  said: string
  /** the same in the top bar, where there is less room, and the colour of its dot */
  pill: { text: string; s: 'idle' | 'loading' | 'reading' | 'tool' | 'gen' }
  activity: PhaseActivity
}

export const PHASES: Record<Phase, PhaseWords> = {
  // (no turn, so nothing is said of one; as one begins, it reads the prompt)
  idle: {
    said: 'Reading the prompt',
    pill: { text: 'Ready', s: 'idle' },
    activity: 'idle',
  },
  error: {
    said: 'Reading the prompt',
    pill: { text: 'Error', s: 'idle' },
    activity: 'error',
  },
  stopped: {
    said: 'Reading the prompt',
    pill: { text: 'Stopped', s: 'idle' },
    activity: 'idle',
  },
  // ComfyUI has the GPU: the model is out of memory until it's done
  waiting: {
    said: 'Waiting for ComfyUI to finish its images',
    pill: { text: 'Waiting for ComfyUI', s: 'loading' },
    activity: 'loading',
  },
  loading: {
    said: 'Loading the model',
    pill: { text: 'Loading the model', s: 'loading' },
    activity: 'loading',
  },
  reading: {
    said: 'Reading the prompt',
    pill: { text: 'Reading the prompt', s: 'reading' },
    activity: 'reading',
  },
  // the model is about to be sent the prompt again
  retrying: {
    said: 'Trying again',
    pill: { text: 'Trying again', s: 'loading' },
    activity: 'reading',
  },
  thinking: {
    said: 'Thinking',
    pill: { text: 'Thinking', s: 'tool' },
    activity: 'thinking',
  },
  writing: {
    said: 'Writing',
    pill: { text: 'Writing', s: 'gen' },
    activity: 'writing',
  },
  // the model writes its calls' arguments
  calling: {
    said: 'Writing the calls to its tools',
    pill: { text: 'Writing tool calls', s: 'gen' },
    activity: 'writing',
  },
  searching: {
    said: 'Searching the web',
    pill: { text: 'Searching the web', s: 'tool' },
    activity: 'searching',
  },
  // places looked up for a map, on the web
  locating: {
    said: 'Finding places',
    pill: { text: 'Finding places', s: 'tool' },
    activity: 'searching',
  },
  running: {
    said: 'Running code',
    pill: { text: 'Running code', s: 'tool' },
    activity: 'running',
  },
  // the sandbox's work too: a repository cloned for the code, packages installed and files
  // downloaded for it
  cloning: {
    said: 'Cloning a repository',
    pill: { text: 'Cloning a repository', s: 'tool' },
    activity: 'running',
  },
  installing: {
    said: 'Installing packages',
    pill: { text: 'Installing packages', s: 'tool' },
    activity: 'running',
  },
  downloading: {
    said: 'Downloading a file',
    pill: { text: 'Downloading a file', s: 'tool' },
    activity: 'running',
  },
  generating: {
    said: 'Making a picture',
    pill: { text: 'Making a picture', s: 'tool' },
    activity: 'generating',
  },
  // the model writes the summary of a conversation's earlier messages
  summarizing: {
    said: 'Summarizing the earlier messages',
    pill: { text: 'Summarizing', s: 'tool' },
    activity: 'writing',
  },
}
