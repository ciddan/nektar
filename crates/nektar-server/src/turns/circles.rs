//! A model going round in circles: thinking or writing the same lines over and over, which it
//! would do until its tokens run out. Nektar stops it there. The first time in a turn, what
//! went round is taken back and the model is told so, as a turn that has worked for minutes
//! shouldn't be lost to it; the second time ends the turn.

use serde_json::{Value, json};

use super::request::join_neighbours;

/// How many times in a row the same lines come in a model's thinking before Nektar stops it as
/// a loop.
const LOOP_REPEATS: usize = 6;
/// The same in what it writes for the user, where lines may well repeat: a page's rows not filled
/// in yet, a table of zeros.
const TEXT_REPEATS: usize = 20;
/// The fewest characters lines must have to count as a loop: short ones, as a table's rule or a
/// list's dash, may well repeat.
const LOOP_CHARS: usize = 24;
/// The most lines that repeat together as one loop. A model checking its answer over and over
/// goes through all of it each time.
const LOOP_LINES: usize = 16;
/// How far the same few words may go on within one line of a model's thinking, in bytes. A model
/// stuck on "unk, unk, unk" never ends the line.
const LOOP_RUN: usize = 2000;
/// The same in what it writes for the user: a drawing's rule, data with nothing in it.
const TEXT_RUN: usize = 8000;
/// The most bytes of the words that repeat within a line.
const RUN_WORDS: usize = 64;
/// How many times lines come before they are a loop when the user wrote them: "write this line a
/// hundred times" is no loop, though a model may not know when to end it either.
const ASKED_REPEATS: usize = 500;

/// What the model is told after its first loop. It isn't said in the chat.
const TOLD: &str = "(From Nektar, not the user: you wrote the same thing several times in a row, \
    so that was removed. Don't repeat it. Go on with the next step, or answer now.)";

/// Lines a model says over and over.
#[derive(Debug, PartialEq)]
pub(super) struct Circles {
    block: Vec<String>,
    /// where in the text their first time ends
    pub(super) first: usize,
    /// how many times in a row they came
    times: usize,
    /// they are in the round's text, not in its thinking
    pub(super) in_text: bool,
}

impl Circles {
    /// Why the reply ends there.
    pub(super) fn why(&self) -> String {
        let lines = self.block.join(" ");
        let mut quoted: String = lines.chars().take(120).collect();
        if quoted.len() < lines.len() {
            quoted.push('…');
        }
        format!(
            "the model went round in circles, writing \"{quoted}\" {} times in a row, \
             so Nektar stopped it",
            self.times
        )
    }

    /// Whether the user may have asked for them, in the request `body`: each line is in a message
    /// of theirs, but for the marks around it, and they haven't come [`ASKED_REPEATS`] times.
    pub(super) fn asked_for(&self, body: &Value) -> bool {
        let messages = body["messages"].as_array().into_iter().flatten();
        let said: Vec<&str> = messages
            .filter(|m| m["role"] == "user")
            .flat_map(|m| {
                let parts = m["content"].as_array().into_iter().flatten();
                let texts = parts.filter_map(|part| part["text"].as_str());
                m["content"].as_str().into_iter().chain(texts)
            })
            .collect();
        self.times < ASKED_REPEATS
            && self.block.iter().all(|line| {
                let words = line.trim_matches(|c: char| !c.is_alphanumeric());
                said.iter().any(|text| text.contains(words))
            })
    }
}

/// What the end of `text` repeats, just after `piece` came: its lines, or words within the last.
pub(super) fn seen(text: &str, piece: &str, in_text: bool) -> Option<Circles> {
    let lines = piece.contains('\n').then(|| looping(text, in_text));
    lines.flatten().or_else(|| within_a_line(text, in_text))
}

/// The words the last line of `text` ends in, over and over for [`LOOP_RUN`] bytes or more, or
/// [`TEXT_RUN`] `in_text`.
fn within_a_line(text: &str, in_text: bool) -> Option<Circles> {
    let enough = if in_text { TEXT_RUN } else { LOOP_RUN };
    let bytes = text.as_bytes();
    let tail = &bytes[bytes.len().checked_sub(enough)?..];
    let size = (1..=RUN_WORDS).find(|size| tail[*size..] == tail[..enough - size])?;
    if tail[..size].contains(&b'\n') {
        return None;
    }
    let mut start = bytes.len() - enough;
    while start > 0 && bytes[start - 1] == bytes[start - 1 + size] {
        start -= 1;
    }
    while !text.is_char_boundary(start) {
        start += 1;
    }
    // what follows a whole time begins as the first did, so it is a character's start too
    let first = start + size;
    Some(Circles {
        block: vec![text[start..first].trim().to_owned()],
        first,
        times: (bytes.len() - start) / size,
        in_text,
    })
}

/// The lines the end of `text` repeats: a block of one to [`LOOP_LINES`] lines, the same
/// [`LOOP_REPEATS`] times or more in a row, or [`TEXT_REPEATS`] `in_text`. Blank lines don't count; the last line counts once
/// it ends.
fn looping(text: &str, in_text: bool) -> Option<Circles> {
    let enough = if in_text { TEXT_REPEATS } else { LOOP_REPEATS };
    let ended = text.ends_with('\n');
    let mut lines: Vec<&str> = text
        .rsplit('\n')
        .skip(usize::from(!ended))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(LOOP_LINES * enough)
        .collect();
    lines.reverse();
    let (size, block) = (1..=LOOP_LINES).find_map(|size| {
        let block = lines.get(lines.len().checked_sub(size)?..)?;
        let chars: usize = block.iter().map(|line| line.chars().count()).sum();
        let repeats = lines
            .rchunks_exact(size)
            .take_while(|chunk| chunk == &block)
            .count();
        (chars >= LOOP_CHARS && repeats >= enough).then_some((size, block))
    })?;
    let (first, times) = the_first(text, size);
    Some(Circles {
        block: block.iter().map(|&line| line.to_owned()).collect(),
        first,
        times,
        in_text,
    })
}

/// Where the first of the blocks of `size` lines ends that `text` repeats at its end, and how
/// many of them there are.
fn the_first(text: &str, size: usize) -> (usize, usize) {
    let mut at = 0;
    let lines: Vec<(&str, usize)> = text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .map(|line| {
            at += line.len();
            (line.trim(), at)
        })
        .filter(|(line, _)| !line.is_empty())
        .collect();
    let mut start = lines.len() - size;
    while start > 0 && lines[start - 1].0 == lines[start - 1 + size].0 {
        start -= 1;
    }
    (lines[start + size - 1].1, (lines.len() - start) / size)
}

/// Tells the model of its loop, in the request: after the round's results or what it said, or
/// in the user's message when that comes last, as chat templates expect the roles to take turns.
pub(super) fn tell(body: &mut Value) {
    let Some(messages) = body["messages"].as_array_mut() else {
        return;
    };
    let told = json!({"role": "user", "content": TOLD});
    let last = messages.pop_if(|last| last["role"] == "user");
    messages.extend(join_neighbours(last.into_iter().chain([told]).collect()));
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{LOOP_RUN, TEXT_RUN, TOLD, looping, seen, tell};

    fn said(text: &str) -> Option<String> {
        looping(text, false).map(|circles| circles.block.join(" "))
    }

    #[test]
    fn a_line_said_six_times_in_a_row_is_a_loop() {
        let line = "Wait, I'll call generate_image for the first one.";
        let five = format!("Let me think.\n\n{}", format!("{line}\n\n").repeat(5));
        assert_eq!(said(&five), None);
        let six = format!("{five}{line}\n");
        assert_eq!(said(&six).as_deref(), Some(line));
        // the line being written doesn't count until it ends
        assert_eq!(said(&format!("{five}{line}")), None);
    }

    #[test]
    fn a_few_lines_said_over_and_over_are_a_loop() {
        let lines = "Actually, I'll do all four.\nWait, I'll call it for the first one.\n";
        assert_eq!(
            said(&lines.repeat(6)).as_deref(),
            Some("Actually, I'll do all four. Wait, I'll call it for the first one.")
        );
        assert_eq!(said(&lines.repeat(5)), None);
    }

    #[test]
    fn short_lines_that_repeat_are_no_loop() {
        // a table's rows, a list of dashes: short, and often the same
        assert_eq!(said(&"| --- | --- |\n".repeat(10)), None);
        assert_eq!(said(&"-\n".repeat(30)), None);
        // nor lines that only look alike
        let steps: String = (1..=10)
            .map(|i| format!("Step {i}: call the tool once more.\n"))
            .collect();
        assert_eq!(said(&steps), None);
    }

    #[test]
    fn the_same_words_on_and_on_within_a_line_are_a_loop() {
        let stuck = |times: usize| format!("The animal is unknown: {}", "unk, ".repeat(times));
        let text = stuck(LOOP_RUN / 5 + 1);
        let circles = seen(&text, "unk, ", false).unwrap();
        assert_eq!(circles.block, ["unk,"]);
        assert_eq!(&text[..circles.first], stuck(1).trim_end());
        assert!(seen(&stuck(LOOP_RUN / 5 - 1), "unk, ", false).is_none());
        // what is written for the user may go on for longer
        assert!(seen(&text, "unk, ", true).is_none());
        assert!(seen(&stuck(TEXT_RUN / 5 + 1), "unk, ", true).is_some());
        // whole characters, whatever their bytes
        let text = format!("så: {}", "å–".repeat(LOOP_RUN));
        assert_eq!(seen(&text, "–", false).unwrap().block, ["å–"]);
        // blank or short lines that repeat aren't one line
        assert!(seen(&"-\n".repeat(LOOP_RUN), "\n", false).is_none());
    }

    #[test]
    fn a_loop_is_cut_to_the_first_time_its_lines_were_said() {
        let kept = "First, the wheel is older than the mill.\n\nThe river feeds the mill.\n";
        let again = "\nThe river feeds the mill.\n";
        let text = format!("{kept}{}", again.repeat(5));
        assert_eq!(&text[..looping(&text, false).unwrap().first], kept);
        // however late it is seen
        let text = format!("{kept}{}", again.repeat(40));
        assert_eq!(&text[..looping(&text, true).unwrap().first], kept);
        // several lines, blank ones between them and none before
        let lines = "The río turns the wheel.\n\nThe wheel turns the stone.\n";
        let text = lines.repeat(6);
        assert_eq!(&text[..looping(&text, false).unwrap().first], lines);
    }

    #[test]
    fn a_whole_answer_checked_over_and_over_is_a_loop() {
        let checks: String = ["goat", "swan", "otter", "badger", "pelican"]
            .iter()
            .map(|animal| format!("*   It was the {animal}.\n"))
            .collect();
        let block = format!("{checks}*   Yes.\n\n*   Final answer:\n*   Wait, I'll check.\n");
        assert!(said(&block.repeat(5)).is_none());
        assert!(said(&block.repeat(6)).is_some());
    }

    #[test]
    fn what_is_written_for_the_user_may_repeat_more_than_a_thought() {
        let rows = |times: usize| "<div class=\"row row--empty\"></div>\n".repeat(times);
        assert!(looping(&rows(6), false).is_some());
        assert!(looping(&rows(19), true).is_none());
        assert!(looping(&rows(20), true).is_some());
    }

    #[test]
    fn lines_the_user_asked_to_have_repeated_are_no_loop_before_hundreds_of_them() {
        let ask = "Write 'I will not waste chalk, ever.' a hundred times.";
        let body = |content: Value| json!({"messages": [{"role": "user", "content": content}]});
        let lines = |times: usize| "I will not waste chalk, ever.\n".repeat(times);
        let circles = looping(&lines(100), true).unwrap();
        assert!(circles.asked_for(&body(json!(ask))));
        assert!(circles.asked_for(&body(json!([{"type": "text", "text": ask}]))));
        assert!(!circles.asked_for(&body(json!("Write something about chalk."))));
        // what the model said itself doesn't count
        let own = json!({"messages": [{"role": "assistant", "content": ask}]});
        assert!(!circles.asked_for(&own));
        // and it ends some time
        let circles = looping(&lines(500), true).unwrap();
        assert!(!circles.asked_for(&body(json!(ask))));
        assert!(circles.why().contains("500 times in a row"));
    }

    #[test]
    fn the_model_is_told_after_the_results_or_in_the_user_s_message() {
        let mut after_results = json!({"messages": [{"role": "tool", "content": "found"}]});
        tell(&mut after_results);
        let told = json!([
            {"role": "tool", "content": "found"},
            {"role": "user", "content": TOLD},
        ]);
        assert_eq!(after_results["messages"], told);

        let mut asked = json!({"messages": [{"role": "user", "content": "Find it."}]});
        tell(&mut asked);
        let content = format!("Find it.\n\n{TOLD}");
        assert_eq!(
            asked["messages"],
            json!([{"role": "user", "content": content}])
        );

        let picture = json!({"type": "image_url", "image_url": {"url": "data:,"}});
        let mut shown = json!({"messages": [{"role": "user", "content": [picture]}]});
        tell(&mut shown);
        let parts = json!([picture, {"type": "text", "text": TOLD}]);
        assert_eq!(
            shown["messages"],
            json!([{"role": "user", "content": parts}])
        );
    }
}
