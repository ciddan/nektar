//! A model going round in circles: thinking or writing the same lines over and over, which it
//! would do until its tokens run out. Nektar stops it there. The first time in a turn, what
//! went round is taken back and the model is told so, as a turn that has worked for minutes
//! shouldn't be lost to it; the second time ends the turn.

use serde_json::{Value, json};

use super::request::join_neighbours;

/// How many times in a row the same lines come before Nektar stops a reply as a loop.
const LOOP_REPEATS: usize = 6;
/// The fewest characters lines must have to count as a loop: short ones, as a table's rule or a
/// list's dash, may well repeat.
const LOOP_CHARS: usize = 24;
/// The most lines that repeat together as one loop.
const LOOP_LINES: usize = 4;

/// What the model is told after its first loop. It isn't said in the chat.
const TOLD: &str = "(From Nektar, not the user: you wrote the same lines several times in a row, \
    so that was removed. Don't repeat them. Go on with the next step, or answer now.)";

/// Lines a model says over and over.
#[derive(Debug, PartialEq)]
pub(super) struct Circles {
    /// the lines, joined into one
    lines: String,
    /// where in the text their first time ends
    pub(super) first: usize,
    /// they are in the round's text, not in its thinking
    pub(super) in_text: bool,
}

impl Circles {
    /// Why the reply ends there.
    pub(super) fn why(&self) -> String {
        let mut quoted: String = self.lines.chars().take(120).collect();
        if quoted.len() < self.lines.len() {
            quoted.push('…');
        }
        format!(
            "the model went round in circles, writing \"{quoted}\" {LOOP_REPEATS} times in a row, \
             so Nektar stopped it"
        )
    }
}

/// The lines the end of `text` repeats: a block of one to [`LOOP_LINES`] lines, the same
/// [`LOOP_REPEATS`] times or more in a row. Blank lines don't count; the last line counts once
/// it ends.
pub(super) fn looping(text: &str, in_text: bool) -> Option<Circles> {
    let ended = text.ends_with('\n');
    let mut lines: Vec<&str> = text
        .rsplit('\n')
        .skip(usize::from(!ended))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(LOOP_LINES * LOOP_REPEATS)
        .collect();
    lines.reverse();
    let (size, block) = (1..=LOOP_LINES).find_map(|size| {
        let block = lines.get(lines.len().checked_sub(size)?..)?;
        let chars: usize = block.iter().map(|line| line.chars().count()).sum();
        let repeats = lines
            .rchunks_exact(size)
            .take_while(|chunk| chunk == &block)
            .count();
        (chars >= LOOP_CHARS && repeats >= LOOP_REPEATS).then_some((size, block))
    })?;
    Some(Circles {
        lines: block.join(" "),
        first: end_of_the_first(text, size),
        in_text,
    })
}

/// Where the first of the blocks of `size` lines ends that `text` repeats at its end.
fn end_of_the_first(text: &str, size: usize) -> usize {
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
    lines[start + size - 1].1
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
    use serde_json::json;

    use super::{TOLD, looping, tell};

    fn said(text: &str) -> Option<String> {
        looping(text, true).map(|circles| circles.lines)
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
    fn a_loop_is_cut_to_the_first_time_its_lines_were_said() {
        let kept = "First, the wheel is older than the mill.\n\nThe river feeds the mill.\n";
        let again = "\nThe river feeds the mill.\n";
        let text = format!("{kept}{}", again.repeat(5));
        assert_eq!(&text[..looping(&text, true).unwrap().first], kept);
        // however late it is seen
        let text = format!("{kept}{}", again.repeat(40));
        assert_eq!(&text[..looping(&text, true).unwrap().first], kept);
        // several lines, blank ones between them and none before
        let lines = "The río turns the wheel.\n\nThe wheel turns the stone.\n";
        let text = lines.repeat(6);
        assert_eq!(&text[..looping(&text, true).unwrap().first], lines);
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
