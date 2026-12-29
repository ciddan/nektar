//! Numbers that come from outside, a runner's JSON or FLM's output or the clock, as the whole
//! numbers the code counts with. Each conversion says what becomes of a number that doesn't fit,
//! where an `as` would cut it short without a word.

use std::time::Duration;

/// A float as a count: its whole part; 0 for one below zero or that is no number, and the
/// largest count for one past it.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a float cast to an integer saturates, which is what a count wants"
)]
pub fn count(n: f64) -> u64 {
    n.max(0.0) as u64
}

/// A time in milliseconds, as the store and the page keep them.
pub fn millis(time: Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

/// A run's time, as the model and the user are told it: "5 minutes", "90 seconds".
pub fn spoken(time: Duration) -> String {
    match time.as_secs() {
        1 => "1 second".to_owned(),
        60 => "1 minute".to_owned(),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// A count as it is written for people and models, its thousands apart: 49,000.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut written = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            written.push(',');
        }
        written.push(digit);
    }
    written
}

/// A count with what it is of: "1 map", "3 maps".
pub fn counted(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_is_never_below_zero_nor_cut_short() {
        assert_eq!(count(12.9), 12);
        assert_eq!(count(-3.0), 0);
        assert_eq!(count(f64::NAN), 0);
        assert_eq!(count(f64::INFINITY), u64::MAX);
        assert_eq!(count(1e30), u64::MAX);
    }

    #[test]
    fn a_count_is_written_with_its_thousands_apart() {
        let written = [0, 999, 1000, 49_000, 1_234_567].map(grouped);
        assert_eq!(written, ["0", "999", "1,000", "49,000", "1,234,567"]);
    }

    #[test]
    fn a_count_says_one_of_what_it_counts_without_an_s() {
        let maps = [0, 1, 3].map(|n| counted(n, "map"));
        assert_eq!(maps, ["0 maps", "1 map", "3 maps"]);
    }

    #[test]
    fn a_time_too_long_for_the_store_is_the_longest_it_keeps() {
        assert_eq!(millis(Duration::from_secs(2)), 2000);
        assert_eq!(millis(Duration::MAX), i64::MAX);
    }
}
