//! The text Kokoro is given: a reply's Markdown read as speech, cut into pieces it reads well.
//!
//! [`Cutter`] is fed text as it comes (a whole text, or a reply's deltas) and gives back pieces
//! as soon as they are known:
//!
//! - Code blocks, display math (`$$`), tables and rules are skipped. Headings, list items and
//!   quotes keep their words without their markers, and end a piece: a line without a full stop
//!   of its own gets one, so Kokoro pauses there.
//! - A sentence ends at `.`, `!`, `?` or `…`, after any closing quotes, brackets or emphasis,
//!   where a space, a line break or the end follows. A title or an initial (`Dr.`, `J.`) doesn't
//!   end one, nor a decimal point.
//! - The first piece goes on its own, as soon as it's known, for the earliest audio: the first
//!   sentence, or only its words up to its first comma when at least [`FIRST_CUT_WORDS`] come
//!   before it (Kokoro makes a short piece sooner: about 1.7 s for a 20-word sentence at two
//!   threads beside Gemma, December 2026). After it, short pieces are joined, up to
//!   [`JOIN_BELOW`] characters, and a long sentence is cut at a comma or a semicolon so no piece
//!   is much over [`SPLIT_ABOVE`].
//! - Within a piece ([`clean`]), emphasis and inline code lose their marks, a link keeps its
//!   words and loses its address, pictures, bare addresses and HTML tags go, and a dash between
//!   words becomes a comma's pause. A piece with no letter or digit is never given.

/// The words a first sentence needs before its first comma to be cut there: fewer, and the cut
/// would make a stilted opening ("Well," "Yes,").
pub const FIRST_CUT_WORDS: usize = 4;
/// Pieces shorter than this, after the first, wait to be joined to the next.
pub const JOIN_BELOW: usize = 40;
/// A sentence longer than this is cut at a comma, a semicolon or a colon.
pub const SPLIT_ABOVE: usize = 300;

/// Words that end in a full stop without ending a sentence, lower case, without the stop.
const TITLES: [&str; 17] = [
    "mr", "mrs", "ms", "dr", "st", "jr", "sr", "prof", "mt", "ft", "vs", "e.g", "i.e", "cf", "no",
    "vol", "approx",
];

/// What may close a sentence after its stop: quotes, brackets, emphasis.
fn closes(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '”' | '’' | '»' | ')' | ']' | '*' | '_' | '`'
    )
}

fn ends_with_stop(text: &str) -> bool {
    text.trim_end_matches(closes)
        .ends_with(['.', '!', '?', '…', ':', ';'])
}

/// What the block a line is in is.
#[derive(Clone, Copy, PartialEq, Default)]
enum Block {
    #[default]
    Prose,
    /// a fenced code block, and the fence's mark
    Code(char),
    /// display math, between `$$` lines
    Math,
}

/// How a line starts, once enough of it is known.
#[derive(PartialEq, Debug)]
enum LineStart {
    /// a line of prose
    Plain,
    /// a heading, a list item or a quote, whose mark is this many bytes long
    Marked(usize),
    /// a code fence, a `$$` line, a table row or a rule: the whole line goes
    Skipped,
}

/// Reads text as it comes, and gives back the pieces to speak.
#[derive(Default)]
pub struct Cutter {
    /// text given, not read yet
    raw: String,
    /// the next of `raw` starts a line
    mid_line: bool,
    /// the line being read is skipped, to its end
    skipping: bool,
    /// the line being read is a heading or an item: its end ends a piece
    marked: bool,
    block: Block,
    /// the sentence being read, its Markdown still in it
    sentence: String,
    /// short pieces waiting to be joined to the next
    held: String,
    /// pieces given so far
    given: usize,
}

impl Cutter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads `text`, the next of what is being said, and gives back the pieces it finished.
    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.raw.push_str(text);
        let mut pieces = Vec::new();
        self.read(false, &mut pieces);
        pieces
    }

    /// Reads to the end: what's left, in pieces.
    pub fn finish(mut self) -> Vec<String> {
        let mut pieces = Vec::new();
        self.read(true, &mut pieces);
        // the text's end ends an item's or a heading's line as a line break would
        let marked = self.mid_line && self.marked;
        self.end_sentence(marked, &mut pieces);
        if !self.held.is_empty() {
            pieces.push(std::mem::take(&mut self.held));
        }
        pieces
    }

    fn read(&mut self, at_end: bool, pieces: &mut Vec<String>) {
        let mut read = 0;
        while read < self.raw.len() {
            let rest = &self.raw[read..];
            if !self.mid_line {
                let line_end = rest.find('\n');
                let line = &rest[..line_end.unwrap_or(rest.len())];
                let complete = line_end.is_some() || at_end;
                let Some(start) = line_start(line, self.block, complete) else {
                    // not enough of the line yet to tell
                    break;
                };
                // whether a skipped line opens or closes a block shows only once it's whole
                if start == LineStart::Skipped && !complete {
                    break;
                }
                self.mid_line = true;
                self.marked = false;
                self.skipping = false;
                match start {
                    LineStart::Skipped => {
                        self.block = next_block(line, self.block);
                        self.skipping = true;
                    }
                    LineStart::Marked(mark) => {
                        self.marked = true;
                        read += mark;
                    }
                    LineStart::Plain => {}
                }
                continue;
            }
            let Some(c) = rest.chars().next() else {
                break;
            };
            read += c.len_utf8();
            if c == '\n' {
                self.mid_line = false;
                if !self.skipping {
                    // a line's end ends a piece: a paragraph's, an item's, a heading's
                    self.end_sentence(true, pieces);
                }
                continue;
            }
            if self.skipping {
                continue;
            }
            if c.is_whitespace() {
                if ends_sentence(&self.sentence) || self.first_clause_ends() {
                    self.end_sentence(false, pieces);
                } else if !self.sentence.is_empty() && !self.sentence.ends_with(' ') {
                    self.sentence.push(' ');
                }
                continue;
            }
            self.sentence.push(c);
        }
        self.raw.drain(..read);
    }

    /// Ends the sentence being read: cleans it, and gives it, holds it or cuts it.
    /// `line_end`: it ended with its line, so it gets a stop if it has none.
    fn end_sentence(&mut self, line_end: bool, pieces: &mut Vec<String>) {
        let mut text = clean(&std::mem::take(&mut self.sentence));
        if !speakable(&text) {
            return;
        }
        if line_end && !ends_with_stop(&text) {
            text.push('.');
        }
        for part in split_long(&text) {
            self.add(part, pieces);
        }
    }

    /// The sentence read so far is the text's first clause, ended by a comma, and long enough
    /// to go on its own; its marks closed, so cleaning it alone reads it as a whole would.
    fn first_clause_ends(&self) -> bool {
        let sentence = &self.sentence;
        if self.given > 0 || !self.held.is_empty() {
            return false;
        }
        if !sentence.trim_end_matches(closes).ends_with(',') {
            return false;
        }
        let words = sentence
            .split_whitespace()
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .count();
        let even = |mark: char| sentence.matches(mark).count().is_multiple_of(2);
        let paired = |open: char, close: char| {
            sentence.matches(open).count() == sentence.matches(close).count()
        };
        words >= FIRST_CUT_WORDS
            && even('*')
            && even('`')
            && even('$')
            && paired('[', ']')
            && paired('(', ')')
            && !sentence.contains('<')
    }

    fn add(&mut self, piece: String, pieces: &mut Vec<String>) {
        if self.given == 0 && self.held.is_empty() {
            // the first goes at once
            self.given += 1;
            pieces.push(piece);
            return;
        }
        if !self.held.is_empty() {
            self.held.push(' ');
        }
        self.held.push_str(&piece);
        if self.held.chars().count() >= JOIN_BELOW {
            self.given += 1;
            pieces.push(std::mem::take(&mut self.held));
        }
    }
}

/// How `line` starts, in a block of kind `block`; None while too little of it is known to say.
/// `complete`: the whole line is there.
fn line_start(line: &str, block: Block, complete: bool) -> Option<LineStart> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let text = &line[indent..];
    match block {
        Block::Code(_) | Block::Math => {
            return Some(LineStart::Skipped);
        }
        Block::Prose => {}
    }
    let first = text.chars().next();
    match first {
        None => complete.then_some(LineStart::Plain),
        Some('`' | '~') => {
            let fence = text.chars().take_while(|c| Some(*c) == first).count();
            if fence >= 3 {
                Some(LineStart::Skipped)
            } else if fence == text.len() && !complete {
                None
            } else {
                Some(LineStart::Plain)
            }
        }
        Some('$') => {
            if text.starts_with("$$") {
                Some(LineStart::Skipped)
            } else if text == "$" && !complete {
                None
            } else {
                Some(LineStart::Plain)
            }
        }
        Some('|') => Some(LineStart::Skipped),
        Some('#') => {
            let hashes = text.chars().take_while(|c| *c == '#').count();
            match text[hashes..].chars().next() {
                Some(' ' | '\t') if hashes <= 6 => Some(LineStart::Marked(indent + hashes + 1)),
                None if !complete => None,
                _ => Some(LineStart::Plain),
            }
        }
        Some('>') => {
            let marks = text
                .chars()
                .take_while(|c| *c == '>' || *c == ' ')
                .map(char::len_utf8)
                .sum::<usize>();
            Some(LineStart::Marked(indent + marks))
        }
        Some('-' | '*' | '_' | '+') => {
            let rule = text.chars().all(|c| c == first.unwrap_or(' ') || c == ' ');
            if rule && text.chars().filter(|c| !c.is_whitespace()).count() >= 3 {
                return complete.then_some(LineStart::Skipped);
            }
            match text.chars().nth(1) {
                Some(' ' | '\t') if first != Some('_') => {
                    // a task list's box goes with its mark
                    let mut mark = indent + 2;
                    for task in ["[ ] ", "[x] ", "[X] "] {
                        if text[2..].starts_with(task) {
                            mark += task.len();
                        }
                    }
                    Some(LineStart::Marked(mark))
                }
                None if !complete => None,
                _ => Some(LineStart::Plain),
            }
        }
        Some(c) if c.is_ascii_digit() => {
            let digits = text.chars().take_while(char::is_ascii_digit).count();
            let after = &text[digits..];
            if (after.starts_with(". ") || after.starts_with(") ")) && digits <= 9 {
                Some(LineStart::Marked(indent + digits + 2))
            } else if (after.is_empty() || after == "." || after == ")") && !complete {
                None
            } else {
                Some(LineStart::Plain)
            }
        }
        Some(_) => Some(LineStart::Plain),
    }
}

/// The block after a skipped line: a fence or a `$$` opens or closes one.
fn next_block(line: &str, block: Block) -> Block {
    let text = line.trim_start_matches([' ', '\t']);
    match block {
        Block::Prose if text.starts_with("```") => Block::Code('`'),
        Block::Prose if text.starts_with("~~~") => Block::Code('~'),
        Block::Prose if text.starts_with("$$") => {
            // `$$ x $$` on one line opens nothing
            if text.len() > 2 && text.trim_end().ends_with("$$") {
                Block::Prose
            } else {
                Block::Math
            }
        }
        Block::Code(mark) if text.starts_with(&String::from(mark).repeat(3)) => Block::Prose,
        Block::Math if text.starts_with("$$") || text.trim_end().ends_with("$$") => Block::Prose,
        block => block,
    }
}

/// Whether `sentence`, as read so far, ends one: a stop, perhaps closed, and not after a title,
/// an initial or a list's number.
fn ends_sentence(sentence: &str) -> bool {
    let open = sentence.trim_end_matches(closes);
    let Some(stop) = open.chars().last() else {
        return false;
    };
    match stop {
        '!' | '?' | '…' => true,
        '.' => {
            let before = open.trim_end_matches('.');
            // an ellipsis of dots ends one
            if open.len() - before.len() > 1 {
                return true;
            }
            let word: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '.')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let word = word.trim_start_matches(|c: char| !c.is_alphanumeric());
            let lower = word.to_lowercase();
            let initial = word.chars().count() == 1 && word.chars().all(char::is_uppercase);
            !(initial || TITLES.contains(&lower.as_str()))
        }
        _ => false,
    }
}

/// Whether there is anything to say: a letter or a digit.
fn speakable(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// A sentence over [`SPLIT_ABOVE`] characters, cut at its last comma, semicolon or colon
/// before that, else at its last space.
fn split_long(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text.trim();
    while rest.chars().count() > SPLIT_ABOVE {
        let limit = rest
            .char_indices()
            .nth(SPLIT_ABOVE)
            .map_or(rest.len(), |(i, _)| i);
        let head = &rest[..limit];
        let floor = head.len() / 3;
        let cut = head
            .rfind([',', ';', ':'])
            .filter(|at| *at > floor)
            .map(|at| at + 1)
            .or_else(|| head.rfind(' ').filter(|at| *at > floor))
            .unwrap_or(limit);
        let (part, after) = rest.split_at(cut);
        if speakable(part) {
            parts.push(part.trim().to_owned());
        }
        rest = after.trim_start();
    }
    if speakable(rest) {
        parts.push(rest.to_owned());
    }
    parts
}

/// A piece's Markdown read as speech: see the module's notes.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            // a picture goes, its words too
            '!' if chars.get(i + 1) == Some(&'[') => {
                if let Some((_, end)) = link_at(&chars, i + 1) {
                    i = end;
                    continue;
                }
                out.push(c);
            }
            '[' => {
                // a footnote's mark goes; a link keeps its words
                if chars.get(i + 1) == Some(&'^')
                    && let Some(close) = chars[i..].iter().position(|c| *c == ']')
                {
                    i += close + 1;
                    continue;
                }
                if let Some((words, end)) = link_at(&chars, i) {
                    out.push_str(&clean(&words));
                    i = end;
                    continue;
                }
                out.push(c);
            }
            '<' => {
                // a tag, or an address in angle brackets, goes
                if let Some(close) = chars[i..].iter().position(|c| *c == '>')
                    && close > 1
                    && !chars[i + 1].is_whitespace()
                {
                    i += close + 1;
                    continue;
                }
                out.push(c);
            }
            'h' if starts_with(&chars[i..], "http://") || starts_with(&chars[i..], "https://") => {
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
                continue;
            }
            '*' | '`' | '$' | '\\' => {}
            '~' if chars.get(i + 1) == Some(&'~') => i += 1,
            // emphasis marks at a word's edge go; within a word (snake_case) they stay
            '_' => {
                let before = i.checked_sub(1).and_then(|b| chars.get(b));
                let after = chars.get(i + 1);
                let inside = before.is_some_and(|c| c.is_alphanumeric())
                    && after.is_some_and(|c| c.is_alphanumeric());
                if inside {
                    out.push(c);
                }
            }
            // a dash between words is a pause
            '—' | '–' => {
                let trimmed = out.trim_end().len();
                out.truncate(trimmed);
                let between = chars
                    .get(i + 1..)
                    .and_then(|rest| rest.iter().find(|c| !c.is_whitespace()))
                    .is_some_and(|c| c.is_alphanumeric() || closes(*c) || *c == '"');
                if c == '–'
                    && out.chars().last().is_some_and(|c| c.is_ascii_digit())
                    && chars.get(i + 1).is_some_and(char::is_ascii_digit)
                {
                    // a range: 1–3
                    out.push_str(" to ");
                } else if between && !out.is_empty() {
                    out.push_str(", ");
                }
                while chars.get(i + 1).is_some_and(|c| c.is_whitespace()) {
                    i += 1;
                }
            }
            _ => out.push(c),
        }
        i += 1;
    }
    // spaces as one, and none before a mark that follows a word
    let mut tidy = String::with_capacity(out.len());
    for word in out.split_whitespace() {
        let joins = word.starts_with([',', '.', ';', ':', '!', '?']) && !tidy.is_empty();
        if !tidy.is_empty() && !joins {
            tidy.push(' ');
        }
        tidy.push_str(word);
    }
    tidy.replace(",,", ",").replace(", ,", ",")
}

fn starts_with(chars: &[char], text: &str) -> bool {
    text.chars()
        .enumerate()
        .all(|(i, c)| chars.get(i) == Some(&c))
}

/// A link at `chars[at]` (`[words](address)` or `[words][ref]`): its words, and where it ends.
fn link_at(chars: &[char], at: usize) -> Option<(String, usize)> {
    let mut depth = 0;
    let mut close = None;
    for (i, c) in chars.iter().enumerate().skip(at) {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let shut = match chars.get(close + 1) {
        Some('(') => ')',
        Some('[') => ']',
        _ => return None,
    };
    let end = chars[close + 2..].iter().position(|c| *c == shut)? + close + 3;
    let words = chars[at + 1..close].iter().collect();
    Some((words, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<String> {
        let mut cutter = Cutter::new();
        let mut pieces = cutter.push(text);
        pieces.extend(cutter.finish());
        pieces
    }

    /// The same text given a character at a time.
    fn cut_by_char(text: &str) -> Vec<String> {
        let mut cutter = Cutter::new();
        let mut pieces = Vec::new();
        for c in text.chars() {
            pieces.extend(cutter.push(&c.to_string()));
        }
        pieces.extend(cutter.finish());
        pieces
    }

    #[test]
    fn the_first_sentence_goes_at_once_and_short_ones_are_joined() {
        let text = "Hi. The rain fell. It fell all night. Mara waited at the window, \
                    counting the lights on the far bank of the river.";
        assert_eq!(
            cut(text),
            [
                "Hi.",
                "The rain fell. It fell all night. Mara waited at the window, counting the \
                 lights on the far bank of the river."
            ]
        );
    }

    #[test]
    fn pieces_come_as_soon_as_they_are_known() {
        let mut cutter = Cutter::new();
        assert!(cutter.push("Rain had followed them").is_empty());
        // the stop alone doesn't end it: "3." or "Dr." could follow
        assert!(cutter.push(" from the coast.").is_empty());
        assert_eq!(
            cutter.push(" By"),
            ["Rain had followed them from the coast."]
        );
    }

    #[test]
    fn deltas_and_a_whole_text_are_cut_alike() {
        let text = "# The mill\n\nRain had followed them from the coast. \"Someone's there,\" \
                    Tomas whispered. She didn't answer!\n\n- three lights\n- a turning wheel\n\n\
                    ```rust\nfn main() {}\n```\n\nDr. Vane said the miller died in spring. \
                    The wheel turned at 3.5 turns a minute… Mara drew her knife.";
        let whole = cut(text);
        assert_eq!(whole, cut_by_char(text));
        assert_eq!(
            whole,
            [
                "The mill.",
                "Rain had followed them from the coast. \"Someone's there,\" Tomas whispered.",
                "She didn't answer! three lights. a turning wheel.",
                "Dr. Vane said the miller died in spring.",
                "The wheel turned at 3.5 turns a minute… Mara drew her knife."
            ]
        );
    }

    #[test]
    fn a_sentence_ends_after_its_closing_quote_or_emphasis() {
        assert_eq!(
            cut("He shouted, \"Stop!\" Nobody did. **Run.** And they ran from the burning mill."),
            [
                "He shouted, \"Stop!\"",
                "Nobody did. Run. And they ran from the burning mill."
            ]
        );
    }

    #[test]
    fn titles_initials_and_decimals_do_not_end_a_sentence() {
        assert_eq!(
            cut(
                "So. Mr. Hale met J. R. Tolkien at St. Giles, e.g. on Fridays, at 4.30 or so. Then."
            ),
            [
                "So.",
                "Mr. Hale met J. R. Tolkien at St. Giles, e.g. on Fridays, at 4.30 or so.",
                "Then."
            ]
        );
    }

    #[test]
    fn the_first_sentence_is_cut_at_its_first_comma() {
        let text = "Rain had followed them from the coast, and nobody spoke of it at the \
                    bridge. Mara stopped, listening, and the wheel turned on.";
        assert_eq!(
            cut(text),
            [
                "Rain had followed them from the coast,",
                "and nobody spoke of it at the bridge. Mara stopped, listening, and the wheel \
                 turned on."
            ]
        );
        assert_eq!(cut(text), cut_by_char(text));
        // it goes as soon as the comma's space comes
        let mut cutter = Cutter::new();
        assert!(
            cutter
                .push("Rain had followed them from the coast,")
                .is_empty()
        );
        assert_eq!(
            cutter.push(" and"),
            ["Rain had followed them from the coast,"]
        );

        for (text, first) in [
            // too few words before it
            (
                "Well, the rain had followed them all the way.",
                "Well, the rain had followed them all the way.",
            ),
            // a number's comma isn't one
            (
                "They paid 1,000 crowns for the mill that year.",
                "They paid 1,000 crowns for the mill that year.",
            ),
            // a quote's comma is
            (
                "\"Someone is down there,\" Tomas whispered at last.",
                "\"Someone is down there,\"",
            ),
            // not inside emphasis or a link, which would lose its marks
            (
                "*Rain had followed them all, the way* home.",
                "Rain had followed them all, the way home.",
            ),
            (
                "[Rain had followed them all, the way](https://x.org) home.",
                "Rain had followed them all, the way home.",
            ),
        ] {
            assert_eq!(cut(text)[0], first, "{text}");
        }
    }

    #[test]
    fn code_math_tables_and_rules_are_skipped() {
        let text = "Look:\n\n~~~\nlet x = 1.\n~~~\n\n$$\nE = mc^2.\n$$\n\n| a | b |\n|---|---|\n\
                    \n---\n\nThat was all of it, really, nothing more.";
        assert_eq!(
            cut(text),
            ["Look:", "That was all of it, really, nothing more."]
        );
        assert_eq!(cut_by_char(text), cut(text));
    }

    #[test]
    fn markers_go_and_words_stay() {
        assert_eq!(
            clean("**Bold** and _soft_ and `code` and [the docs](https://x.dev/a) and snake_case"),
            "Bold and soft and code and the docs and snake_case"
        );
        assert_eq!(clean("A picture ![a mill](m.png) here."), "A picture here.");
        assert_eq!(
            clean("See https://example.com/x or <b>this</b>[^1]."),
            "See or this."
        );
        assert_eq!(
            clean("The man—tall and grey—stood"),
            "The man, tall and grey, stood"
        );
        assert_eq!(clean("Pages 1–3, then more"), "Pages 1 to 3, then more");
        assert_eq!(clean("~~gone~~ $x$"), "gone x");
    }

    #[test]
    fn items_and_quotes_lose_their_marks() {
        assert_eq!(
            cut("1. First thing to do\n2) Second\n> A quote here\n- [x] done and dusted"),
            [
                "First thing to do.",
                "Second. A quote here. done and dusted."
            ]
        );
    }

    #[test]
    fn nothing_to_say_gives_nothing() {
        assert!(cut("").is_empty());
        assert!(cut("```\ncode\n```").is_empty());
        assert!(cut("— … !!").is_empty());
        assert!(cut("\n\n---\n").is_empty());
    }

    #[test]
    fn a_long_sentence_is_cut_at_a_comma() {
        let clause = "and the river ran loud and brown with the week's storms";
        let long = format!("{}.", [clause; 8].join(", "));
        let pieces = cut(&long);
        assert!(pieces.len() > 1, "{pieces:?}");
        for piece in &pieces {
            assert!(piece.chars().count() <= SPLIT_ABOVE, "{piece}");
        }
        assert!(pieces[0].ends_with(','));
        assert_eq!(pieces.join(" "), long);
    }

    #[test]
    fn an_unfinished_reply_is_said_to_its_end() {
        let mut cutter = Cutter::new();
        assert_eq!(cutter.push("It began. And then"), ["It began."]);
        assert_eq!(cutter.finish(), ["And then"]);
    }
}
