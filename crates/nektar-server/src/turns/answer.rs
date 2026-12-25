//! The model's answer to a request of a turn's, read event by event: until its end, a failure,
//! or the user stopping the turn, or steering it at once.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::watch;

use super::{Phase, Signal, Turn};
use crate::App;
use crate::chat::{self, ChatEvent, ChatStream, Load, Own};
use crate::responses::SseLines;

/// How long a reply that said it's done is given to end.
const END_WAIT: Duration = Duration::from_secs(2);

/// How a round ended early.
pub(super) enum Stopped {
    /// the user stopped it
    ByUser,
    /// the user sent a message now, which the turn takes up at once (steer.rs)
    ToSteer,
    Failed(String),
}

/// What ends a turn's work before it is done: the user stopping the turn, or, for the work that
/// gives way to that ([`Stop::or_steered`]), sending a message now to steer it.
pub(super) struct Stop {
    signal: watch::Receiver<Signal>,
    steered: bool,
}

impl Stop {
    pub(super) fn new(signal: watch::Receiver<Signal>) -> Self {
        Stop {
            signal,
            steered: false,
        }
    }

    /// For work that a message sent now ends too.
    pub(super) fn or_steered(&self) -> Self {
        Stop {
            signal: self.signal.clone(),
            steered: true,
        }
    }

    /// Why the work must end, if it must.
    pub(super) fn asked(&self) -> Option<Stopped> {
        match *self.signal.borrow() {
            Signal::Stop => Some(Stopped::ByUser),
            Signal::Steer if self.steered => Some(Stopped::ToSteer),
            Signal::Steer | Signal::GoOn => None,
        }
    }
}

/// What a reply says next.
pub(super) enum Said {
    /// about its model's load
    Load(Load),
    /// one of the runner's events
    Chunk(Value),
}

/// The reply to a request of the turn's, read event by event.
pub(super) struct Answer {
    events: ChatStream,
    lines: SseLines,
    /// the runner's events read and not yet given
    ready: VecDeque<Vec<u8>>,
}

impl Answer {
    /// Sends the request.
    pub(super) async fn to(
        app: &Arc<App>,
        body: &Value,
        own: Own,
        stop: &mut Stop,
    ) -> Result<Self, Stopped> {
        let events = tokio::select! {
            events = chat::ask(app, body, own) => events.map_err(Stopped::Failed)?,
            why = stopped(stop) => return Err(why),
        };
        Ok(Answer {
            events,
            lines: SseLines::default(),
            ready: VecDeque::new(),
        })
    }

    /// What the reply says next; none at its end. A reply that fails, or that the user stops,
    /// ends there.
    pub(super) async fn next(&mut self, stop: &mut Stop) -> Result<Option<Said>, Stopped> {
        loop {
            while let Some(data) = self.ready.pop_front() {
                if data == b"[DONE]" {
                    // read to its end, which is what records it as completed: left here, it
                    // would count as one the reader gave up on
                    let end = async { while self.events.next().await.is_some() {} };
                    let _ = tokio::time::timeout(END_WAIT, end).await;
                    return Ok(None);
                }
                let Ok(chunk) = serde_json::from_slice::<Value>(&data) else {
                    continue; // a line that is not JSON: skipped
                };
                if let Some(error) = chunk.get("error") {
                    let message = error["message"].as_str().unwrap_or("the reply failed");
                    return Err(Stopped::Failed(message.to_owned()));
                }
                return Ok(Some(Said::Chunk(chunk)));
            }
            let event = tokio::select! {
                event = self.events.next() => event,
                why = stopped(stop) => return Err(why),
            };
            match event {
                None => return Ok(None),
                Some(Ok(ChatEvent::Load(load))) => return Ok(Some(Said::Load(load))),
                Some(Ok(ChatEvent::Piece(piece))) => self.ready.extend(self.lines.feed(&piece)),
                Some(Err(broken)) => return Err(Stopped::Failed(broken.to_string())),
            }
        }
    }
}

/// The text a request is answered with, read whole. With `phases`, a model loading meanwhile is
/// told to the pages, and the phase given after it.
pub(super) async fn answer_text(
    app: &Arc<App>,
    body: &Value,
    aside: bool,
    phases: Option<(&Turn, Phase)>,
    stop: &mut Stop,
) -> Result<String, Stopped> {
    let own = Own { aside, split: None };
    let mut answer = Answer::to(app, body, own, stop).await?;
    let mut text = String::new();
    while let Some(said) = answer.next(stop).await? {
        match (said, phases) {
            (Said::Load(load), Some((turn, after))) => turn.phase(match load {
                Load::Loaded { .. } => after,
                Load::Waiting => Phase::Waiting,
                Load::Loading => Phase::Loading,
            }),
            (Said::Load(_), None) => {}
            (Said::Chunk(chunk), _) => {
                if let Some(piece) = chunk["choices"][0]["delta"]["content"].as_str() {
                    text.push_str(piece);
                }
            }
        }
    }
    Ok(text)
}

/// Settles when the user ends the work: answers why.
pub(super) async fn stopped(stop: &mut Stop) -> Stopped {
    loop {
        if let Some(why) = stop.asked() {
            return why;
        }
        if stop.signal.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
