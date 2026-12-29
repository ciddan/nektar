//! What an answer's tools are made of, and what more than one of their families reads or changes
//! as the answer goes on.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::args::Args;
use super::code::{Coding, Sandboxed};
use super::documents::ReadDocument;
use super::view::{self, Viewed};
use super::{Call, ImageSearching, Offered, image, training};
use crate::App;
use crate::page_limits::AnswerLimits;
use crate::store::{MemorySettings, Message, Skill};
use crate::turns::TurnSettings;
use crate::turns::answer::Stop;
use crate::turns::reply::Reply;
use crate::turns::request::{Picture, UsedSkill, branch_pictures, skills_in};

/// What an answer's tools are made of, as its turn begins.
pub(in crate::turns) struct Given<'a> {
    pub(in crate::turns) app: &'a Arc<App>,
    /// what the reply is written with: Nektar's look at pictures made in the background, and its
    /// answers to a training's notes, are written with them too
    pub(in crate::turns) settings: &'a TurnSettings,
    /// Settings' limits
    pub(in crate::turns) limits: AnswerLimits,
    /// Settings' image search
    pub(in crate::turns) image_search: ImageSearching,
    /// the skills there are: those the model may load, and those only the user chooses
    pub(in crate::turns) skills: &'a [Skill],
    /// the one the user chose for the message
    pub(in crate::turns) chosen: Option<&'a Skill>,
    /// the chat model reads pictures: it is shown those its tools make, and may look at those
    /// its code makes, and those its image searches find
    pub(in crate::turns) sees: bool,
    /// the answer is Nektar's look at pictures made in the background, or one to a note of a
    /// training's: no more are made in it, and none are trained
    pub(in crate::turns) looking: bool,
    /// the body of the message it answers
    pub(in crate::turns) answered: &'a Map<String, Value>,
    /// Settings' memories, where the chat has them
    pub(in crate::turns) memories: Option<MemorySettings>,
    /// the chat's id
    pub(in crate::turns) conversation: &'a str,
    /// what was said before the answer, and what a reply that goes on did
    pub(in crate::turns) known: &'a [Message],
}

/// What more than one family of an answer's tools reads or changes.
pub(super) struct Shared {
    /// which of the tools that hand each other addresses and files the answer has
    pub(super) offered: Offered,
    /// the model reads pictures
    pub(super) sees: bool,
    /// there are skills for the model to load
    pub(super) skills: bool,
    /// the skills loaded: in the conversation, and in this answer
    pub(super) loaded: Vec<UsedSkill>,
    /// ComfyUI's address, where the skills' workflows make pictures
    pub(super) comfy: Option<String>,
    /// a skill carries a workflow that runs: one to load, or one loaded when the answer began
    pub(super) workflows: bool,
    /// the pictures in the conversation that a workflow may be handed, the user's and those made
    pub(super) in_chat: Vec<Picture>,
    /// the sandbox, where the model may run code
    pub(super) coding: Option<Coding>,
    /// the documents the answer read, as they were then, latest last; none when there are no
    /// documents to read
    pub(super) read: Option<Vec<ReadDocument>>,
    /// how many pictures the model looked at in the answer
    pub(super) views: usize,
    pub(super) showing: Showing,
}

/// The pictures of a round that the model is shown after it.
#[derive(Default)]
pub(super) struct Showing {
    /// those its workflows made, by their hashes
    pub(super) made: Vec<String>,
    /// those it looked at
    pub(super) viewed: Vec<Viewed>,
    /// a training's samples it got
    pub(super) samples: Vec<Viewed>,
}

impl Shared {
    /// That of an answer, as its turn begins. The `sandboxed` files and tools are where the
    /// answer may run code.
    pub(super) async fn of(given: &Given<'_>, sandboxed: Option<Sandboxed>) -> Self {
        let web = given.settings.web;
        let offered = Offered {
            web,
            images: web && given.app.web.searches_images().await,
            code: sandboxed.is_some(),
        };
        Self {
            offered,
            sees: given.sees,
            skills: given.skills.iter().any(|skill| !skill.manual),
            // the skills the conversation has loaded, which needn't load again
            loaded: skills_in(given.known),
            comfy: given.app.comfy_address(),
            workflows: false,
            in_chat: branch_pictures(given.known),
            coding: sandboxed.map(Coding::new),
            read: None,
            views: 0,
            showing: Showing::default(),
        }
    }

    /// `picture` is in the conversation now.
    pub(super) fn add_picture(&mut self, picture: Picture) {
        if !self.in_chat.iter().any(|p| p.hash == picture.hash) {
            self.in_chat.push(picture);
        }
    }
}

impl Showing {
    /// The message that shows them to the model: one of the user's, as a tool's answer can't carry
    /// them in every chat template, which says they are the model's own.
    pub(super) fn message(self) -> Option<Value> {
        let Showing {
            made,
            viewed,
            samples,
        } = self;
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

/// A call being answered: what it is given besides what its family keeps.
pub(super) struct Calling<'a> {
    pub(super) app: &'a Arc<App>,
    pub(super) call: &'a Call,
    pub(super) args: &'a Args,
    pub(super) reply: &'a mut Reply,
    /// the user's stop, for a call that looks for it itself
    pub(super) stop: Stop,
    /// what the answer can still use of the tools that hand each other addresses and files: a
    /// next step names search or open only while a round of them is left
    pub(super) offered: Offered,
    pub(super) shared: &'a mut Shared,
}
