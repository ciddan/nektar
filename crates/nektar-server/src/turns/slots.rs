//! Slots in a system prompt: `{{current_date}}` and the others in [`NAMES`], which a turn fills
//! in as it starts, each with its value then. A slot may have spaces inside its braces; one of
//! another name is sent as it is written.
//!
//! The values change seldom, as each changes the start of every request, and with it the
//! runner's cache of the conversation: the date once a day, the tools when Settings change
//! them. There is no slot for the time, which would change it at every turn.

use super::request::{local_time, today};

/// The slots, as they are written between the braces; the prompt editor lists them
/// (`PROMPT_SLOTS` in prompts.svelte.ts).
#[cfg(test)]
const NAMES: [&str; 8] = [
    "current_date",
    "current_date_iso",
    "timezone",
    "workspace",
    "tools",
    "model",
    "project",
    "chat_title",
];

/// Where code works in the sandbox (see `run_system`).
const WORKSPACE: &str = "/work/scratch";

/// What the slots are filled with.
pub struct Slots {
    /// today, as "Friday, December 18, 2026"
    pub date: String,
    /// today, as "2026-12-18"
    pub date_iso: String,
    /// this machine's time zone, as "Europe/Stockholm (UTC+01:00)"
    pub timezone: String,
    /// the model that answers
    pub model: String,
    pub chat_title: String,
    /// the project the conversation is in, as its path from the top
    pub project: Option<String>,
    /// the turn may search the web
    pub web: bool,
    /// Running code is on, and Podman is there to run it
    pub code: bool,
    /// ComfyUI is set up, for pictures
    pub pictures: bool,
}

impl Slots {
    /// The date and time zone of now, in this machine's time zone; the rest left to fill in.
    pub fn now() -> Self {
        let tm = local_time();
        Slots {
            date: today(),
            date_iso: format!(
                "{:04}-{:02}-{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday
            ),
            timezone: timezone(zone_name(), tm.tm_gmtoff),
            model: String::new(),
            chat_title: String::new(),
            project: None,
            web: false,
            code: false,
            pictures: false,
        }
    }

    /// The value of slot `name`; none for a name that isn't a slot.
    fn value(&self, name: &str) -> Option<String> {
        Some(match name {
            "current_date" => self.date.clone(),
            "current_date_iso" => self.date_iso.clone(),
            "timezone" => self.timezone.clone(),
            "workspace" if self.code => WORKSPACE.to_owned(),
            "workspace" => "none: running code is off".to_owned(),
            "tools" => self.tools(),
            "model" => self.model.clone(),
            "project" => self.project.clone().unwrap_or_else(|| "none".to_owned()),
            "chat_title" => self.chat_title.clone(),
            _ => return None,
        })
    }

    /// What the turn can do besides answer, in words: "web search and running code in a
    /// sandbox"; "none".
    fn tools(&self) -> String {
        let tools: Vec<&str> = [
            (self.web, "web search"),
            (self.code, "running code in a sandbox"),
            (self.pictures, "making pictures with ComfyUI"),
        ]
        .into_iter()
        .filter_map(|(on, tool)| on.then_some(tool))
        .collect();
        match tools.as_slice() {
            [] => "none".to_owned(),
            [one] => (*one).to_owned(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    }
}

/// `text` with its slots filled in from `slots`.
pub fn fill(text: &str, slots: &Slots) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let inside = &rest[start + 2..];
        let Some(end) = inside.find("}}") else {
            break;
        };
        // "{{a {{current_date}}": the slot is the last opened
        if let Some(later) = inside[..end].rfind("{{") {
            filled.push_str(&rest[..start + 2 + later]);
            rest = &rest[start + 2 + later..];
            continue;
        }
        filled.push_str(&rest[..start]);
        match slots.value(inside[..end].trim()) {
            Some(value) => filled.push_str(&value),
            None => filled.push_str(&rest[start..start + 2 + end + 2]),
        }
        rest = &inside[end + 2..];
    }
    filled.push_str(rest);
    filled
}

/// The time zone's name and its offset from UTC: "Europe/Stockholm (UTC+01:00)", or the offset
/// alone without a name.
fn timezone(name: Option<String>, offset_s: i64) -> String {
    let sign = if offset_s < 0 { '-' } else { '+' };
    let minutes = offset_s.abs() / 60;
    let utc = format!("UTC{sign}{:02}:{:02}", minutes / 60, minutes % 60);
    match name {
        Some(name) => format!("{name} ({utc})"),
        None => utc,
    }
}

/// This machine's time zone by its name, "Europe/Stockholm": from TZ, else from where
/// /etc/localtime points.
fn zone_name() -> Option<String> {
    let path = match std::env::var("TZ") {
        Ok(tz) if !tz.trim().is_empty() => tz.trim().trim_start_matches(':').to_owned(),
        _ => std::fs::read_link("/etc/localtime")
            .ok()?
            .to_str()?
            .to_owned(),
    };
    let name = path
        .rsplit_once("zoneinfo/")
        .map_or(path.as_str(), |(_, name)| name);
    // a path that isn't under zoneinfo names no zone
    (!name.is_empty() && !name.starts_with('/')).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{NAMES, Slots, fill, timezone};

    fn slots() -> Slots {
        Slots {
            date: "Friday, December 18, 2026".into(),
            date_iso: "2026-12-18".into(),
            timezone: "Europe/Stockholm (UTC+01:00)".into(),
            model: "qwen4:35b".into(),
            chat_title: "Ideas".into(),
            project: Some("Work / Research".into()),
            web: true,
            code: true,
            pictures: false,
        }
    }

    #[test]
    fn slots_are_filled_in_and_other_braces_left_as_written() {
        let text = "Today is {{current_date}} ({{ current_date_iso }}), {{timezone}}. Work in \
            {{workspace}} with {{tools}}. You are {{model}}, in {{project}}: {{chat_title}}. \
            {{user}} {{ }} {x} {{a {{model}} {{open";
        assert_eq!(
            fill(text, &slots()),
            "Today is Friday, December 18, 2026 (2026-12-18), Europe/Stockholm (UTC+01:00). \
             Work in /work/scratch with web search and running code in a sandbox. You are \
             qwen4:35b, in Work / Research: Ideas. {{user}} {{ }} {x} {{a qwen4:35b {{open"
        );
        assert_eq!(fill("no slots", &slots()), "no slots");
    }

    #[test]
    fn a_turn_without_tools_or_project_says_so() {
        let mut bare = slots();
        (bare.web, bare.code, bare.project) = (false, false, None);
        assert_eq!(
            fill("{{tools}}; {{workspace}}; {{project}}", &bare),
            "none; none: running code is off; none"
        );
        bare.pictures = true;
        bare.web = true;
        bare.code = true;
        assert_eq!(
            fill("{{tools}}", &bare),
            "web search, running code in a sandbox and making pictures with ComfyUI"
        );
    }

    #[test]
    fn every_slot_has_a_value() {
        for name in NAMES {
            let slot = format!("{{{{{name}}}}}");
            assert_ne!(fill(&slot, &slots()), slot, "{name}");
        }
    }

    #[test]
    fn a_time_zone_is_its_name_and_offset() {
        assert_eq!(
            timezone(Some("Europe/Stockholm".into()), 3600),
            "Europe/Stockholm (UTC+01:00)"
        );
        assert_eq!(timezone(None, -(5 * 3600 + 1800)), "UTC-05:30");
    }
}
