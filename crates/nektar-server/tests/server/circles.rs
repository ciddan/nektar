//! A model that goes round in circles: told so once, then stopped.

use super::*;

const CIRCLED: &str = "Wait, I'll call the tool for the first one.";
/// The start of what Nektar tells a model that went in circles.
const TOLD_OF_CIRCLES: &str = "(From Nektar, not the user: you wrote the same thing";

#[tokio::test]
async fn a_model_that_thinks_in_circles_once_is_told_so_and_goes_on() {
    let nektar = nektar().await;
    nektar.flm.circle_times(1);
    let settings = json!({"model": "qwen3:0.6b"});
    let (events, reply) = asked_to_circle(&nektar, "Think in circles", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply.get("error"), None);
    // what it thought in the loop is gone, here and on the pages
    assert_eq!(reply["reasoning"], "Let me think.");
    assert_eq!(reply["content"], "Hello there!");
    let shown = ("Hello there!".to_owned(), "Let me think.".to_owned());
    assert_eq!(as_followed(&events), shown);
    // left before it was done, and told with the question
    assert_eq!(nektar.flm.disconnects(), 1);
    let sent = nektar.flm.requests();
    let messages = sent[1]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    let told = messages[0]["content"].as_str().unwrap();
    let start = format!("Think in circles\n\n{TOLD_OF_CIRCLES}");
    assert!(told.starts_with(&start), "{told}");
    // in the request, not the chat
    let asked = saved_message(&nektar, "chat", "q1").await;
    assert_eq!(asked["content"], "Think in circles");
}

#[tokio::test]
async fn a_model_that_writes_in_circles_goes_on_from_the_first_time_it_said_it() {
    let nektar = nektar().await;
    nektar.flm.circle_times(1);
    let settings = json!({"model": "qwen3:0.6b"});
    let (events, reply) = asked_to_circle(&nektar, "Go in circles aloud", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    let text = format!("{CIRCLED}\n\nHello there!");
    assert_eq!(reply["content"], text);
    // its thinking wasn't the loop, and stays
    let thought = "Let me think.\n\nLet me think.";
    assert_eq!(reply["reasoning"], thought);
    assert_eq!(as_followed(&events), (text, thought.to_owned()));
    let sent = nektar.flm.requests();
    let messages = sent[1]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(
        messages[1],
        json!({"role": "assistant", "content": CIRCLED})
    );
    assert_eq!(messages[2]["role"], "user");
    let told = messages[2]["content"].as_str().unwrap();
    assert!(told.starts_with(TOLD_OF_CIRCLES), "{told}");
}

#[tokio::test]
async fn a_model_in_circles_after_a_tool_call_keeps_what_the_tools_found() {
    let nektar = nektar().await;
    nektar.flm.circle_times(1);
    nektar.flm.call_tool("search", json!({"query": "bees"}));
    let settings = json!({"model": "qwen3:0.6b", "web": true});
    let (_, reply) = asked_to_circle(&nektar, "Think in circles", settings).await;
    assert_eq!(reply["finish"], "stop", "{reply}");
    assert_eq!(reply["content"], "Hello there!");
    assert_eq!(steps_of(&reply, "search").len(), 1);
    let sent = nektar.flm.requests();
    let messages = sent[2]["messages"].as_array().unwrap();
    let [.., result, told] = messages.as_slice() else {
        panic!("a result and what it was told");
    };
    assert_eq!(result["role"], "tool");
    assert_eq!(told["role"], "user");
    let told = told["content"].as_str().unwrap();
    assert!(told.starts_with(TOLD_OF_CIRCLES), "{told}");
}

#[tokio::test]
async fn a_reply_that_goes_round_in_circles_twice_is_stopped() {
    let nektar = nektar().await;
    let settings = json!({"model": "qwen3:0.6b"});
    let (_, reply) = asked_to_circle(&nektar, "Think in circles", settings).await;
    assert_eq!(reply["finish"], "error");
    assert_eq!(
        reply["error"],
        format!(
            "Error: the model went round in circles, writing \"{CIRCLED}\" 6 times in a row, so \
             Nektar stopped it"
        )
    );
    // the second time's thinking stays, and the model was left before it was done, both times
    let reasoning = reply["reasoning"].as_str().unwrap();
    assert!(reasoning.starts_with("Let me think."));
    assert_eq!(reasoning.matches(CIRCLED).count(), 6);
    assert_eq!(reply["content"], "");
    assert_eq!(nektar.flm.requests().len(), 2);
    assert_eq!(nektar.flm.disconnects(), 2);
}
