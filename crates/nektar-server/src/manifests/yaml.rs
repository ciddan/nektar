//! The YAML of pnpm's and yarn's files (`pnpm-workspace.yaml`, `pnpm-lock.yaml` and yarn 2+'s
//! `yarn.lock`), read with serde-saphyr into the types that say what is read of each. A scalar
//! read as a `String` is kept as written, `1.10` or `true` included. The files come from the
//! project, which isn't trusted, so the parser's own limits are kept (nesting 64 deep, 50,000
//! aliases and, past 100, no more than ten for each anchor, 64 MiB of text in scalars), and only
//! its count of events and nodes is raised, to as many as a file that may be read could hold. An
//! alias that expands past them, or nesting deeper, is an error, and the file is then left out as
//! one that can't be checked.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_saphyr::{Budget, Options};

use super::MAX_FILE;

/// Reads `text` as a `T`.
pub fn read<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, String> {
    // as many nodes as a file that may be read can hold: a large lockfile has hundreds of
    // thousands, past the parser's own default
    let most = usize::try_from(MAX_FILE).unwrap_or(usize::MAX);
    let mut budget = Budget::default();
    budget.max_events = most;
    budget.max_nodes = most;
    let mut options = Options::default();
    options.budget = Some(budget);
    // one line, for the step and the model, not a picture of the file
    options.with_snippet = false;
    serde_saphyr::from_str_with_options(text, options).map_err(|e| e.to_string())
}

/// A mapping's entries, in their order, each value read as a `V`.
#[derive(Debug)]
pub struct Entries<V>(pub Vec<(String, V)>);

impl<V> Default for Entries<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> Entries<V> {
    /// The value of `key`.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Entries<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor<V>(PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for EntriesVisitor<V> {
            type Value = Entries<V>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a mapping")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Entries<V>, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry::<String, V>()? {
                    entries.push(entry);
                }
                Ok(Entries(entries))
            }
        }

        deserializer.deserialize_map(EntriesVisitor(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde::de::IgnoredAny;

    use super::*;

    #[derive(Deserialize)]
    struct Lock {
        #[serde(rename = "lockfileVersion")]
        version: String,
        packages: Entries<Package>,
    }

    #[derive(Deserialize)]
    struct Package {
        resolution: Entries<String>,
    }

    #[test]
    fn a_pnpm_lockfile_reads_as_written_in_its_order() {
        let lock = "lockfileVersion: '9.0'\n\
                    \n\
                    settings:\n  autoInstallPeers: true\n\
                    packages:\n\
                    \n  '@nektar/greet@2.0.0':\n    resolution: {integrity: sha512-abc==}\n\
                    \n  left-pad@1.0.0:  # a comment\n    resolution: {integrity: sha512-x/y+z=}\n\
                    \x20   engines: {node: '>=8'}\n";
        let lock: Lock = read(lock).unwrap();
        assert_eq!(lock.version, "9.0");
        let names: Vec<&str> = lock.packages.0.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["@nektar/greet@2.0.0", "left-pad@1.0.0"]);
        let left_pad = lock.packages.get("left-pad@1.0.0").unwrap();
        assert_eq!(
            left_pad.resolution.0,
            [("integrity".to_owned(), "sha512-x/y+z=".to_owned())]
        );
    }

    #[test]
    fn a_plain_scalar_read_as_a_string_stays_as_written() {
        let catalog: Entries<String> = read("a: 1.10\nb: true\nc: 010\nd: ^2\n").unwrap();
        let values: Vec<&str> = catalog.0.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(values, ["1.10", "true", "010", "^2"]);
    }

    #[test]
    fn an_alias_that_expands_past_the_limits_is_an_error() {
        // each level ten of the one before: a billion strings from a few lines
        let mut bomb = String::from("a: &a [x, x, x, x, x, x, x, x, x, x]\n");
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        for pair in names.windows(2) {
            let items = vec![format!("*{}", pair[0]); 10].join(", ");
            bomb.push_str(&format!("{0}: &{0} [{items}]\n", pair[1]));
        }
        assert!(read::<IgnoredAny>(&bomb).is_err());
        let deep = format!("{}{}", "[".repeat(1000), "]".repeat(1000));
        assert!(read::<IgnoredAny>(&deep).is_err());
    }

    #[test]
    fn what_isn_t_yaml_is_an_error_of_one_line() {
        for text in [
            "a: 1\n    b: 2\n",
            "a: {b: 1\n",
            "a: 'open\n",
            "a: 1\na: 2\n",
        ] {
            let why = read::<Entries<IgnoredAny>>(text).unwrap_err();
            assert!(!why.contains('\n'), "{text:?}: {why}");
        }
    }
}
