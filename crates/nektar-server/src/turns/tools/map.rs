//! The map tool: where places are, shown on a map in the reply with a card for each. The server
//! looks the places up with Nominatim, OpenStreetMap's geocoder (Photon when Nominatim fails),
//! asking Nominatim at most once a second as its policy asks, and takes each card's lines and
//! picture from Wikipedia. The picture is kept in the store, so the card still shows later and
//! offline. The page draws the map (`MapStep.svelte`); the model is told what was found, so its
//! text agrees with the map.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;
use url::Url;

use super::Call;
use super::download::file_type;
use crate::App;
use crate::turns::reply::Reply;
use crate::turns::steps::{MapPlace, MapStep, State, Step};
use crate::web::WebError;

/// How many maps one answer may show.
pub(crate) const MAPS: usize = 3;

/// The most places one map shows.
pub(crate) const MOST_PLACES: usize = 10;

/// The most of a Wikipedia article's first lines a card keeps, in characters.
const SUMMARY_CHARS: usize = 320;

/// The largest picture a card keeps, in bytes, and how long fetching it may take.
const PICTURE_BYTES: u64 = 2 << 20;
const PICTURE_TIME: Duration = Duration::from_secs(15);

/// The pictures a card keeps: those the page shows anywhere.
const PICTURE_TYPES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

/// The language the cards are in when the model names none.
const LANGUAGE: &str = "en";

/// A place as the model asked for it: a name to look up, or where it is.
#[derive(Debug, Clone, PartialEq)]
enum Asked {
    Name(String),
    At { lat: f64, lon: f64 },
}

/// A place asked for, with the model's label for it.
#[derive(Debug, Clone, PartialEq)]
struct AskedPlace {
    asked: Asked,
    label: Option<String>,
}

impl AskedPlace {
    /// The place as the step and later answers name it: its name, or its coordinates.
    fn text(&self) -> String {
        match &self.asked {
            Asked::Name(name) => name.clone(),
            Asked::At { lat, lon } => format!("{lat}, {lon}"),
        }
    }
}

/// A place the geocoder found, and its Wikipedia article as OpenStreetMap tags it: its language
/// and title.
struct Found {
    place: MapPlace,
    article: Option<(String, String)>,
}

/// Shows the places a call names on a map, with a step in the reply for it. Answers what the
/// model is given: what was found, what wasn't, and how many maps the answer has left
/// (`left`, after this one).
pub(super) async fn show_map(
    app: &Arc<App>,
    call: &Call,
    reply: &mut Reply,
    left: usize,
) -> String {
    let args: Value = serde_json::from_str(&call.args).unwrap_or(Value::Null);
    let mut asked = asked_places(&args["places"]);
    let dropped = asked.len().saturating_sub(MOST_PLACES);
    asked.truncate(MOST_PLACES);
    let language = language(args["language"].as_str());
    let zoom = args["zoom"].as_f64().map(|z| z.clamp(1.0, 18.0));
    let mut step = MapStep {
        asked: asked.iter().map(AskedPlace::text).collect(),
        state: State::Run,
        err: None,
        places: Vec::new(),
        missing: Vec::new(),
        zoom,
    };
    if asked.is_empty() {
        return "Error: no places to show. Name each place, or give its lat and lon.".to_owned();
    }
    let at = reply.add_step(Step::Map(&step));

    // the geocoder one place at a time, as Nominatim asks; then the cards, all at once
    let mut found = Vec::new();
    let mut failed = None;
    for place in &asked {
        match locate(app, place, &language).await {
            Ok(Some(one)) => found.push(one),
            Ok(None) => step.missing.push(place.text()),
            Err(why) => {
                step.missing.push(place.text());
                failed.get_or_insert(why);
            }
        }
    }
    let cards = found
        .into_iter()
        .map(|found| with_card(app, found, &language));
    step.places = join_all(cards).await;

    let answer = if step.places.is_empty() {
        let why = match failed {
            Some(why) => format!("the places couldn't be looked up: {why}"),
            None => "not found".to_owned(),
        };
        let answer = format!(
            "Error: {why}. No map is shown. Don't guess where {} {}: say so, or try another \
             name.",
            step.missing.join(", "),
            if step.missing.len() == 1 { "is" } else { "are" }
        );
        step.state = State::Err;
        step.err = Some(why);
        answer
    } else {
        step.state = State::Ok;
        map_answer(&step, dropped, failed.as_deref())
    };
    reply.set_step(at, Step::Map(&step));
    reply.save().await;
    format!("{answer}\n\n{}", maps_left(left))
}

/// How many more maps the answer may show.
pub(super) fn maps_left(left: usize) -> String {
    match left {
        0 => "No maps left in this answer.".to_owned(),
        1 => format!("1 of {MAPS} maps left in this answer."),
        n => format!("{n} of {MAPS} maps left in this answer."),
    }
}

/// The places a call asks for: each a name, coordinates as "lat, lon", or an object with a
/// `name` or a `lat` and `lon`, and a `label`. Those that are none of these are left out.
fn asked_places(places: &Value) -> Vec<AskedPlace> {
    let one = |place: &Value| -> Option<AskedPlace> {
        let text = |key: &str| {
            place[key]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        if let Some(name) = place.as_str() {
            return Some(AskedPlace {
                asked: asked_text(name)?,
                label: None,
            });
        }
        let label = text("label");
        let at = match (number(&place["lat"]), number(&place["lon"])) {
            (Some(lat), Some(lon)) => coordinates(lat, lon),
            _ => None,
        };
        let asked = at.or_else(|| asked_text(&text("name").or_else(|| text("query"))?))?;
        Some(AskedPlace { asked, label })
    };
    match places {
        Value::Array(places) => places.iter().filter_map(one).collect(),
        Value::String(_) => one(places).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// A place given as text: coordinates when it's two numbers that can be them, else a name.
fn asked_text(text: &str) -> Option<Asked> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let at = text
        .split_once(',')
        .and_then(|(lat, lon)| coordinates(lat.trim().parse().ok()?, lon.trim().parse().ok()?));
    Some(at.unwrap_or_else(|| Asked::Name(text.to_owned())))
}

/// A latitude and longitude, when they're on the earth.
fn coordinates(lat: f64, lon: f64) -> Option<Asked> {
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon))
        .then_some(Asked::At { lat, lon })
}

/// A number, as JSON has it or as text: Nominatim gives its coordinates as text.
fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|n: &f64| n.is_finite())
}

/// The language the cards are in: the one the model names, else English.
fn language(given: Option<&str>) -> String {
    given
        .and_then(language_code)
        .unwrap_or_else(|| LANGUAGE.to_owned())
}

/// A language code, as Wikipedia names its languages ("en", "sv", "zh-yue"): none for text
/// that can't be one.
fn language_code(text: &str) -> Option<String> {
    let code = text.trim().to_lowercase();
    ((2..=12).contains(&code.len())
        && code.starts_with(|c: char| c.is_ascii_lowercase())
        && code.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
    .then_some(code)
}

/// Where a place is: given, or as the geocoders find it. None when neither finds it.
async fn locate(
    app: &Arc<App>,
    place: &AskedPlace,
    language: &str,
) -> Result<Option<Found>, String> {
    let name = match &place.asked {
        Asked::At { lat, lon } => {
            let name = place.label.clone().unwrap_or_else(|| place.text());
            return Ok(Some(Found {
                place: MapPlace {
                    asked: place.text(),
                    name,
                    kind: None,
                    within: None,
                    lat: *lat,
                    lon: *lon,
                    bounds: None,
                    osm: None,
                    wikipedia: None,
                    summary: None,
                    picture: None,
                },
                article: None,
            }));
        }
        Asked::Name(name) => name,
    };
    let found = match nominatim(app, name, language).await {
        Ok(found) => found,
        // Photon only when Nominatim fails, not when it finds nothing
        Err(why) => photon(app, name, language).await.map_err(|_| why)?,
    };
    Ok(found.map(|mut found| {
        if let Some(label) = &place.label {
            found.place.name = label.clone();
        }
        found
    }))
}

/// Asks Nominatim where a place is, at most once a second.
async fn nominatim(app: &Arc<App>, name: &str, language: &str) -> Result<Option<Found>, String> {
    let services = &app.config.map_services;
    let url = Url::parse_with_params(
        &format!("{}/search", services.nominatim),
        [
            ("q", name),
            ("format", "jsonv2"),
            ("limit", "1"),
            ("addressdetails", "1"),
            ("extratags", "1"),
            ("accept-language", language),
        ],
    )
    .map_err(|_| "the geocoder's address is wrong".to_owned())?;
    {
        let mut last = app.geocoded.lock().await;
        if let Some(at) = *last {
            let wait = services.nominatim_every.saturating_sub(at.elapsed());
            tokio::time::sleep(wait).await;
        }
        *last = Some(Instant::now());
    }
    let answer = app.web.json(url.as_str()).await.map_err(service_error)?;
    Ok(answer
        .as_array()
        .and_then(|hits| hits.first())
        .and_then(|hit| nominatim_place(name, hit)))
}

/// A place as Nominatim's `jsonv2` gives it.
fn nominatim_place(asked: &str, hit: &Value) -> Option<Found> {
    let text = |value: &Value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let lat = number(&hit["lat"])?;
    let lon = number(&hit["lon"])?;
    let name = text(&hit["name"])
        .or_else(|| {
            text(&hit["display_name"])?
                .split(',')
                .next()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| asked.to_owned());
    // [south, north, west, east]
    let bounds = hit["boundingbox"].as_array().and_then(|b| {
        let n = |k: usize| number(b.get(k)?);
        Some([n(2)?, n(0)?, n(3)?, n(1)?])
    });
    let address = &hit["address"];
    let region = text(&address["state"]).or_else(|| text(&address["county"]));
    let osm = match (hit["osm_type"].as_str(), hit["osm_id"].as_u64()) {
        (Some(kind @ ("node" | "way" | "relation")), Some(id)) => {
            Some(format!("https://www.openstreetmap.org/{kind}/{id}"))
        }
        _ => None,
    };
    Some(Found {
        place: MapPlace {
            asked: asked.to_owned(),
            kind: kind_of(
                hit["type"].as_str().unwrap_or_default(),
                hit["addresstype"].as_str().unwrap_or_default(),
            ),
            within: within(&name, region, text(&address["country"])),
            name,
            lat,
            lon,
            bounds,
            osm,
            wikipedia: None,
            summary: None,
            picture: None,
        },
        article: hit["extratags"]["wikipedia"].as_str().and_then(article_tag),
    })
}

/// Asks Photon where a place is: when Nominatim failed.
async fn photon(app: &Arc<App>, name: &str, language: &str) -> Result<Option<Found>, String> {
    let mut params = vec![("q", name), ("limit", "1")];
    // the languages Photon names places in
    if ["en", "de", "fr"].contains(&language) {
        params.push(("lang", language));
    }
    let url = Url::parse_with_params(&format!("{}/api", app.config.map_services.photon), params)
        .map_err(|_| "the geocoder's address is wrong".to_owned())?;
    let answer = app.web.json(url.as_str()).await.map_err(service_error)?;
    Ok(answer["features"]
        .as_array()
        .and_then(|features| features.first())
        .and_then(|feature| photon_place(name, feature)))
}

/// A place as Photon's GeoJSON gives it.
fn photon_place(asked: &str, feature: &Value) -> Option<Found> {
    let props = &feature["properties"];
    let text = |key: &str| {
        props[key]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let point = feature["geometry"]["coordinates"].as_array()?;
    let lon = number(point.first()?)?;
    let lat = number(point.get(1)?)?;
    let name = text("name").unwrap_or_else(|| asked.to_owned());
    // [west, north, east, south]
    let bounds = props["extent"].as_array().and_then(|e| {
        let n = |k: usize| number(e.get(k)?);
        Some([n(0)?, n(3)?, n(2)?, n(1)?])
    });
    let osm = match (text("osm_type").as_deref(), props["osm_id"].as_u64()) {
        (Some("N"), Some(id)) => Some(format!("https://www.openstreetmap.org/node/{id}")),
        (Some("W"), Some(id)) => Some(format!("https://www.openstreetmap.org/way/{id}")),
        (Some("R"), Some(id)) => Some(format!("https://www.openstreetmap.org/relation/{id}")),
        _ => None,
    };
    Some(Found {
        place: MapPlace {
            asked: asked.to_owned(),
            kind: kind_of(
                props["osm_value"].as_str().unwrap_or_default(),
                props["type"].as_str().unwrap_or_default(),
            ),
            within: within(
                &name,
                text("state").or_else(|| text("county")),
                text("country"),
            ),
            name,
            lat,
            lon,
            bounds,
            osm,
            wikipedia: None,
            summary: None,
            picture: None,
        },
        article: props["extra"]["wikipedia"].as_str().and_then(article_tag),
    })
}

/// What a place is, in words: OpenStreetMap's type ("castle", "city"), or for a boundary,
/// what it bounds ("municipality").
fn kind_of(kind: &str, address_type: &str) -> Option<String> {
    let kind = match kind {
        "" | "yes" | "administrative" | "unclassified" => address_type,
        kind => kind,
    };
    let kind = kind.trim().replace('_', " ");
    (!kind.is_empty()).then_some(kind)
}

/// Where a place is, as its card says: its region and country, those that aren't the place
/// itself.
fn within(name: &str, region: Option<String>, country: Option<String>) -> Option<String> {
    let parts: Vec<String> = [region, country]
        .into_iter()
        .flatten()
        .filter(|part| !part.eq_ignore_ascii_case(name))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// An article as OpenStreetMap's `wikipedia` tag names it, "sv:Kalmar slott": its language and
/// title.
fn article_tag(tag: &str) -> Option<(String, String)> {
    let (lang, title) = tag.split_once(':')?;
    let title = title.trim();
    (!title.is_empty()).then(|| Some((language_code(lang)?, title.to_owned())))?
}

/// A place with its card: the first lines of its Wikipedia article, in `language` when the
/// article has one in it, and its picture. Without an article, the place as it was found.
async fn with_card(app: &Arc<App>, found: Found, language: &str) -> MapPlace {
    let Found { mut place, article } = found;
    let Some((lang, title)) = article else {
        return place;
    };
    let (lang, title) = if lang == language {
        (lang, title)
    } else {
        match title_in(app, &lang, &title, language).await {
            Some(title) => (language.to_owned(), title),
            None => (lang, title),
        }
    };
    let Some(wiki) = wiki(app, &lang) else {
        return place;
    };
    let title_path = utf8_percent_encode(&title.replace(' ', "_"), NON_ALPHANUMERIC).to_string();
    let Ok(summary) = app
        .web
        .json(&format!("{wiki}/api/rest_v1/page/summary/{title_path}"))
        .await
    else {
        return place;
    };
    if summary["type"] == "disambiguation" {
        return place;
    }
    place.summary = summary["extract"].as_str().and_then(first_lines);
    place.wikipedia = summary["content_urls"]["desktop"]["page"]
        .as_str()
        .map(str::to_owned);
    if let Some(picture) = summary["thumbnail"]["source"].as_str() {
        place.picture = keep_picture(app, picture).await;
    }
    place
}

/// Wikipedia's address in a language: none for a language that can't be one.
fn wiki(app: &Arc<App>, lang: &str) -> Option<String> {
    (language_code(lang).as_deref() == Some(lang))
        .then(|| app.config.map_services.wikipedia.replace("{lang}", lang))
}

/// The title of the article in `language` on the same subject as `title` in `lang`, when there
/// is one.
async fn title_in(app: &Arc<App>, lang: &str, title: &str, language: &str) -> Option<String> {
    let url = Url::parse_with_params(
        &format!("{}/w/api.php", wiki(app, lang)?),
        [
            ("action", "query"),
            ("prop", "langlinks"),
            ("titles", title),
            ("lllang", language),
            ("redirects", "1"),
            ("format", "json"),
            ("formatversion", "2"),
        ],
    )
    .ok()?;
    let answer = app.web.json(url.as_str()).await.ok()?;
    answer["query"]["pages"][0]["langlinks"][0]["title"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// An article's first lines, whole sentences within [`SUMMARY_CHARS`]: the first sentence cut
/// when it alone is longer.
fn first_lines(extract: &str) -> Option<String> {
    let text = extract.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    let mut kept = String::new();
    for sentence in text.split_inclusive(". ") {
        if kept.chars().count() + sentence.chars().count() > SUMMARY_CHARS {
            break;
        }
        kept.push_str(sentence);
    }
    let kept = kept.trim_end();
    if !kept.is_empty() {
        return Some(kept.to_owned());
    }
    let cut: String = text.chars().take(SUMMARY_CHARS - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

/// Keeps a card's picture in the store: its hash. None when it can't be fetched, or isn't a
/// picture the page shows.
async fn keep_picture(app: &Arc<App>, url: &str) -> Option<String> {
    let folder = app.store.incoming().to_owned();
    let downloaded = app
        .web
        .download(url, &folder, PICTURE_BYTES, PICTURE_TIME)
        .await
        .inspect_err(|error| tracing::warn!(target: crate::telemetry::LOCAL, "a map card's picture, {url}: {error:?}"))
        .ok()?;
    let mime = file_type(&downloaded.content_type, "", &downloaded.head);
    if !PICTURE_TYPES.contains(&mime) {
        return None;
    }
    let hash = downloaded.hash.clone();
    let (file, size) = (downloaded.file, downloaded.size);
    let kept = {
        let hash = hash.clone();
        app.store
            .run(move |store| store.keep_file(mime, file, &hash, size))
            .await
    };
    match kept {
        Ok(()) => Some(hash),
        Err(error) => {
            tracing::warn!(target: crate::telemetry::LOCAL, "keeping a map card's picture, {url}: {error}");
            None
        }
    }
}

fn service_error(error: WebError) -> String {
    match error {
        WebError::BadRequest(why) | WebError::Missing(why) | WebError::Failed(why) => why,
    }
}

/// A place as the model is told of it: its name, what and where it is, and its coordinates.
pub(crate) fn place_line(place: &MapPlace) -> String {
    let what = match (&place.kind, &place.within) {
        (Some(kind), Some(within)) => format!(" ({kind} in {within})"),
        (Some(kind), None) => format!(" ({kind})"),
        (None, Some(within)) => format!(" (in {within})"),
        (None, None) => String::new(),
    };
    format!(
        "{}{what}, at {:.4}, {:.4}",
        place.name, place.lat, place.lon
    )
}

/// What the model is told of a map shown: each place found, with its card's lines; those not
/// found; those left out past the most a map shows (`dropped`); and that the user sees it.
fn map_answer(step: &MapStep, dropped: usize, failed: Option<&str>) -> String {
    let mut lines = vec!["Shown on a map in the reply, with a card for each place:".to_owned()];
    for (k, place) in step.places.iter().enumerate() {
        let mut line = format!("{}. {}", k + 1, place_line(place));
        if let Some(summary) = &place.summary {
            line.push_str(&format!(". Wikipedia: {summary}"));
        }
        lines.push(line);
    }
    let mut answer = lines.join("\n");
    if !step.missing.is_empty() {
        let why = failed.map_or_else(String::new, |why| format!(" (a geocoder failed: {why})"));
        answer.push_str(&format!(
            "\n\nNot found{why}: {}. Don't guess where: say so, or try another name.",
            step.missing.join(", ")
        ));
    }
    if dropped > 0 {
        answer.push_str(&format!(
            "\n\n{dropped} more left out: a map shows at most {MOST_PLACES} places."
        ));
    }
    answer.push_str(
        "\n\nThe user sees the map above your reply: don't draw another, or list the \
         coordinates unless asked.",
    );
    answer
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn places_are_names_or_coordinates_with_labels() {
        let asked = asked_places(&json!([
            "Kalmar slott",
            " 56.66, 16.36 ",
            {"name": "Öland", "label": "The island"},
            {"lat": "59.3", "lon": 18.07, "label": "Stockholm"},
            {"lat": 95, "lon": 0},
            "",
            7,
        ]));
        assert_eq!(
            asked,
            [
                AskedPlace {
                    asked: Asked::Name("Kalmar slott".into()),
                    label: None
                },
                AskedPlace {
                    asked: Asked::At {
                        lat: 56.66,
                        lon: 16.36
                    },
                    label: None
                },
                AskedPlace {
                    asked: Asked::Name("Öland".into()),
                    label: Some("The island".into())
                },
                AskedPlace {
                    asked: Asked::At {
                        lat: 59.3,
                        lon: 18.07
                    },
                    label: Some("Stockholm".into())
                },
            ]
        );
        assert_eq!(asked[1].text(), "56.66, 16.36");
        // a single place given alone
        assert_eq!(asked_places(&json!("Kalmar")).len(), 1);
        assert!(asked_places(&Value::Null).is_empty());
    }

    #[test]
    fn a_language_is_a_code_or_english() {
        assert_eq!(language(Some("SV")), "sv");
        assert_eq!(language(Some("zh-yue")), "zh-yue");
        assert_eq!(language(Some("en/../x")), "en");
        assert_eq!(language(Some("")), "en");
        assert_eq!(language(None), "en");
    }

    #[test]
    fn nominatim_s_answer_gives_the_place_and_its_article() {
        let hit = json!({
            "osm_type": "relation", "osm_id": 935_485, "lat": "56.6634447", "lon": "16.3566789",
            "category": "boundary", "type": "administrative", "addresstype": "city",
            "name": "Kalmar", "display_name": "Kalmar, Kalmar County, Sweden",
            "address": {"city": "Kalmar", "county": "Kalmar County", "country": "Sweden"},
            "extratags": {"wikipedia": "sv:Kalmar", "wikidata": "Q26097"},
            "boundingbox": ["56.62", "56.71", "16.25", "16.42"],
        });
        let found = nominatim_place("Kalmar", &hit).unwrap();
        assert_eq!(
            found.place,
            MapPlace {
                asked: "Kalmar".into(),
                name: "Kalmar".into(),
                kind: Some("city".into()),
                within: Some("Kalmar County, Sweden".into()),
                lat: 56.663_444_7,
                lon: 16.356_678_9,
                bounds: Some([16.25, 56.62, 16.42, 56.71]),
                osm: Some("https://www.openstreetmap.org/relation/935485".into()),
                wikipedia: None,
                summary: None,
                picture: None,
            }
        );
        assert_eq!(found.article, Some(("sv".into(), "Kalmar".into())));
        // a castle is a castle, and a country is in nothing
        let castle = json!({"lat": "56.65", "lon": "16.35", "type": "castle",
                            "addresstype": "historic", "name": "Kalmar slott",
                            "address": {"state": "Kalmar län", "country": "Sverige"}});
        let castle = nominatim_place("Kalmar slott", &castle).unwrap().place;
        assert_eq!(castle.kind.as_deref(), Some("castle"));
        assert_eq!(castle.within.as_deref(), Some("Kalmar län, Sverige"));
        let country = json!({"lat": "60", "lon": "15", "type": "administrative",
                             "addresstype": "country", "name": "Sweden",
                             "address": {"country": "Sweden"}});
        assert_eq!(
            nominatim_place("Sweden", &country).unwrap().place.within,
            None
        );
        // no coordinates, no place
        assert!(nominatim_place("x", &json!({"name": "x"})).is_none());
    }

    #[test]
    fn photon_s_answer_gives_the_place() {
        let feature = json!({
            "geometry": {"type": "Point", "coordinates": [16.3567, 56.6634]},
            "properties": {"osm_type": "R", "osm_id": 935_485, "osm_value": "city",
                           "type": "city", "name": "Kalmar", "state": "Kalmar County",
                           "country": "Sweden", "extent": [16.25, 56.71, 16.42, 56.62]},
        });
        let place = photon_place("Kalmar", &feature).unwrap().place;
        assert_eq!((place.lat, place.lon), (56.6634, 16.3567));
        assert_eq!(place.bounds, Some([16.25, 56.62, 16.42, 56.71]));
        assert_eq!(place.kind.as_deref(), Some("city"));
        assert_eq!(
            place.osm.as_deref(),
            Some("https://www.openstreetmap.org/relation/935485")
        );
    }

    #[test]
    fn an_article_tag_names_its_language_and_title() {
        assert_eq!(
            article_tag("sv:Kalmar slott"),
            Some(("sv".into(), "Kalmar slott".into()))
        );
        assert_eq!(article_tag("Kalmar"), None);
        assert_eq!(article_tag("sv:"), None);
        assert_eq!(article_tag("../x:Kalmar"), None);
    }

    #[test]
    fn a_card_keeps_whole_sentences_within_its_room() {
        assert_eq!(
            first_lines("Kalmar is a city.  It has a castle. ").as_deref(),
            Some("Kalmar is a city. It has a castle.")
        );
        let long = format!("{}. Then more.", "word ".repeat(80));
        let cut = first_lines(&long).unwrap();
        assert!(
            cut.ends_with('…') && cut.chars().count() <= SUMMARY_CHARS,
            "{cut}"
        );
        let two = format!("{}. {}.", "a".repeat(200), "b".repeat(200));
        assert_eq!(first_lines(&two).unwrap(), format!("{}.", "a".repeat(200)));
        assert_eq!(first_lines("  "), None);
    }

    #[test]
    fn the_model_is_told_what_was_found_and_what_wasn_t() {
        let place = MapPlace {
            asked: "Kalmar".into(),
            name: "Kalmar".into(),
            kind: Some("city".into()),
            within: Some("Kalmar County, Sweden".into()),
            lat: 56.663_444_7,
            lon: 16.356_678_9,
            bounds: None,
            osm: None,
            wikipedia: None,
            summary: Some("Kalmar is a city.".into()),
            picture: None,
        };
        let step = MapStep {
            asked: vec!["Kalmar".into(), "Nyckelhamn".into()],
            state: State::Ok,
            err: None,
            places: vec![place],
            missing: vec!["Nyckelhamn".into()],
            zoom: None,
        };
        assert_eq!(
            map_answer(&step, 2, None),
            "Shown on a map in the reply, with a card for each place:\n\
             1. Kalmar (city in Kalmar County, Sweden), at 56.6634, 16.3567. Wikipedia: Kalmar \
             is a city.\n\n\
             Not found: Nyckelhamn. Don't guess where: say so, or try another name.\n\n\
             2 more left out: a map shows at most 10 places.\n\n\
             The user sees the map above your reply: don't draw another, or list the \
             coordinates unless asked."
        );
        assert_eq!(maps_left(0), "No maps left in this answer.");
        assert_eq!(maps_left(2), "2 of 3 maps left in this answer.");
    }
}
