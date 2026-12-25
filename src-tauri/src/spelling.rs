//! Spell checking in the window's text boxes on Linux. WebKitGTK leaves it off until asked, and
//! checks nothing until it's given languages, each by the name of a dictionary installed.

use std::path::PathBuf;

use gtk::glib;
use nektar_server::telemetry::LOCAL;
use webkit2gtk::{WebContextExt, WebViewExt};

/// Underlines misspelt words in the composer and other text boxes, with suggestions on a
/// right-click, in the system's languages (`LANGUAGE`, `LANG`) that have a dictionary installed.
/// (Fields that take names, paths or commands say `spellcheck="false"`.)
pub fn check(window: &tauri::WebviewWindow) {
    let names: Vec<String> = glib::language_names()
        .into_iter()
        .map(String::from)
        .collect();
    let languages = languages(&names, &installed());
    let done = window.with_webview(move |webview| {
        if let Some(context) = webview.inner().context() {
            context.set_spell_checking_enabled(true);
            let languages: Vec<&str> = languages.iter().map(String::as_str).collect();
            context.set_spell_checking_languages(&languages);
        }
    });
    if let Err(e) = done {
        tracing::warn!(target: LOCAL, "couldn't turn on spell checking: {e}");
    }
}

/// The hunspell dictionaries installed, such as "en_US", where enchant, which WebKitGTK checks
/// spelling with, looks for them.
fn installed() -> Vec<String> {
    let mut folders: Vec<PathBuf> = vec![glib::user_config_dir().join("enchant")];
    folders.extend(glib::system_data_dirs());
    folders.push("/usr/share".into());
    folders
        .iter()
        .filter_map(|folder| folder.join("hunspell").read_dir().ok())
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let dictionary = path.extension()? == "dic" && path.with_extension("aff").exists();
            dictionary.then(|| path.file_stem()?.to_str().map(str::to_owned))?
        })
        .collect()
}

/// The languages to check, from the system's names for them, the preferred first: "en_US.UTF-8",
/// "en_US", "en.UTF-8", "en", "C". One without a dictionary of its own, as English in Sweden
/// ("en_SE") is, is checked with another of its language. (WebKitGTK passes over a name that has
/// no dictionary; those not in `installed` stay, as enchant has other sources than hunspell.)
fn languages(names: &[String], installed: &[String]) -> Vec<String> {
    let mut languages: Vec<String> = names
        .iter()
        .filter(|name| !name.contains(['.', '@']) && !matches!(name.as_str(), "C" | "POSIX"))
        .cloned()
        .collect();
    let mut spoken: Vec<&str> = Vec::new();
    for name in &languages {
        let language = name.split('_').next().unwrap_or(name);
        if !spoken.contains(&language) {
            spoken.push(language);
        }
    }
    let others: Vec<String> = spoken
        .into_iter()
        .filter(|language| {
            let of_language = |name: &&String| name.split('_').next() == Some(language);
            !languages
                .iter()
                .filter(of_language)
                .any(|name| installed.contains(name))
        })
        .filter_map(|language| another(language, installed))
        .collect();
    languages.extend(others);
    languages
}

/// The dictionary of `language` to use when none is of the user's own country: its home's
/// ("de_DE"), the United States' for English, else the first by name.
fn another(language: &str, installed: &[String]) -> Option<String> {
    let home = format!("{language}_{}", language.to_uppercase());
    installed
        .iter()
        .filter(|name| name.split('_').next() == Some(language))
        .min_by_key(|name| (**name != home && *name != "en_US", *name))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(names: &[&str], installed: &[&str]) -> Vec<String> {
        let owned = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        languages(&owned(names), &owned(installed))
    }

    #[test]
    fn a_language_with_its_own_dictionary_is_checked_with_it_alone() {
        let names = ["en_GB.UTF-8", "en_GB", "en.UTF-8", "en", "C"];
        assert_eq!(checked(&names, &["en_US", "en_GB"]), ["en_GB", "en"]);
    }

    #[test]
    fn a_language_without_one_is_checked_with_another_of_it() {
        let names = ["en_SE.UTF-8", "en_SE", "en.UTF-8", "en", "C"];
        let installed = ["en_AU", "en_US-large", "en_US", "sv_SE"];
        assert_eq!(checked(&names, &installed), ["en_SE", "en", "en_US"]);
        assert_eq!(checked(&["de_LU", "de"], &["de_AT", "de_DE"])[2], "de_DE");
        assert_eq!(checked(&["fr_LU", "fr"], &["fr_CH", "fr_CA"])[2], "fr_CA");
    }

    #[test]
    fn each_language_the_system_names_is_checked() {
        let names = ["en_SE", "en", "sv_SE", "sv", "C"];
        assert_eq!(
            checked(&names, &["en_US", "sv_SE", "fi_FI"]),
            ["en_SE", "en", "sv_SE", "sv", "en_US"]
        );
        // none installed that hunspell reads: enchant may have others
        assert_eq!(checked(&["fi_FI", "fi", "C"], &["en_US"]), ["fi_FI", "fi"]);
        assert!(checked(&["C"], &["en_US"]).is_empty());
    }
}
