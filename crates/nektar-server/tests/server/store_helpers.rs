//! What the page keeps in Nektar, saved and read back in one line: files, documents, skills,
//! chats and their messages.

use super::*;

/// Uploads `bytes` as a file a skill can carry; answers its hash.
pub(super) async fn upload_file(nektar: &Nektar, mime: &str, bytes: &[u8]) -> String {
    let headers = [PAGE[0], ("Content-Type", mime)];
    let stored = call_raw(nektar, "POST", "/store/files", Some(bytes), &headers).await;
    stored.json()["hash"].as_str().unwrap().to_owned()
}

/// A conversation's messages, every branch's, as the store has them.
pub(super) async fn all_messages(nektar: &Nektar, conversation: &str) -> Vec<Value> {
    let detail = call(
        nektar,
        "GET",
        &format!("/store/conversations/{conversation}"),
        None,
        &PAGE,
    )
    .await
    .json();
    detail["messages"].as_array().cloned().unwrap_or_default()
}

/// Waits until the conversation has `count` messages, the last finished, and its turn makes room
/// for another; answers them.
pub(super) async fn messages_when(nektar: &Nektar, conversation: &str, count: usize) -> Vec<Value> {
    let what = format!("{conversation} has {count} messages, all written");
    let messages = eventually(what, async || {
        let messages = all_messages(nektar, conversation).await;
        let done = messages.len() == count
            && messages
                .iter()
                .all(|m| m["role"] == "user" || m["finish"] != "running");
        if done {
            Ok(messages)
        } else {
            Err(format!("{:#}", json!(messages)))
        }
    })
    .await;
    once_no_turn(nektar, |turn| turn["conversation"] == conversation).await;
    messages
}

/// Has a training's note wait to go in `conversation`, about its reply `reply`, with no answer.
pub(super) fn training_note_waits(db: &rusqlite::Connection, conversation: &str, reply: &str) {
    let ask = "INSERT INTO training_asks (id, conversation, message, step, settings, created)
               VALUES ('ask', ?1, ?2, 0, '{}', 1)";
    db.execute(ask, [conversation, reply]).unwrap();
    let note = json!({"text": "A note", "look": false, "shown": {"what": "done"}});
    let waits =
        "INSERT INTO training_notes (key, ask, note, created) VALUES ('note', 'ask', ?1, 1)";
    db.execute(waits, [note.to_string()]).unwrap();
}

/// The status of a PUT from the page.
pub(super) async fn put_status(nektar: &Nektar, path: &str, body: Value) -> u16 {
    call(nektar, "PUT", path, Some(body), &PAGE).await.status
}

/// Saves a document through the page's route: the document as saved.
pub(super) async fn save_document(nektar: &Nektar, id: &str, document: Value) -> Value {
    let path = format!("/store/documents/{id}");
    let saved = call(nektar, "PUT", &path, Some(document), &PAGE).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    saved.json()
}

/// Saves a skill through the page's route.
pub(super) async fn save_skill(nektar: &Nektar, id: &str, skill: Value) {
    let path = format!("/store/skills/{id}");
    let saved = call(nektar, "PUT", &path, Some(skill), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());
}

/// The ids of the chats a list from the page holds: the chat list's, or the bin's.
pub(super) async fn listed_ids(nektar: &Nektar, path: &str) -> Vec<String> {
    let listed = call(nektar, "GET", path, None, &PAGE).await;
    assert_eq!(listed.status, 200, "{}", listed.text());
    listed
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect()
}

pub(super) async fn status_of(nektar: &Nektar, method: &str, path: &str) -> u16 {
    call(nektar, method, path, None, &PAGE).await.status
}
