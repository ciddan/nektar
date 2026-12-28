//! The request to the model as a turn holds it, from its first round to its last: the messages it
//! sends of the branch, and after them the turn's own, which are the calls of each round, their
//! results, the pictures shown and what the user wrote meanwhile. The two are kept apart, so a
//! place among the turn's own stays right when the branch's are summarized, and nothing outside
//! counts from where one ends.
//!
//! It becomes JSON when it is sent ([`Sent::written`]). What the last result is told in the last
//! round (last_round.rs) is only put there then, so it needn't be taken back.

use serde_json::{Value, json};

use super::last_round;
use super::request::join_neighbours;
use super::room::{guess_sent, guess_sent_messages, guess_tools};

/// A turn's request.
pub(super) struct Sent {
    /// its fields in the order they are sent, with `messages` at its place among them, empty
    fields: Value,
    /// the system message and the branch's messages
    earlier: Vec<Value>,
    /// the turn's own
    own: Vec<Value>,
    /// the round it is sent for is the last, for answering
    is_last: bool,
}

impl Sent {
    /// The request with `fields`, whose `messages` are filled in when it is sent.
    pub(super) fn new(mut fields: Value, earlier: Vec<Value>, own: Vec<Value>) -> Self {
        fields["messages"] = json!([]);
        Sent {
            fields,
            earlier,
            own,
            is_last: false,
        }
    }

    /// Whether it has nothing of the turn's own yet: only what it sends of the branch.
    pub(super) fn is_fresh(&self) -> bool {
        self.own.is_empty()
    }

    /// The turn's own messages, without what the last result is told in the last round.
    pub(super) fn own(&self) -> &[Value] {
        &self.own
    }

    pub(super) fn own_mut(&mut self) -> &mut [Value] {
        &mut self.own
    }

    /// The turn's newest result of a tool call.
    pub(super) fn last_tool_result_mut(&mut self) -> Option<&mut Value> {
        let at = self.last_tool_result()?;
        self.own.get_mut(at)
    }

    fn last_tool_result(&self) -> Option<usize> {
        self.own.iter().rposition(|m| m["role"] == "tool")
    }

    /// Adds a message to the turn's own; answers where it is among them.
    pub(super) fn push(&mut self, message: Value) -> usize {
        self.own.push(message);
        self.own.len() - 1
    }

    /// Adds a message from the user, to the last message when that is one too: chat templates
    /// expect the roles to take turns. In a request that is still fresh that is the question.
    pub(super) fn say(&mut self, message: Value) {
        let is_user = |m: &Value| m["role"] == "user";
        let last_is_question = self.own.is_empty() && self.earlier.last().is_some_and(is_user);
        let messages = if last_is_question {
            &mut self.earlier
        } else {
            &mut self.own
        };
        let last = messages.pop_if(|last| is_user(last));
        messages.extend(join_neighbours(last.into_iter().chain([message]).collect()));
    }

    /// Sends `earlier` in place of what it sent of the branch, the turn's own after it.
    pub(super) fn set_earlier(&mut self, earlier: Vec<Value>) {
        self.earlier = earlier;
    }

    /// Goes on with `own` in place of the turn's own.
    pub(super) fn set_own(&mut self, own: Vec<Value>) {
        self.own = own;
    }

    pub(super) fn model(&self) -> &str {
        self.fields["model"].as_str().unwrap_or_default()
    }

    /// Sets a field: one it has keeps its place among them.
    pub(super) fn set(&mut self, field: &str, value: Value) {
        self.fields[field] = value;
    }

    /// Readies it for a round: in the `last` the model is told to answer. A message that steers the
    /// reply gives it more rounds, and then it isn't told any more.
    pub(super) fn set_last(&mut self, last: bool) {
        if self.fields.get("tools").is_none() {
            return;
        }
        self.set("tool_choice", json!(if last { "none" } else { "auto" }));
        self.is_last = last;
    }

    /// The result that is told to be the last, and where it is, when the round is.
    fn told(&self) -> Option<(usize, Value)> {
        let at = self.last_tool_result().filter(|_| self.is_last)?;
        Some((at, last_round::told(&self.own[at])))
    }

    /// A guess at the tokens it takes.
    pub(super) fn guess(&self) -> u64 {
        let own: u64 = match self.told() {
            Some((at, told)) => {
                let (before, after) = (&self.own[..at], &self.own[at + 1..]);
                guess_sent_messages(before) + guess_sent(&told) + guess_sent_messages(after)
            }
            None => guess_sent_messages(&self.own),
        };
        self.guess_earlier() + own + guess_tools(&self.fields)
    }

    /// A guess at the tokens that what it sends of the branch takes.
    pub(super) fn guess_earlier(&self) -> u64 {
        guess_sent_messages(&self.earlier)
    }

    /// Where the turn's own begin among the messages of the request as it is written.
    pub(super) fn start(&self) -> usize {
        self.earlier.len()
    }

    /// The request as it is sent.
    pub(super) fn written(&self) -> Value {
        let mut messages = [self.earlier.as_slice(), &self.own].concat();
        if let Some((at, told)) = self.told() {
            messages[self.earlier.len() + at] = told;
        }
        let mut body = self.fields.clone();
        body["messages"] = Value::Array(messages);
        body
    }
}

#[cfg(test)]
impl Sent {
    /// The request `body`, whose own messages begin at `start`.
    pub(super) fn of(body: &Value, start: usize) -> Self {
        let messages = body["messages"].as_array().unwrap();
        let (earlier, own) = messages.split_at(start);
        Sent::new(body.clone(), earlier.to_vec(), own.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::super::room::{Measure, guess_request, shorten_latest};
    use super::*;

    fn body() -> Value {
        json!({"model": "m", "messages": [
            {"role": "tool", "content": "an earlier answer's"},
            {"role": "user", "content": "Find it."},
            {"role": "tool", "content": "first"},
            {"role": "tool", "content": "second"},
            {"role": "user", "content": "The pictures you made."},
        ], "stream": true, "tools": [{}], "tool_choice": "auto"})
    }

    #[test]
    fn it_is_written_as_it_was_given_its_fields_in_their_order() {
        let sent = Sent::of(&body(), 2);
        assert_eq!(sent.written().to_string(), body().to_string());
        assert_eq!(sent.own().len(), 3);
        assert_eq!((sent.start(), sent.model()), (2, "m"));
        assert_eq!(sent.guess(), guess_request(&body()));
    }

    #[test]
    fn the_last_result_says_to_answer_until_the_reply_has_more_rounds() {
        let mut sent = Sent::of(&body(), 2);
        sent.set_last(true);
        // once, however often the round is readied
        sent.set_last(true);
        let last = sent.written();
        assert_eq!(last["tool_choice"], "none");
        let told = last["messages"][3]["content"].as_str().unwrap();
        assert!(told.starts_with("second\n\nThat was the last tool call"));
        assert_eq!(last["messages"][2]["content"], "first");
        // it is measured with it
        assert_eq!(sent.guess(), guess_request(&last));
        assert!(sent.guess() > guess_request(&body()));
        // and the result itself never had it
        assert_eq!(sent.own()[1]["content"], "second");
        sent.set_last(false);
        assert_eq!(sent.written().to_string(), body().to_string());
    }

    #[test]
    fn a_result_shortened_after_it_was_told_says_so_whole_and_once() {
        let call = json!({"role": "assistant", "content": "", "tool_calls": [{}]});
        let result = json!({"role": "tool", "name": "run", "content": "x".repeat(9000)});
        let mut sent = Sent::of(&json!({"tools": [], "messages": [call, result]}), 0);
        sent.set_last(true);
        assert_eq!(shorten_latest(&mut sent, (400, 100), Measure::new()), 1);
        let written = sent.written();
        let told = written["messages"][1]["content"].as_str().unwrap();
        assert!(told.len() < 1000, "{told}");
        assert_eq!(told.matches("That was the last tool call").count(), 1);
        assert!(told.ends_with("the user can ask you to go on."), "{told}");
        sent.set_last(false);
        assert!(!sent.written().to_string().contains("That was the last"));
    }

    #[test]
    fn only_the_turn_s_own_results_are_told() {
        let mut sent = Sent::of(&body(), 4);
        sent.set_last(true);
        assert_eq!(sent.written()["tool_choice"], "none");
        assert_eq!(sent.written()["messages"], body()["messages"]);
        // a request without tools has nothing to choose
        let plain = json!({"messages": [{"role": "tool", "content": "one"}]});
        let mut sent = Sent::of(&plain, 0);
        sent.set_last(true);
        assert_eq!(sent.written(), plain);
    }

    #[test]
    fn what_the_user_says_joins_the_question_only_while_there_is_nothing_after_it() {
        let said = |text: &str| json!({"role": "user", "content": text});
        let question = json!({"model": "m", "messages": [said("Find it.")]});
        let mut sent = Sent::of(&question, 1);
        sent.say(said("Now."));
        assert!(sent.is_fresh());
        assert_eq!(
            sent.written()["messages"],
            json!([said("Find it.\n\nNow.")])
        );
        sent.push(json!({"role": "tool", "content": "one"}));
        sent.say(said("Also this."));
        sent.say(said("And that."));
        assert_eq!(sent.own().len(), 2);
        assert_eq!(sent.own()[1], said("Also this.\n\nAnd that."));
    }

    #[test]
    fn a_summary_of_the_branch_leaves_the_turn_s_own_as_they_are() {
        let mut sent = Sent::of(&body(), 2);
        let own = sent.own().to_vec();
        sent.set_earlier(vec![
            json!({"role": "user", "content": "In short: find it."}),
        ]);
        assert_eq!(sent.own(), own);
        assert_eq!(sent.start(), 1);
        let messages = &sent.written()["messages"];
        assert_eq!(messages.as_array().unwrap().len(), 4);
        assert_eq!(messages[1], own[0]);
    }
}
