//! `show_map`: places shown on a map in the reply, offered with web search. How they are looked up
//! and shown is in map.rs.

use serde_json::{Value, json};

use super::family::{Family, Stopping, tools};
use super::map::{self, MapArgs};
use super::outcome::{Failure, Outcome};
use super::shared::{Calling, Given, Shared};
use super::{DOWNLOAD_TOOL, Offered};
use crate::num::counted;
use crate::page_limits::WebLimits;
use crate::store::Message;
use crate::turns::Phase;
use crate::turns::answer::Stopped;
use crate::turns::steps::Step;

pub const MAP_TOOL: &str = "show_map";

tools! {
    pub(super) enum Tool {
        Show = MAP_TOOL,
    }
}

/// The maps of an answer that may search the web.
pub(super) struct Maps {
    limits: WebLimits,
    /// how many it has shown
    shown: usize,
}

impl Family for Maps {
    type Tool = Tool;

    async fn of(given: &Given<'_>, shared: &mut Shared) -> Option<Self> {
        shared.offered.web.then_some(Maps {
            limits: given.limits.web,
            shown: 0,
        })
    }

    /// Web search's part of it tells of the maps too.
    fn system(&self, _shared: &Shared) -> Option<String> {
        None
    }

    fn keeps_steps(&self) -> bool {
        true
    }

    fn offers(&self, Tool::Show: Tool, _shared: &Shared) -> bool {
        true
    }

    fn definition(&self, Tool::Show: Tool, shared: &Shared) -> Value {
        map_tool(self.limits, shared.offered)
    }

    fn rounds(&self, Tool::Show: Tool, _shared: &Shared) -> usize {
        self.limits.maps
    }

    fn stopping(Tool::Show: Tool) -> Stopping {
        Stopping::Marked(|step| matches!(step, Step::Map(_)))
    }

    async fn call(&mut self, Tool::Show: Tool, at: Calling<'_>) -> Result<Outcome, Stopped> {
        if self.shown >= self.limits.maps {
            let told = "Map limit reached for this answer: answer with the maps shown.";
            return Ok(Outcome::past_limit(told));
        }
        let asked: MapArgs = at.args.read();
        // (which shows nothing, and so doesn't count)
        if asked.names_none() {
            let why = "no places to show. Name each place, or give its lat and lon.";
            return Ok(Failure::from(why).into());
        }
        self.shown += 1;
        at.reply.phase(Phase::Locating);
        let left = self.limits.maps - self.shown;
        Ok(map::show_map(at, asked, left, self.limits).await)
    }

    fn steered(&mut self, _ended: &Message) {}
}

/// The tool that shows places on a map in the reply: offered with web search, as it looks the
/// places up on the web and the page fetches the map from it. Data drawn on a map is for code
/// to draw, when that's `offered`.
fn map_tool(limits: WebLimits, offered: Offered) -> Value {
    let data = if offered.code {
        format!(
            " It's for where things are, not for data: a chart over a region is for code to draw \
             (run, with the data fetched by {DOWNLOAD_TOOL})."
        )
    } else {
        " It's for where things are, not for data.".to_owned()
    };
    let description = format!(
        "Show places on an interactive map in your reply, each with a card: its name, what it \
         is, a picture and a line from Wikipedia. The server looks the places up (OpenStreetMap) \
         and tells you what it found and where; a place it can't find isn't shown, so don't \
         guess one. Use it when the user asks where a place is, or to see places on a map, \
         rather than describing it or drawing a map. At most {} on a map, {} in one \
         answer.{data}",
        counted(limits.places, "place"),
        counted(limits.maps, "map"),
    );
    json!({
        "type": "function",
        "function": {
            "name": MAP_TOOL,
            "description": description,
            "parameters": {
                "type": "object",
                "properties": {
                    "places": {
                        "type": "array",
                        "description": "the places, each a name to look up, as specific as it takes (\"Kalmar slott, Kalmar\"), or an object with lat and lon for a point you were given; either may have a label",
                        "items": {
                            "anyOf": [
                                {"type": "string"},
                                {
                                    "type": "object",
                                    "properties": {
                                        "name": {"type": "string"},
                                        "lat": {"type": "number"},
                                        "lon": {"type": "number"},
                                        "label": {"type": "string", "description": "what the map calls it, in place of its name"},
                                    },
                                },
                            ],
                        },
                    },
                    "language": {"type": "string", "description": "the language of the user's question, as a code (en, sv, de): the cards are in it where Wikipedia has it"},
                    "zoom": {"type": "number", "description": "how close to show a single place, 1 (the world) to 18 (a street); by default, the whole of it"},
                },
                "required": ["places"],
            },
        },
    })
}
