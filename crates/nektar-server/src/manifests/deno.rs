//! `deno.json` (or `deno.jsonc`), a `package.json` beside it, its workspace's members, and
//! `deno.lock`.
//!
//! The import map is kept entry by entry: `npm:<name>@<range>` and `jsr:@<scope>/<name>@<range>`,
//! and paths within the project. URL imports are dropped (deno.land/x and the like are downloads
//! from anywhere), and so is everything else in the file but what links a workspace's members.
//! `nodeModulesDir` is set to `none`: Deno keeps its npm packages in its own folder
//! (`DENO_DIR`), beside its jsr packages, where a script anywhere in the sandbox finds them.

use std::path::{Component, Path};

use serde_json::{Map, Value, json};

use super::npm::{self, split_at_version, valid_name, valid_range, without_trailing_commas};
use super::{Dropped, Lock, Origins, Rebuilt, members, read_file};
use crate::fetch::Installer;

/// Why an import map's entry isn't one to keep, or none when it is: a package on npm or JSR by
/// a range, perhaps a path within it; or a path within the project, from `dir`, a folder of
/// it.
fn why_not(target: &str, dir: &str) -> Option<&'static str> {
    if let Some(package) = target.strip_prefix("npm:") {
        let package = package.trim_start_matches('/');
        let (name, rest) = split_at_version(package);
        // a path within the package, after its version, or after its name
        let (name, range) = match rest {
            Some(rest) => (name, rest.split_once('/').map_or(rest, |(range, _)| range)),
            None => (name, ""),
        };
        let name = if rest.is_none() && !name.starts_with('@') {
            name.split('/').next().unwrap_or(name)
        } else {
            name
        };
        return (!valid_name(name) || !valid_range(range))
            .then_some("not a package on npm by a version range");
    }
    if let Some(package) = target.strip_prefix("jsr:") {
        let package = package.trim_start_matches('/');
        let (name, rest) = split_at_version(package);
        let range = rest.map_or("", |r| r.split_once('/').map_or(r, |(range, _)| range));
        let scoped = name.strip_prefix('@').and_then(|n| n.split_once('/'));
        let part = |p: &str| {
            !p.is_empty()
                && p.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        };
        let fine =
            scoped.is_some_and(|(scope, name)| part(scope) && part(name)) && valid_range(range);
        return (!fine).then_some("not a package on JSR by a version range");
    }
    if target.starts_with("file:") || target.starts_with('/') {
        return Some("a path outside the project");
    }
    if target.contains("://") || target.starts_with("http:") || target.starts_with("https:") {
        return Some("a URL import, which downloads from anywhere");
    }
    if target.starts_with("./") || target.starts_with("../") {
        return (!inside(dir, target)).then_some("a path outside the project");
    }
    Some("not a package on npm or JSR")
}

/// Whether `path`, from the folder `dir` of the project, stays within it.
fn inside(dir: &str, path: &str) -> bool {
    let mut depth: usize = dir
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .count();
    for part in Path::new(path).components() {
        match part {
            Component::ParentDir if depth == 0 => return false,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => return false,
        }
    }
    true
}

/// JSON with comments and trailing commas, as deno.jsonc may be, without them.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut star = false;
                for c in chars.by_ref() {
                    if star && c == '/' {
                        break;
                    }
                    star = c == '*';
                }
            }
            _ => out.push(c),
        }
    }
    without_trailing_commas(&out)
}

/// A deno.json rebuilt: its import map filtered, what names and exports a workspace member,
/// and its members. `dir` is its folder in the project.
fn rebuild(config: &Value, dir: &str) -> (Map<String, Value>, Vec<Dropped>) {
    let mut out = Map::new();
    let mut dropped = Vec::new();
    if let Some(name) = config["name"].as_str() {
        out.insert("name".into(), json!(name));
    }
    if let Some(version) = config["version"].as_str().filter(|v| valid_range(v)) {
        out.insert("version".into(), json!(version));
    }
    // a member's exports, within it: how the others import it
    let within = |v: &Value| {
        v.as_str()
            .is_some_and(|p| p.starts_with("./") && inside(dir, p))
    };
    match &config["exports"] {
        exports @ Value::String(_) if within(exports) => {
            out.insert("exports".into(), exports.clone());
        }
        Value::Object(map) if map.values().all(within) => {
            out.insert("exports".into(), Value::Object(map.clone()));
        }
        _ => {}
    }
    let mut imports = Map::new();
    for (key, target) in config["imports"].as_object().into_iter().flatten() {
        let text = target.as_str().unwrap_or_default();
        match why_not(text, dir) {
            None => {
                imports.insert(key.clone(), json!(text));
            }
            Some(why) => dropped.push(Dropped::new(format!("{key}: {text}"), why)),
        }
    }
    if !imports.is_empty() {
        out.insert("imports".into(), Value::Object(imports));
    }
    if config.get("scopes").is_some() {
        dropped.push(Dropped::new(
            "scopes",
            "scoped import maps aren't installed",
        ));
    }
    // Deno's npm packages in DENO_DIR, beside its jsr packages
    out.insert("nodeModulesDir".into(), json!("none"));
    (out, dropped)
}

/// The workspace members a deno.json names: folders, or globs of them.
fn workspace_patterns(config: &Value) -> Vec<String> {
    let list = match &config["workspace"] {
        Value::Array(list) => list.clone(),
        Value::Object(o) => o
            .get("members")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    list.iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The Deno project in `project`, its config `name`, rebuilt.
pub(super) fn read(project: &Path, name: &str, origins: &Origins) -> Result<Rebuilt, String> {
    let text = read_file(&project.join(name))?.ok_or_else(|| format!("There is no {name}."))?;
    let config: Value = serde_json::from_str(&without_comments(&text))
        .map_err(|e| format!("{name} isn't JSON: {e}"))?;
    let mut rebuilt = Rebuilt::new(Installer::Deno);
    let (mut root, mut dropped) = rebuild(&config, "");
    let asked: Vec<(String, String)> = root
        .get("imports")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, t)| {
            t.as_str()
                .is_some_and(|t| t.starts_with("npm:") || t.starts_with("jsr:"))
        })
        .map(|(key, target)| (key.clone(), target.as_str().unwrap_or_default().to_owned()))
        .collect();

    let (member_dirs, more) = members(project, &workspace_patterns(&config), "deno.json");
    dropped.extend(more);
    for dir in &member_dirs {
        let path = project.join(dir).join("deno.json");
        let Some(Ok(member)) =
            read_file(&path)?.map(|t| serde_json::from_str::<Value>(&without_comments(&t)))
        else {
            dropped.push(Dropped::new(format!("{dir}/deno.json"), "it isn't JSON"));
            continue;
        };
        let (member, more) = rebuild(&member, dir);
        dropped.extend(more.into_iter().map(|d| Dropped {
            what: format!("{dir}: {}", d.what),
            ..d
        }));
        rebuilt.files.push((
            format!("{dir}/deno.json"),
            serde_json::to_string_pretty(&member).expect("JSON"),
        ));
    }
    if !member_dirs.is_empty() {
        root.insert("workspace".into(), json!(member_dirs));
    }
    rebuilt.files.insert(
        0,
        (
            "deno.json".into(),
            serde_json::to_string_pretty(&root).expect("JSON"),
        ),
    );

    // a package.json beside it, which Deno reads too
    if let Some(text) = read_file(&project.join("package.json"))? {
        let manifest: Value =
            serde_json::from_str(&text).map_err(|e| format!("package.json isn't JSON: {e}"))?;
        let (manifest, more) = npm::rebuild_alone(&manifest);
        dropped.extend(more);
        rebuilt.files.push((
            "package.json".into(),
            serde_json::to_string_pretty(&manifest).expect("JSON"),
        ));
    }

    rebuilt.lock = match read_file(&project.join("deno.lock"))? {
        None => Lock::None,
        Some(text) => {
            // what it pins of the dropped would be fetched all the same
            let checked = if dropped.is_empty() {
                check_lock(&text, origins).map(|()| text)
            } else {
                Err("it pins what the filter left out".to_owned())
            };
            Lock::settle("deno.lock", checked, &mut rebuilt.files)
        }
    };
    rebuilt.dropped = dropped;
    rebuilt.asked = asked;
    rebuilt.members = member_dirs.len();
    Ok(rebuilt)
}

/// Why a deno.lock can't be kept, or nothing when it can: every npm package in it on the
/// registry with its sha512, every jsr package with its hash, and no URL imports.
pub(super) fn check_lock(text: &str, origins: &Origins) -> Result<(), String> {
    let lock: Value = serde_json::from_str(text).map_err(|_| "it isn't JSON".to_owned())?;
    if !matches!(lock["version"].as_str(), Some("4" | "5")) {
        return Err("it is of an older Deno, which this can't check".to_owned());
    }
    for key in ["remote", "redirects"] {
        if lock[key].as_object().is_some_and(|o| !o.is_empty()) {
            return Err("it pins URL imports".to_owned());
        }
    }
    for (package, entry) in lock["npm"].as_object().into_iter().flatten() {
        let hashed = entry["integrity"]
            .as_str()
            .is_some_and(|h| h.starts_with("sha512-"));
        let from_registry = entry["tarball"]
            .as_str()
            .is_none_or(|t| t.starts_with(&origins.npm));
        if !hashed || !from_registry {
            return Err(format!(
                "npm:{package} isn't a package on the registry with its hash"
            ));
        }
    }
    for (package, entry) in lock["jsr"].as_object().into_iter().flatten() {
        let hashed = entry["integrity"]
            .as_str()
            .is_some_and(|h| h.len() >= 64 && h.bytes().all(|c| c.is_ascii_hexdigit()));
        if !hashed {
            return Err(format!(
                "jsr:{package} isn't a package on JSR with its hash"
            ));
        }
    }
    Ok(())
}

/// A list of packages, each `jsr:@scope/name@range` or `npm:name@range`, as a deno.json.
pub(super) fn from_packages(packages: &[&str]) -> Result<Rebuilt, String> {
    let mut rebuilt = Rebuilt::new(Installer::Deno);
    let mut imports = Map::new();
    for package in packages {
        match why_not(package, "") {
            None if package.starts_with("npm:") || package.starts_with("jsr:") => {
                let (name, _) = split_at_version(package[4..].trim_start_matches('/'));
                imports.insert(name.to_owned(), json!(package));
                rebuilt.asked.push((name.to_owned(), (*package).to_owned()));
            }
            _ => rebuilt.dropped.push(Dropped::new(
                *package,
                "not jsr:@scope/name@range or npm:name@range",
            )),
        }
    }
    if imports.is_empty() {
        return Err(npm::no_packages(&rebuilt.dropped));
    }
    let config = json!({"imports": imports, "nodeModulesDir": "none"});
    rebuilt.files.push((
        "deno.json".into(),
        serde_json::to_string_pretty(&config).expect("JSON"),
    ));
    Ok(rebuilt)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fetch::Registries;

    fn origins() -> Origins {
        Origins::of(&Registries::default())
    }

    #[test]
    fn the_import_map_keeps_npm_jsr_and_the_project_s_own_paths() {
        let dir = tempfile::tempdir().unwrap();
        let config = r#"{
            // a comment, as deno.jsonc has
            "imports": {
                "@std/path": "jsr:@std/path@^1.0.0", "chalk": "npm:chalk@5",
                "preact/": "npm:/preact@10.5.13/", "lib/": "./lib/",
                "x": "https://deno.land/x/evil/mod.ts", "y": "http://evil.example/y.ts",
                "outside": "../../etc/", "abs": "file:///etc/passwd", "bare": "chalk",
                "bad": "jsr:not-scoped@1",
            },
            "tasks": {"dev": "deno run -A main.ts"}, "compilerOptions": {"strict": true},
            "nodeModulesDir": "auto", "scopes": {"https://x/": {"a": "b"}}
        }"#;
        fs::write(dir.path().join("deno.jsonc"), config).unwrap();
        let rebuilt = read(dir.path(), "deno.jsonc", &origins()).unwrap();
        let out: Value = serde_json::from_str(&rebuilt.files[0].1).unwrap();
        assert_eq!(
            out,
            json!({"imports": {"@std/path": "jsr:@std/path@^1.0.0", "chalk": "npm:chalk@5",
                               "preact/": "npm:/preact@10.5.13/", "lib/": "./lib/"},
                   "nodeModulesDir": "none"})
        );
        let why: Vec<(&str, &str)> = rebuilt
            .dropped
            .iter()
            .map(|d| (d.what.as_str(), d.why.as_str()))
            .collect();
        assert_eq!(
            why,
            [
                (
                    "x: https://deno.land/x/evil/mod.ts",
                    "a URL import, which downloads from anywhere"
                ),
                (
                    "y: http://evil.example/y.ts",
                    "a URL import, which downloads from anywhere"
                ),
                ("outside: ../../etc/", "a path outside the project"),
                ("abs: file:///etc/passwd", "a path outside the project"),
                ("bare: chalk", "not a package on npm or JSR"),
                (
                    "bad: jsr:not-scoped@1",
                    "not a package on JSR by a version range"
                ),
                ("scopes", "scoped import maps aren't installed"),
            ]
        );
        assert_eq!(rebuilt.asked.len(), 3);
    }

    #[test]
    fn a_lockfile_with_a_url_import_or_a_tarball_elsewhere_is_left_out() {
        let lock = json!({
            "version": "5",
            "specifiers": {"jsr:@std/path@^1": "1.1.6", "npm:chalk@5": "5.6.2"},
            "jsr": {"@std/path@1.1.6": {"integrity": "a".repeat(64)}},
            "npm": {"chalk@5.6.2": {"integrity": "sha512-abc"}},
        });
        assert_eq!(check_lock(&lock.to_string(), &origins()), Ok(()));
        let mut remote = lock.clone();
        remote["remote"] = json!({"https://deno.land/x/a.ts": "abc"});
        assert_eq!(
            check_lock(&remote.to_string(), &origins()),
            Err("it pins URL imports".into())
        );
        let mut elsewhere = lock.clone();
        elsewhere["npm"]["chalk@5.6.2"]["tarball"] = json!("https://evil.example/chalk.tgz");
        assert!(check_lock(&elsewhere.to_string(), &origins()).is_err());
        let mut unhashed = lock;
        unhashed["jsr"]["@std/path@1.1.6"] = json!({});
        assert!(check_lock(&unhashed.to_string(), &origins()).is_err());
        assert!(check_lock(r#"{"version": "3"}"#, &origins()).is_err());
    }

    #[test]
    fn a_project_s_lockfile_goes_with_it_only_when_it_checks_out() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, value: Value| {
            fs::write(dir.path().join(name), value.to_string()).unwrap();
        };
        let locks = || {
            let rebuilt = read(dir.path(), "deno.json", &origins()).unwrap();
            let sent = rebuilt.files.into_iter().find(|(n, _)| n == "deno.lock");
            (rebuilt.lock, sent.map(|(_, text)| text))
        };
        let dropped = |why: &str| Lock::Dropped {
            name: "deno.lock".into(),
            why: why.into(),
        };
        write("deno.json", json!({"imports": {"chalk": "npm:chalk@5"}}));
        assert_eq!(locks(), (Lock::None, None));

        let lock = json!({"version": "5", "npm": {"chalk@5.6.2": {"integrity": "sha512-abc"}}});
        write("deno.lock", lock.clone());
        assert_eq!(
            locks(),
            (Lock::Kept("deno.lock".into()), Some(lock.to_string()))
        );
        let mut elsewhere = lock.clone();
        elsewhere["remote"] = json!({"https://deno.land/x/a.ts": "abc"});
        write("deno.lock", elsewhere);
        assert_eq!(locks(), (dropped("it pins URL imports"), None));

        write("deno.lock", lock);
        let away = json!({"imports": {"x": "https://deno.land/x/a.ts"}});
        write("deno.json", away);
        assert_eq!(locks(), (dropped("it pins what the filter left out"), None));
    }

    #[test]
    fn a_workspace_s_members_are_read_within_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "deno.json",
            r#"{"workspace": ["./add", "../escape"], "imports": {"@std/assert": "jsr:@std/assert@1"}}"#,
        );
        write(
            "add/deno.json",
            r#"{"name": "@me/add", "version": "1.0.0", "exports": "./mod.ts",
                "imports": {"evil": "https://evil.example/e.ts"}}"#,
        );
        let rebuilt = read(dir.path(), "deno.json", &origins()).unwrap();
        assert_eq!(rebuilt.members, 1);
        let member: Value = serde_json::from_str(&rebuilt.files[1].1).unwrap();
        assert_eq!(
            member,
            json!({"name": "@me/add", "version": "1.0.0", "exports": "./mod.ts", "nodeModulesDir": "none"})
        );
        let root: Value = serde_json::from_str(&rebuilt.files[0].1).unwrap();
        assert_eq!(root["workspace"], json!(["add"]));
        let what: Vec<&str> = rebuilt.dropped.iter().map(|d| d.what.as_str()).collect();
        assert_eq!(
            what,
            [
                "workspace ../escape",
                "add: evil: https://evil.example/e.ts"
            ]
        );
    }

    #[test]
    fn a_list_of_packages_names_its_registry() {
        let rebuilt = from_packages(&["jsr:@std/path@^1", "npm:chalk@5", "chalk"]).unwrap();
        let config: Value = serde_json::from_str(&rebuilt.files[0].1).unwrap();
        assert_eq!(
            config,
            json!({"imports": {"@std/path": "jsr:@std/path@^1", "chalk": "npm:chalk@5"},
                   "nodeModulesDir": "none"})
        );
        assert_eq!(rebuilt.dropped[0].what, "chalk");
    }
}
