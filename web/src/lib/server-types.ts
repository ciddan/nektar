// Written by the server's tests from its own types (crates/nektar-server/src/page_types.rs).
// Don't edit it: change the Rust type, then run
//   NEKTAR_WRITE_TYPES=1 cargo test -p nektar-server page_types
import type { Msg, StoredFile } from './conv-types'
import type { JsonObject } from './json-doc'

/**
 * Who a message is from.
 */
export type Role = "user" | "assistant";

/**
 * What a turn does.
 */
export type TurnKind = "send" | "again" | "continue" | "compact" | "summary" | "event" | "picture";

/**
 * What a turn is doing, as the page shows it.
 */
export type TurnPhase = "waiting" | "loading" | "reading" | "retrying" | "thinking" | "writing" | "calling" | "searching" | "locating" | "running" | "cloning" | "installing" | "downloading" | "generating" | "summarizing";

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
stopped?: boolean, 
/**
 * a job's: the note that says how its pictures went, as it is in the conversation
 */
note?: Msg, 
/**
 * a job's: the turn that writes Nektar's look at the pictures, whose reply `reply` is
 */
turn?: string, };

/**
 * One event of a turn.
 */
export type TurnEvent = { "type": "start", reply: Msg, model: string, web: boolean, } | { "type": "content", text: string, } | { "type": "reasoning", text: string, } | { "type": "reply", fields: Partial<Msg>, } | { "type": "phase", phase: TurnPhase, } | { "type": "title", title: string, } | { "type": "summary", message: string, summary: string, } | { "type": "preview", step: number, src: string, } | { "type": "step", reply: string, at: number, step: Step, files: StoredFile[], } | { "type": "landed", look: boolean, } | { "type": "speech", id?: string, error?: string, } | { "type": "steer", ended: Msg, messages: Msg[], reply: Msg, } | { "type": "end" } & TurnEnd | { "type": "next", turn: string, conversation: string, question: Msg, reply: Msg, };

/**
 * How far a step is.
 */
export type StepState = "run" | "queued" | "running" | "ok" | "err" | "stopped";

export type WebKind = "search" | "open";

/**
 * A link on a page opened.
 */
export type PageLink = { 
/**
 * its words
 */
text: string, url: string, 
/**
 * it leads to a file rather than a page
 */
file: boolean, };

/**
 * A web search, or a page of the web read.
 */
export type WebStep = { kind: WebKind, 
/**
 * what was searched for
 */
q: string, 
/**
 * the search engine asked alone, when the model named one
 */
engine?: string, 
/**
 * which page of its results, when not the first
 */
page?: number, 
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
results: Array<number>, 
/**
 * a file opened that isn't text: its type
 */
mime?: string, 
/**
 * and its size, when the server said it
 */
size?: number, 
/**
 * the links of the page opened, files first, as later answers are given them again
 */
links?: Array<PageLink>, };

/**
 * Code the model ran in the sandbox. What the run gave is there once it ran.
 */
export type RunStep = { language: 'python' | 'bash' | 'node' | 'bun' | 'deno', code: string, state: StepState, 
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
 * A git repository the server cloned for the model's code. Where it is, at what commit and how
 * large, once it is cloned.
 */
export type CloneStep = { 
/**
 * the URL as the model gave it
 */
url: string, 
/**
 * how the reply names it: `owner/repo`, or the URL when it isn't one that can be cloned
 */
repo: string, 
/**
 * the branch or tag asked for
 */
ref?: string, state: StepState, 
/**
 * why it wasn't cloned
 */
err?: string, 
/**
 * where the code finds it
 */
path?: string, 
/**
 * the commit cloned, whole
 */
commit?: string, 
/**
 * what it takes on disk, its history included, in bytes
 */
size?: number, };

/**
 * Packages the server installed for the model's code: from a manifest of the conversation's
 * files, or a list. What was asked for and what the filter dropped, once the manifest is
 * read; what was installed, or the end of what the installer printed when it failed.
 */
export type InstallStep = { 
/**
 * the manifest, as the model named it
 */
manifest?: string, 
/**
 * the packages listed, as the model named them
 */
packages?: Array<string>, 
/**
 * whose packages: once known
 */
language: 'node' | 'deno' | 'python', 
/**
 * what they are for, as the reply names it: the manifest's folder, or the manifest
 */
for?: string, 
/**
 * the package manager that installs them: npm, pnpm, yarn, bun, deno or uv
 */
installer: 'npm' | 'pnpm' | 'yarn' | 'bun' | 'deno' | 'uv', state: StepState, 
/**
 * why they weren't installed
 */
err?: string, 
/**
 * the end of what the installer printed, when it failed
 */
output?: string, 
/**
 * what the filter left out, and why: each `[what, why]`
 */
dropped?: Array<[string, string]>, 
/**
 * the lockfile: kept, or left out and why
 */
lock?: string, 
/**
 * the packages asked for, each `[name, version installed]`
 */
installed?: Array<[string, string]>, 
/**
 * how many packages the set has, those they depend on included
 */
count?: number, 
/**
 * what the set takes on disk, in bytes
 */
size?: number, 
/**
 * where the code finds them
 */
path?: string, };

/**
 * A file the server downloaded for the model's code. Where it came from in the end, its name,
 * type and size, and where the code finds it, once it's kept.
 */
export type DownloadStep = { 
/**
 * the URL as the model gave it
 */
url: string, 
/**
 * where it came from after redirects
 */
finalUrl?: string, 
/**
 * as the model asked for it; once kept, as the reply's `files` has it
 */
name?: string, mime?: string, 
/**
 * in bytes
 */
size?: number, 
/**
 * the file's hash, which the reply's `files` has
 */
hash?: string, 
/**
 * where the code finds it
 */
path?: string, state: StepState, 
/**
 * why it wasn't downloaded
 */
err?: string, };

/**
 * A text file of a loaded skill that the model read.
 */
export type ReadStep = { skill: string, file: string, state: StepState, err?: string, 
/**
 * how long the file's text is, in characters
 */
chars?: number, };

/**
 * What the model did with the user's documents: searched them, or read one.
 */
export type DocumentAction = "find" | "read";

/**
 * A search of the user's documents, or one of them read (turns/tools/documents.rs).
 */
export type DocumentStep = { action: DocumentAction, 
/**
 * the search's words
 */
query?: string, 
/**
 * the type searched or read
 */
document_type?: string, 
/**
 * the document read, by its topic as the store has it
 */
topic?: string, 
/**
 * the part read, as `$.prompting`
 */
path?: string, 
/**
 * the version read
 */
version?: number, 
/**
 * the document's id, for the page to open it
 */
id?: string, state: StepState, err?: string, 
/**
 * how many documents the search found
 */
found?: number, 
/**
 * how long what was read is, in characters
 */
chars?: number, };

/**
 * A change the model proposed to one of the user's documents, or a new one
 * (turns/tools/proposals.rs). The proposal itself, and whether the user approved it, is in the
 * store: the step names it.
 */
export type ProposalStep = { 
/**
 * the proposal's id; none when it was refused
 */
proposal?: string, document_type: string, topic: string, 
/**
 * a new document, not a change to one
 */
new: boolean, 
/**
 * the model's reason, in a line
 */
why: string, 
/**
 * the keys it sets or removes, as `$.prompting.tags`: the first of them
 */
changes: Array<string>, 
/**
 * how many more keys it sets or removes than `changes` lists
 */
more_changes: number, 
/**
 * the files it adds, replaces or removes, by name
 */
files: Array<string>, 
/**
 * it took the place of an earlier proposal of the same document in the chat
 */
replaces: boolean, state: StepState, err?: string, };

/**
 * What the model did with the memories.
 */
export type MemoryDid = "add" | "update" | "forget" | "read" | "find";

/**
 * A memory saved, updated, forgotten or read, or a search of them (turns/tools/memories.rs). The
 * change itself, and what the user did with it, is in the store: the step names it. What one
 * read said isn't in the step.
 */
export type MemoryStep = { did: MemoryDid, 
/**
 * the change's id; none for a read, or one refused
 */
change?: string, 
/**
 * the memory's number; none for a new one that waits
 */
memory?: number, 
/**
 * what it says, or would; for one forgotten, what it said
 */
line?: string, 
/**
 * the project it applies in, by its path; none: everywhere
 */
place?: string, 
/**
 * the user was asked first
 */
waits: boolean, 
/**
 * the search's words
 */
query?: string, 
/**
 * how many the search found
 */
found?: number, state: StepState, err?: string, };

/**
 * What a call of the training tools did.
 */
export type TrainingAction = "train" | "status" | "stop" | "save" | "samples";

/**
 * A LoRA asked for.
 */
export type TrainingAsked = { 
/**
 * the zip's path in the sandbox
 */
dataset: string, 
/**
 * the name it got
 */
name: string, 
/**
 * what was changed in its config, besides what was for all
 */
overrides: Record<string, unknown>, steps: number, pictures: number, 
/**
 * the pictures its set leaves out
 */
excluded: number, 
/**
 * the optimizer is fetched too
 */
keep_optimizer?: boolean, };

/**
 * A checkpoint the model put into ComfyUI.
 */
export type LoraSaved = { step: number, 
/**
 * its name there
 */
as: string, 
/**
 * its folder among ComfyUI's LoRAs; "": right in it
 */
folder: string, 
/**
 * the number of the prompt whose sample is its preview, from 1; 0: none
 */
preview: number, };

/**
 * The sample pictures of a training the model got.
 */
export type SamplesGot = { 
/**
 * the steps they are of; 0: from before the training
 */
steps: Array<number>, 
/**
 * the number of the one prompt asked for, from 1
 */
prompt?: number, 
/**
 * their hashes in the store
 */
pictures: Array<string>, };

/**
 * LoRAs the model asked to train, or a look at those there are, or one stopped
 * (turns/tools/training.rs). How they go on is in the store: the step names the call.
 */
export type TrainingStep = { action: TrainingAction, 
/**
 * the call's id, which its trainings have (`Training.ask`); none when it was refused
 */
ask?: string, jobs: Array<TrainingAsked>, 
/**
 * what was changed in every config
 */
overrides: Record<string, unknown>, 
/**
 * the GPU asked for, by RunPod's id
 */
gpu?: string, 
/**
 * the LoRA put into ComfyUI
 */
lora?: LoraSaved, samples?: SamplesGot, 
/**
 * the training looked at, stopped or saved from; none: all, or the pod
 */
name?: string, 
/**
 * they joined a pod approved before, without asking
 */
joined: boolean, state: StepState, 
/**
 * what went wrong; of a LoRA that was saved, what is still to be done about it
 */
err?: string, };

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
pictures?: Array<string>, err?: string, 
/**
 * ComfyUI makes them in the background, followed by a job once the reply's turn is over
 * (see `turns::jobs`)
 */
background?: boolean, 
/**
 * they could have been made in the background: the model waited for them
 */
waited?: boolean, };

/**
 * A picture in the sandbox the model looked at: one its code wrote, or one of the
 * conversation's files. The model is shown it in its next request; the reply doesn't show it as
 * a picture of its own, and later answers aren't shown it again.
 */
export type ViewStep = { 
/**
 * where it is in the sandbox: as the model gave it, and in full once it is found; empty
 * for a picture an image search found
 */
path: string, 
/**
 * the id of a picture an image search found, when it's one of those
 */
picture?: string, 
/**
 * that picture's title
 */
title?: string, state: StepState, 
/**
 * why it couldn't be shown
 */
err?: string, 
/**
 * its width and height in pixels
 */
size?: [number, number], 
/**
 * the width and height the model was shown it at, when that was smaller
 */
shown?: [number, number], 
/**
 * its hash, when the store keeps the same file (one the reply's code wrote, or one of the
 * conversation's): the page shows it from there
 */
hash?: string, };

/**
 * A place on a map, and what its card says of it.
 */
export type MapPlace = { 
/**
 * as the model asked for it
 */
asked: string, 
/**
 * its name, as the geocoder gives it, or the model's label
 */
name: string, 
/**
 * what it is, as OpenStreetMap says: "city", "castle"
 */
kind?: string, 
/**
 * where it is: its region and country
 */
in?: string, lat: number, lon: number, 
/**
 * what it covers: west, south, east, north
 */
bounds?: [number, number, number, number], 
/**
 * its page on OpenStreetMap
 */
osm?: string, 
/**
 * its article on Wikipedia
 */
wikipedia?: string, 
/**
 * the article's first lines
 */
summary?: string, 
/**
 * the article's picture, kept in the store: its hash
 */
picture?: string, };

/**
 * A map the model showed: the places it asked for, those found, each with what the page's card
 * shows of it, and those not found. Opening the chat again draws the same map from this, with
 * no new lookups.
 */
export type MapStep = { 
/**
 * the places as the model asked for them: a name to look up, or coordinates
 */
asked: Array<string>, state: StepState, 
/**
 * why there's no map
 */
err?: string, 
/**
 * those found, in the order asked
 */
places: Array<MapPlace>, 
/**
 * those not found, as asked
 */
missing: Array<string>, 
/**
 * how close the model asked the map to show one place, as a map's zoom (1 to 18)
 */
zoom?: number, };

/**
 * A picture an image search found, with its thumbnail kept in the store.
 */
export type FoundPicture = { 
/**
 * how the model names it, to look at it: the first characters of its thumbnail's hash
 */
id: string, title: string, 
/**
 * the page it's on
 */
page: string, 
/**
 * the picture itself, at its own size
 */
image: string, 
/**
 * its width and height in pixels, when the engine said
 */
size?: [number, number], 
/**
 * the engine that found it
 */
engine?: string, 
/**
 * its thumbnail, as the store keeps it
 */
thumb: string, };

/**
 * A search for pictures: what was searched for, and the pictures found whose thumbnails were
 * kept, which the page shows as a grid. Opening the chat again shows the same grid, from the
 * store, with no new requests.
 */
export type ImageSearchStep = { 
/**
 * what was searched for
 */
q: string, 
/**
 * the search engine asked alone, when the model named one
 */
engine?: string, 
/**
 * which page of its results, when not the first
 */
page?: number, 
/**
 * how many pictures the model asked for, when it named a number
 */
count?: number, state: StepState, 
/**
 * why nothing was found
 */
err?: string, 
/**
 * those found, in the engines' order
 */
pictures: Array<FoundPicture>, };

/**
 * How a turn made room in the context between its rounds.
 */
export type Compaction = "cleared" | "shortened" | "summarized" | "noted";

/**
 * Room made in the context between a turn's rounds, so that the next round fits.
 */
export type CompactStep = { how: Compaction, 
/**
 * how many tool results were cleared
 */
results?: number, 
/**
 * the note the model wrote, once written
 */
note?: string, state: StepState, 
/**
 * why the summary or the note couldn't be written
 */
err?: string, };

/**
 * A tool call whose arguments couldn't be read, so it wasn't run (turns/unread.rs).
 */
export type UnreadStep = { tool: string, 
/**
 * how much of its arguments was written, in characters
 */
chars: number, 
/**
 * the model's output reached its limit in the middle of it
 */
cut_off: boolean, state: StepState, 
/**
 * what is wrong with the arguments, when they weren't cut off
 */
err?: string, };

/**
 * A step of a reply, as it is kept: one of the kinds below, which `kind` names.
 */
export type Step = { "kind": "run" } & RunStep | { "kind": "clone" } & CloneStep | { "kind": "install" } & InstallStep | { "kind": "download" } & DownloadStep | { "kind": "read" } & ReadStep | { "kind": "document" } & DocumentStep | { "kind": "proposal" } & ProposalStep | { "kind": "memory" } & MemoryStep | { "kind": "training" } & TrainingStep | { "kind": "image" } & ImageStep | { "kind": "view" } & ViewStep | { "kind": "map" } & MapStep | { "kind": "imagesearch" } & ImageSearchStep | { "kind": "compact" } & CompactStep | { "kind": "unread" } & UnreadStep | WebStep;

/**
 * Where one of a reply's rounds of tool calls ended: how much of the reply's reasoning and text
 * had been written by then, and how many steps it had. The page draws the reply's work in the
 * order it was done from these (`rounds` on the reply), and later turns send it so (replay.rs).
 * The lengths are in UTF-16 units, as the page counts a string's.
 */
export type RoundEnd = { reasoning: number, content: number, steps: number, };

/**
 * How a reply ended, or that it is being written.
 */
export type Finish = "running" | "stop" | "length" | "full" | "limit" | "aborted" | "steered" | "error" | "incomplete";

/**
 * What runs a model. Written as its name in the API (see [`Runner::id`]).
 */
export type Runner = "flm" | "llama.cpp" | "remote";

/**
 * How much a chat's model reasons: a level, `none` for not at all, or `default`, the model's
 * own choice. The names are llama.cpp's, OpenAI's and Gemini's.
 */
export type Reasoning = "default" | "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max";

/**
 * What a model can do about reasoning.
 */
export type ReasoningKind = "none" | "always" | "levels" | "unknown";

/**
 * Where a model's levels come from.
 */
export type ReasoningVia = "native" | "budget";

/**
 * What a model can do about reasoning, for the chat's picker and the turn's clamp.
 */
export type ReasoningCaps = { kind: ReasoningKind, 
/**
 * the levels to offer, lowest first, without `none` and `default`; none for a model that
 * only thinks or doesn't
 */
levels: Array<Reasoning>, 
/**
 * thinking can be turned off
 */
off: boolean, 
/**
 * what `default` turns out to be, where known: a level, or `none`
 */
default?: Reasoning, via: ReasoningVia, 
/**
 * its runner can cap the thinking (llama.cpp)
 */
budgets: boolean, };

/**
 * What `/health` answers: the runner of the last model asked for, which runners answer, and
 * what the machine has to spare.
 */
export type Health = { status: string, 
/**
 * the engine of the last model asked for
 */
arch: string, 
/**
 * and its runner
 */
runner: Runner, 
/**
 * the last model asked for
 */
model: string | null, 
/**
 * its context, in tokens
 */
context_tokens: number, kv_slots: number, context_compaction: boolean, scheduler: HealthScheduler, runners: HealthRunners, 
/**
 * what the settings call the remote API
 */
remote_name?: string, system?: HealthSystem, };

/**
 * Which runners answer: llama.cpp's and the remote API's are null when there is none.
 */
export type HealthRunners = { flm: boolean, "llama.cpp": boolean | null, remote: boolean | null, };

/**
 * The chat requests in flight and those that ended, counted since nektar started.
 */
export type HealthScheduler = { active: number, queued: number, capacity: number, max_queue: number, completed: number, 
/**
 * ended with an error
 */
failed: number, 
/**
 * left by who asked, before the end
 */
cancelled: number, };

/**
 * The machine's memory and processors, and what the engine takes of them.
 */
export type HealthSystem = { ram_total_gb: number, ram_avail_gb: number, engine_rss_gb: number, engine_cpu_pct?: number, cores: number, 
/**
 * the GPU, when the driver says how busy it is: busy %, and the memory it holds in GB
 */
gpu_busy_pct?: number, gpu_mem_gb?: number, gpu_mem_total_gb?: number, 
/**
 * whether that memory is the GPU's own (a card's), not the system's it maps
 */
gpu_own_memory?: boolean, };

/**
 * How a server nektar may start stands, as Settings shows it.
 */
export type ServeState = "starting" | "running" | "failed" | "stopped" | "external";

/**
 * The settings nektar starts `flm serve` with.
 */
export type ServeSettings = { 
/**
 * start flm serve with nektar, when it isn't running
 */
start: boolean, 
/**
 * the model to load at start; none: FLM loads one on the first chat
 */
model: string | null, 
/**
 * `--ctx-len`; none: the model's own
 */
ctx_len: number | null, 
/**
 * `--pmode`; none: FLM's default
 */
power_mode: string | null, 
/**
 * any other options for flm serve, as a shell would split them
 */
extra_args: string, };

/**
 * flm serve as nektar sees it, for Settings. Only the desktop app, or the server with
 * `--start-flm`, starts it.
 */
export type ServeStatus = { 
/**
 * nektar can start flm serve
 */
available: boolean, 
/**
 * why it can't, when it can't
 */
reason?: string, settings: ServeSettings, 
/**
 * why the config file couldn't be read
 */
settings_error: string | null, 
/**
 * where the output of an flm serve nektar starts goes
 */
log: string, 
/**
 * where it stands, when nektar can start it
 */
state?: ServeState, 
/**
 * it runs with the saved settings
 */
applied?: boolean, 
/**
 * why the one nektar started ended
 */
error?: string | null, 
/**
 * the installed models, to load one at start
 */
models?: Array<string>, };

/**
 * The settings nektar starts llama.cpp's `llama-server` with, as a router.
 */
export type LlamaServeSettings = { 
/**
 * start llama-server with nektar
 */
start: boolean, 
/**
 * the `llama-server` command; none: llama-server, on PATH or in ~/.local/bin (commands.rs)
 */
command: string | null, 
/**
 * where nektar keeps its llama.cpp models; none: the default folder
 */
models_dir: string | null, 
/**
 * `--sleep-idle-seconds`, in minutes: a model unused this long leaves memory; none: never
 */
idle_minutes: number | null, 
/**
 * any other options for llama-server, as a shell would split them
 */
extra_args: string, 
/**
 * a llama-server started elsewhere, which nektar uses and leaves alone; read at start
 */
url: string | null, 
/**
 * ComfyUI on this machine, which llama.cpp's models share the GPU with
 */
comfyui: string | null, 
/**
 * how ComfyUI previews a picture being made, one of [`COMFYUI_PREVIEWS`]
 */
comfyui_previews: string, 
/**
 * how they share it: hand it over, one at a time (see [`crate::gpu`]), or side by side,
 * each keeping its models on the card
 */
hand_over: boolean, 
/**
 * handing it over, the chat's prompt cache waits on disk meanwhile (see [`crate::runner`])
 */
keep_cache: boolean, 
/**
 * the cache kept is the chat's among this many of the model's latest requests: the newest
 * round of a turn, or with none, the newest nearly as long as the longest
 */
keep_cache_from: number, };

/**
 * llama-server as nektar sees it, for Settings. Only the desktop app, or the server with
 * `--start-llama`, starts it.
 */
export type LlamaServeStatus = { 
/**
 * nektar runs llama-server
 */
available: boolean, 
/**
 * why it doesn't, when it doesn't and none was started elsewhere
 */
reason?: string, 
/**
 * where nektar reaches it
 */
url: string | null, settings: LlamaServeSettings, 
/**
 * why the config file couldn't be read
 */
settings_error: string | null, 
/**
 * the config file, which alone sets the command and the arguments that could start
 * programs or reach for files
 */
config_file: string | null, 
/**
 * where the output of a llama-server nektar starts goes
 */
log: string, models_dir: string, default_models_dir: string, 
/**
 * the program the command names
 */
command?: string, 
/**
 * why there is none
 */
command_error?: string, 
/**
 * where it stands: `external` for one started elsewhere
 */
state?: ServeState, 
/**
 * it runs with the saved settings
 */
applied?: boolean, 
/**
 * why the one nektar started ended
 */
error?: string | null, };

/**
 * The settings nektar starts Kokoro with, and speaks with.
 */
export type KokoroServeSettings = { 
/**
 * start Kokoro with nektar
 */
start: boolean, 
/**
 * its command line, as a shell would split it, with `{port}` and `{threads}` filled in;
 * none: nektar starts none
 */
command: string | null, 
/**
 * a Kokoro started elsewhere, which nektar uses and leaves alone; read at start
 */
url: string | null, 
/**
 * the CPU threads it may use: `OMP_NUM_THREADS` in its environment, and `{threads}`
 */
threads: number, 
/**
 * the voice when a request names none; none: nektar's default
 */
voice: string | null, 
/**
 * the speed when a request gives none: 1 is Kokoro's own pace
 */
speed: number, 
/**
 * how many seconds of a text's audio Kokoro makes ahead of the listener, at most
 */
ahead_seconds: number, 
/**
 * the longest text `/v1/audio/speech` takes, in characters
 */
max_chars: number, };

/**
 * Kokoro as nektar sees it, for Settings.
 */
export type KokoroServeStatus = { 
/**
 * nektar runs Kokoro
 */
available: boolean, 
/**
 * why it doesn't, when it doesn't and none was started elsewhere
 */
reason?: string, 
/**
 * where nektar reaches it
 */
url: string | null, settings: KokoroServeSettings, 
/**
 * why the config file couldn't be read
 */
settings_error: string | null, 
/**
 * the config file, which alone sets the command
 */
config_file: string | null, 
/**
 * where the output of a Kokoro nektar starts goes
 */
log: string, 
/**
 * the program the command names
 */
command?: string, 
/**
 * why there is none
 */
command_error?: string, 
/**
 * where it stands: `external` for one started elsewhere
 */
state?: ServeState, 
/**
 * it runs with the saved settings
 */
applied?: boolean, 
/**
 * why the one nektar started ended
 */
error?: string | null, };

/**
 * An OpenAI-compatible API elsewhere, such as OpenAI's, OpenRouter's, or a vLLM server's.
 */
export type RemoteSettings = { 
/**
 * its address, as its documentation gives it: `https://api.openai.com/v1`
 */
url: string | null, 
/**
 * the heading of its models; none: its host
 */
name: string | null, 
/**
 * the models to offer; empty: all it lists that can chat
 */
models: Array<string>, 
/**
 * the context of a model its list gives none for
 */
context: number | null, 
/**
 * whether a model its list says nothing of reads pictures
 */
pictures: boolean, };

/**
 * The API elsewhere as nektar sees it, for Settings: the settings as saved, with what the
 * environment sets in their place, and the API's state.
 */
export type RemoteStatus = { settings: RemoteSettings, 
/**
 * a key is saved
 */
has_key: boolean, 
/**
 * the address NEKTAR_REMOTE_URL or --remote-url sets in place of the saved one
 */
url_from_env: string | null, 
/**
 * NEKTAR_REMOTE_KEY sets the key in place of the saved one
 */
key_from_env: boolean, 
/**
 * nektar has a config file to save the settings in
 */
can_save: boolean, 
/**
 * why the API isn't used or doesn't answer
 */
error: string | null, 
/**
 * the API in use: its heading
 */
name?: string, 
/**
 * and the models it offers, by id
 */
models?: Array<string>, };

/**
 * When Nektar gives up on a pod or a training, and how much is asked for at once.
 */
export type RunPodLimits = { 
/**
 * a new pod is judged after this many minutes: ready, or as good as, or given up
 */
judged_minutes: number, 
/**
 * the most minutes a new pod gets to be ready
 */
ready_minutes: number, 
/**
 * how many pods are tried under one approval, when they are too slow or fail to start
 */
pods_tried: number, 
/**
 * how many minutes an approval waits for a GPU to be free
 */
gpu_wait_minutes: number, 
/**
 * a training that gets no further for this many minutes is given up, and so is a pod where
 * AI Toolkit doesn't answer for as long
 */
stuck_minutes: number, 
/**
 * how many minutes a pod that ends has to give what was trained on it
 */
fetch_minutes: number, 
/**
 * with nektar off, RunPod stops a pod this many minutes after its trainings should be done
 */
off_minutes: number, 
/**
 * the same, from now, while it can't be told when they will be done
 */
off_unknown_minutes: number, 
/**
 * how many hours before a pod reaches its cap the chats are told again
 */
cap_notice_hours: number, 
/**
 * how many trainings may be asked for in one go
 */
trainings_asked: number, 
/**
 * what a file of a training set may be, in MB; a larger one couldn't be sent to a pod
 */
file_mb: number, 
/**
 * what a training set may be in all, in MB
 */
set_mb: number, };

/**
 * How nektar rents GPUs from RunPod to train LoRAs. Always from its Secure Cloud, which is
 * therefore not a setting.
 */
export type RunPodSettings = { 
/**
 * the id of the user's pod template, which runs AI Toolkit; none: not chosen yet
 */
template: string | null, 
/**
 * the GPUs to rent, by RunPod's ids, the first one tried first
 */
gpus: Array<string>, 
/**
 * the pod's own disk, for the models, in GB
 */
disk_gb: number, 
/**
 * what a pod may cost before nektar asks, in whole dollars
 */
cap_usd: number, 
/**
 * a pod with nothing to train ends after this many minutes
 */
idle_minutes: number, 
/**
 * how many trainings a pod is given at once: the one that runs, and those next in AI
 * Toolkit's queue; the others wait in nektar's
 */
at_once: number, 
/**
 * the chat's model may ask to train LoRAs
 */
in_chats: boolean, 
/**
 * a chat is told of each checkpoint of the trainings it asked for, and its model answers
 */
checkpoint_notes: boolean, 
/**
 * the folder in ComfyUI's LoRAs where trained ones go to begin with; none: right in it
 */
lora_folder: string | null, limits: RunPodLimits, };

/**
 * The settings as saved, for Settings.
 */
export type RunPodStatus = { settings: RunPodSettings, 
/**
 * a key is saved
 */
has_key: boolean, 
/**
 * nektar has a config file to save the settings in
 */
can_save: boolean, 
/**
 * why the settings can't be read
 */
error: string | null, };

/**
 * How many of a GPU there are to rent now.
 */
export type RunPodStock = "high" | "medium" | "low" | "none" | "unknown";

/**
 * A GPU to rent in the Secure Cloud.
 */
export type RunPodGpu = { 
/**
 * RunPod's id, which the settings name it by: `NVIDIA GeForce RTX 5090`
 */
id: string, 
/**
 * its short name: `RTX 5090`
 */
name: string, memory_gb: number, 
/**
 * dollars an hour
 */
price: number, stock: RunPodStock, };

/**
 * The user's template, without the values of its variables.
 */
export type RunPodTemplate = { name: string, image: string, 
/**
 * the size of its volume disk, which outlives a stop, in GB
 */
volume_gb: number | null, };

/**
 * What RunPod says of the account, for Settings. Each part is there, or its problem is.
 */
export type RunPodAccount = { 
/**
 * the account's money, in dollars
 */
balance: number | null, 
/**
 * the template the settings name
 */
template: RunPodTemplate | null, 
/**
 * the GPUs there are to rent, the cheapest first
 */
gpus: Array<RunPodGpu> | null, 
/**
 * why something couldn't be read, or what stands in the way
 */
problems: Array<string>, 
/**
 * pods there with a name as Nektar gives, that this Nektar doesn't know: another's, or left
 * from a data folder since lost
 */
strays: Array<string>, };

export type RunPodPodState = "creating" | "starting" | "ready" | "ending" | "gone";

export type RunPodDownload = { done_bytes: number, total_bytes: number, 
/**
 * over the last minute; none before that can be said
 */
bytes_per_second: number | null, };

export type RunPodFetching = { 
/**
 * the training the file is of
 */
training: string, done_bytes: number, total_bytes: number, };

/**
 * AI Toolkit's own page on a pod, for the user to open.
 */
export type RunPodToolkit = { address: string, 
/**
 * that Nektar chose, for this pod alone
 */
password: string, };

/**
 * A rented pod, for the page.
 */
export type RunPodPod = { 
/**
 * its name at RunPod
 */
name: string, state: RunPodPodState, 
/**
 * RunPod's id for its GPU
 */
gpu: string, 
/**
 * dollars an hour
 */
price: number, data_center: string | null, created: number, ended: number | null, 
/**
 * why it ended, or is to
 */
why: string | null, 
/**
 * the base model on its way there
 */
download: RunPodDownload | null, 
/**
 * what was trained, on its way here
 */
fetching: RunPodFetching | null, 
/**
 * while RunPod has the pod; it takes a moment to answer
 */
toolkit: RunPodToolkit | null, };

/**
 * An approval to rent, and what came of it, for the page.
 */
export type RunPodRental = { id: string, 
/**
 * it may rent, or has a pod
 */
open: boolean, cap_usd: number, 
/**
 * dollars so far, by the hourly prices
 */
spent: number, 
/**
 * how it ended
 */
why: string | null, 
/**
 * what stands in the way now
 */
trouble: string | null, 
/**
 * the pod is stopped with files on it that aren't fetched: the user has them fetched, or ends
 * it without them
 */
stuck: boolean, 
/**
 * the first one first: more than one when some were too slow
 */
pods: Array<RunPodPod>, 
/**
 * how many may be tried
 */
pods_tried: number, };

export type TrainingState = "asked" | "waiting" | "sending" | "queued" | "training" | "done" | "failed" | "stopped";

/**
 * A training, for the page.
 */
export type Training = { id: string, name: string, state: TrainingState, step: number, steps: number, pictures: number, 
/**
 * the pictures the set leaves out
 */
excluded: number, 
/**
 * what AI Toolkit says it is doing
 */
info: string, 
/**
 * told to stop, and not stopped yet
 */
stopping: boolean, created: number, started: number | null, ended: number | null, 
/**
 * why it failed or was stopped
 */
why: string | null, 
/**
 * the call in a chat it was asked for with
 */
ask: string | null, 
/**
 * the checkpoints that are here, and the sample pictures
 */
loras: number, samples: number, 
/**
 * what they and the optimizer take, in bytes
 */
bytes: number, 
/**
 * the training is over, and some of what it made is still on its pod
 */
coming: boolean, 
/**
 * the pod went with some of it
 */
lost: boolean, };

export type TrainingFileKind = "lora" | "sample" | "optimizer";

/**
 * A file a training made.
 */
export type TrainingFile = { 
/**
 * which time it was trained: more than the first when its pod ended before it was done
 */
run: number, name: string, kind: TrainingFileKind, 
/**
 * the step it is of; 0: from before the training
 */
step: number, size: number, 
/**
 * where it was put among ComfyUI's LoRAs
 */
comfy: string | null, };

export type TrainingFiles = { files: Array<TrainingFile>, 
/**
 * what its samples were made with, in the order of their numbers
 */
prompts: Array<string>, };

/**
 * Where a LoRA can be put.
 */
export type LoraPlaces = { 
/**
 * the folders LoraManager has its LoRAs in, as full paths
 */
roots: Array<string>, 
/**
 * the folders in those that have LoRAs in them
 */
folders: Array<string>, 
/**
 * the one Settings has for trained LoRAs; "": none, right in the root
 */
folder: string, 
/**
 * why none can be put there now
 */
problem: string | null, };

/**
 * What the page is told once one was.
 */
export type ComfySaved = { notice: string | null, files: Array<TrainingFile>, 
/**
 * what its samples were made with, in the order of their numbers
 */
prompts: Array<string>, };

/**
 * How long trainings take on a GPU, by the latest of them: on the pod there is, by those on it
 * where they say.
 */
export type TrainingPace = { 
/**
 * RunPod's id for it
 */
gpu: string, 
/**
 * from asking for a pod to the first step of its first training, in ms
 */
start_ms: number | null, 
/**
 * from the start of a later training to its first step, in ms
 */
load_ms: number | null, 
/**
 * a step, its samples and checkpoints counted in, in ms
 */
step_ms: number | null, };

/**
 * Where telemetry goes, and how much of it waits: `[telemetry]`, read at start.
 */
export type TelemetrySettings = { 
/**
 * send traces, logs and metrics
 */
enabled: boolean, 
/**
 * the stores' machine on the LAN, `http://192.168.50.10`: each store at its usual port
 * there
 */
address: string | null, 
/**
 * Tempo's OTLP traces, in full; none: from the address
 */
traces_url: string | null, 
/**
 * VictoriaMetrics' OTLP metrics, in full; none: from the address
 */
metrics_url: string | null, 
/**
 * VictoriaLogs' OTLP logs, in full; none: from the address
 */
logs_url: string | null, 
/**
 * spans waiting to be sent, at most: more are dropped
 */
span_queue: number, 
/**
 * log records waiting to be sent, at most: more are dropped
 */
log_queue: number, 
/**
 * how long one export may take, in seconds, before it's given up
 */
export_timeout_s: number, 
/**
 * how often the metrics are sent, in seconds
 */
metric_interval_s: number, 
/**
 * the share of new traces kept, in percent; a trace begun elsewhere keeps its caller's
 * choice
 */
sampling_percent: number, };

/**
 * Telemetry as the server started with it, for Settings: shown, not changed there.
 */
export type TelemetryStatus = { 
/**
 * the settings applied at start
 */
settings: TelemetrySettings, 
/**
 * where each signal goes, as the settings have it
 */
traces: string | null, metrics: string | null, logs: string | null, 
/**
 * whether telemetry goes out now
 */
sending: boolean, 
/**
 * why the config file's settings couldn't be used; then nothing goes out
 */
error: string | null, 
/**
 * the config file, where they are changed
 */
file: string | null, 
/**
 * the file says otherwise now: a restart applies it
 */
changed: boolean, };

/**
 * What Settings shows of the sandbox.
 */
export type SandboxStatus = { podman: boolean, 
/**
 * the image is built
 */
image: boolean, building: boolean, 
/**
 * why the last build failed
 */
failed: string | null, 
/**
 * the last build's output, its last lines
 */
output: Array<string>, 
/**
 * what the image has, a few lines
 */
inventory: string | null, };

export type ModelPullPhase = "downloading" | "cancelling" | "verifying" | "done" | "cancelled" | "failed" | "unconfirmed" | "incompatible";

/**
 * A download of one of FLM's models, as the page follows it.
 */
export type ModelPull = { id: string, model: string, phase: ModelPullPhase, bytes_done: number, 
/**
 * none until `flm pull` has said what every file of it is
 */
bytes_total: number | null, message: string | null, };

export type LlamaPullPhase = "downloading" | "cancelling" | "verifying" | "done" | "cancelled" | "failed";

/**
 * A download of a llama.cpp model from Hugging Face, as the page follows it.
 */
export type LlamaPull = { id: string, 
/**
 * the model's id
 */
model: string, repo: string, phase: LlamaPullPhase, 
/**
 * the file being fetched or checked
 */
file: string | null, bytes_done: number, bytes_total: number, message: string | null, };

/**
 * How full a conversation leaves a model's context, for the page's meter.
 */
export type ContextUse = { 
/**
 * about how many tokens sending the conversation takes
 */
used: number, 
/**
 * the model's context, in tokens; null when its runner doesn't say
 */
size: number | null, 
/**
 * there is something before the last question that "Summarize now" would summarize
 */
can_compact: boolean, };

/**
 * Where a file came from.
 */
export type FileOrigin = "uploaded" | "code" | "comfyui" | "downloaded";

/**
 * A chat a file is in, and the first message there that has it.
 */
export type FileChat = { id: string, title: string, message: string, };

/**
 * A file as the Files list shows it.
 */
export type KeptFile = { 
/**
 * the file shown: for a picture the user attached, its scaled copy
 */
hash: string, 
/**
 * the other files that go with it: a picture's original
 */
also: Array<string>, 
/**
 * its name, when a message gives one
 */
name: string | null, mime: string, 
/**
 * in bytes: of the original, when there is one
 */
size: number, 
/**
 * shown as a picture
 */
picture: boolean, 
/**
 * a picture's width and height in pixels, as its file says, for the page to place it before
 * it loads: none for a file Nektar can't read the size of
 */
width: number | null, height: number | null, origin: FileOrigin, 
/**
 * where it was downloaded from, for a file downloaded
 */
url?: string, 
/**
 * ComfyUI made it in the background, after the reply that asked for it
 */
background: boolean, 
/**
 * when the first message with it was saved, in milliseconds
 */
created: number, 
/**
 * the chats it is in, the first first
 */
chats: Array<FileChat>, };

/**
 * Which files the Files list shows, by where they came from: what the user attached, what
 * Nektar made (the code's files and ComfyUI's pictures), and what a reply's code downloaded.
 */
export type FileFilter = "all" | "uploaded" | "generated" | "downloaded";

/**
 * How many files the search finds under each filter.
 */
export type FileCounts = { all: number, uploaded: number, generated: number, downloaded: number, };

/**
 * A page of the Files list.
 */
export type FilesPage = { files: Array<KeptFile>, 
/**
 * where the next page starts, to ask for as `after`: none after the last page
 */
next: string | null, 
/**
 * how many files the search finds under each filter, on every page
 */
counts: FileCounts, 
/**
 * the bytes of all the files the search finds under the filter, on every page
 */
size: number, };

/**
 * A chat in the bin, as the page lists it.
 */
export type BinnedChat = { id: string, title: string, created: number, updated: number, 
/**
 * its system prompt, as the list has it
 */
promptId: string | null, 
/**
 * when it went to the bin, in milliseconds
 */
binned: number, 
/**
 * the project it goes back to when restored: the one it was in, while that is still there
 */
projectId: string | null, };

/**
 * A memory, as the page lists it.
 */
export type Memory = { 
/**
 * its number, never used again: the model sees it as `m12`
 */
id: number, 
/**
 * the project it applies in, and those inside it; none: everywhere
 */
project_id: string | null, line: string, details: string, 
/**
 * the chat it came from, while that is there and not in the bin, and the reply; none for
 * one the user wrote
 */
conversation: string | null, message: string | null, created: number, updated: number, 
/**
 * when it was removed; none while it is in use
 */
removed: number | null, };

/**
 * What a memory says, and where it applies: as the user or the model writes it, and as a change
 * keeps it (memory_changes.rs).
 */
export type MemoryText = { line: string, details: string, project_id: string | null, };

/**
 * What a change does to a memory.
 */
export type MemoryAction = "add" | "update" | "forget";

/**
 * Where a change is.
 */
export type MemoryChangeState = "made" | "undone" | "pending" | "approved" | "discarded";

/**
 * A change of the model's to a memory.
 */
export type MemoryChange = { id: string, 
/**
 * the memory's number; none for a new one not saved yet
 */
memory: number | null, action: MemoryAction, 
/**
 * the memory as it was; none for one added, and once that isn't kept any more
 */
before: MemoryText | null, 
/**
 * as it became, or would; none for one forgotten, and once that isn't kept any more
 */
after: MemoryText | null, state: MemoryChangeState, conversation: string, 
/**
 * the reply that made it
 */
message: string, created: number, 
/**
 * when the user undid, approved or discarded it
 */
settled: number | null, };

/**
 * All the page shows of memories.
 */
export type MemoryList = { 
/**
 * those in use, by number
 */
memories: Array<Memory>, 
/**
 * those removed, the latest first
 */
removed: Array<Memory>, 
/**
 * what waits for the user, the oldest first
 */
waiting: Array<MemoryChange>, 
/**
 * the memories a chat isn't given at its start, as they don't fit in Settings' budget, by
 * the project it is in; under "" for a chat in none. Only where there are any
 */
left_out: { [key in string]: Array<number> }, };

/**
 * A file a document carries, with the user's description of it.
 */
export type DocumentFile = { name: string, hash: string, mime: string, 
/**
 * its bytes, as the store has them: what the page sends is ignored
 */
size: number, description: string, };

/**
 * A document as the page edits it and the model reads it: the version in use.
 */
export type StoredDocument = { id: string, document_type: string, topic: string, 
/**
 * the version in use, counted from 1
 */
version: number, 
/**
 * always a JSON object
 */
document: JsonObject, files: Array<DocumentFile>, created: number, updated: number, };

/**
 * A document as a list shows it.
 */
export type DocumentSummary = { id: string, document_type: string, topic: string, 
/**
 * other names its topic goes by (its `aliases`)
 */
aliases: Array<string>, version: number, updated: number, 
/**
 * its keys at the top, in order
 */
keys: Array<string>, 
/**
 * how many files it carries
 */
files: number, };

/**
 * A version saved, as its history shows it.
 */
export type DocumentVersion = { version: number, saved: number, document: JsonObject, files: Array<DocumentFile>, 
/**
 * the proposal of the model's it came from, when the user approved one
 */
proposal: string | null, };

/**
 * What the page saves: the document as edited, and the version it was edited from.
 */
export type DocumentEdit = { document_type: string, topic: string, document: JsonObject, files: Array<DocumentFile>, 
/**
 * the version the edit started from; none for a new document
 */
base_version?: number, };

/**
 * What an import did.
 */
export type DocumentsImport = { document_type: string, 
/**
 * documents that weren't here
 */
added: number, 
/**
 * documents of a topic that was, saved as their new version
 */
updated: number, };

/**
 * Where a proposal is: pending until the user settles it, or a later proposal of the same
 * document in the same chat takes its place.
 */
export type ProposalState = "pending" | "approved" | "rejected" | "superseded";

/**
 * A change the model proposed: the document as it would be.
 */
export type Proposal = { id: string, document_type: string, topic: string, 
/**
 * the document it changes; none for a new one
 */
document_id: string | null, 
/**
 * the version it was made from
 */
base_version: number | null, document: JsonObject, 
/**
 * every file the document would carry; none once it is settled
 */
files: Array<DocumentFile>, 
/**
 * the model's reason, in a line
 */
why: string, conversation: string, 
/**
 * the reply that proposed it, and its step there
 */
message: string, step: number, state: ProposalState, 
/**
 * approved: the version it made, and whether the user edited it first
 */
version: number | null, edited: boolean, created: number, settled: number | null, };

/**
 * A proposal as its card shows it: with the version it was made from, and the version in use
 * now, which differ when the document changed since.
 */
export type ProposalView = { 
/**
 * the version it was made from, to draw what it changes
 */
before: DocumentVersion | null, 
/**
 * the version in use now; none while there is no such document
 */
current_version: number | null, id: string, document_type: string, topic: string, 
/**
 * the document it changes; none for a new one
 */
document_id: string | null, 
/**
 * the version it was made from
 */
base_version: number | null, document: JsonObject, 
/**
 * every file the document would carry; none once it is settled
 */
files: Array<DocumentFile>, 
/**
 * the model's reason, in a line
 */
why: string, conversation: string, 
/**
 * the reply that proposed it, and its step there
 */
message: string, step: number, state: ProposalState, 
/**
 * approved: the version it made, and whether the user edited it first
 */
version: number | null, edited: boolean, created: number, settled: number | null, };

/**
 * What approving a proposal did: the proposal as settled, and the document as saved.
 */
export type Approval = { proposal: Proposal, document: StoredDocument, };

export type LlamaRole = "model" | "projector" | "draft";

/**
 * What a model's GGUF header says about it, read when it's added.
 */
export type LlamaFacts = { architecture?: string, 
/**
 * `general.name`
 */
name?: string, 
/**
 * `general.basename`, such as "gemma-4"
 */
base_name?: string, 
/**
 * `general.size_label`, such as "26B-A4B"
 */
size_label?: string, 
/**
 * the file type llama.cpp names, such as "Q4_K_M"
 */
quantization?: string, 
/**
 * the context it was trained with
 */
context_length?: number, 
/**
 * for a mixture of experts: how many, and how many each token uses
 */
experts?: number, experts_used?: number, 
/**
 * its chat template turns thinking on and off (`enable_thinking`)
 */
thinks: boolean, 
/**
 * it holds its own multi-token-prediction head, which drafts for speculative decoding with
 * no draft model (`{arch}.nextn_predict_layers`, as Qwen 4's and GLM's do); none: not read
 * yet, in a model added before Nektar read it, and read when the models are next listed
 */
drafter?: boolean, };

/**
 * A KV cache's numbers: 16 bits, or quantized to 8 or 4, which takes a half or a quarter of
 * the memory. llama.cpp turns flash attention on for a quantized one.
 */
export type KvCache = "f16" | "q8_0" | "q4_0";

/**
 * A GGUF file in a folder, for picking the files of a model to add.
 */
export type LlamaCandidate = { path: string, name: string, size: number, 
/**
 * what it looks like: a model, a projector or a draft; None when its header doesn't read
 */
role: LlamaRole | null, facts: LlamaFacts, 
/**
 * the parts of a model split in several files, the first one included; empty otherwise
 */
parts?: Array<string>, error?: string, 
/**
 * the id it could be added under
 */
suggested_id: string, };

/**
 * A folder's GGUF files and the folders in it.
 */
export type LlamaFolder = { dir: string, parent: string | null, dirs: Array<string>, files: Array<LlamaCandidate>, };

/**
 * What adding files on this computer asks for.
 */
export type LocalLlamaModel = { id: string, name?: string, model: string, projector?: string, draft?: string, };

/**
 * A GGUF file in a repository.
 */
export type HfFile = { 
/**
 * in the repository
 */
path: string, size: number, sha256: string | null, };

/**
 * One quantization of the model: one file, or the parts of one in several.
 */
export type HfQuantization = { 
/**
 * what sets it apart from the others, such as `UD-Q4_K_XL`
 */
label: string, files: Array<HfFile>, size: number, };

/**
 * A Hugging Face repository's GGUF files at its latest commit, grouped, with what the machine
 * has for one of them, in bytes.
 */
export type HfRepo = { repo: string, revision: string, suggested_id: string, 
/**
 * the machine's memory
 */
ram: number | null, 
/**
 * what the GPU can map
 */
gpu_memory: number | null, 
/**
 * whether the GPU's memory is its own (a card's), beside the machine's
 */
gpu_own_memory: boolean | null, 
/**
 * what is free on the models folder's disk
 */
disk_free: number | null, quantizations: Array<HfQuantization>, 
/**
 * `mmproj` files, which let a model read pictures
 */
projectors: Array<HfFile>, 
/**
 * draft models for speculative decoding: names with `mtp` or `draft`
 */
drafts: Array<HfFile>, };

/**
 * What `POST /llama/pull` asks for: a repository at a commit, the files to fetch by their
 * paths there, and the model's id and name.
 */
export type HfPullRequest = { repo: string, revision: string, id: string, name?: string, 
/**
 * the model's file, or its parts
 */
model: Array<string>, projector?: string, draft?: string, };

/**
 * What removing a model would take, for the page to confirm.
 */
export type ModelRemoval = { disk_bytes: number | null, 
/**
 * the models that share its folder
 */
shared: Array<string>, 
/**
 * models built on it that have files of their own
 */
dependants: Array<string>, 
/**
 * those of them FLM has loaded; none when it didn't say
 */
loaded: Array<string> | null, };

/**
 * One model's settings; each one unset keeps its runner's default.
 */
export type Sampling = { temperature?: number, top_k?: number, top_p?: number, min_p?: number, repetition_penalty?: number, };

export type Voice = { id: string, default: boolean, };

/**
 * Kokoro's voices, and the one a request without a voice gets.
 */
export type Voices = { voices: Array<Voice>, default: string, };

/**
 * What Nektar keeps on disk, by kind, in bytes.
 */
export type DiskParts = { 
/**
 * llama.cpp's models, in the data folder or wherever they are kept
 */
models: number, 
/**
 * the files chats, documents and skills name: attached, downloaded or written by code
 */
files: number, 
/**
 * the repositories cloned for the chats' code
 */
repos: number, 
/**
 * the packages installed for it, their download cache, and its scratch folders
 */
code: number, 
/**
 * the LoRAs trained, their sample pictures, and the sets that wait to be trained
 */
trainings: number, 
/**
 * the store's database, and the copies made before its migrations
 */
database: number, 
/**
 * the rest: pictures' previews, the sandbox's runs, the prompt cache kept for ComfyUI
 */
other: number, };

/**
 * One chat's share, in bytes.
 */
export type ChatDiskUse = { id: string, title: string, 
/**
 * in the bin, waiting to go for good
 */
binned: boolean, 
/**
 * the text of its messages, of every branch, its draft and its queued messages
 */
messages: number, 
/**
 * the files its messages name, each once: one named in another chat too counts in both
 */
files: number, 
/**
 * its cloned repositories
 */
repos: number, 
/**
 * its installed packages and its scratch folder
 */
code: number, total: number, };

/**
 * What Settings' "Disk use" shows: `GET /store/disk-use`.
 */
export type DiskUse = { 
/**
 * when the folders were measured, in milliseconds
 */
measured: number, 
/**
 * Nektar's data folder
 */
folder: string, 
/**
 * all of it, each file once
 */
total: number, parts: DiskParts, 
/**
 * every chat, the bin's too, the largest first
 */
chats: Array<ChatDiskUse>, };

export const COMPACT_AT = 0.7

/** The limits among the page's settings, each with its default and bounds. */
export const LIMITS = {
  /** how many times the model may run code in one answer, and the rounds that adds */
  codeRuns: { default: 20, least: 1, most: 1000 },
  /** how much of what a run prints the model reads, and of its errors, in characters: the
   * sandbox keeps 64 KB of each (nektar-run) */
  codeOutput: { default: 40000, least: 1000, most: 65536 },
  /** how long a run may take, in seconds: the code stops 2 seconds before the container
   * does, to give back its output and files */
  codeTime: { default: 300, least: 5, most: 3600 },
  /** how much memory a run may use, in GB */
  codeMemory: { default: 2, least: 1, most: 32 },
  /** how much swap a run may use besides its memory, in GB */
  codeSwap: { default: 1, least: 0, most: 32 },
  /** how many of the files the answer's runs write to /work/out are kept */
  codeFiles: { default: 100, least: 1, most: 1000 },
  /** how large the folder of the files for the user (/work/out) may be, in MB: it is in the
   * sandbox's memory, and comes back whole after each run, so it goes less far than the
   * scratch folder */
  codeOutMb: { default: 50, least: 10, most: 1024 },
  /** how many pictures the model may look at (view_image) in one answer, in the sandbox and
   * those its image searches found: each is about as much of the context as an attached one */
  codeViews: { default: 50, least: 1, most: 500 },
  /** how large the code's scratch folder (/work/scratch) may be, in MB: it is in the
   * sandbox's memory, as /work/out is */
  codeScratchMb: { default: 200, least: 10, most: 4096 },
  /** how large the sandbox's /tmp may be, in MB: it is in its memory too, and gone with the
   * answer; what a run prints goes there before it is cut */
  codeTmpMb: { default: 256, least: 64, most: 4096 },
  /** how large a git repository cloned for the code (clone_repo) may be on disk, its history
   * included, in MB */
  cloneMb: { default: 200, least: 1, most: 4096 },
  /** how many repositories one answer may clone, and the rounds that adds */
  clones: { default: 3, least: 1, most: 50 },
  /** how large a chat's set of installed packages (install_packages) may be, each language's,
   * in MB */
  packagesMb: { default: 2048, least: 1, most: 16384 },
  /** how large the packages' download cache, which every chat shares, may be, in MB */
  packageCacheMb: { default: 20480, least: 512, most: 204800 },
  /** how many times one answer may install packages, and the rounds that adds */
  installs: { default: 3, least: 1, most: 50 },
  /** how large a file the model downloads for its code may be, in MB */
  downloadMb: { default: 50, least: 1, most: 1024 },
  /** how long a download may take, in seconds */
  downloadTime: { default: 60, least: 5, most: 600 },
  /** how many files one answer may download, and the rounds that adds */
  downloads: { default: 10, least: 1, most: 100 },
  /** how many rounds of one answer may search the web or open pages */
  webRounds: { default: 10, least: 1, most: 100 },
  /** how many pictures an image search returns, unless the model asks for fewer */
  imageResults: { default: 12, least: 1, most: 50 },
  /** how many results of a web search the model is given, on each page of them */
  webResults: { default: 6, least: 1, most: 10 },
  /** how much of a page's text the model is given, in characters, its list of files included */
  webPageChars: { default: 4000, least: 500, most: 100000 },
  /** how much of a text file's text the model is given, in characters: more than a page's,
   * as data is read for its values, not its gist */
  webTextChars: { default: 12000, least: 1000, most: 100000 },
  /** how many maps one answer may show, and the rounds that adds */
  maps: { default: 3, least: 1, most: 50 },
  /** how many places one map shows: they are looked up one a second */
  mapPlaces: { default: 10, least: 1, most: 50 },
  /** the fewest rounds of calls an answer has, whatever its tools give it: with the rounds of
   * searches and pages in them, which come on top once they are more */
  leastRounds: { default: 6, least: 1, most: 100 },
  /** how many more rounds an answer has each time the user steers it, any of which may search
   * the web: what is asked late in an answer may need some */
  steerRounds: { default: 3, least: 0, most: 50 },
  /** how many more rounds an answer that may make pictures has, to search LoRAs in */
  loraRounds: { default: 2, least: 0, most: 50 },
  /** how many more rounds an answer that may look up ComfyUI's nodes has, to look them up in */
  nodeRounds: { default: 10, least: 0, most: 100 },
  /** how many more rounds an answer that may train LoRAs has, to ask for them and look at them
   * in */
  trainingRounds: { default: 4, least: 0, most: 50 },
  /** how many times the model may run a ComfyUI workflow in one answer */
  imageRuns: { default: 4, least: 1, most: 100 },
  /** how long a workflow run may take, its wait in ComfyUI's queue included, in minutes: the
   * chat's, and other apps' */
  imageMinutes: { default: 10, least: 1, most: 240 },
  /** how many workflow runs a chat may have going in the background at once */
  imagesAtOnce: { default: 4, least: 1, most: 50 },
  /** how long a picture another app sent is kept after it was last sent or used, in minutes */
  appPictureMinutes: { default: 60, least: 5, most: 1440 },
  /** the largest picture another app may send, in megabytes */
  appPictureMegabytes: { default: 16, least: 1, most: 64 },
  /** how many documents a search of the model's lists */
  documentsListed: { default: 20, least: 1, most: 200 },
  /** how many times the model may search or read documents in one answer */
  documentReads: { default: 20, least: 1, most: 200 },
  /** how much of a document one read gives the model, in characters */
  documentsReadChars: { default: 12000, least: 1000, most: 100000 },
  /** how many files a document carries */
  documentFiles: { default: 20, least: 1, most: 200 },
  /** how large a document's file may be, in MB: at most what the page uploads */
  documentFileMb: { default: 16, least: 1, most: 100 },
  /** how many changes to documents the model may propose in one answer */
  documentProposals: { default: 50, least: 1, most: 500 },
  /** about how many tokens the memories' lines may take at the start of a chat */
  memoryTokens: { default: 1000, least: 100, most: 20000 },
  /** how long a memory's line may be, in characters */
  memoryLineChars: { default: 200, least: 80, most: 1000 },
  /** how long a memory's details may be, in characters */
  memoryDetailsChars: { default: 4000, least: 500, most: 50000 },
  /** how many memories the model may save, update or forget in one answer */
  memorySaves: { default: 10, least: 1, most: 100 },
  /** how many times it may read or search memories in one answer */
  memoryReads: { default: 10, least: 1, most: 100 },
  /** how many days a deleted chat, or a removed memory, waits before it goes for good */
  binDays: { default: 3, least: 1, most: 30 },
  /** how many of the chats last viewed are kept for Ctrl+Tab and the quick-open box */
  recentKept: { default: 20, least: 5, most: 100 },
} as const

/** The key of a limit in the page's settings. */
export type LimitKey = keyof typeof LIMITS
