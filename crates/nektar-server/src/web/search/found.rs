//! What a search has found so far, and the pages it was given out in.

use std::collections::HashSet;

use serde_json::{Value, json};

/// What a search has found so far, and how it was given out: a page of SearXNG's holds more than
/// one of Nektar's, so those not shown yet come before it's asked for its next.
#[derive(Debug, Clone, Default)]
pub(in crate::web) struct Found {
    /// the results, each address once
    pub(super) rows: Vec<Value>,
    /// the direct answers that came with the first
    answers: Vec<Value>,
    /// how many of the source's pages these are
    pub(super) asked: usize,
    /// where each page given out ends in `rows`
    pub(super) ends: Vec<usize>,
}

impl Found {
    /// How many of the results are on the pages given out.
    pub(super) fn shown(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }

    /// Adds the source's next page: the results not found before. One with nothing new isn't
    /// counted, so it's asked for again: its engines may not have answered.
    pub(super) fn add(&mut self, rows: Vec<Value>, answers: Vec<Value>) {
        // a picture by its own address: a page may have many
        let address = |row: &Value| row.get("image").unwrap_or(&row["url"]).to_string();
        if self.asked == 0 {
            self.answers = answers;
        }
        let mut seen: HashSet<String> = self.rows.iter().map(address).collect();
        let before = self.rows.len();
        self.rows
            .extend(rows.into_iter().filter(|row| seen.insert(address(row))));
        if self.rows.len() > before {
            self.asked += 1;
        }
    }

    /// Makes the next page, of up to `n` results; false when none is left.
    pub(super) fn turn(&mut self, n: usize) -> bool {
        let start = self.shown();
        let end = self.rows.len().min(start + n);
        if end > start {
            self.ends.push(end);
        }
        end > start
    }

    /// Takes the pictures at these addresses off page `page`, and the page back, so it's made
    /// again with the next ones in their place. Only the last page made can be: those after it
    /// begin where it ends.
    pub(super) fn take_back(&mut self, page: usize, lost: &[String]) {
        if self.ends.len() != page {
            return;
        }
        self.ends.pop();
        let start = self.shown();
        let mut at = 0;
        self.rows.retain(|row| {
            at += 1;
            at <= start || !lost.iter().any(|image| row["image"] == image.as_str())
        });
    }

    /// A page made before, from 1, as a search answers it.
    pub(super) fn page(&self, query: &str, page: usize) -> Option<Value> {
        let end = *self.ends.get(page - 1)?;
        let start = page.checked_sub(2).map_or(0, |before| self.ends[before]);
        Some(self.answer(query, page, &self.rows[start..end]))
    }

    /// A page past the last one.
    pub(super) fn nothing(&self, query: &str, page: usize) -> Value {
        self.answer(query, page, &[])
    }

    /// The direct answers go with the first page alone.
    fn answer(&self, query: &str, page: usize, rows: &[Value]) -> Value {
        let answers: &[Value] = if page == 1 { &self.answers } else { &[] };
        json!({"q": query, "results": rows, "answers": answers})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_s_pages_show_what_is_left_over_first_and_each_result_once() {
        let rows = |numbers: std::ops::Range<usize>| -> Vec<Value> {
            let url = |n| json!({"url": format!("https://example.com/{n}")});
            numbers.map(url).collect()
        };
        let shown = |found: &Found, page| {
            let page = found.page("q", page)?;
            Some((page["results"].clone(), page["answers"].clone()))
        };
        let mut found = Found::default();
        assert!(!found.turn(3));
        found.add(rows(0..5), vec![json!("42")]);
        assert!(found.turn(3));
        // SearXNG's second page has two of its first again
        found.add(rows(3..7), vec![json!("43")]);
        assert_eq!(found.asked, 2);
        assert!(found.turn(3) && found.turn(3) && !found.turn(3));
        assert_eq!(shown(&found, 1), Some((json!(rows(0..3)), json!(["42"]))));
        assert_eq!(shown(&found, 2), Some((json!(rows(3..6)), json!([]))));
        assert_eq!(shown(&found, 3), Some((json!(rows(6..7)), json!([]))));
        assert_eq!(shown(&found, 4), None);
        // nothing new: that page is asked for again
        found.add(rows(0..7), Vec::new());
        assert_eq!(found.asked, 2);

        // two pictures on one page are two results
        let picture = |n| json!({"image": format!("https://example.com/{n}.jpg"), "page": "https://example.com"});
        let mut pictures = Found::default();
        pictures.add(vec![picture(1), picture(2), picture(1)], Vec::new());
        assert_eq!(pictures.rows.len(), 2);
    }

    #[test]
    fn a_page_of_pictures_taken_back_is_made_again_with_the_next_ones() {
        let address = |n: usize| format!("https://example.com/{n}.jpg");
        let shown = |found: &Found, page| -> Vec<String> {
            let page = found.page("q", page).unwrap();
            let rows = page["results"].as_array().unwrap().iter();
            rows.map(|row| row["image"].as_str().unwrap().to_owned())
                .collect()
        };
        let mut found = Found::default();
        let rows = (0..8).map(|n| json!({"image": address(n)})).collect();
        found.add(rows, Vec::new());
        assert!(found.turn(2) && found.turn(2));
        // the first has a page after it: it stays as it was given out
        found.take_back(1, &[address(0)]);
        assert_eq!(shown(&found, 1), [address(0), address(1)]);
        found.take_back(2, &[address(2)]);
        assert!(found.turn(2) && found.turn(2));
        assert_eq!(shown(&found, 1), [address(0), address(1)]);
        assert_eq!(shown(&found, 2), [address(3), address(4)]);
        assert_eq!(shown(&found, 3), [address(5), address(6)]);
    }
}
