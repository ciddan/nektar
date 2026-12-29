//! The search engines: those SearXNG has, which of them Settings turned on or off, and what
//! Settings lists.

use serde_json::{Value, json};

use super::Provider;
use super::duckduckgo::DUCKDUCKGO;
use crate::store::SearchChoices;
use crate::web::{WebError, WebSearch};

/// How Settings names one of SearXNG's engines: this, then the engine's name.
pub const SEARXNG_ENGINE: &str = "searxng/";

/// The image engines Settings lists, of those SearXNG loads, in the order it lists them: each
/// its name in SearXNG, its group in Settings, and Nektar's own default where it differs from
/// SearXNG's. Icon sets, memes and GIFs, regional search engines and small metasearch sites are
/// left out; an image engine SearXNG has on that isn't here is listed under "Other", so one a
/// search asks is never hidden. A list of names, not a limit: not a setting.
const IMAGE_ENGINES: [(&str, &str, Option<bool>); 12] = [
    ("bing images", "Image search", None),
    ("brave.images", "Image search", None),
    ("google cse images", "Image search", None),
    ("google images", "Image search", None),
    // DuckDuckGo has put a bot check on this machine's address once: asked only when turned on
    ("duckduckgo images", "Image search", Some(false)),
    ("qwant images", "Image search", None),
    ("yandex images", "Image search", None),
    ("wikicommons.images", "Free to reuse", None),
    ("openverse", "Free to reuse", None),
    ("flickr", "Free to reuse", None),
    ("public domain image archive", "Free to reuse", None),
    ("pinterest", "Social", None),
];

/// The group Settings lists an image engine SearXNG has on, and Nektar doesn't name, under.
const OTHER_IMAGE_ENGINES: &str = "Other";

impl WebSearch {
    /// Settings' choices; results found with the ones before aren't given again.
    pub fn set_choices(&self, choices: SearchChoices) {
        *self.choices.lock() = choices;
        self.cache.lock().clear();
    }

    /// Whether DuckDuckGo is asked when SearXNG doesn't answer.
    pub(super) fn duckduckgo_on(&self) -> bool {
        !self
            .choices
            .lock()
            .off
            .iter()
            .any(|name| name == DUCKDUCKGO)
    }

    /// Whether Settings changed any of SearXNG's engines: if not, SearXNG chooses.
    pub(super) fn engines_changed(&self) -> bool {
        let choices = self.choices.lock();
        let mut changed = choices.off.iter().chain(&choices.on).chain(&choices.named);
        changed.any(|name| name.starts_with(SEARXNG_ENGINE))
    }

    /// The engines on, of SearXNG's (by name, with whether SearXNG has it on itself): those only
    /// a search naming them asks among them.
    pub(super) fn engines_on(&self, engines: &[(String, bool)]) -> Vec<String> {
        let choices = self.choices.lock().clone();
        engines
            .iter()
            .filter(|(name, default)| is_on(&choices, name, *default))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// For Settings: SearXNG and its engines, general and image, DuckDuckGo, which is turned off,
    /// which a search goes to now, and what the last one got.
    pub async fn providers(&self) -> Value {
        let choices = self.choices.lock().clone();
        let searx = if self.searx.is_empty() {
            Value::Null
        } else {
            let config = self.searx_config().await;
            let engines = config.as_ref().map(|c| engines_of(c, "general"));
            let listed: Vec<Value> = engines
                .iter()
                .flatten()
                .map(|(name, default)| {
                    let on = is_on(&choices, name, *default);
                    let named = is_named_only(&choices, name);
                    json!({"name": name, "on": on, "default": default, "named": named})
                })
                .collect();
            let images = config
                .as_ref()
                .map(|c| image_engines_listed(&engines_of(c, "images"), &choices))
                .unwrap_or_default();
            json!({
                "address": self.searx,
                "answers": config.is_some(),
                "engines": listed,
                "imageEngines": images,
            })
        };
        let using = match self.provider().await {
            Provider::Searx(_) => json!("searxng"),
            Provider::DuckDuckGo => json!(DUCKDUCKGO),
            Provider::Nothing => Value::Null,
        };
        json!({
            "searxng": searx,
            "duckduckgo": {
                "on": self.duckduckgo_on(),
                "paused": self.pause_left().map(|left| left.as_secs().max(1)),
            },
            "using": using,
            "off": choices.off,
            "on": choices.on,
            "named": choices.named,
            "last": self.last.lock().clone(),
        })
    }

    /// SearXNG's engines for a general search, by name, each with whether SearXNG has it on
    /// itself; None when it doesn't answer. Engines it doesn't load (`inactive`) aren't listed.
    pub(super) async fn searx_engines(&self) -> Option<Vec<(String, bool)>> {
        Some(engines_of(&self.searx_config().await?, "general"))
    }

    /// The engines a search may name; None when SearXNG doesn't answer.
    pub async fn engines(&self) -> Option<SearchEngines> {
        let config = self.searx_config().await?;
        let choices = self.choices.lock().clone();
        let images: Vec<String> = engines_of(&config, "images")
            .into_iter()
            .filter(|(name, searx_on)| is_on(&choices, name, image_default(name, *searx_on)))
            .map(|(name, _)| name)
            .collect();
        let web = self.engines_on(&engines_of(&config, "general"));
        let mut named: Vec<String> = web.iter().chain(&images).cloned().collect();
        named.retain(|name| is_named_only(&choices, name));
        named.sort();
        named.dedup();
        Some(SearchEngines { web, images, named })
    }
}

/// Whether an image engine is asked when Settings hasn't turned it: Nektar's default for it, else
/// SearXNG's.
fn image_default(name: &str, searx_on: bool) -> bool {
    IMAGE_ENGINES
        .iter()
        .find(|(listed, _, _)| *listed == name)
        .and_then(|(_, _, default)| *default)
        .unwrap_or(searx_on)
}

/// Whether SearXNG's engine `name` is asked: as Settings turned it, else as SearXNG has it.
fn is_on(choices: &SearchChoices, name: &str, default: bool) -> bool {
    let id = format!("{SEARXNG_ENGINE}{name}");
    if choices.off.contains(&id) {
        false
    } else if choices.on.contains(&id) {
        true
    } else {
        default
    }
}

/// Whether SearXNG's engine `name` is asked only by a search that names it, when it's on.
pub(super) fn is_named_only(choices: &SearchChoices, name: &str) -> bool {
    choices.named.contains(&format!("{SEARXNG_ENGINE}{name}"))
}

/// The engines a search may name, to ask one alone: SearXNG's that are on, as Settings turned
/// them, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchEngines {
    /// for pages
    pub web: Vec<String>,
    /// for pictures
    pub images: Vec<String>,
    /// those of both that only a search naming them asks
    pub named: Vec<String>,
}

impl SearchEngines {
    /// Whether `name` is an engine for pictures and none for pages.
    pub fn finds_pictures_alone(&self, name: &str) -> bool {
        find_engine(&self.images, name).is_some() && find_engine(&self.web, name).is_none()
    }

    /// The engine `name` names, for pictures or for pages, as SearXNG writes it; or which ones
    /// there are.
    pub(super) fn named(&self, name: &str, images: bool) -> Result<String, WebError> {
        let (engines, others, finds, not) = if images {
            (&self.images, &self.web, "pictures", "pages")
        } else {
            (&self.web, &self.images, "pages", "pictures")
        };
        if let Some(engine) = find_engine(engines, name) {
            return Ok(engine.to_owned());
        }
        let why = match find_engine(others, name) {
            Some(other) => format!("{other} finds {not}, not {finds}"),
            None => format!("no search engine named \"{name}\" is turned on"),
        };
        let there = if engines.is_empty() {
            format!("none for {finds} is turned on in Settings")
        } else {
            format!("those for {finds} are {}", engines.join(", "))
        };
        Err(WebError::BadRequest(format!("{why}: {there}")))
    }
}

/// The one of `engines` that `name` names, in any case.
fn find_engine<'a>(engines: &'a [String], name: &str) -> Option<&'a str> {
    let name = name.trim().to_lowercase();
    let found = engines.iter().find(|engine| engine.to_lowercase() == name);
    found.map(String::as_str)
}

/// The engines of a `category` in SearXNG's `/config`, by name, each with whether SearXNG has
/// it on itself, sorted, each once.
fn engines_of(config: &Value, category: &str) -> Vec<(String, bool)> {
    let mut engines: Vec<(String, bool)> = config["engines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|engine| {
            let categories = engine["categories"].as_array();
            categories.is_some_and(|c| c.iter().any(|c| c == category))
        })
        .filter_map(|engine| {
            let name = engine["name"].as_str()?.to_owned();
            Some((name, engine["enabled"] == true))
        })
        .collect();
    engines.sort();
    engines.dedup_by(|a, b| a.0 == b.0);
    engines
}

/// The image engines Settings lists, of `loaded` (SearXNG's, each with whether it has it on):
/// those in [`IMAGE_ENGINES`], in its order, then any other SearXNG has on, under "Other". Each
/// with its group, whether a search asks it, and whether it would if Settings hadn't turned it.
fn image_engines_listed(loaded: &[(String, bool)], choices: &SearchChoices) -> Vec<Value> {
    let row = |name: &str, group: &str, searx_on: bool| {
        let default = image_default(name, searx_on);
        json!({
            "name": name,
            "group": group,
            "on": is_on(choices, name, default),
            "default": default,
            "named": is_named_only(choices, name),
        })
    };
    let loaded_on = |name: &str| loaded.iter().find(|(n, _)| n == name).map(|(_, on)| *on);
    let named = IMAGE_ENGINES
        .iter()
        .filter_map(|(name, group, _)| Some(row(name, group, loaded_on(name)?)));
    let others = loaded
        .iter()
        .filter(|(name, on)| *on && !IMAGE_ENGINES.iter().any(|(n, _, _)| n == name))
        .map(|(name, on)| row(name, OTHER_IMAGE_ENGINES, *on));
    named.chain(others).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_names_an_engine_that_is_on_for_what_it_finds() {
        let engines = SearchEngines {
            web: vec!["bing".into(), "both".into(), "brave".into()],
            images: vec!["bing images".into(), "both".into()],
            named: Vec::new(),
        };
        assert_eq!(engines.named(" Brave ", false).unwrap(), "brave");
        assert_eq!(engines.named("Bing Images", true).unwrap(), "bing images");
        let refused = |engines: &SearchEngines, name, images| match engines.named(name, images) {
            Err(WebError::BadRequest(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            refused(&engines, "bing", true),
            "bing finds pages, not pictures: those for pictures are bing images, both"
        );
        assert_eq!(
            refused(&engines, "altavista", false),
            "no search engine named \"altavista\" is turned on: those for pages are bing, both, brave"
        );
        assert_eq!(
            refused(&SearchEngines::default(), "bing", false),
            "no search engine named \"bing\" is turned on: none for pages is turned on in Settings"
        );
        assert!(engines.finds_pictures_alone("BING images"));
        assert!(!engines.finds_pictures_alone("both"));
        assert!(!engines.finds_pictures_alone("altavista"));
    }

    #[test]
    fn settings_list_the_chosen_image_engines_and_any_other_searxng_has_on() {
        let config = json!({"engines": [
            {"name": "bing images", "categories": ["images", "web"], "enabled": true},
            {"name": "duckduckgo images", "categories": ["images"], "enabled": true},
            {"name": "google images", "categories": ["images", "web"], "enabled": false},
            {"name": "giphy", "categories": ["images"], "enabled": false},
            {"name": "my own images", "categories": ["images"], "enabled": true},
            {"name": "bing", "categories": ["general", "web"], "enabled": true},
        ]});
        let loaded = engines_of(&config, "images");
        assert_eq!(loaded.len(), 5);
        let rows = |choices: &SearchChoices| {
            image_engines_listed(&loaded, choices)
                .into_iter()
                .map(|r| format!("{} {} {} {}", r["group"], r["name"], r["on"], r["default"]))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&SearchChoices::default()),
            [
                r#""Image search" "bing images" true true"#,
                r#""Image search" "google images" false false"#,
                // on in SearXNG, off in Nektar until turned on
                r#""Image search" "duckduckgo images" false false"#,
                r#""Other" "my own images" true true"#,
            ]
        );
        let choices = SearchChoices {
            off: vec!["searxng/bing images".into()],
            on: vec!["searxng/duckduckgo images".into()],
            named: Vec::new(),
        };
        let changed = rows(&choices);
        assert_eq!(changed[0], r#""Image search" "bing images" false true"#);
        assert_eq!(
            changed[2],
            r#""Image search" "duckduckgo images" true false"#
        );
        assert!(!image_default("duckduckgo images", true));
        assert!(image_default("bing images", true));
        assert!(!image_default("giphy", false));
    }
}
