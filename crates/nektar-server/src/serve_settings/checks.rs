//! What more than one section checks of its settings.

use url::Url;

/// Whether `url` is a web address; if not, why not.
pub fn check_address(url: &str) -> Result<(), String> {
    let parsed = Url::parse(url).map_err(|e| format!("{url:?} is not a URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(format!("{url:?} is not an http:// or https:// address"));
    }
    Ok(())
}

/// Extra arguments, split as a shell would; `refused` says why an option can't be one.
pub fn extra_words(
    extra_args: &str,
    refused: impl Fn(&str) -> Option<&'static str>,
) -> Result<Vec<String>, String> {
    let words = shell_words::split(extra_args)
        .map_err(|_| "The extra arguments have an unclosed quote.".to_owned())?;
    for word in &words {
        let option = word.split('=').next().unwrap_or_default();
        if let Some(why) = refused(option) {
            return Err(format!("{option} can't be an extra argument. {why}."));
        }
    }
    Ok(words)
}
