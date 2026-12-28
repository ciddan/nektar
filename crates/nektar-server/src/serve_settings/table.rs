//! What makes a section of the settings from its table: the macro a setting is a line of, the
//! kinds of setting there are, and how a section is read, checked and written.

use std::fmt::Display;
use std::ops::RangeInclusive;
use std::path::Path;

use serde_json::Value;
use toml_edit::{Item, value};

use super::fields::{Fields, JsonFields, TomlFields};
use super::{read_document, write_table};

/// What [`settings!`] writes for a struct of settings.
pub trait Settings: Default {
    /// The settings in `fields`, with the defaults for those that aren't there.
    fn from_fields(fields: &dyn Fields) -> Result<Self, String>;

    /// Each setting by its key, in the table's order, as the config file has it: None for what is
    /// the default, which isn't written unless the key is one of `always`.
    fn values(&self, always: &[&str]) -> Vec<(&'static str, Option<Item>)>;

    /// Whether each setting is within its bounds; if not, which isn't.
    fn check_bounds(&self) -> Result<(), String>;

    /// The most each may be, and the default of those with no bounds.
    fn most() -> Self;
}

/// A table of the config file, and the settings in it.
pub trait Section: Settings {
    /// The table's name in the config file.
    const TABLE: &'static str;
    /// The keys written when they are at their default too.
    const ALWAYS: &'static [&'static str] = &[];
    /// Whether what is wrong with a setting is told with the table's name.
    const NAMED: bool = false;

    /// Whether the settings make sense; if not, why not.
    fn check(&self) -> Result<(), String>;
}

/// The settings the page sent, checked. A field left out keeps its default; `null` or an empty
/// string means none.
pub fn from_json<T: Section>(json: &Value) -> Result<T, String> {
    let settings = T::from_fields(&JsonFields::of(json)?)?;
    settings.check()?;
    Ok(settings)
}

/// A section's settings in the config file at `path`, checked; the defaults while there are none.
pub fn read<T: Section>(path: &Path) -> Result<T, String> {
    let Some(doc) = read_document(path)? else {
        return Ok(T::default());
    };
    let Some(table) = doc.get(T::TABLE) else {
        return Ok(T::default());
    };
    let shown = path.display();
    let at = format!("{shown}: {}", T::TABLE);
    let table = table
        .as_table_like()
        .ok_or_else(|| format!("{at} must be a table"))?;
    let settings = T::from_fields(&TomlFields { table, at })?;
    settings.check().map_err(|why| {
        if T::NAMED {
            format!("{shown}: {}: {why}", T::TABLE)
        } else {
            format!("{shown}: {why}")
        }
    })?;
    Ok(settings)
}

/// Saves a section's settings in the config file at `path`, leaving the rest of it as it is.
pub fn write<T: Section>(path: &Path, settings: &T) -> Result<(), String> {
    write_table(path, T::TABLE, settings.values(T::ALWAYS))
}

/// A kind of setting: how it is read, and how the config file has it.
pub trait Setting: Sized + PartialEq {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String>;
    /// None for what the config file has no key for.
    fn item(&self) -> Option<Item>;
}

impl Setting for bool {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String> {
        fields.flag(key)
    }
    fn item(&self) -> Option<Item> {
        Some(value(*self))
    }
}

impl Setting for u32 {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String> {
        fields.number(key)
    }
    fn item(&self) -> Option<Item> {
        Some(value(i64::from(*self)))
    }
}

impl Setting for f64 {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String> {
        fields.decimal(key)
    }
    fn item(&self) -> Option<Item> {
        Some(value(*self))
    }
}

impl Setting for String {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String> {
        fields.text(key)
    }
    fn item(&self) -> Option<Item> {
        Some(value(self.as_str()))
    }
}

impl Setting for Vec<String> {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String> {
        fields.list(key)
    }
    fn item(&self) -> Option<Item> {
        let mut list = toml_edit::Array::new();
        list.extend(self.iter().map(String::as_str));
        Some(value(list))
    }
}

/// One that may be absent.
impl<T: Setting> Setting for Option<T> {
    fn read(fields: &dyn Fields, key: &str) -> Result<Option<Self>, String> {
        Ok(T::read(fields, key)?.map(Some))
    }
    fn item(&self) -> Option<Item> {
        self.as_ref().and_then(T::item)
    }
}

/// A setting that is a number, which may have bounds.
pub trait Bounded: Sized {
    type Number: Copy + PartialOrd + Display;
    /// The number, when it is set.
    fn number(&self) -> Option<Self::Number>;
    fn of(number: Self::Number) -> Self;
}

impl Bounded for u32 {
    type Number = u32;
    fn number(&self) -> Option<u32> {
        Some(*self)
    }
    fn of(number: u32) -> Self {
        number
    }
}

impl Bounded for f64 {
    type Number = f64;
    fn number(&self) -> Option<f64> {
        Some(*self)
    }
    fn of(number: f64) -> Self {
        number
    }
}

impl Bounded for Option<u32> {
    type Number = u32;
    fn number(&self) -> Option<u32> {
        *self
    }
    fn of(number: u32) -> Self {
        Some(number)
    }
}

/// Refuses a number out of its bounds, with what `says` says, the bounds in place of its `{}`.
pub fn check_bounds<T: Bounded>(
    setting: &T,
    bounds: &RangeInclusive<T::Number>,
    says: &str,
) -> Result<(), String> {
    match setting.number() {
        Some(number) if !bounds.contains(&number) => {
            let between = format!("between {} and {}", bounds.start(), bounds.end());
            Err(says.replace("{}", &between))
        }
        _ => Ok(()),
    }
}

/// The most a number may be.
pub fn most<T: Bounded>(bounds: &RangeInclusive<T::Number>) -> T {
    T::of(*bounds.end())
}

/// A struct of settings, each one line after what it is:
///
/// ```text
/// /// what it is
/// key: type = default;
/// /// what it is
/// key: type = default, least..=most, "What is said of it out of its bounds: it must be {}.";
/// // settings with a table of their own, kept beside these
/// ..key: type;
/// ```
///
/// It writes the struct, with its `Default` and [`Settings`]. The key is the field's name, in the
/// config file and in the page's JSON; the type is one there is a [`Setting`] for.
macro_rules! settings {
    ($(#[$about:meta])*
    pub struct $name:ident {
        $(
            $(#[$doc:meta])*
            $key:ident: $kind:ty = $default:expr $(, $bounds:expr, $says:literal)?;
        )+
        $(..$group:ident: $settings:ty;)?
    }) => {
        #[derive(Clone, Debug, PartialEq, ::serde::Serialize, ::ts_rs::TS)]
        $(#[$about])*
        pub struct $name {
            $($(#[$doc])* pub $key: $kind,)+
            $(pub $group: $settings,)?
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    $($key: $default,)+
                    $($group: <$settings>::default(),)?
                }
            }
        }

        impl $crate::serve_settings::table::Settings for $name {
            fn from_fields(
                fields: &dyn $crate::serve_settings::fields::Fields,
            ) -> Result<Self, String> {
                use $crate::serve_settings::table::Setting;
                Ok(Self {
                    $($key: <$kind as Setting>::read(fields, stringify!($key))?
                        .unwrap_or_else(|| $default),)+
                    $($group: match fields.group(stringify!($group))? {
                        Some(fields) => <$settings>::from_fields(&*fields)?,
                        None => <$settings>::default(),
                    },)?
                })
            }

            fn values(&self, always: &[&str]) -> Vec<(&'static str, Option<::toml_edit::Item>)> {
                use $crate::serve_settings::table::Setting;
                let default = Self::default();
                #[allow(unused_mut, reason = "for the settings in a table of their own")]
                let mut values = vec![$({
                    let key = stringify!($key);
                    let written = self.$key != default.$key || always.contains(&key);
                    (key, written.then(|| self.$key.item()).flatten())
                },)+];
                $(values.extend(self.$group.values(always));)?
                values
            }

            fn check_bounds(&self) -> Result<(), String> {
                $($($crate::serve_settings::table::check_bounds(&self.$key, &$bounds, $says)?;)?)+
                Ok(())
            }

            fn most() -> Self {
                Self {
                    $($key: settings!(@most $default $(, $bounds)?),)+
                    $($group: <$settings>::most(),)?
                }
            }
        }
    };
    (@most $default:expr) => { $default };
    (@most $default:expr, $bounds:expr) => { $crate::serve_settings::table::most(&$bounds) };
}

pub(super) use settings;

#[cfg(test)]
mod tests {
    use super::super::{
        KokoroSettings, LlamaSettings, RemoteSettings, RunPodSettings, ServeSettings,
        TelemetrySettings,
    };
    use super::*;

    /// A section's defaults make sense, and the most each setting may be is within its bounds.
    fn makes_sense<T: Section>() {
        let table = T::TABLE;
        assert_eq!(T::default().check(), Ok(()), "{table}");
        assert_eq!(T::most().check_bounds(), Ok(()), "{table}");
        let mut keys: Vec<_> = T::default()
            .values(&[])
            .iter()
            .map(|(key, _)| *key)
            .collect();
        assert!(T::ALWAYS.iter().all(|key| keys.contains(key)), "{table}");
        let all = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all, "{table} has a key twice");
    }

    #[test]
    fn every_section_s_defaults_are_within_their_bounds_and_its_keys_are_its_own() {
        makes_sense::<ServeSettings>();
        makes_sense::<LlamaSettings>();
        makes_sense::<KokoroSettings>();
        makes_sense::<RemoteSettings>();
        makes_sense::<RunPodSettings>();
        makes_sense::<TelemetrySettings>();
    }

    #[test]
    fn a_default_is_written_only_where_the_section_always_writes_it() {
        let written = |always: &[&str]| {
            let mut values = ServeSettings::default().values(always);
            values.retain(|(_, item)| item.is_some());
            values.iter().map(|(key, _)| *key).collect::<Vec<_>>()
        };
        assert!(written(&[]).is_empty());
        assert_eq!(written(ServeSettings::ALWAYS), ["start"]);
        assert!(KokoroSettings::ALWAYS.is_empty());
    }

    #[test]
    fn a_setting_out_of_its_bounds_in_the_file_is_refused_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[flm_serve]\nctx_len = 0\n[telemetry]\nlog_queue = 1\n",
        )
        .unwrap();
        let at = path.display();
        assert_eq!(
            read::<ServeSettings>(&path),
            Err(format!(
                "{at}: The context length must be between 1 and 1048576."
            ))
        );
        assert_eq!(
            read::<TelemetrySettings>(&path),
            Err(format!(
                "{at}: telemetry: log_queue must be between 256 and 65536."
            ))
        );
    }
}
