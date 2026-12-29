//! A model that keeps calling a tool past its limit is told to answer, whichever tool it is: each
//! tool with a limit of its own says when a call was past it, or the model goes on for as many
//! rounds as all its tools give the answer.

use super::odd_arguments::{MODEL, Tried, served, set, tried};
use super::*;

/// How many rounds in a row may do nothing before the model is told to answer.
const IDLE_ROUNDS: usize = 3;

/// The tools with a limit in Settings, by the server each needs, with part of what a call past it
/// is told.
const SPENT: [(&str, &[(&str, &str)]); 2] = [
    (
        "clone_repo",
        &[
            ("run", "Run limit reached"),
            ("clone_repo", "Clone limit reached"),
            ("download_file", "Download limit reached"),
            ("view_image", "1 picture"),
            ("generate_image", "At most 1 workflow run"),
            ("search", "Search limit reached"),
            ("show_map", "Map limit reached"),
            ("find_documents", "At most 1 searches and reads"),
            ("read_document", "At most 1 searches and reads"),
            ("propose_document", "at most 1 proposals"),
        ],
    ),
    (
        "install_packages",
        &[("install_packages", "Install limit reached")],
    ),
];

#[tokio::test]
async fn an_answer_that_keeps_calling_a_tool_past_its_limit_is_told_to_answer() {
    for (server, tools) in SPENT {
        let dir = tempfile::tempdir().unwrap();
        let served = served(dir.path(), server).await;
        let nektar = &served.nektar;
        let limits = [
            "codeRuns",
            "clones",
            "installs",
            "downloads",
            "codeViews",
            "imageRuns",
            "webRounds",
            "maps",
            "documentReads",
            "documentProposals",
        ];
        set(
            nektar,
            limits.map(|limit| (limit, json!(1))).into_iter().collect(),
        )
        .await;
        for (tool, refused) in tools {
            let Tried { before, good, .. } = tried(tool, &served);
            for (name, args) in before {
                nektar.flm.call_tool(name, args);
            }
            for _ in 0..12 {
                nektar.flm.call_tool(tool, good.clone());
            }
            let mut asked = question(&format!("{tool}-q"), None, "Go.");
            asked["files"] = served.files.clone();
            let settings = json!({"model": MODEL, "web": true});
            let started = turn_request(tool, asked, tool, settings);
            let reply = ended_reply(&whole_turn(nektar, started).await);
            assert_eq!(reply["finish"], "stop", "{tool}: {reply}");
            nektar.flm.forget_calls();

            let told = tool_answers(nektar);
            let first = told.iter().position(|told| told.contains(refused));
            let first = first.unwrap_or_else(|| panic!("{tool} is never refused: {told:?}"));
            assert_eq!(told.len(), first + IDLE_ROUNDS, "{tool}: {told:?}");
            for told in &told[first..] {
                assert!(told.contains(refused), "{tool}: {told}");
            }
            assert!(
                told.last().unwrap().ends_with(LAST_CALL),
                "{tool}: {told:?}"
            );
        }
    }
}
