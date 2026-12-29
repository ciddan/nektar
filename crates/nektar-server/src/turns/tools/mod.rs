//! The tools a turn's answer may call between rounds: web search (web.rs), the skills'
//! instructions and files (skills.rs), their ComfyUI workflows (image.rs) and the LoRAs those
//! may take (loras.rs), code in the sandbox (code.rs), the git repositories it reads (repo.rs),
//! the packages it imports (install.rs) and the files it downloads (download.rs), the pictures
//! the model looks at there (view.rs), the maps that show where places are (map.rs), the
//! documents the user keeps (documents.rs), and the memories the model does (memories.rs).
//! [`Tools`] holds which of them an answer has, and what they have done in it so far.

mod code;
mod documents;
mod download;
pub(crate) mod image;
mod image_search;
mod install;
mod loras;
mod map;
mod memories;
mod nodes;
mod outcome;
mod pictures;
mod proposals;
mod repo;
mod skills;
mod training;
mod view;
mod web;

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};
use tracing::Span;

use self::code::Coding;
pub use self::code::{Attached, Sandboxed};
use self::documents::Documents;
pub(crate) use self::documents::{FIND_TOOL, READ_TOOL};
use self::image::ImageRuns;
pub use self::image_search::ImageSearching;
use self::image_search::Next;
pub(crate) use self::image_search::found_then;
pub(crate) use self::map::place_line;
use self::memories::{FORGET_MEMORY_TOOL, READ_MEMORY_TOOL, Remembering, SAVE_MEMORY_TOOL};
pub(crate) use self::memories::{earlier_memory, settled as memory_settled};
pub(super) use self::outcome::Outcome;
use self::proposals::{Described, Proposing, Sources};
pub(crate) use self::proposals::{PROPOSE_TOOL, earlier_proposal};
pub use self::proposals::{Settled, settled_notes};
pub(crate) use self::training::earlier_training;
pub use self::training::told;
use self::training::{Offer, SAMPLES_TOOL, SAVE_TOOL, STATUS_TOOL, STOP_TOOL, TRAIN_TOOL};
pub use self::view::VIEW_TOOL;
use self::view::Viewed;
pub(crate) use self::view::earlier_view;
pub(super) use self::web::Opened;
use super::answer::{Stop, Stopped, until_stopped};
use super::reply::Reply;
use super::request::{
    CLONE_TOOL, DOWNLOAD_TOOL, IMAGE_TOOL, INSTALL_TOOL, InPaths, LORAS_TOOL, MAP_TOOL, NODES_TOOL,
    OPEN_TOOL, RUN_TOOL, SEARCH_TOOL, SKILL_FILE_TOOL, SKILL_TOOL, UsedSkill, WORKFLOW_FOR_IMAGES,
    branch_pictures, changed_skill_exchange, clone_tool, download_tool, image_tool, install_tool,
    load_skill, loras_tool, map_tool, nodes_tool, run_system, run_tool, skill_exchange,
    skill_file_tool, skill_tool, skills_in, skills_system, today, used_skill, web_system,
    web_tools,
};
use super::{Phase, TurnSettings};
use crate::App;
use crate::page_limits::{DocumentLimits, ImageLimits, WebLimits};
use crate::sandbox;
use crate::store::{MemorySettings, Message, Skill};
use crate::turns::request::Picture;
use crate::turns::steps::{FoundPicture, State, Step, WebKind, steps_of};
use crate::web::SearchEngines;

/// How many rounds of calls an answer has besides those its tools give it, to load skills in.
const OWN_ROUNDS: usize = 3;

/// The fewest rounds of calls an answer has, whatever its tools give it.
const LEAST_ROUNDS: usize = 6;

/// How many more rounds an answer has each time the user steers it, any of which may search the
/// web: what is asked late in an answer may need some. The limits Settings give stay.
const STEER_ROUNDS: usize = 3;

/// How many more rounds an answer that may make pictures has, to search LoRAs in.
const LORA_ROUNDS: usize = 2;

/// How many more rounds an answer that may look up ComfyUI's nodes has, to look them up in.
const NODE_ROUNDS: usize = 10;

/// How many more rounds an answer that may train LoRAs has, to ask for them and look at them in.
const TRAINING_ROUNDS: usize = 4;

/// How an answer makes pictures.
pub(super) struct Picturing {
    /// ComfyUI's address, where the skills' workflows make pictures
    pub(super) comfy: Option<String>,
    /// what the reply is written with: Nektar's look at pictures made in the background is
    /// written with them too
    pub(super) settings: TurnSettings,
    /// the answer is Nektar's look at pictures made in the background: no more are made in it
    pub(super) looking: bool,
    /// Settings' limits on making pictures
    pub(super) limits: ImageLimits,
    /// the chat model reads pictures: it is shown those its tools make, and may look at those
    /// its code makes, and those its image searches find
    pub(super) sees: bool,
    /// Settings' image search
    pub(super) image_search: ImageSearching,
}

/// Which of the tools that hand each other addresses and files an answer is offered: a tool's
/// description and answers name another only when it's offered. They come in two sets: web
/// search's, and running code's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Offered {
    /// `search` and `open`
    pub web: bool,
    /// `search` for pictures: SearXNG answers
    pub images: bool,
    /// `run`, `clone_repo`, `install_packages` and `download_file`, and `view_image` for a model
    /// that reads pictures
    pub code: bool,
}

/// The tools an answer has, and what they have done in it so far.
pub(super) struct Tools {
    /// web search is on
    web: bool,
    /// Settings' limits on searching the web
    web_limits: WebLimits,
    /// the skills the model may load
    skills: Vec<Skill>,
    /// the skills loaded: in the conversation, and in this answer
    loaded: Vec<UsedSkill>,
    /// what the skills' files are to the model, by hash (`skills::what_files_are`)
    what: HashMap<String, String>,
    /// the sandbox, where the model may run code
    coding: Option<Coding>,
    /// ComfyUI's address, where the skills' workflows make pictures
    comfy: Option<String>,
    images: ImageRuns,
    /// a skill carries files to read: one to load, or one loaded when the answer began
    files: bool,
    /// a skill carries a workflow that runs: one to load, or one loaded when the answer began
    workflows: bool,
    /// the rounds the answer has besides those its tools give it: more each time the user
    /// steers it
    extra_rounds: usize,
    /// the rounds that searched the web or opened pages
    searches: usize,
    /// the maps shown
    maps: usize,
    /// the pictures made in this round
    made: Vec<String>,
    /// the model reads pictures, so it may look at those in the sandbox
    sees: bool,
    /// the pictures it looked at in the answer
    views: usize,
    /// web search may search for pictures: SearXNG answers
    searches_images: bool,
    /// the search engines the model may name: none without SearXNG
    engines: SearchEngines,
    /// Settings' image search
    image_search: ImageSearching,
    /// the pictures image searches found earlier in the chat, which the model may look at
    found: Vec<FoundPicture>,
    /// those it looked at in this round
    viewed: Vec<Viewed>,
    /// a training's sample pictures it got in this round
    samples: Vec<Viewed>,
    /// the user's documents, when there are any to read
    documents: Option<Documents>,
    /// the skills only the user chooses: not offered to the model, but known as loaded
    manual: Vec<Skill>,
    /// the types of document the skills describe
    described: Vec<Described>,
    /// the skill the user chose for the message, by name
    chosen: Option<String>,
    /// the documents the answer may propose, once the answer is given the documents' tools
    proposing: Option<Proposing>,
    /// what LoRAs may be trained with, when RunPod is set up
    training: Option<Offer>,
    /// the memories, where the chat has them
    memories: Option<Remembering>,
}

impl Tools {
    /// The tools of an answer to `branch`: web search within `web`, when it's
    /// on, the `skills` to load and the one the user `chosen`, the sandbox and ComfyUI
    /// (`picturing`) where there are any. An answer that goes on ends the branch as it was, and
    /// has their limits anew.
    pub(super) async fn new(
        app: &Arc<App>,
        web: Option<WebLimits>,
        skills: Vec<Skill>,
        chosen: Option<&Skill>,
        sandboxed: Option<Sandboxed>,
        picturing: Picturing,
        branch: &[Message],
    ) -> Self {
        let Picturing {
            comfy,
            settings,
            looking,
            limits,
            sees,
            image_search,
        } = picturing;
        let searches_images = web.is_some() && app.web.searches_images().await;
        let engines = if searches_images {
            app.web.engines().await.unwrap_or_default()
        } else {
            SearchEngines::default()
        };
        let what = match &comfy {
            Some(base) => {
                let files = skills.iter().chain(chosen).flat_map(|s| &s.files);
                skills::what_files_are(app, base, files).await
            }
            None => HashMap::new(),
        };
        let described = skills
            .iter()
            .chain(chosen)
            .filter_map(|s| {
                Some(Described {
                    document_type: s.document_type.clone()?,
                    skill: s.name.trim().to_owned(),
                    manual: s.manual,
                })
            })
            .fold(Vec::new(), |mut all: Vec<Described>, d| {
                if !all.iter().any(|a| a.document_type == d.document_type) {
                    all.push(d);
                }
                all
            });
        // a skill only the user chooses isn't the model's to load
        let (manual, skills): (Vec<Skill>, Vec<Skill>) = skills.into_iter().partition(|s| s.manual);
        Tools {
            web: web.is_some(),
            web_limits: web.unwrap_or_default(),
            skills,
            // the skills the conversation has loaded, which needn't load again
            loaded: skills_in(branch),
            what,
            coding: sandboxed.map(|sandboxed| Coding {
                sandboxed,
                folder: None,
                runs: 0,
                clones: 0,
                repos_given: false,
                installs: 0,
                packages_given: false,
                downloads: 0,
                failed_downloads: 0,
                documents: Vec::new(),
            }),
            comfy,
            images: ImageRuns {
                runs: 0,
                limits,
                in_chat: branch_pictures(branch),
                background: app.comfy_side_by_side(),
                settings,
                looking,
            },
            files: false,
            workflows: false,
            extra_rounds: 0,
            searches: 0,
            maps: 0,
            made: Vec::new(),
            sees,
            views: 0,
            viewed: Vec::new(),
            samples: Vec::new(),
            searches_images,
            engines,
            image_search,
            found: branch.iter().flat_map(found_in).collect(),
            documents: None,
            manual,
            described,
            chosen: chosen.map(|s| s.name.trim().to_owned()),
            proposing: None,
            training: None,
            memories: None,
        }
    }

    /// Lets the answer to the message `answered` ask to train LoRAs, when Settings has what renting a pod takes, and the
    /// sandbox to take their sets from.
    pub(super) fn offer_training(&mut self, app: &App, answered: &serde_json::Map<String, Value>) {
        if self.coding.is_none() {
            return;
        }
        self.training = crate::runpod::offered_in_chats(app).map(|offered| Offer {
            gpus: offered.gpus,
            limits: offered.limits,
            settings: self.images.settings.clone(),
            looking: self.images.looking,
            may_stop: training::at_checkpoint(answered),
            comfy: app.comfy_address().is_some(),
        });
    }

    /// Lets the answer save and read memories, as `settings` say: none where the chat has no
    /// memories. `known` is what was said before it.
    pub(super) async fn offer_memories(
        &mut self,
        app: &Arc<App>,
        settings: Option<MemorySettings>,
        conversation: &str,
        known: &[Message],
    ) {
        if let Some(settings) = settings {
            self.memories = Remembering::of(app, settings, conversation, known).await;
        }
    }

    /// Lets the answer search and read the user's documents, when there are any, within
    /// Settings' limits on them.
    pub(super) async fn offer_documents(&mut self, app: &Arc<App>) {
        let found = app
            .store
            .run(|store| {
                let types = store.document_types()?;
                Ok((types, DocumentLimits::from_settings(&store.settings()?)))
            })
            .await;
        let (types, limits) = match found {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("the documents couldn't be read: {error}");
                return;
            }
        };
        if !self.described.is_empty() {
            self.proposing = Some(Proposing {
                described: self.described.clone(),
                limits,
                made: 0,
            });
        }
        if types.is_empty() {
            return;
        }
        self.documents = Some(Documents {
            types: types.into_iter().map(|(name, _)| name).collect(),
            limits,
            used: 0,
            read: Vec::new(),
        });
    }

    /// Where the code finds each of the conversation's files, named with the message it came
    /// with, and which of its repositories it finds.
    pub(super) fn in_paths(&self) -> InPaths {
        let Some(coding) = &self.coding else {
            return InPaths::new();
        };
        let originals = &coding.sandboxed.originals;
        let names = sandbox::in_names(originals.iter().map(|o| o.name.as_str()));
        InPaths {
            files: originals
                .iter()
                .map(|o| o.hash.clone())
                .zip(names)
                .collect(),
            repos: Some(coding.sandboxed.repos.iter().cloned().collect()),
            packages: Some(coding.sandboxed.packages.iter().cloned().collect()),
        }
    }

    /// How much of what a run prints its result has, in characters.
    pub(super) fn output(&self) -> usize {
        let limits = self.coding.as_ref().map(|c| c.sandboxed.limits);
        limits.unwrap_or_default().output
    }

    /// What the tools add to the system message, each its part.
    pub(super) fn system(&self) -> Vec<String> {
        [
            self.web.then(|| web_system(&today(), self.searches_images)),
            (!self.skills.is_empty()).then(|| skills_system(&self.skills)),
            self.documents
                .as_ref()
                .map(|d| documents::documents_system(&d.types)),
            (self.documents.is_some() || self.proposing.is_some())
                .then(|| proposals::writers_system(&self.described, self.chosen.as_deref())),
            self.coding.is_some().then(run_system),
            self.memories.as_ref().map(Remembering::system),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Whether the answer's tools show their work as steps in the reply.
    pub(super) fn has_steps(&self) -> bool {
        self.web
            || self.coding.is_some()
            || self.documents.is_some()
            || self.proposing.is_some()
            || self.memories.is_some()
    }

    /// The types of document the answer may propose now; none when it may propose none.
    fn proposable(&self) -> Vec<String> {
        self.proposing
            .as_ref()
            .map(|p| p.types(&self.loaded))
            .unwrap_or_default()
    }

    /// The skills the answer starts with, as the messages that give them to the model: the one
    /// the user `chosen`, and those loaded earlier that have changed since. The reply names
    /// them. `at` is the question's place in the branch, which the messages' ids are made of.
    /// After this, which tools the answer has is settled.
    pub(super) fn start_with(
        &mut self,
        chosen: Option<Skill>,
        reply: &mut Reply,
        at: usize,
    ) -> Vec<Value> {
        let mut messages = Vec::new();
        if let Some(chosen) =
            chosen.filter(|s| !s.name.trim().is_empty() && !s.text.trim().is_empty())
        {
            let used = UsedSkill::of(&chosen, &self.what);
            reply.set("skills", json!([used_skill(&used, true)]));
            messages.extend(skill_exchange(std::slice::from_ref(&used), &at.to_string()));
            // in place of the version an earlier answer loaded, whose files may have changed
            load_skill(&mut self.loaded, used);
        }
        // a skill loaded earlier that has changed since: the model is given it again, as the
        // model's own use_skill would, rather than go on by the instructions and files it had
        let changed: Vec<UsedSkill> = self
            .loaded
            .iter()
            .filter_map(|old| {
                let key = |name: &str| name.trim().to_lowercase();
                let now = self
                    .skills
                    .iter()
                    .chain(&self.manual)
                    .find(|s| key(&s.name) == key(&old.name))?;
                let now = UsedSkill::of(now, &self.what);
                (!old.same_as(&now)).then_some(now)
            })
            .collect();
        if !changed.is_empty() {
            let mut all = reply.field("skills");
            all.extend(changed.iter().map(|used| used_skill(used, false)));
            reply.set("skills", json!(all));
            messages.extend(changed_skill_exchange(&changed, &format!("{at}_changed")));
            for used in changed {
                load_skill(&mut self.loaded, used);
            }
        }

        // a skill that carries files: one to load, or one loaded
        self.files = self.skills.iter().any(|s| !s.files.is_empty())
            || self.loaded.iter().any(|s| !s.files.is_empty());
        // a workflow that runs: in a skill to load, or one loaded
        self.workflows = self.comfy.is_some()
            && (self
                .what
                .values()
                .any(|w| w.starts_with(WORKFLOW_FOR_IMAGES))
                || self
                    .loaded
                    .iter()
                    .flat_map(|s| &s.files)
                    .any(|f| f.what.starts_with(WORKFLOW_FOR_IMAGES)));
        messages
    }

    /// Whether the answer may look up ComfyUI's nodes: ComfyUI is set, and the answer has the
    /// skills' tools or the sandbox's, which a workflow is made or read with. An answer that
    /// has neither has no tools for this one to join.
    fn nodes(&self) -> bool {
        self.comfy.is_some() && (!self.skills.is_empty() || self.workflows || self.coding.is_some())
    }

    /// Whether the answer has any tool to call.
    pub(super) fn any(&self) -> bool {
        self.web
            || !self.skills.is_empty()
            || self.coding.is_some()
            || self.files
            || self.workflows
            || self.documents.is_some()
            || !self.proposable().is_empty()
            || self.memories.is_some()
    }

    /// Which of the tools that hand each other addresses and files the answer has.
    pub(super) fn offered(&self) -> Offered {
        Offered {
            web: self.web,
            images: self.web && self.searches_images,
            code: self.coding.is_some(),
        }
    }

    /// The tools as the request describes them to the model.
    pub(super) fn definitions(&self) -> Vec<Value> {
        let mut tools: Vec<Value> = Vec::new();
        let offered = self.offered();
        if self.web {
            tools.extend(web_tools(offered, &self.engines, self.image_search.most));
            tools.push(map_tool(self.web_limits, offered));
        }
        if !self.skills.is_empty() {
            tools.push(skill_tool(&self.skills));
        }
        if self.files {
            tools.push(skill_file_tool());
        }
        if let Some(documents) = &self.documents {
            tools.push(documents::find_tool(&documents.types));
            tools.push(documents::read_tool(
                &documents.types,
                offered,
                self.workflows,
            ));
        }
        let proposable = self.proposable();
        if !proposable.is_empty() {
            tools.push(proposals::propose_tool(&proposable));
        }
        if self.workflows {
            tools.push(image_tool(self.images.background, self.images.limits.runs));
            tools.push(loras_tool());
        }
        if self.nodes() {
            tools.push(nodes_tool());
        }
        if let Some(coding) = &self.coding {
            tools.push(run_tool(
                &coding.sandboxed.inventory,
                coding.sandboxed.limits,
            ));
            tools.push(clone_tool(
                coding.sandboxed.limits.clone_mb,
                &coding.sandboxed.git_hosts,
            ));
            tools.push(install_tool(coding.sandboxed.limits.packages().set));
            tools.push(download_tool(coding.sandboxed.downloads, offered));
            if self.sees {
                let most = coding.sandboxed.limits.views;
                tools.push(view::view_tool(most, true, offered.images));
            }
        } else if self.sees && offered.images {
            tools.push(view::view_tool(self.image_search.views, false, true));
        }
        if let Some(offer) = &self.training {
            tools.extend(training::tools(offer));
        }
        if let Some(memories) = &self.memories {
            tools.extend(memories.tools());
        }
        tools
    }

    /// How many rounds of the answer may call tools.
    pub(super) fn max_rounds(&self) -> usize {
        let runs = if let Some(coding) = &self.coding {
            let Sandboxed {
                limits, downloads, ..
            } = &coding.sandboxed;
            let views = if self.sees { limits.views } else { 0 };
            // the downloads that fail have as many rounds of their own
            limits.runs + limits.clones + limits.installs + 2 * downloads.count + views
        } else {
            0
        };
        let images = if self.workflows {
            self.images.limits.runs + LORA_ROUNDS
        } else {
            0
        };
        let nodes = if self.nodes() { NODE_ROUNDS } else { 0 };
        let (web, maps) = if self.web {
            (self.web_limits.rounds, self.web_limits.maps)
        } else {
            (0, 0)
        };
        // looking at the pictures found, without the sandbox's looks
        let looks = if self.coding.is_none() && self.sees && self.searches_images {
            self.image_search.views
        } else {
            0
        };
        let documents = self.documents.as_ref().map_or(0, |d| d.limits.reads);
        let proposals = self.proposing.as_ref().map_or(0, |p| p.limits.proposals);
        let trains = self.training.as_ref().map_or(0, |_| TRAINING_ROUNDS);
        let memories = self.memories.as_ref().map_or(0, Remembering::rounds);
        let own = runs + images + nodes + maps + looks + documents + proposals + trains + memories;
        (OWN_ROUNDS + web).max(LEAST_ROUNDS) + own + self.extra_rounds
    }

    /// A search or read of the user's documents. A read's files go to the code that runs after
    /// it.
    async fn documents_call(
        &mut self,
        app: &Arc<App>,
        call: &Call,
        reply: &mut Reply,
        offered: Offered,
    ) -> Outcome {
        let workflows = self.workflows;
        let Some(documents) = self.documents.as_mut() else {
            return no_tool(&call.name);
        };
        if call.name == FIND_TOOL {
            return documents::find_documents(app, call, reply, documents).await;
        }
        let answer =
            documents::read_document(app, call, reply, documents, (offered, workflows)).await;
        if let Some(coding) = &mut self.coding {
            coding.documents.clone_from(&documents.read);
        }
        answer
    }

    /// A change proposed to a document, or a new one, while the answer may propose them.
    async fn propose_call(&mut self, app: &Arc<App>, call: &Call, reply: &mut Reply) -> Outcome {
        let Some(proposing) = self.proposing.as_mut() else {
            return no_tool(&call.name);
        };
        let sources = Sources {
            loaded: &self.loaded,
            pictures: &self.images.in_chat,
        };
        proposals::propose_document(app, call, reply, proposing, &sources).await
    }

    /// Saves, reads or forgets a memory.
    async fn memory_call(&mut self, app: &Arc<App>, call: &Call, reply: &mut Reply) -> Outcome {
        let Some(remembering) = &mut self.memories else {
            return no_tool(&call.name);
        };
        memories::memory_call(app, call, reply, remembering).await
    }

    /// Answers a call of the model's: what it is given back. A tool that takes its time ends
    /// when the user stops the turn, or steers it at once.
    pub(super) async fn call(
        &mut self,
        app: &Arc<App>,
        call: &Call,
        reply: &mut Reply,
        stop: &mut Stop,
    ) -> Result<Outcome, Stopped> {
        let nodes = self.nodes();
        // what the answer can still use: a next step names search or open only while a round of
        // them is left
        let offered = Offered {
            web: self.web && self.searches < self.web_limits.rounds,
            ..self.offered()
        };
        let Tools {
            skills,
            loaded,
            what,
            coding,
            comfy,
            images,
            training,
            ..
        } = self;
        match (call.name.as_str(), coding, comfy.as_deref()) {
            (SKILL_TOOL, _, _) if !skills.is_empty() => {
                Ok(skills::use_skill(call, reply, loaded, skills, what).into())
            }
            (IMAGE_TOOL, _, Some(_)) => self.make_pictures(app, call, reply, stop).await,
            (LORAS_TOOL, _, Some(base)) if self.workflows => {
                let documents = self.documents.as_ref();
                let found = loras::find_loras(app, call, loaded, base, documents);
                until_stopped(stop, found).await
            }
            (FIND_TOOL | READ_TOOL, _, _) if self.documents.is_some() => {
                Ok(self.documents_call(app, call, reply, offered).await)
            }
            (PROPOSE_TOOL, _, _) if self.proposing.is_some() => {
                Ok(self.propose_call(app, call, reply).await)
            }
            (SAVE_MEMORY_TOOL | READ_MEMORY_TOOL | FORGET_MEMORY_TOOL, _, _) => {
                Ok(self.memory_call(app, call, reply).await)
            }
            (NODES_TOOL, _, Some(base)) if nodes => {
                let found = nodes::comfy_nodes(app, call, base);
                until_stopped(stop, found).await
            }
            (SKILL_FILE_TOOL, _, _) if self.files => {
                Ok(skills::read_skill_file(app, call, reply, loaded).await)
            }
            (RUN_TOOL, Some(coding), base) => {
                reply.phase(Phase::Running);
                let pictures = base.map(|_| &mut images.in_chat);
                let ran = async |reply: &mut Reply| {
                    code::run_code(app, call, reply, coding, loaded, pictures).await
                };
                or_stop_step(reply, stop, |s| matches!(s, Step::Run(_)), ran).await
            }
            (CLONE_TOOL, Some(coding), _) => {
                reply.phase(Phase::Cloning);
                let cloned = async |reply: &mut Reply| {
                    repo::clone_repo(app, call, reply, coding, offered).await
                };
                or_stop_step(reply, stop, |s| matches!(s, Step::Clone(_)), cloned).await
            }
            (INSTALL_TOOL, Some(coding), _) => {
                reply.phase(Phase::Installing);
                let installed = async |reply: &mut Reply| {
                    install::install_packages(app, call, reply, coding, loaded, offered).await
                };
                or_stop_step(reply, stop, |s| matches!(s, Step::Install(_)), installed).await
            }
            (DOWNLOAD_TOOL, Some(coding), base) => {
                reply.phase(Phase::Downloading);
                let pictures = base.map(|_| &mut images.in_chat);
                let downloaded = async |reply: &mut Reply| {
                    download::download_file(app, call, reply, coding, pictures, offered).await
                };
                or_stop_step(reply, stop, |s| matches!(s, Step::Download(_)), downloaded).await
            }
            (TRAIN_TOOL | STATUS_TOOL | STOP_TOOL | SAVE_TOOL, Some(coding), _)
                if let Some(offer) = training =>
            {
                Ok(training::training_call(app, call, reply, coding, loaded, offer).await)
            }
            (SAMPLES_TOOL, Some(_), _) if training.is_some() => {
                Ok(self.training_samples(app, call, reply).await)
            }
            (VIEW_TOOL, coding, _) if coding.is_some() || self.searches_images => {
                Ok(self.view_image(app, call, reply).await)
            }
            (MAP_TOOL, _, _) if self.web => self.show_map(app, call, reply, stop).await,
            (name, _, _) if !self.web || !searching_tool(name) => Ok(no_tool(name)),
            _ => self.web_call(app, call, reply, stop, offered).await,
        }
    }

    /// Pictures made with a workflow, with ComfyUI.
    async fn make_pictures(
        &mut self,
        app: &Arc<App>,
        call: &Call,
        reply: &mut Reply,
        stop: &mut Stop,
    ) -> Result<Outcome, Stopped> {
        let base = self.comfy.as_deref().unwrap_or_default();
        let images = &mut self.images;
        let made = image::generate_image(app, call, reply, &self.loaded, base, stop, images);
        let (answer, made) = made.await?;
        let switched_on = image::loras_switched_on(call);
        let mut answer = with_lora_notes(app, answer, &switched_on, self.documents.as_ref()).await;
        // the code that runs after it finds the pictures beside the conversation's files
        if let Some(coding) = &mut self.coding
            && let Some(given) = code::give_pictures(app, reply, coding, &made)
        {
            answer = answer.and(&format!("\n\n{given}"));
        }
        self.made.extend(made);
        Ok(answer)
    }

    /// A search of the web or for pictures, or a page read, while a round of them is left.
    async fn web_call(
        &self,
        app: &Arc<App>,
        call: &Call,
        reply: &mut Reply,
        stop: &mut Stop,
        offered: Offered,
    ) -> Result<Outcome, Stopped> {
        if self.searches >= self.web_limits.rounds {
            let told = "Search limit reached for this answer: answer now with what you found, \
                        citing the sources.";
            return Ok(Outcome::past_limit(told));
        }
        // this round is one of them
        let left = self.web_limits.rounds - self.searches - 1;
        let next = Next {
            look: self.sees,
            download: offered.code,
        };
        let images = (self.image_search, next);
        reply.phase(Phase::Searching);
        let found = async |reply: &mut Reply| {
            web::web_tool(
                app,
                call,
                reply,
                offered,
                (left, self.web_limits),
                images,
                &self.engines,
            )
            .await
        };
        or_stop_step(reply, stop, is_search, found).await
    }

    /// How many of `calls`, from the first, open pages that are fetched side by side: none when
    /// the answer has no round of them left, which [`Tools::call`] says.
    pub(super) fn opens(&self, calls: &[Call]) -> usize {
        if !self.web || self.searches >= self.web_limits.rounds {
            return 0;
        }
        let opens = calls.iter().take_while(|call| call.name == OPEN_TOOL);
        opens.take(web::PAGES_AT_ONCE).count()
    }

    /// Opens the pages that `calls` name, as many as [`Tools::opens`] said, each in its span.
    /// Answers how each went, and why the user ended the work, if they did.
    pub(super) async fn open(
        &self,
        app: &Arc<App>,
        calls: &[(&Call, Span)],
        reply: &mut Reply,
        stop: &mut Stop,
    ) -> (Vec<Opened>, Option<Stopped>) {
        // this round is one of them
        let left = self.web_limits.rounds.saturating_sub(self.searches + 1);
        let offered = Offered {
            web: true,
            ..self.offered()
        };
        reply.phase(Phase::Searching);
        web::open_pages(app, calls, reply, offered, (left, self.web_limits), stop).await
    }

    /// Shows the model the picture a call names, after the round: one in the sandbox, or one an
    /// image search found. A model that can't see pictures isn't offered the tool: should it
    /// call it, it is told why.
    async fn view_image(&mut self, app: &Arc<App>, call: &Call, reply: &mut Reply) -> Outcome {
        if !self.sees {
            return view::cant_see(reply, call);
        }
        // this answer's searches, then the chat's
        let mut found = found_in(&reply.message);
        found.extend(self.found.iter().cloned());
        let most = self
            .coding
            .as_ref()
            .map_or(self.image_search.views, |c| c.sandboxed.limits.views);
        let sandbox = (self.coding.as_mut(), self.loaded.as_slice());
        let viewed = view::view_image(app, call, reply, sandbox, &found, (&mut self.views, most));
        let (answer, viewed) = viewed.await;
        self.viewed.extend(viewed);
        answer
    }

    /// Gets the sample pictures of a training a call names: in the reply, in the sandbox, and for
    /// the model to see after the round. A workflow may be handed them too.
    async fn training_samples(
        &mut self,
        app: &Arc<App>,
        call: &Call,
        reply: &mut Reply,
    ) -> Outcome {
        let Some(coding) = &mut self.coding else {
            return no_tool(&call.name);
        };
        let seeing = (self.sees, &mut self.views);
        let got = training::samples::training_samples(app, call, reply, coding, seeing);
        let (answer, hashes, viewed) = got.await;
        self.samples.extend(viewed);
        for hash in hashes {
            if !self.images.in_chat.iter().any(|p| p.hash == hash) {
                self.images.in_chat.push(Picture { hash, name: None });
            }
        }
        answer
    }

    /// Shows the places a call names on a map, while the answer has a map left.
    async fn show_map(
        &mut self,
        app: &Arc<App>,
        call: &Call,
        reply: &mut Reply,
        stop: &mut Stop,
    ) -> Result<Outcome, Stopped> {
        if self.maps >= self.web_limits.maps {
            let told = "Map limit reached for this answer: answer with the maps shown.";
            return Ok(Outcome::past_limit(told));
        }
        self.maps += 1;
        reply.phase(Phase::Locating);
        let left = self.web_limits.maps - self.maps;
        let shown =
            async |reply: &mut Reply| map::show_map(app, call, reply, left, self.web_limits).await;
        or_stop_step(reply, stop, |s| matches!(s, Step::Map(_)), shown).await
    }

    /// The user steered the answer: `ended` is the reply so far, and `messages` what they wrote,
    /// with `attached`, its files. Their files and pictures are there for the tools as the
    /// conversation's are, and so are the pictures the reply so far found.
    pub(super) fn steered(
        &mut self,
        ended: &Message,
        messages: &[Message],
        attached: Vec<Attached>,
    ) {
        self.found.extend(found_in(ended));
        if let Some(memories) = &mut self.memories {
            memories.steered(ended);
        }
        for picture in branch_pictures(messages) {
            if !self.images.in_chat.iter().any(|p| p.hash == picture.hash) {
                self.images.in_chat.push(picture);
            }
        }
        if let Some(coding) = &mut self.coding {
            let originals = &mut coding.sandboxed.originals;
            for file in attached {
                if !originals.iter().any(|o| o.hash == file.hash) {
                    originals.push(file);
                }
            }
        }
        self.extra_rounds += STEER_ROUNDS;
        self.searches = self.searches.saturating_sub(STEER_ROUNDS);
    }

    /// Ends a round whose `calls` were answered: a round that searched counts against the
    /// answer's searches. Answers the message that shows the model the pictures the round made
    /// and those it looked at, when it `reads_pictures`: in a message of the user's, as a tool's
    /// answer can't carry them in every chat template, which says they are the model's own.
    pub(super) fn round_done(&mut self, calls: &[Call], reads_pictures: bool) -> Option<Value> {
        if calls.iter().any(|c| searching_tool(&c.name)) {
            self.searches += 1;
        }
        let made = std::mem::take(&mut self.made);
        let viewed = std::mem::take(&mut self.viewed);
        let samples = std::mem::take(&mut self.samples);
        if !reads_pictures {
            return None;
        }
        let mut content = Vec::new();
        if !made.is_empty() {
            content.extend(image::pictures_parts(&made));
        }
        if !viewed.is_empty() {
            content.extend(view::viewed_parts(view::VIEWED, &viewed));
        }
        if !samples.is_empty() {
            let why = training::samples::SAMPLES_SHOWN;
            content.extend(view::viewed_parts(why, &samples));
        }
        (!content.is_empty()).then(|| json!({"role": "user", "content": content}))
    }
}

/// Marks the step `of` the call that was going on when the user stopped the turn, or steered it at
/// once, as stopped, so it is saved as such rather than as still going. Answers `why` the call
/// ended.
fn stop_step(reply: &mut Reply, of: fn(&Step) -> bool, why: Stopped) -> Stopped {
    let mut steps = reply.field("steps");
    let stopped = steps.iter_mut().rev().any(|kept| {
        Step::change(kept, |step| {
            let going = step.state() == State::Run && of(step);
            if going {
                step.set_state(State::Stopped);
            }
            going
        })
    });
    if stopped {
        reply.set("steps", json!(steps));
    }
    why
}

/// Whether a step is a search of the web's pages.
fn is_search(step: &Step) -> bool {
    matches!(step, Step::Web(step) if step.kind == WebKind::Search)
}

/// The pictures the image searches of a message found.
fn found_in(message: &Message) -> Vec<FoundPicture> {
    let steps = steps_of(&message.body).into_iter();
    steps
        .filter_map(|step| match step {
            Step::ImageSearch(step) => Some(step.pictures),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Does a tool's `work` on the reply, unless the user ends it before it's done: the step it was
/// at, one of `its` kind, is then marked stopped.
async fn or_stop_step(
    reply: &mut Reply,
    stop: &mut Stop,
    its: fn(&Step) -> bool,
    work: impl AsyncFnOnce(&mut Reply) -> Outcome,
) -> Result<Outcome, Stopped> {
    let done = until_stopped(stop, work(reply)).await;
    done.map_err(|why| stop_step(reply, its, why))
}

/// What a call of a tool there isn't is answered, or of one the answer doesn't have.
fn no_tool(name: &str) -> Outcome {
    format!("There is no tool named {name}.").into()
}

/// Whether a tool is one of web search's that searches or reads pages: a round that calls one
/// counts against the answer's searches. No other does, nor a name that is no tool's.
fn searching_tool(name: &str) -> bool {
    matches!(name, SEARCH_TOOL | OPEN_TOOL)
}

/// A tool's answer that came across LoRAs, with a note for each document anchored on one the
/// answer hasn't read.
async fn with_lora_notes(
    app: &Arc<App>,
    answer: Outcome,
    names: &[String],
    documents: Option<&Documents>,
) -> Outcome {
    let Some(documents) = documents else {
        return answer;
    };
    let notes = lora_notes(app, names, &documents.read).await;
    notes
        .into_iter()
        .fold(answer, |answer, note| answer.and(&format!("\n\n{note}")))
}

/// The notes for the documents anchored on the LoRAs named, that the answer hasn't `read`.
async fn lora_notes(
    app: &Arc<App>,
    names: &[String],
    read: &[documents::ReadDocument],
) -> Vec<String> {
    if names.is_empty() {
        return Vec::new();
    }
    let anchors = match app.store.run(|store| store.anchored("lora:")).await {
        Ok(anchors) => anchors,
        Err(error) => {
            tracing::warn!("the documents' anchors couldn't be read: {error}");
            return Vec::new();
        }
    };
    let keys: Vec<(String, String)> = names
        .iter()
        .map(|name| (format!("lora:{name}"), format!("the LoRA {name}")))
        .collect();
    documents::anchored_notes(&anchors, &keys, read)
}

/// A tool call as the stream gives it, in pieces.
#[derive(Default, Clone)]
pub(super) struct Call {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) args: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_tools_that_search_or_read_pages_count_as_web_search_s() {
        assert!(searching_tool(SEARCH_TOOL) && searching_tool(OPEN_TOOL));
        // each of the others, and a name no tool has: a round of them uses up no search
        let others = [
            SKILL_TOOL,
            SKILL_FILE_TOOL,
            RUN_TOOL,
            CLONE_TOOL,
            INSTALL_TOOL,
            DOWNLOAD_TOOL,
            IMAGE_TOOL,
            LORAS_TOOL,
            NODES_TOOL,
            MAP_TOOL,
            VIEW_TOOL,
            FIND_TOOL,
            READ_TOOL,
            PROPOSE_TOOL,
            TRAIN_TOOL,
            STATUS_TOOL,
            STOP_TOOL,
            SAVE_TOOL,
            SAMPLES_TOOL,
            SAVE_MEMORY_TOOL,
            READ_MEMORY_TOOL,
            FORGET_MEMORY_TOOL,
            "web_search",
            "",
        ];
        for name in others {
            assert!(!searching_tool(name), "{name}");
        }
    }
}
