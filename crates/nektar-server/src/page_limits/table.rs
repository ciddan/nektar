//! What makes the table of [`super`]: the macro a limit is a line of, how one is read, and its row
//! for the page.

use std::ops::RangeInclusive;

use serde_json::{Map, Value};

/// A limit's row in the table the page is given (`page_types.rs`).
#[cfg(test)]
pub struct Row {
    /// what the page's settings keep it under
    pub key: &'static str,
    /// what it is
    pub about: String,
    pub default: u64,
    pub least: u64,
    pub most: u64,
}

/// The limit kept under `key`, within its bounds; the default where there is none, or what is
/// there isn't a whole number.
pub fn read<T: TryFrom<u64> + Ord>(
    settings: &Map<String, Value>,
    key: &str,
    default: T,
    bounds: RangeInclusive<T>,
) -> T {
    let (least, most) = bounds.into_inner();
    settings
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| T::try_from(n).ok())
        .map_or(default, |n| n.clamp(least, most))
}

/// The page's limits, in groups. Each group is a struct with a field for each of its limits, and
/// a limit is one line, after what it is:
///
/// ```text
/// /// what it is
/// field: type = "keyInSettings", default, least..=most;
/// ```
///
/// It writes each struct, with its `Default` and `from_settings`, and `rows`, the whole table.
macro_rules! page_limits {
    ($(
        $(#[$group:meta])*
        pub struct $name:ident {
            $(
                $(#[doc = $about:literal])+
                $field:ident: $kind:ty = $key:literal, $default:literal, $least:literal..=$most:expr;
            )+
        }
    )+) => {
        $(
            $(#[$group])*
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub struct $name {
                $($(#[doc = $about])+ pub $field: $kind,)+
            }

            $(#[$group])*
            impl $name {
                /// The limits Settings has, each kept within its bounds; the defaults where it
                /// has none.
                pub fn from_settings(
                    settings: &::serde_json::Map<String, ::serde_json::Value>,
                ) -> Self {
                    Self {
                        $($field: table::read(settings, $key, $default, $least..=$most),)+
                    }
                }
            }

            impl Default for $name {
                fn default() -> Self {
                    Self { $($field: $default,)+ }
                }
            }
        )+

        /// Every limit, in the table's order.
        #[cfg(test)]
        pub fn rows() -> Vec<table::Row> {
            vec![$($(
                table::Row {
                    key: $key,
                    about: [$($about.trim()),+].join("\n"),
                    default: $default,
                    least: $least,
                    most: u64::try_from($most).unwrap(),
                },
            )+)+]
        }
    };
}

pub(super) use page_limits;
