//! A `nektar-server` on another machine, which the window can open on instead of this computer's
//! own: the user names it in Settings (General, "Remote server"), which keeps it in `app.json`
//! in the app's config folder (`~/.config/io.github.ciddan.nektar/app.json`):
//!
//! ```json
//! { "remote": true, "server": "https://nektar.example.dev" }
//! ```
//!
//! or with `NEKTAR_SERVER`, which wins over the file; set but empty, it means this computer's.
//! The server there answers to that name when it's started with `--allow-host` naming it
//! (docs/remote-server.md).
//!
//! On Windows this is the only way the app runs, as the server itself needs Linux; the file is in
//! `%APPDATA%\io.github.ciddan.nektar`.

use std::error::Error;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Url};

use crate::HAS_SERVER;

/// How long a server elsewhere has to answer before the app says it can't reach it.
const ANSWER_WITHIN: Duration = Duration::from_secs(8);

/// The app's own settings, in `app.json`.
#[derive(Serialize, Deserialize, Default)]
struct Settings {
    /// whether the window opens on the server elsewhere; without it, it does when one is named
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote: Option<bool>,
    /// a server elsewhere, by its address, kept while remote mode is off
    #[serde(default)]
    server: Option<String>,
}

impl Settings {
    fn is_remote(&self) -> bool {
        self.remote
            .unwrap_or_else(|| self.server.as_deref().is_some_and(|s| !s.trim().is_empty()))
    }
}

/// `NEKTAR_SERVER`, when it's set: it wins over the setting.
fn from_env() -> Result<Option<String>, String> {
    std::env::var_os("NEKTAR_SERVER")
        .map(|named| {
            named
                .into_string()
                .map_err(|_| "NEKTAR_SERVER isn't text".to_owned())
        })
        .transpose()
}

/// The server the user named, by its origin; None for this computer's own. An error says why
/// the setting can't be used.
pub fn chosen(app: &AppHandle) -> Result<Option<Url>, String> {
    if let Some(named) = from_env()? {
        return server_url(&named).map_err(|why| format!("NEKTAR_SERVER: {why}"));
    }
    let (file, settings) = read_settings(app)?;
    if !settings.is_remote() {
        return Ok(None);
    }
    let named = settings.server.unwrap_or_default();
    server_url(&named).map_err(|why| format!("{}: {why}", file.display()))
}

/// How to name a server elsewhere without the page's Settings, for when no page is open.
pub fn how_to_name(app: &AppHandle) -> String {
    let file = app.path().app_config_dir().map_or_else(
        |_| "app.json in Nektar's config folder".to_owned(),
        |dir| dir.join("app.json").display().to_string(),
    );
    format!(
        "Name the server in {file}:\n\n\
         {{ \"remote\": true, \"server\": \"https://nektar.example.dev\" }}\n\n\
         or in the environment variable NEKTAR_SERVER, then start Nektar again."
    )
}

/// `app.json`, and what it says; the defaults when there's none.
fn read_settings(app: &AppHandle) -> Result<(std::path::PathBuf, Settings), String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("Nektar has no config folder: {e}"))?;
    let file = dir.join("app.json");
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((file, Settings::default()));
        }
        Err(e) => return Err(format!("{} can't be read: {e}", file.display())),
    };
    let settings = serde_json::from_str(&text)
        .map_err(|e| format!("{} isn't the JSON Nektar expects: {e}", file.display()))?;
    Ok((file, settings))
}

/// The setting, as Settings shows it.
#[derive(Serialize)]
pub struct ServerSetting {
    remote: bool,
    /// the server elsewhere, as the user wrote it; kept while remote mode is off
    address: String,
    /// `NEKTAR_SERVER`, which wins over the setting
    env: Option<String>,
}

/// The page's Settings: the setting as `app.json` has it.
#[tauri::command]
pub fn server_setting(app: AppHandle) -> Result<ServerSetting, String> {
    let (_, settings) = read_settings(&app)?;
    Ok(ServerSetting {
        remote: settings.is_remote(),
        address: settings.server.clone().unwrap_or_default(),
        env: from_env().ok().flatten(),
    })
}

/// The page's Settings: opens the window on the server elsewhere, or on this computer's own,
/// from now on. A server elsewhere must answer first. The app saves the choice in `app.json`
/// and starts again with it, which stops this computer's server if it was running.
#[tauri::command]
pub async fn switch_server(app: AppHandle, remote: bool, address: String) -> Result<(), String> {
    if !remote && !HAS_SERVER {
        return Err(crate::NO_SERVER.to_owned());
    }
    let address = address.trim().to_owned();
    if remote {
        let server = server_url(&address)?.ok_or(
            "Write the address of Nektar on the other machine, such as https://nektar.example.dev",
        )?;
        ask(&server).await?;
    } else if !address.is_empty() {
        server_url(&address)?;
    }
    let (file, _) = read_settings(&app)?;
    let settings = Settings {
        remote: Some(remote),
        server: Some(address).filter(|a| !a.is_empty()),
    };
    write_settings(&file, &settings)
        .map_err(|e| format!("Nektar couldn't save {}: {e}", file.display()))?;
    app.request_restart();
    Ok(())
}

/// Writes the settings whole, so a crash leaves the old file or the new one.
fn write_settings(file: &std::path::Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)? + "\n";
    let partial = file.with_extension("json.part");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, file)
}

/// A server's address as the user writes it (`https://nektar.example.dev`, or just the name,
/// which means https), as its origin; None when it's empty.
fn server_url(named: &str) -> Result<Option<Url>, String> {
    let named = named.trim();
    if named.is_empty() {
        return Ok(None);
    }
    let written = if named.contains("://") {
        named.to_owned()
    } else {
        format!("https://{named}")
    };
    let url = Url::parse(&written).map_err(|e| format!("{named:?} isn't an address: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(format!(
            "{named:?} isn't the address of a web server, such as https://nektar.example.dev"
        ));
    }
    let origin = url.origin().ascii_serialization();
    Url::parse(&origin)
        .map(Some)
        .map_err(|e| format!("{named:?}: {e}"))
}

/// What a server says of itself at `/server`.
#[derive(Deserialize)]
struct Answer {
    hostname: Option<String>,
}

/// Asks the server whether it answers, and its machine's name; or says why it can't be used.
pub async fn ask(server: &Url) -> Result<Option<String>, String> {
    let host = server.host_str().unwrap_or_default();
    let client = reqwest::Client::builder()
        .timeout(ANSWER_WITHIN)
        .build()
        .map_err(|e| format!("Nektar can't make requests: {}", chain(&e)))?;
    let url = server.join("/server").map_err(|e| e.to_string())?;
    // as the page it opens asks: the page needs no app key, through a proxy too
    let reply = client
        .get(url)
        .header("X-Nektar-UI", "1")
        .send()
        .await
        .map_err(|e| format!("{server} doesn't answer: {}", chain(&e)))?;
    let status = reply.status();
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(format!(
            "{server} answers, but not to the name {host}. Start nektar-server there with \
             --allow-host {host}."
        ));
    }
    if !status.is_success() {
        return Err(format!(
            "{server} answered {status} where Nektar's server says what it is. Is it a \
             nektar-server, as new as this app?"
        ));
    }
    let text = reply
        .text()
        .await
        .map_err(|e| format!("{server} stopped answering: {}", chain(&e)))?;
    let answer: Answer = serde_json::from_str(&text).map_err(|_| {
        format!("{server} answers, but not as Nektar's server does. Is it a nektar-server?")
    })?;
    Ok(answer.hostname.filter(|name| !name.is_empty()))
}

/// An error with its causes, which say more than reqwest's own message ("error sending
/// request").
fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(e) = cause {
        text += &format!(": {e}");
        cause = e.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_named_by_its_origin() {
        let origin = |named: &str| server_url(named).unwrap().map(|url| url.to_string());
        assert_eq!(
            origin("https://nektar.example.dev"),
            Some("https://nektar.example.dev/".to_owned())
        );
        assert_eq!(
            origin(" nektar.example.dev "),
            Some("https://nektar.example.dev/".to_owned())
        );
        assert_eq!(
            origin("http://tower:8790/chat?x=1"),
            Some("http://tower:8790/".to_owned())
        );
        assert_eq!(origin(""), None);
        assert!(server_url("ftp://nektar.example.dev").is_err());
        assert!(server_url("https://").is_err());
    }

    #[test]
    fn a_named_server_is_used_unless_remote_mode_is_off() {
        let settings = |json: &str| serde_json::from_str::<Settings>(json).unwrap().is_remote();
        assert!(settings(r#"{"server": "https://nektar.example.dev"}"#));
        assert!(settings(
            r#"{"remote": true, "server": "https://nektar.example.dev"}"#
        ));
        assert!(!settings(
            r#"{"remote": false, "server": "https://nektar.example.dev"}"#
        ));
        assert!(!settings(r#"{"server": " "}"#));
        assert!(!settings("{}"));
    }
}
