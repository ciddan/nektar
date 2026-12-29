//! The steps of a reply: what the model did on the way to its answer, each kept on the reply
//! (`steps`) as the page shows it. The page's side of them is `Step` in
//! `web/src/lib/server-types.ts`, made from these.
//!
//! A step is written here as it is made and as it goes on, and one kept on a saved reply is read
//! back through the same types ([`Step::read`], in read.rs): a reply saved by an older Nektar may
//! have fewer fields, which are then their defaults, and one saved by a newer Nektar may have a
//! kind of step this one doesn't know.

mod read;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

pub use self::read::{IN_BACKGROUND, steps_of};

/// A step of a reply, as it is kept: one of the kinds below, which `kind` names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Step {
    Run(RunStep),
    Clone(CloneStep),
    Install(InstallStep),
    Download(DownloadStep),
    Read(ReadStep),
    Document(DocumentStep),
    Proposal(ProposalStep),
    Memory(MemoryStep),
    Training(TrainingStep),
    Image(ImageStep),
    View(ViewStep),
    Map(MapStep),
    /// a search for pictures, shown as a grid
    ImageSearch(ImageSearchStep),
    Compact(CompactStep),
    /// a call that couldn't be read, which wasn't run
    Unread(UnreadStep),
    /// a search or a page opened: it says which itself
    #[serde(untagged)]
    Web(WebStep),
    /// one of a kind this Nektar doesn't know, as it is kept
    #[serde(untagged)]
    #[ts(skip)]
    Unknown(Value),
}

/// How far a step is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename = "StepState")]
pub enum State {
    /// begun
    Run,
    /// a workflow's job, waiting in ComfyUI's queue
    Queued,
    /// a workflow's job, on a node
    Running,
    Ok,
    Err,
    /// the user stopped the turn while a workflow ran
    Stopped,
    /// a saved step says none, or one this Nektar doesn't know: it isn't going on, nor done
    #[default]
    #[serde(other)]
    #[ts(skip)]
    Unknown,
}

impl State {
    /// Whether a step so is begun and not yet over.
    pub fn goes_on(self) -> bool {
        matches!(self, State::Run | State::Queued | State::Running)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum WebKind {
    Search,
    Open,
}

/// A web search, or a page of the web read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(optional_fields)]
pub struct WebStep {
    // (with no default, unlike the rest: a step isn't one of these without it)
    pub kind: WebKind,
    /// what was searched for
    #[serde(default)]
    pub q: String,
    /// the search engine asked alone, when the model named one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// which page of its results, when not the first
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// the page opened
    #[serde(default)]
    pub url: String,
    /// the page's title
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// what it found, as numbers of the reply's `sources`, from 1
    #[serde(default)]
    pub results: Vec<usize>,
    /// a file opened that isn't text: its type
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// and its size, when the server said it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// the links of the page opened, files first, as later answers are given them again
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<PageLink>>,
}

/// A link on a page opened.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct PageLink {
    /// its words
    pub text: String,
    pub url: String,
    /// it leads to a file rather than a page
    pub file: bool,
}

/// Code the model ran in the sandbox. What the run gave is there once it ran.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(optional_fields)]
pub struct RunStep {
    #[ts(type = "'python' | 'bash' | 'node' | 'bun' | 'deno'")]
    pub language: String,
    pub code: String,
    pub state: State,
    /// why the sandbox couldn't run it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// how the code ended: its exit code, or none when it didn't end by itself
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "read::present"
    )]
    pub exit: Option<Option<i32>>,
    /// stopped at the time limit
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    /// the files it wrote, by name, which the reply's `files` has
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
}

/// A git repository the server cloned for the model's code. Where it is, at what commit and how
/// large, once it is cloned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct CloneStep {
    /// the URL as the model gave it
    pub url: String,
    /// how the reply names it: `owner/repo`, or the URL when it isn't one that can be cloned
    pub repo: String,
    /// the branch or tag asked for
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub state: State,
    /// why it wasn't cloned
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// where the code finds it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// the commit cloned, whole
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// what it takes on disk, its history included, in bytes
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// Packages the server installed for the model's code: from a manifest of the conversation's
/// files, or a list. What was asked for and what the filter dropped, once the manifest is
/// read; what was installed, or the end of what the installer printed when it failed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct InstallStep {
    /// the manifest, as the model named it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
    /// the packages listed, as the model named them
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packages: Option<Vec<String>>,
    /// whose packages: once known
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(type = "'node' | 'deno' | 'python'")]
    pub language: Option<String>,
    /// what they are for, as the reply names it: the manifest's folder, or the manifest
    #[serde(rename = "for", skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// the package manager that installs them: npm, pnpm, yarn, bun, deno or uv
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(type = "'npm' | 'pnpm' | 'yarn' | 'bun' | 'deno' | 'uv'")]
    pub installer: Option<String>,
    pub state: State,
    /// why they weren't installed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// the end of what the installer printed, when it failed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// what the filter left out, and why: each `[what, why]`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dropped: Option<Vec<(String, String)>>,
    /// the lockfile: kept, or left out and why
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<String>,
    /// the packages asked for, each `[name, version installed]`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<Vec<(String, String)>>,
    /// how many packages the set has, those they depend on included
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// what the set takes on disk, in bytes
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// where the code finds them
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A file the server downloaded for the model's code. Where it came from in the end, its name,
/// type and size, and where the code finds it, once it's kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(optional_fields)]
pub struct DownloadStep {
    /// the URL as the model gave it
    pub url: String,
    /// where it came from after redirects
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    /// as the model asked for it; once kept, as the reply's `files` has it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// in bytes
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// the file's hash, which the reply's `files` has
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// where the code finds it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub state: State,
    /// why it wasn't downloaded
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

/// A map the model showed: the places it asked for, those found, each with what the page's card
/// shows of it, and those not found. Opening the chat again draws the same map from this, with
/// no new lookups.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct MapStep {
    /// the places as the model asked for them: a name to look up, or coordinates
    pub asked: Vec<String>,
    pub state: State,
    /// why there's no map
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// those found, in the order asked
    #[serde(deserialize_with = "read::each")]
    pub places: Vec<MapPlace>,
    /// those not found, as asked
    pub missing: Vec<String>,
    /// how close the model asked the map to show one place, as a map's zoom (1 to 18)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
}

/// A search for pictures: what was searched for, and the pictures found whose thumbnails were
/// kept, which the page shows as a grid. Opening the chat again shows the same grid, from the
/// store, with no new requests.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct ImageSearchStep {
    /// what was searched for
    pub q: String,
    /// the search engine asked alone, when the model named one
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// which page of its results, when not the first
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// how many pictures the model asked for, when it named a number
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    pub state: State,
    /// why nothing was found
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// those found, in the engines' order
    #[serde(deserialize_with = "read::each")]
    pub pictures: Vec<FoundPicture>,
}

/// A picture an image search found, with its thumbnail kept in the store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(optional_fields)]
pub struct FoundPicture {
    /// how the model names it, to look at it: the first characters of its thumbnail's hash
    pub id: String,
    pub title: String,
    /// the page it's on
    pub page: String,
    /// the picture itself, at its own size
    pub image: String,
    /// its width and height in pixels, when the engine said
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// the engine that found it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// its thumbnail, as the store keeps it
    pub thumb: String,
}

/// A place on a map, and what its card says of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(optional_fields)]
pub struct MapPlace {
    /// as the model asked for it
    pub asked: String,
    /// its name, as the geocoder gives it, or the model's label
    pub name: String,
    /// what it is, as OpenStreetMap says: "city", "castle"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// where it is: its region and country
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    pub lat: f64,
    pub lon: f64,
    /// what it covers: west, south, east, north
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[f64; 4]>,
    /// its page on OpenStreetMap
    #[serde(skip_serializing_if = "Option::is_none")]
    pub osm: Option<String>,
    /// its article on Wikipedia
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wikipedia: Option<String>,
    /// the article's first lines
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// the article's picture, kept in the store: its hash
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// How a turn made room in the context between its rounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Compaction {
    /// older tool results of the turn are no longer sent: the steps keep them
    #[default]
    Cleared,
    /// the latest tool results didn't fit whole: the middle of the longest was left out
    Shortened,
    /// the messages before the question were summarized
    Summarized,
    /// the model wrote a note of the turn's work so far, which it goes on from
    Noted,
}

/// Where one of a reply's rounds of tool calls ended: how much of the reply's reasoning and text
/// had been written by then, and how many steps it had. The page draws the reply's work in the
/// order it was done from these (`rounds` on the reply), and later turns send it so (replay.rs).
/// The lengths are in UTF-16 units, as the page counts a string's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RoundEnd {
    pub reasoning: usize,
    pub content: usize,
    pub steps: usize,
}

/// Room made in the context between a turn's rounds, so that the next round fits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct CompactStep {
    pub how: Compaction,
    /// how many tool results were cleared
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results: Option<usize>,
    /// the note the model wrote, once written
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub state: State,
    /// why the summary or the note couldn't be written
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

/// A tool call whose arguments couldn't be read, so it wasn't run (turns/unread.rs).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct UnreadStep {
    pub tool: String,
    /// how much of its arguments was written, in characters
    pub chars: usize,
    /// the model's output reached its limit in the middle of it
    pub cut_off: bool,
    pub state: State,
    /// what is wrong with the arguments, when they weren't cut off
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

/// What the model did with the user's documents: searched them, or read one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum DocumentAction {
    Find,
    #[default]
    Read,
}

/// A search of the user's documents, or one of them read (turns/tools/documents.rs).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct DocumentStep {
    pub action: DocumentAction,
    /// the search's words
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// the type searched or read
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_type: Option<String>,
    /// the document read, by its topic as the store has it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// the part read, as `$.prompting`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// the version read
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// the document's id, for the page to open it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// how many documents the search found
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<usize>,
    /// how long what was read is, in characters
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars: Option<usize>,
}

/// A change the model proposed to one of the user's documents, or a new one
/// (turns/tools/proposals.rs). The proposal itself, and whether the user approved it, is in the
/// store: the step names it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct ProposalStep {
    /// the proposal's id; none when it was refused
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<String>,
    pub document_type: String,
    pub topic: String,
    /// a new document, not a change to one
    pub new: bool,
    /// the model's reason, in a line
    pub why: String,
    /// the keys it sets or removes, as `$.prompting.tags`: the first of them
    pub changes: Vec<String>,
    /// how many more keys it sets or removes than `changes` lists
    #[serde(skip_serializing_if = "is_zero")]
    pub more_changes: usize,
    /// the files it adds, replaces or removes, by name
    pub files: Vec<String>,
    /// it took the place of an earlier proposal of the same document in the chat
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replaces: bool,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

/// What the model did with the memories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum MemoryDid {
    #[default]
    Add,
    Update,
    Forget,
    /// one's details read
    Read,
    /// a search
    Find,
}

/// A memory saved, updated, forgotten or read, or a search of them (turns/tools/memories.rs). The
/// change itself, and what the user did with it, is in the store: the step names it. What one
/// read said isn't in the step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct MemoryStep {
    pub did: MemoryDid,
    /// the change's id; none for a read, or one refused
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
    /// the memory's number; none for a new one that waits
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<i64>,
    /// what it says, or would; for one forgotten, what it said
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
    /// the project it applies in, by its path; none: everywhere
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// the user was asked first
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
    /// the search's words
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// how many the search found
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<usize>,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

impl MemoryStep {
    pub fn new(did: MemoryDid) -> Self {
        MemoryStep {
            did,
            change: None,
            memory: None,
            line: None,
            place: None,
            waits: false,
            query: None,
            found: None,
            state: State::Ok,
            err: None,
        }
    }
}

/// What a call of the training tools did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum TrainingAction {
    Train,
    #[default]
    Status,
    Stop,
    /// a LoRA put into ComfyUI
    Save,
    /// the sample pictures it made put in the reply
    Samples,
}

/// A LoRA asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct TrainingAsked {
    /// the zip's path in the sandbox
    pub dataset: String,
    /// the name it got
    pub name: String,
    /// what was changed in its config, besides what was for all
    #[ts(type = "Record<string, unknown>")]
    pub overrides: Map<String, Value>,
    pub steps: u32,
    pub pictures: u32,
    /// the pictures its set leaves out
    pub excluded: u32,
    /// the optimizer is fetched too
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_optimizer: bool,
}

/// A checkpoint the model put into ComfyUI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct LoraSaved {
    pub step: u32,
    /// its name there
    #[serde(rename = "as")]
    pub named: String,
    /// its folder among ComfyUI's LoRAs; "": right in it
    pub folder: String,
    /// the number of the prompt whose sample is its preview, from 1; 0: none
    pub preview: u32,
}

/// The sample pictures of a training the model got.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(optional_fields)]
pub struct SamplesGot {
    /// the steps they are of; 0: from before the training
    pub steps: Vec<u32>,
    /// the number of the one prompt asked for, from 1
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<u32>,
    /// their hashes in the store
    pub pictures: Vec<String>,
}

/// LoRAs the model asked to train, or a look at those there are, or one stopped
/// (turns/tools/training.rs). How they go on is in the store: the step names the call.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct TrainingStep {
    pub action: TrainingAction,
    /// the call's id, which its trainings have (`Training.ask`); none when it was refused
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    pub jobs: Vec<TrainingAsked>,
    /// what was changed in every config
    #[ts(type = "Record<string, unknown>")]
    pub overrides: Map<String, Value>,
    /// the GPU asked for, by RunPod's id
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    /// the LoRA put into ComfyUI
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lora: Option<LoraSaved>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub samples: Option<SamplesGot>,
    /// the training looked at, stopped or saved from; none: all, or the pod
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// they joined a pod approved before, without asking
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
    pub state: State,
    /// what went wrong; of a LoRA that was saved, what is still to be done about it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
}

impl TrainingStep {
    /// A call that did `action`, to the training `name` when it named one.
    pub fn new(action: TrainingAction, name: Option<String>) -> Self {
        Self {
            action,
            ask: None,
            jobs: Vec::new(),
            overrides: Map::new(),
            gpu: None,
            lora: None,
            samples: None,
            name,
            joined: false,
            state: State::Ok,
            err: None,
        }
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A text file of a loaded skill that the model read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct ReadStep {
    pub skill: String,
    pub file: String,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// how long the file's text is, in characters
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars: Option<usize>,
}

/// A picture in the sandbox the model looked at: one its code wrote, or one of the
/// conversation's files. The model is shown it in its next request; the reply doesn't show it as
/// a picture of its own, and later answers aren't shown it again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct ViewStep {
    /// where it is in the sandbox: as the model gave it, and in full once it is found; empty
    /// for a picture an image search found
    pub path: String,
    /// the id of a picture an image search found, when it's one of those
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// that picture's title
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: State,
    /// why it couldn't be shown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// its width and height in pixels
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// the width and height the model was shown it at, when that was smaller
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<[u32; 2]>,
    /// its hash, when the store keeps the same file (one the reply's code wrote, or one of the
    /// conversation's): the page shows it from there
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// Pictures the model made with a ComfyUI workflow a loaded skill carries.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(optional_fields)]
pub struct ImageStep {
    pub skill: String,
    pub file: String,
    /// the slots as the model sent them; once ComfyUI has the job, as they were set, seed
    /// included
    #[ts(type = "Record<string, unknown>")]
    pub slots: Map<String, Value>,
    pub state: State,
    /// jobs ahead of it in ComfyUI's queue
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ahead: Option<usize>,
    /// while it runs, the node it is on
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// that node's steps: so many done, of so many
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<[u64; 2]>,
    /// when ComfyUI was given the job, in milliseconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    /// how long it took from then, to a tenth
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// the pictures' hashes, which the reply's `files` has
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    /// ComfyUI makes them in the background, followed by a job once the reply's turn is over
    /// (see `turns::jobs`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<bool>,
    /// they could have been made in the background: the model waited for them
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waited: Option<bool>,
}

impl ImageStep {
    /// The step of a call as the model made it, before ComfyUI has it.
    pub fn asked(skill: &str, file: &str, slots: Map<String, Value>) -> Self {
        Self {
            skill: skill.to_owned(),
            file: file.to_owned(),
            slots,
            state: State::Run,
            ahead: None,
            node: None,
            progress: None,
            started: None,
            seconds: None,
            pictures: None,
            err: None,
            background: None,
            waited: None,
        }
    }

    /// The job runs: it waits no longer.
    pub fn runs(&mut self) {
        self.state = State::Running;
        self.ahead = None;
    }

    /// Takes off what only holds while the job runs.
    pub fn no_longer_running(&mut self) {
        (self.ahead, self.node, self.progress) = (None, None, None);
    }

    /// Fails the step for `why` when its pictures were being made in the background. Answers
    /// whether they were.
    pub fn fail_in_background(&mut self, why: &str) -> bool {
        if !self.state.goes_on() || self.background != Some(true) {
            return false;
        }
        self.state = State::Err;
        self.err = Some(why.to_owned());
        self.no_longer_running();
        true
    }
}

#[cfg(test)]
mod stored_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn kept(step: Step) -> Value {
        serde_json::to_value(step).unwrap()
    }

    #[test]
    fn a_web_step_is_kept_as_the_page_reads_it() {
        let mut step = WebStep {
            kind: WebKind::Search,
            q: "hummingbirds".into(),
            engine: None,
            page: None,
            url: String::new(),
            title: None,
            state: State::Run,
            err: None,
            results: Vec::new(),
            mime: None,
            size: None,
            links: None,
        };
        assert_eq!(
            kept(Step::Web(step.clone())),
            json!({"kind": "search", "q": "hummingbirds", "url": "", "state": "run", "results": []})
        );
        step.kind = WebKind::Open;
        step.title = Some("Birds".into());
        step.state = State::Err;
        step.err = Some("no answer".into());
        step.results = vec![2];
        assert_eq!(
            kept(Step::Web(step.clone())),
            json!({"kind": "open", "q": "hummingbirds", "url": "", "title": "Birds",
                   "state": "err", "err": "no answer", "results": [2]})
        );
    }

    #[test]
    fn a_run_step_has_what_the_run_gave_once_it_ran() {
        let mut step = RunStep {
            language: "python".into(),
            code: "print(1)".into(),
            state: State::Run,
            err: None,
            exit: None,
            timed_out: None,
            stdout: None,
            stderr: None,
            files: None,
            notes: None,
        };
        assert_eq!(
            kept(Step::Run(step.clone())),
            json!({"kind": "run", "language": "python", "code": "print(1)", "state": "run"})
        );
        step.state = State::Err;
        step.exit = Some(None);
        step.timed_out = Some(true);
        step.stdout = Some("1\n".into());
        step.stderr = Some(String::new());
        step.files = Some(vec!["a.txt".into()]);
        step.notes = Some(Vec::new());
        assert_eq!(
            kept(Step::Run(step.clone())),
            json!({"kind": "run", "language": "python", "code": "print(1)", "state": "err",
                   "exit": null, "timedOut": true, "stdout": "1\n", "stderr": "",
                   "files": ["a.txt"], "notes": []})
        );
    }

    #[test]
    fn a_clone_step_says_where_the_repository_is_once_cloned() {
        let mut step = CloneStep {
            url: "https://github.com/me/tools".into(),
            repo: "me/tools".into(),
            reference: Some("v1".into()),
            state: State::Run,
            err: None,
            path: None,
            commit: None,
            size: None,
        };
        assert_eq!(
            kept(Step::Clone(step.clone())),
            json!({"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
                   "ref": "v1", "state": "run"})
        );
        step.state = State::Ok;
        step.path = Some("/work/in/repos/tools".into());
        step.commit = Some("abc1234".into());
        step.size = Some(4200);
        assert_eq!(
            kept(Step::Clone(step.clone())),
            json!({"kind": "clone", "url": "https://github.com/me/tools", "repo": "me/tools",
                   "ref": "v1", "state": "ok", "path": "/work/in/repos/tools",
                   "commit": "abc1234", "size": 4200})
        );
    }

    #[test]
    fn a_download_step_says_where_the_file_came_from_once_kept() {
        let mut step = DownloadStep {
            url: "https://example.com/map".into(),
            final_url: None,
            name: None,
            mime: None,
            size: None,
            hash: None,
            path: None,
            state: State::Run,
            err: None,
        };
        assert_eq!(
            kept(Step::Download(step.clone())),
            json!({"kind": "download", "url": "https://example.com/map", "state": "run"})
        );
        step.state = State::Ok;
        step.final_url = Some("https://cdn.example.com/map.png".into());
        step.name = Some("map.png".into());
        step.mime = Some("image/png".into());
        step.size = Some(2400);
        step.hash = Some("abc".into());
        step.path = Some("/work/in/map.png".into());
        assert_eq!(
            kept(Step::Download(step.clone())),
            json!({"kind": "download", "url": "https://example.com/map",
                   "finalUrl": "https://cdn.example.com/map.png", "name": "map.png",
                   "mime": "image/png", "size": 2400, "hash": "abc",
                   "path": "/work/in/map.png", "state": "ok"})
        );
    }

    #[test]
    fn a_map_step_keeps_its_places_and_those_not_found() {
        let mut step = MapStep {
            asked: vec!["Kalmar".into(), "Nowhere".into()],
            state: State::Run,
            err: None,
            places: Vec::new(),
            missing: Vec::new(),
            zoom: None,
        };
        assert_eq!(
            kept(Step::Map(step.clone())),
            json!({"kind": "map", "asked": ["Kalmar", "Nowhere"], "state": "run",
                   "places": [], "missing": []})
        );
        step.state = State::Ok;
        step.places = vec![MapPlace {
            asked: "Kalmar".into(),
            name: "Kalmar".into(),
            kind: Some("city".into()),
            within: Some("Kalmar County, Sweden".into()),
            lat: 56.66,
            lon: 16.36,
            bounds: Some([16.3, 56.6, 16.4, 56.7]),
            osm: None,
            wikipedia: Some("https://en.wikipedia.org/wiki/Kalmar".into()),
            summary: Some("Kalmar is a city.".into()),
            picture: None,
        }];
        step.missing = vec!["Nowhere".into()];
        assert_eq!(
            kept(Step::Map(step.clone())),
            json!({"kind": "map", "asked": ["Kalmar", "Nowhere"], "state": "ok",
                   "places": [{"asked": "Kalmar", "name": "Kalmar", "kind": "city",
                               "in": "Kalmar County, Sweden", "lat": 56.66, "lon": 16.36,
                               "bounds": [16.3, 56.6, 16.4, 56.7],
                               "wikipedia": "https://en.wikipedia.org/wiki/Kalmar",
                               "summary": "Kalmar is a city."}],
                   "missing": ["Nowhere"]})
        );
    }

    #[test]
    fn a_read_step_says_how_long_the_file_is() {
        let step = ReadStep {
            skill: "Charts".into(),
            file: "notes.md".into(),
            state: State::Ok,
            err: None,
            chars: Some(120),
        };
        assert_eq!(
            kept(Step::Read(step.clone())),
            json!({"kind": "read", "skill": "Charts", "file": "notes.md", "state": "ok",
                   "chars": 120})
        );
    }

    #[test]
    fn an_image_step_has_only_what_holds_now() {
        let mut step = ImageStep {
            skill: "Portraits".into(),
            file: "portrait.json".into(),
            slots: Map::from_iter([("prompt".to_owned(), json!("a fox"))]),
            state: State::Run,
            ahead: None,
            node: None,
            progress: None,
            started: None,
            seconds: None,
            pictures: None,
            err: None,
            background: None,
            waited: None,
        };
        assert_eq!(
            kept(Step::Image(step.clone())),
            json!({"kind": "image", "skill": "Portraits", "file": "portrait.json",
                   "slots": {"prompt": "a fox"}, "state": "run"})
        );
        step.state = State::Running;
        step.started = Some(5);
        step.node = Some("KSampler".into());
        step.progress = Some([3, 20]);
        assert_eq!(
            kept(Step::Image(step.clone())),
            json!({"kind": "image", "skill": "Portraits", "file": "portrait.json",
                   "slots": {"prompt": "a fox"}, "state": "running", "started": 5,
                   "node": "KSampler", "progress": [3, 20]})
        );
        (step.node, step.progress) = (None, None);
        step.state = State::Ok;
        step.pictures = Some(vec!["abc".into()]);
        step.seconds = Some(1.5);
        assert_eq!(
            kept(Step::Image(step.clone())),
            json!({"kind": "image", "skill": "Portraits", "file": "portrait.json",
                   "slots": {"prompt": "a fox"}, "state": "ok", "started": 5,
                   "pictures": ["abc"], "seconds": 1.5})
        );
    }
}
