// What a conversation and its messages are, as the page holds them and the server's store sends and
// keeps them (convs.svelte.ts has them, conv-tree.ts works on their branches).
import type { Source } from './markdown'
import type { Finish, Reasoning, Role, RoundEnd, Step } from './server-types'
import type { UsedSkill } from './skills.svelte'

export interface Stats {
  /** prompt tokens, from FLM's usage */
  prompt?: number
  /** the first round's prompt tokens: the conversation without the reply's own work. Null when
   * the runner didn't count it alone */
  first?: number | null
  /** of which FLM's prefix cache already had */
  cached?: number
  /** tokens the last round wrote: its prompt holds what the rounds before it wrote */
  last?: number | null
  /** tokens written, in all rounds; an estimate (approx) when the reply stopped before FLM's usage came */
  out?: number | null
  approx?: boolean
  /** seconds to the first token, a model load included */
  ttft?: number | null
  /** seconds nektar waited for the model to load, before the prompt was read */
  load?: number | null
  /** prompt tokens read per second, and tokens written per second */
  pps?: number | null
  tps?: number | null
  /** where the request began: the message holding the summary it was sent with, or 0 */
  from?: number
  /** how much the model reasoned: the level used, the one the chat asked for when the model
   * hasn't it, and on llama.cpp the budget when it cut the thinking short, or that the last
   * round had no room left to think */
  reasoning?: { level: Reasoning; asked?: Reasoning; budget?: number; skipped?: boolean }
  /** seconds the turn took, from its start to its end */
  took?: number
}

export interface Doc {
  name: string
  pages?: number
  text: string
}

/** A file the user attached, its bytes unchanged, kept beside what the model is sent (the scaled
 * picture, the document's text) while "Running code" is on. */
export interface Original {
  hash: string
  mime: string
  size: number
}

/** An original as a message names it. */
export interface StoredFile extends Original {
  name: string
  /** where a reply's file was downloaded from, for its code */
  url?: string
}

/** A file deleted from a message on the Files page (store/files.rs): where it was, the chat
 * shows that it was. */
export interface DeletedFile {
  name?: string
  mime: string
  picture: boolean
}

export interface Msg {
  /** made by the page; `m<position>` for a message from before conversations were trees */
  id: string
  /** the message it follows, or null for a first message */
  parent: string | null
  /** when it was first saved, in milliseconds: siblings are in this order */
  created: number
  role: Role
  content: string
  reasoning?: string
  images?: string[]
  /** the originals of what was attached, never sent to the model; on a reply, the files the
   * code it ran wrote */
  files?: StoredFile[]
  docs?: Doc[]
  /** how it ended, in Nektar's words or, seldom, one of the runner's own, which none of these is */
  finish?: Finish
  error?: string
  stats?: Stats
  /** the Reasoning block open or closed, as the user left it */
  thinkOpen?: boolean
  steps?: Step[]
  /** where each round of tool calls ended in the reasoning, the text and the steps, so that the
   * page draws the work in the order it was done (turn-work.ts); none on a reply from before,
   * or once its text is edited */
  rounds?: RoundEnd[]
  sources?: Source[]
  /** On the first message kept when the conversation was compacted: what the messages before it
   * said. The model is sent this in their place. */
  summary?: string
  /** The skills loaded for this reply, as they were then: the model is sent them again with the
   * conversation's later turns, and after a summary in its system prompt. */
  skills?: UsedSkill[]
  /** when its text was last edited, in milliseconds */
  edited?: number
  /** On a reply, when the system prompt asks for them: what the user could send next, as the
   * model suggested after the reply. The page shows them under the latest reply. */
  suggestions?: string[]
  /** A note from Nektar, not the user: pictures made in the background are done ("picture"), or
   * there is news of LoRAs being trained ("training"). The model reads it; the page shows it as a
   * line of its own. */
  event?: 'picture' | 'training'
  /** the note's: the reply that asked for them, its step, and how it went */
  about?: string
  step?: number
  state?: 'ok' | 'err' | 'stopped'
  /** a training note's (crates/nektar-server/src/runpod/tell.rs): what it is about, in words for
   * the user, and why it came to that */
  what?: 'up' | 'checkpoint' | 'done' | 'failed' | 'stopped' | 'cap' | 'stuck' | 'over'
  said?: string
  why?: string
  /** AI Toolkit's own page on the pod that is up, and its password */
  toolkit?: { address: string; password: string }
  /** the approval whose cap is too low for all there is to train, or whose pod is stopped */
  rental?: string
  /** the training that is done, or at a checkpoint, whose files are shown */
  training?: string
  /** the one checkpoint the note tells of */
  checkpoint?: { run: number; step: number }
  /** how long its training still takes from there, and what that costs, in words */
  left?: string
  /** the files deleted from it, in the order they went */
  deleted?: DeletedFile[]
}

export interface ConvSummary {
  id: string
  title: string
  created: number
  updated: number
  promptId: string | null
  /** how much its model reasons; none kept: the default for new chats in Settings */
  reasoning?: Reasoning | null
  /** its replies are read aloud as they're written (speech-player.svelte.ts) */
  speak?: boolean | null
  /** its model is given the memories and may save some; none kept: as Settings has it */
  memories?: boolean | null
  /** the project it is in (projects.svelte.ts), if any */
  projectId?: string | null
  /** in the server's list: whether it has a draft (drafts.svelte.ts) */
  draft?: boolean
  /** in the server's list: something happened in it while no page showed it */
  unread?: boolean
  /** in the server's list: how many messages wait in its queues (queue.svelte.ts) */
  queued?: number
}

export interface Conv extends ConvSummary {
  /** the branch shown, from the first message to its last */
  messages: Msg[]
  /** the messages of the other branches */
  branches: Msg[]
}

/** A conversation as the server keeps it: every branch's messages, and the shown one's last. */
export interface StoredConv extends ConvSummary {
  leaf?: string | null
  messages: Msg[]
}
