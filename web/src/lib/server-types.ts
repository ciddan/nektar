// Written by the server's tests from its own types (crates/nektar-server/src/page_types.rs).
// Don't edit it: change the Rust type, then run
//   NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types
import type { Msg } from './convs.svelte'

/**
 * Who a message is from.
 */
export type Role = "user" | "assistant";

/**
 * What a turn does.
 */
export type TurnKind = "send" | "again" | "continue" | "compact" | "summary";

/**
 * What a turn is doing, as the page shows it.
 */
export type TurnPhase = "waiting" | "loading" | "reading" | "thinking" | "writing" | "searching" | "running" | "generating" | "summarizing";

/**
 * How a turn's work ended: with one of these.
 */
export type TurnEnd = { 
/**
 * the reply, as saved: one that failed says so in its `finish` and `error`
 */
reply?: Msg, 
/**
 * the summary, for a turn that writes one alone
 */
summary?: string, 
/**
 * what went wrong, when there is no reply to show
 */
error?: string, 
/**
 * the user stopped a summary
 */
stopped?: boolean, };

/**
 * One event of a turn.
 */
export type TurnEvent = { "type": "start", reply: Msg, } | { "type": "content", text: string, } | { "type": "reasoning", text: string, } | { "type": "reply", fields: Partial<Msg>, } | { "type": "phase", phase: TurnPhase, } | { "type": "title", title: string, } | { "type": "summary", message: string, summary: string, } | { "type": "preview", step: number, src: string, } | { "type": "end" } & TurnEnd;

/**
 * How far a step is.
 */
export type StepState = "run" | "queued" | "running" | "ok" | "err" | "stopped";

export type WebKind = "search" | "open";

/**
 * A web search, or a page of the web read.
 */
export type WebStep = { kind: WebKind, 
/**
 * what was searched for
 */
q: string, 
/**
 * the page opened
 */
url: string, 
/**
 * the page's title
 */
title?: string, state: StepState, err?: string, 
/**
 * what it found, as numbers of the reply's `sources`, from 1
 */
results: Array<number>, };

/**
 * Code the model ran in the sandbox. What the run gave is there once it ran.
 */
export type RunStep = { language: 'python' | 'bash', code: string, state: StepState, 
/**
 * why the sandbox couldn't run it
 */
err?: string, 
/**
 * how the code ended: its exit code, or none when it didn't end by itself
 */
exit?: number | null, 
/**
 * stopped at the time limit
 */
timedOut?: boolean, stdout?: string, stderr?: string, 
/**
 * the files it wrote, by name, which the reply's `files` has
 */
files?: Array<string>, notes?: Array<string>, };

/**
 * A text file of a loaded skill that the model read.
 */
export type ReadStep = { skill: string, file: string, state: StepState, err?: string, 
/**
 * how long the file's text is, in characters
 */
chars?: number, };

/**
 * Pictures the model made with a ComfyUI workflow a loaded skill carries.
 */
export type ImageStep = { skill: string, file: string, 
/**
 * the slots as the model sent them; once ComfyUI has the job, as they were set, seed
 * included
 */
slots: Record<string, unknown>, state: StepState, 
/**
 * jobs ahead of it in ComfyUI's queue
 */
ahead?: number, 
/**
 * while it runs, the node it is on
 */
node?: string, 
/**
 * that node's steps: so many done, of so many
 */
progress?: [number, number], 
/**
 * when ComfyUI was given the job, in milliseconds
 */
started?: number, 
/**
 * how long it took from then, to a tenth
 */
seconds?: number, 
/**
 * the pictures' hashes, which the reply's `files` has
 */
pictures?: Array<string>, err?: string, };

/**
 * A step of a reply, as it is kept: one of the kinds below, which `kind` names.
 */
export type Step = { "kind": "run" } & RunStep | { "kind": "read" } & ReadStep | { "kind": "image" } & ImageStep | WebStep;
