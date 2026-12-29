//! The map tool: places looked up, and kept with their cards on the reply.

use super::*;

#[tokio::test]
async fn show_map_looks_places_up_and_keeps_them_with_their_cards_on_the_reply() {
    let (address, asked, _places) = fake_places().await;
    let site = format!("http://places.test:{}", address.port());
    let nektar = nektar_with(Options {
        web_resolve: vec![("places.test".to_owned(), address)],
        map_services: Some(nektar_server::MapServices {
            nominatim: format!("{site}/nominatim"),
            photon: format!("{site}/photon"),
            wikipedia: format!("{site}/wiki/{{lang}}"),
            nominatim_every: Duration::ZERO,
        }),
        ..Options::default()
    })
    .await;
    let places = json!(["Kalmar", "Kalmar slott", "Öland", "Kalmar Nyckelhamn"]);
    nektar
        .flm
        .call_tool("show_map", json!({"places": places, "language": "en"}));
    nektar
        .flm
        .call_tool("show_map", json!({"places": ["Kalmar Nyckelhamn"]}));
    nektar.flm.call_tool(
        "show_map",
        json!({"places": [{"lat": 56.66, "lon": 16.36, "label": "Here"}], "zoom": 30}),
    );
    nektar
        .flm
        .call_tool("show_map", json!({"places": ["Kalmar"]}));
    let reply = asked_with_web(&nektar, "q1", None, "r1").await;
    assert_eq!(reply["finish"], "stop", "{reply}");

    // the map: the places found, each with its card, and the one that wasn't
    let steps = reply["steps"].as_array().unwrap();
    let map = &steps[0];
    assert_eq!(
        (&map["kind"], &map["state"]),
        (&json!("map"), &json!("ok")),
        "{map}"
    );
    assert_eq!(map["asked"], places);
    assert_eq!(map["missing"], json!(["Kalmar Nyckelhamn"]));
    let kalmar = &map["places"][0];
    assert_eq!(kalmar["name"], "Kalmar");
    assert_eq!(kalmar["kind"], "city");
    assert_eq!(kalmar["in"], "Kalmar County, Sweden");
    assert_eq!(kalmar["bounds"], json!([16.25, 56.62, 16.42, 56.71]));
    assert_eq!(
        kalmar["osm"],
        "https://www.openstreetmap.org/relation/935485"
    );
    // in English, though OpenStreetMap tags the Swedish article
    assert_eq!(kalmar["wikipedia"], "https://en.wikipedia.org/wiki/Kalmar");
    assert_eq!(
        kalmar["summary"],
        "Kalmar is a city in the southeast of Sweden. It has a castle."
    );
    // its picture, kept in the store
    let picture = kalmar["picture"].as_str().unwrap();
    let kept = call(
        &nektar,
        "GET",
        &format!("/store/attachments/{picture}"),
        None,
        &PAGE,
    )
    .await;
    assert_eq!(kept.status, 200);
    // no article in English: the Swedish one, without a picture
    let castle = &map["places"][1];
    assert_eq!(castle["kind"], "castle");
    assert_eq!(castle["summary"], "Kalmar slott är ett slott i Kalmar.");
    assert_eq!(castle.get("picture"), None);
    // Nominatim failed for Öland: Photon found it
    assert_eq!(map["places"][2]["kind"], "island");
    assert_eq!(map["places"][2]["lat"], 56.75);

    // none found: no map; a point given: no lookup; then no maps left
    assert_eq!(steps[1]["state"], "err");
    assert_eq!(steps[1]["err"], "not found");
    assert_eq!(steps[2]["state"], "ok");
    assert_eq!(steps[2]["places"][0]["name"], "Here");
    assert_eq!(steps[2]["zoom"], 18.0);
    assert_eq!(steps.len(), 3);

    // the geocoders were asked honestly, Photon only when Nominatim failed
    let asked = asked.lock().unwrap().clone();
    let queries: Vec<&str> = asked.iter().map(|(_, q)| q.as_str()).collect();
    assert_eq!(
        queries,
        [
            "Kalmar",
            "Kalmar slott",
            "Öland",
            "photon Öland",
            "Kalmar Nyckelhamn",
            "Kalmar Nyckelhamn"
        ]
    );
    assert!(
        asked.iter().all(|(agent, _)| agent.starts_with("Nektar/")),
        "{asked:?}"
    );

    // the model told what was found, so its text agrees with the map
    let told = tool_answers(&nektar);
    assert!(
        told[0].starts_with(
            "Shown on a map in the reply, with a card for each place:\n1. Kalmar (city in \
             Kalmar County, Sweden), at 56.6634, 16.3567. Wikipedia: Kalmar is a city in the \
             southeast of Sweden. It has a castle.\n2. Kalmar slott (castle in Kalmar County, \
             Sweden), at 56.6589, 16.3540."
        ),
        "{}",
        told[0]
    );
    assert!(
        told[0].contains("\n\nNot found: Kalmar Nyckelhamn."),
        "{}",
        told[0]
    );
    assert!(
        told[0].ends_with("2 of 3 maps left in this answer."),
        "{}",
        told[0]
    );
    assert!(
        told[1].starts_with("Error: not found. No map is shown."),
        "{}",
        told[1]
    );
    assert_eq!(
        told[3],
        "Map limit reached for this answer: answer with the maps shown."
    );

    // a later answer is told of the map, and the reply keeps its picture
    asked_with_web(&nektar, "q2", Some("r1"), "r2").await;
    let sent = last_with_tools(&nektar);
    let again: Vec<&str> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool" && m["name"] == "show_map")
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(
        again[0],
        "Showed a map then of:\n- Kalmar (city in Kalmar County, Sweden), at 56.6634, 16.3567\n\
         - Kalmar slott (castle in Kalmar County, Sweden), at 56.6589, 16.3540\n\
         - Öland (island in Kalmar County, Sweden), at 56.7500, 16.6500\n\
         Not found: Kalmar Nyckelhamn."
    );
    assert_eq!(again[1], "Error: not found. No map was shown.");
}
