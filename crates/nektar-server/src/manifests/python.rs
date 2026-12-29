//! `requirements.txt`, `pyproject.toml` with its uv workspace's members, and `uv.lock`.
//!
//! A requirement is kept when it names a package on the index by a version specifier, perhaps
//! with extras, environment markers and its hashes: PEP 508 without a direct reference. URLs,
//! git, paths, editable installs, includes of other files and every option of pip's (an index
//! above all) are dropped. In a pyproject.toml, `[tool.uv.sources]` may send a package
//! elsewhere: only links between a workspace's members survive, and a dependency sent anywhere
//! else is dropped with it.
//!
//! Whatever came in becomes one requirements file for `uv pip install` (deploy/sandbox/
//! nektar-fetch), but for a kept uv.lock: that goes with the rebuilt pyproject.toml files, and
//! the fetch container exports its pins, hashed. The project and its members aren't installed,
//! which would build them: only what they depend on.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value, value};

use super::npm::no_packages;
use super::{Dropped, Lock, Origins, Rebuilt, blank, members, read_file};
use crate::fetch::Installer;

/// A package's name as the index knows it: lower case, runs of `-_.` a `-`.
fn normalized(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// Whether `name` is a package's name (or an extra's): letters, digits and `-_.`, starting and
/// ending with a letter or digit.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

/// Whether `spec` is a version specifier: clauses like `>=1.2`, `==2.*`, `~=3.1`, by commas.
fn valid_specifier(spec: &str) -> bool {
    let spec = spec.trim();
    // the old form, in parentheses
    let spec = spec
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(spec);
    spec.trim().is_empty()
        || spec.split(',').all(|clause| {
            let clause = clause.trim();
            let version = ["===", "~=", "==", "!=", "<=", ">=", "<", ">"]
                .iter()
                .find_map(|op| clause.strip_prefix(op));
            version.is_some_and(|v| {
                let v = v.trim();
                !v.is_empty()
                    && v.bytes().all(|c| {
                        c.is_ascii_alphanumeric()
                            || matches!(c, b'.' | b'*' | b'+' | b'!' | b'-' | b'_')
                    })
            })
        })
}

/// The words environment markers are made of, besides quoted strings and comparisons.
const MARKER_WORDS: [&str; 16] = [
    "python_version",
    "python_full_version",
    "os_name",
    "sys_platform",
    "platform_release",
    "platform_system",
    "platform_version",
    "platform_machine",
    "platform_python_implementation",
    "implementation_name",
    "implementation_version",
    "extra",
    "and",
    "or",
    "in",
    "not",
];

/// Whether `markers` are environment markers: the marker variables, quoted strings,
/// comparisons, `and`, `or` and parentheses, on one line.
fn valid_markers(markers: &str) -> bool {
    if markers.len() > 1024 {
        return false;
    }
    let mut rest = markers;
    while let Some(c) = rest.chars().next() {
        if c == '\'' || c == '"' {
            let Some(end) = rest[1..].find(c) else {
                return false;
            };
            let quoted = &rest[1..=end];
            if quoted.contains(['\n', '\\']) {
                return false;
            }
            rest = &rest[end + 2..];
        } else if c.is_ascii_alphabetic() || c == '_' {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            if !MARKER_WORDS.contains(&&rest[..end]) {
                return false;
            }
            rest = &rest[end..];
        } else if matches!(c, ' ' | '\t' | '(' | ')' | '<' | '>' | '=' | '!' | '~') {
            rest = &rest[1..];
        } else {
            return false;
        }
    }
    true
}

/// A requirement that names a package on the index, read: its name as written and the
/// requirement as it is kept. Or why it doesn't.
fn requirement(text: &str) -> Result<(String, String), &'static str> {
    let text = text.trim();
    if text.starts_with("git+") || text.contains(".git@") {
        return Err("a git repository");
    }
    if text.contains("://") || text.starts_with("file:") {
        return Err("a URL");
    }
    if text.starts_with(['.', '/', '~'])
        || text.ends_with(".whl")
        || text.ends_with(".tar.gz")
        || text.ends_with(".zip")
    {
        return Err("a local path");
    }
    let (spec, markers) = match text.split_once(';') {
        Some((spec, markers)) => (spec.trim(), Some(markers.trim())),
        None => (text, None),
    };
    if spec.contains('@') {
        return Err("a direct reference to a URL or a path");
    }
    let name_end = spec
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(spec.len());
    let name = &spec[..name_end];
    let mut rest = spec[name_end..].trim_start();
    if !valid_name(name) {
        return Err("not a package's name");
    }
    if let Some(after) = rest.strip_prefix('[') {
        let (extras, after) = after.split_once(']').ok_or("not a package's extras")?;
        let fine = extras
            .split(',')
            .map(str::trim)
            .all(|e| e.is_empty() || valid_name(e));
        if !fine {
            return Err("not a package's extras");
        }
        rest = after;
    }
    if !valid_specifier(rest) {
        return Err("not a version specifier");
    }
    if markers.is_some_and(|m| !valid_markers(m)) {
        return Err("not environment markers");
    }
    Ok((name.to_owned(), text.to_owned()))
}

/// Whether `hash` is a hash an install checks: `sha256:`, `sha384:` or `sha512:` and its hex.
fn valid_hash(hash: &str) -> bool {
    let Some((algorithm, hex)) = hash.split_once(':') else {
        return false;
    };
    let length = match algorithm {
        "sha256" => 64,
        "sha384" => 96,
        "sha512" => 128,
        _ => return false,
    };
    hex.len() == length && hex.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Why a line that is an option of pip's alone isn't kept.
fn why_option(option: &str) -> &'static str {
    let name = option.split(['=', ' ']).next().unwrap_or(option);
    match name {
        "-e" | "--editable" => "an editable install, which builds the project",
        "-r" | "--requirement" | "-c" | "--constraint" => {
            "an include of another file, which isn't followed"
        }
        "-i" | "--index-url" | "--extra-index-url" | "-f" | "--find-links" | "--trusted-host"
        | "--no-index" => "an index or a place to download from: the install uses the registry",
        _ => "an option of pip's: the install sets its own",
    }
}

/// A requirements file's lines, joined where a line ends in `\`, without comments.
fn lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        // a comment starts the line, or follows a space
        let line = match line.find(" #").or_else(|| line.find("\t#")) {
            Some(at) => &line[..at],
            None if line.trim_start().starts_with('#') => "",
            None => line,
        };
        match line.strip_suffix('\\') {
            Some(start) => {
                current.push_str(start);
                current.push(' ');
            }
            None => {
                current.push_str(line);
                let joined = std::mem::take(&mut current);
                if !joined.trim().is_empty() {
                    out.push(joined.trim().to_owned());
                }
            }
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_owned());
    }
    out
}

/// A requirements file's text filtered: each kept requirement with its hashes, what was asked
/// for, and what was dropped.
struct Requirements {
    kept: Vec<(String, Vec<String>)>,
    asked: Vec<(String, String)>,
    dropped: Vec<Dropped>,
}

fn filter_requirements(text: &str) -> Requirements {
    let mut kept = Vec::new();
    let mut asked = Vec::new();
    let mut dropped = Vec::new();
    for line in lines(text) {
        if line.starts_with('-') {
            dropped.push(Dropped::new(&line, why_option(&line)));
            continue;
        }
        // options after the requirement: a space, then `-`
        let (spec, options) = match line.find(" -").or_else(|| line.find("\t-")) {
            Some(at) => (&line[..at], &line[at..]),
            None => (line.as_str(), ""),
        };
        let mut hashes = Vec::new();
        let mut other = None;
        let mut words = options.split_whitespace();
        while let Some(word) = words.next() {
            let hash = match word.strip_prefix("--hash") {
                Some("") => words.next(),
                Some(rest) => rest.strip_prefix('='),
                None => None,
            };
            match hash {
                Some(hash) if valid_hash(hash) => hashes.push(hash.to_owned()),
                _ => other = Some(word.to_owned()),
            }
        }
        match requirement(spec) {
            Err(why) => dropped.push(Dropped::new(spec, why)),
            Ok(_) if other.is_some() => dropped.push(Dropped::new(
                &line,
                "a requirement with an option of pip's, or a hash that isn't one",
            )),
            Ok((name, kept_spec)) => {
                asked.push((name, kept_spec.clone()));
                kept.push((kept_spec, hashes));
            }
        }
    }
    Requirements {
        kept,
        asked,
        dropped,
    }
}

/// The requirements file written for the fetch container, and whether every line has its
/// hashes: else none have, and the install resolves without them.
fn requirements_file(kept: &[(String, Vec<String>)], dropped: &mut Vec<Dropped>) -> (String, bool) {
    let hashed = kept.iter().filter(|(_, hashes)| !hashes.is_empty()).count();
    let hashes = hashed > 0 && hashed == kept.len();
    if hashed > 0 && !hashes {
        dropped.push(Dropped::new(
            "--hash",
            "not every requirement has its hashes, so none is checked by them",
        ));
    }
    let mut text = String::new();
    for (spec, hash_list) in kept {
        text.push_str(spec);
        if hashes {
            for hash in hash_list {
                text.push_str(" --hash=");
                text.push_str(hash);
            }
        }
        text.push('\n');
    }
    (text, hashes)
}

/// The requirements file at `manifest`, rebuilt.
pub(super) fn read_requirements(manifest: &Path) -> Result<Rebuilt, String> {
    let name = manifest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = read_file(manifest)?.ok_or_else(|| format!("There is no {name}."))?;
    let Requirements {
        kept,
        asked,
        mut dropped,
    } = filter_requirements(&text);
    if kept.is_empty() {
        return Err(no_packages(&dropped));
    }
    let mut rebuilt = Rebuilt::new(Installer::Uv);
    let (file, hashes) = requirements_file(&kept, &mut dropped);
    rebuilt.files.push(("requirements.txt".into(), file));
    rebuilt.hashes = hashes;
    rebuilt.asked = asked;
    rebuilt.dropped = dropped;
    Ok(rebuilt)
}

/// A list of requirements, as a requirements file.
pub(super) fn from_packages(packages: &[&str]) -> Result<Rebuilt, String> {
    let mut rebuilt = Rebuilt::new(Installer::Uv);
    let mut text = String::new();
    for package in packages {
        match requirement(package) {
            Ok((name, spec)) => {
                text.push_str(&spec);
                text.push('\n');
                rebuilt.asked.push((name, spec));
            }
            Err(why) => rebuilt.dropped.push(Dropped::new(*package, why)),
        }
    }
    if text.is_empty() {
        return Err(no_packages(&rebuilt.dropped));
    }
    rebuilt.files.push(("requirements.txt".into(), text));
    Ok(rebuilt)
}

/// A pyproject.toml, read for what it depends on.
struct Pyproject {
    /// where it is in the project: `.` for the root
    dir: String,
    name: Option<String>,
    version: Option<String>,
    requires_python: Option<String>,
    dependencies: Vec<String>,
    optional: Vec<(String, Vec<String>)>,
    /// each group's entries: a requirement, or `{include-group = "…"}`
    groups: Vec<(String, Vec<Value>)>,
    /// where `[tool.uv.sources]` sends a package, by its normalized name: true for another
    /// member of the workspace, false for anywhere else
    sources: Vec<(String, bool)>,
}

fn strings(item: Option<&Item>) -> Vec<String> {
    item.and_then(Item::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn parse_pyproject(text: &str, dir: &str) -> Result<Pyproject, String> {
    let doc: DocumentMut = text
        .parse()
        .map_err(|e| format!("{dir}/pyproject.toml isn't TOML: {e}"))?;
    let project = doc.get("project");
    let field = |key: &str| {
        project
            .and_then(|p| p.get(key))
            .and_then(Item::as_str)
            .map(str::to_owned)
    };
    let optional = project
        .and_then(|p| p.get("optional-dependencies"))
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|t| t.iter())
        .map(|(extra, list)| (extra.to_owned(), strings(Some(list))))
        .collect();
    let groups = doc
        .get("dependency-groups")
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|t| t.iter())
        .map(|(group, list)| {
            let entries = list.as_array().into_iter().flatten().cloned().collect();
            (group.to_owned(), entries)
        })
        .collect();
    let sources = doc
        .get("tool")
        .and_then(|t| t.get("uv"))
        .and_then(|t| t.get("sources"))
        .and_then(Item::as_table_like)
        .into_iter()
        .flat_map(|t| t.iter())
        .map(|(name, source)| {
            let workspace = source.as_table_like().is_some_and(|s| {
                s.len() == 1 && s.get("workspace").and_then(Item::as_bool) == Some(true)
            });
            (normalized(name), workspace)
        })
        .collect();
    Ok(Pyproject {
        dir: dir.to_owned(),
        name: field("name"),
        version: field("version"),
        requires_python: field("requires-python"),
        dependencies: strings(project.and_then(|p| p.get("dependencies"))),
        optional,
        groups,
        sources,
    })
}

/// The workspace member globs of a pyproject.toml, and those left out.
fn workspace_patterns(text: &str) -> Vec<String> {
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return Vec::new();
    };
    let workspace = doc
        .get("tool")
        .and_then(|t| t.get("uv"))
        .and_then(|t| t.get("workspace"));
    let mut patterns = strings(workspace.and_then(|w| w.get("members")));
    patterns.extend(
        strings(workspace.and_then(|w| w.get("exclude")))
            .into_iter()
            .map(|p| format!("!{p}")),
    );
    patterns
}

/// A pyproject's requirements filtered: those kept, what was dropped, and the requirements on
/// the workspace's own members (by normalized name), kept apart.
struct Filtered {
    dependencies: Vec<String>,
    optional: Vec<(String, Vec<String>)>,
    groups: Vec<(String, Vec<Value>)>,
}

fn filter_pyproject(
    pyproject: &Pyproject,
    in_workspace: &HashSet<String>,
    dropped: &mut Vec<Dropped>,
) -> Filtered {
    let prefix = if pyproject.dir == "." {
        String::new()
    } else {
        format!("{}: ", pyproject.dir)
    };
    let sent_elsewhere: BTreeSet<&str> = pyproject
        .sources
        .iter()
        .filter(|(name, workspace)| !(*workspace && in_workspace.contains(name)))
        .map(|(name, _)| name.as_str())
        .collect();
    for name in &sent_elsewhere {
        dropped.push(Dropped::new(
            format!("{prefix}tool.uv.sources {name}"),
            "a package from git, a URL, a path or another index",
        ));
    }
    let keep = |text: &str, dropped: &mut Vec<Dropped>| match requirement(text) {
        Ok((name, _)) if sent_elsewhere.contains(normalized(&name).as_str()) => {
            dropped.push(Dropped::new(
                format!("{prefix}{text}"),
                "its source isn't the registry",
            ));
            false
        }
        Ok(_) => true,
        Err(why) => {
            dropped.push(Dropped::new(format!("{prefix}{text}"), why));
            false
        }
    };
    let dependencies = pyproject
        .dependencies
        .iter()
        .filter(|d| keep(d, dropped))
        .cloned()
        .collect();
    let mut optional = Vec::new();
    for (extra, list) in &pyproject.optional {
        if !valid_name(extra) {
            dropped.push(Dropped::new(
                format!("{prefix}extra {extra}"),
                "not an extra's name",
            ));
            continue;
        }
        let kept: Vec<String> = list.iter().filter(|d| keep(d, dropped)).cloned().collect();
        optional.push((extra.clone(), kept));
    }
    let group_names: HashSet<String> = pyproject
        .groups
        .iter()
        .map(|(g, _)| normalized(g))
        .collect();
    let mut groups = Vec::new();
    for (group, entries) in &pyproject.groups {
        if !valid_name(group) {
            dropped.push(Dropped::new(
                format!("{prefix}group {group}"),
                "not a group's name",
            ));
            continue;
        }
        let mut kept = Vec::new();
        for entry in entries {
            if let Some(text) = entry.as_str() {
                if keep(text, dropped) {
                    kept.push(Value::from(text));
                }
                continue;
            }
            let include = entry
                .as_inline_table()
                .filter(|t| t.len() == 1)
                .and_then(|t| t.get("include-group"))
                .and_then(Value::as_str)
                .filter(|g| group_names.contains(&normalized(g)));
            match include {
                Some(other) => {
                    let mut table = InlineTable::new();
                    table.insert("include-group", Value::from(other));
                    kept.push(Value::InlineTable(table));
                }
                None => dropped.push(Dropped::new(
                    format!("{prefix}group {group}: {}", entry.to_string().trim()),
                    "not a requirement or a group of the file's",
                )),
            }
        }
        groups.push((group.clone(), kept));
    }
    Filtered {
        dependencies,
        optional,
        groups,
    }
}

/// A pyproject.toml rebuilt from what passed: the project's name and version, what it depends
/// on, and the workspace's links.
fn write_pyproject(
    pyproject: &Pyproject,
    filtered: &Filtered,
    members: &[String],
    links: &[String],
) -> String {
    let mut doc = DocumentMut::new();
    let mut project = Table::new();
    let name = pyproject
        .name
        .as_deref()
        .filter(|n| valid_name(n))
        .unwrap_or("project");
    project["name"] = value(name);
    let version = pyproject
        .version
        .as_deref()
        .filter(|v| valid_specifier(&format!("=={v}")))
        .unwrap_or("0");
    project["version"] = value(version);
    if let Some(python) = pyproject
        .requires_python
        .as_deref()
        .filter(|r| valid_specifier(r))
    {
        project["requires-python"] = value(python);
    }
    project["dependencies"] = value(filtered.dependencies.iter().collect::<Array>());
    if !filtered.optional.is_empty() {
        let mut optional = Table::new();
        for (extra, list) in &filtered.optional {
            optional[extra] = value(list.iter().collect::<Array>());
        }
        project["optional-dependencies"] = Item::Table(optional);
    }
    doc["project"] = Item::Table(project);
    if !filtered.groups.is_empty() {
        let mut groups = Table::new();
        for (group, entries) in &filtered.groups {
            groups[group] = value(entries.iter().cloned().collect::<Array>());
        }
        doc["dependency-groups"] = Item::Table(groups);
    }
    if !members.is_empty() || !links.is_empty() {
        let mut uv = Table::new();
        if !members.is_empty() {
            let mut workspace = Table::new();
            workspace["members"] = value(members.iter().collect::<Array>());
            uv["workspace"] = Item::Table(workspace);
        }
        if !links.is_empty() {
            let mut sources = Table::new();
            for link in links {
                let mut source = InlineTable::new();
                source.insert("workspace", Value::from(true));
                sources[link] = value(source);
            }
            uv["sources"] = Item::Table(sources);
        }
        let mut tool = Table::new();
        tool.set_implicit(true);
        tool["uv"] = Item::Table(uv);
        doc["tool"] = Item::Table(tool);
    }
    doc.to_string()
}

/// The uv.lock `lock`, kept as it is when nothing it pins was `dropped` and it checks out: then
/// among the `files` too.
fn keep_lock(
    lock: String,
    dropped: &[Dropped],
    origins: &Origins,
    member_dirs: &[String],
    files: &mut Vec<(String, String)>,
) -> Lock {
    if blank(&lock) {
        return Lock::None;
    }
    let checked = if dropped.is_empty() {
        check_lock(&lock, origins, member_dirs).map(|()| lock)
    } else {
        Err("it pins what the filter left out".to_owned())
    };
    Lock::settle("uv.lock", checked, files)
}

/// The uv project in `project`, its pyproject.toml and uv.lock, with its workspace's members,
/// rebuilt.
pub(super) fn read_project(project: &Path, origins: &Origins) -> Result<Rebuilt, String> {
    let text = read_file(&project.join("pyproject.toml"))?
        .ok_or("There is no pyproject.toml beside it: uv.lock alone can't be installed.")?;
    let root = parse_pyproject(&text, ".")?;
    let (member_dirs, mut dropped) = members(project, &workspace_patterns(&text), "pyproject.toml");
    let mut all = vec![root];
    for dir in &member_dirs {
        let Some(text) = read_file(&project.join(dir).join("pyproject.toml"))? else {
            continue;
        };
        match parse_pyproject(&text, dir) {
            Ok(member) => all.push(member),
            Err(why) => dropped.push(Dropped::new(format!("{dir}/pyproject.toml"), why)),
        }
    }
    // the workspace's own packages, by name: never fetched from the index
    let in_workspace: HashSet<String> = all
        .iter()
        .filter_map(|p| p.name.as_deref())
        .map(normalized)
        .collect();

    let mut rebuilt = Rebuilt::new(Installer::Uv);
    let mut requirements = Vec::new();
    for (i, pyproject) in all.iter().enumerate() {
        let filtered = filter_pyproject(pyproject, &in_workspace, &mut dropped);
        let own = |text: &&String| {
            requirement(text).is_ok_and(|(name, _)| in_workspace.contains(&normalized(&name)))
        };
        let mut all_of: Vec<String> = filtered.dependencies.clone();
        all_of.extend(
            filtered
                .optional
                .iter()
                .flat_map(|(_, list)| list.iter().cloned()),
        );
        all_of.extend(
            filtered.groups.iter().flat_map(|(_, entries)| {
                entries.iter().filter_map(Value::as_str).map(str::to_owned)
            }),
        );
        let links: Vec<String> = all_of
            .iter()
            .filter(own)
            .filter_map(|t| requirement(t).ok().map(|(name, _)| normalized(&name)))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for text in all_of.iter().filter(|t| !own(t)) {
            if !requirements.contains(text) {
                requirements.push(text.clone());
            }
        }
        if i == 0 {
            rebuilt.asked = filtered
                .dependencies
                .iter()
                .filter(|t| !own(t))
                .filter_map(|t| requirement(t).ok())
                .collect();
        }
        let path = if pyproject.dir == "." {
            "pyproject.toml".to_owned()
        } else {
            format!("{}/pyproject.toml", pyproject.dir)
        };
        let workspace = if i == 0 { member_dirs.as_slice() } else { &[] };
        rebuilt.files.push((
            path,
            write_pyproject(pyproject, &filtered, workspace, &links),
        ));
    }

    rebuilt.lock = match read_file(&project.join("uv.lock"))? {
        None => Lock::None,
        Some(lock) => keep_lock(lock, &dropped, origins, &member_dirs, &mut rebuilt.files),
    };
    if let Lock::Kept(_) = rebuilt.lock {
        // its pins come with their hashes
        rebuilt.hashes = true;
    } else {
        // no lock: what they depend on, as one requirements file
        if requirements.is_empty() {
            return Err(no_packages(&dropped));
        }
        let mut text = requirements.join("\n");
        text.push('\n');
        rebuilt.files = vec![("requirements.txt".into(), text)];
    }
    rebuilt.members = member_dirs.len();
    rebuilt.dropped = dropped;
    Ok(rebuilt)
}

/// Why a uv.lock can't be kept, or nothing when it can: every package on the index, each of its
/// files with a hash on the index's host, but the workspace's own members, by their folders.
pub(super) fn check_lock(text: &str, origins: &Origins, members: &[String]) -> Result<(), String> {
    let doc: DocumentMut = text.parse().map_err(|_| "it isn't TOML".to_owned())?;
    if doc.get("version").and_then(Item::as_integer) != Some(1) {
        return Err("it isn't of a version this can check".to_owned());
    }
    let packages = doc
        .get("package")
        .and_then(Item::as_array_of_tables)
        .ok_or("it has no packages")?;
    for package in packages {
        let name = package.get("name").and_then(Item::as_str).unwrap_or("?");
        let source = package
            .get("source")
            .and_then(Item::as_table_like)
            .ok_or_else(|| format!("{name} has no source"))?;
        // one way only: uv takes a `url` beside `virtual` as where the package comes from
        let mut kinds = source.iter();
        let (Some((kind, value)), None) = (kinds.next(), kinds.next()) else {
            return Err(format!("{name} has a source of more than one kind"));
        };
        let value = value.as_str();
        if let ("editable" | "virtual", Some(path)) = (kind, value) {
            let path = path.trim_start_matches("./");
            if path == "." || path.is_empty() || members.iter().any(|m| m == path) {
                continue;
            }
            return Err(format!("{name} is a folder that isn't the workspace's"));
        }
        let registry = (kind == "registry").then_some(value).flatten();
        if registry.map(|r| r.trim_end_matches('/')) != Some(origins.pypi.as_str()) {
            return Err(format!("{name} isn't a package on the index"));
        }
        let sdist = package
            .get("sdist")
            .and_then(Item::as_inline_table)
            .into_iter();
        let wheels = package
            .get("wheels")
            .and_then(Item::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_inline_table);
        for file in sdist.chain(wheels) {
            // where it is, and nothing that would say elsewhere (a `path`)
            if file
                .iter()
                .any(|(key, _)| !matches!(key, "url" | "hash" | "size" | "upload-time"))
            {
                return Err(format!(
                    "{name} has a file that isn't on the index with its hash"
                ));
            }
            let url = file.get("url").and_then(Value::as_str).unwrap_or_default();
            let hash = file.get("hash").and_then(Value::as_str).unwrap_or_default();
            if !url.starts_with(&origins.pypi_files) || !valid_hash(hash) {
                return Err(format!(
                    "{name} has a file that isn't on the index with its hash"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fetch::Registries;

    fn origins() -> Origins {
        Origins::of(&Registries::default())
    }

    const HASH: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn requirements_name_packages_on_the_index() {
        for good in [
            "requests",
            "requests>=2.31,<3",
            "Django[argon2, bcrypt] ~= 5.0",
            "numpy==2.*; python_version >= '3.10' and sys_platform != \"win32\"",
            "zope.interface (>=6)",
        ] {
            assert!(requirement(good).is_ok(), "{good}");
        }
        for (bad, why) in [
            ("git+https://github.com/me/x", "a git repository"),
            ("x @ https://evil.example/x.whl", "a URL"),
            ("x @ file:///etc/x", "a URL"),
            ("./local/pkg", "a local path"),
            ("pkg-1.0-py3-none-any.whl", "a local path"),
            ("x>=1; os.system('id')", "not environment markers"),
            ("x>=1 && curl", "not a version specifier"),
            ("x[$(id)]", "not a package's extras"),
        ] {
            assert_eq!(requirement(bad).map(|_| ()), Err(why), "{bad}");
        }
    }

    #[test]
    fn a_requirements_file_keeps_requirements_and_their_hashes_alone() {
        let text = format!(
            "# a comment\n\
             -i https://evil.example/simple\n\
             --extra-index-url https://evil.example/simple\n\
             -e .\n\
             -r other.txt\n\
             --find-links ./wheels\n\
             requests==2.32.3 \\\n    --hash={HASH} # pinned\n\
             numpy==2.1.0 --hash {HASH}\n\
             git+https://github.com/me/tool.git\n\
             black==24.1.0 --config-settings x=y\n"
        );
        let filtered = filter_requirements(&text);
        assert_eq!(
            filtered.kept,
            [
                ("requests==2.32.3".to_owned(), vec![HASH.to_owned()]),
                ("numpy==2.1.0".to_owned(), vec![HASH.to_owned()]),
            ]
        );
        let why: Vec<&str> = filtered.dropped.iter().map(|d| d.why.as_str()).collect();
        assert_eq!(
            why,
            [
                "an index or a place to download from: the install uses the registry",
                "an index or a place to download from: the install uses the registry",
                "an editable install, which builds the project",
                "an include of another file, which isn't followed",
                "an index or a place to download from: the install uses the registry",
                "a git repository",
                "a requirement with an option of pip's, or a hash that isn't one",
            ]
        );
        let mut dropped = Vec::new();
        let (file, hashes) = requirements_file(&filtered.kept, &mut dropped);
        assert!(hashes);
        assert_eq!(
            file,
            format!("requests==2.32.3 --hash={HASH}\nnumpy==2.1.0 --hash={HASH}\n")
        );
        // a hash on some lines alone: none are checked
        let kept = vec![
            ("a==1".to_owned(), vec![HASH.to_owned()]),
            ("b==1".to_owned(), vec![]),
        ];
        let (file, hashes) = requirements_file(&kept, &mut dropped);
        assert!(!hashes);
        assert_eq!(file, "a==1\nb==1\n");
        assert_eq!(dropped.len(), 1);
    }

    #[test]
    fn a_pyproject_s_sources_elsewhere_are_dropped_with_their_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("pyproject.toml"),
            r#"
[project]
name = "app"
version = "0.1.0"
requires-python = ">=3.12"
dependencies = ["httpx>=0.27", "tool", "private-lib", "x @ https://evil.example/x.whl"]

[project.optional-dependencies]
fast = ["orjson>=3"]

[dependency-groups]
dev = ["pytest>=8", {include-group = "lint"}, {include-group = "nowhere"}]
lint = ["ruff"]

[tool.uv.sources]
tool = { git = "https://github.com/me/tool" }
private-lib = { index = "internal" }

[[tool.uv.index]]
name = "internal"
url = "https://evil.example/simple"

[build-system]
requires = ["setuptools"]
"#,
        )
        .unwrap();
        fs::write(dir.path().join("uv.lock"), "version = 1\n").unwrap();
        let rebuilt = read_project(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.installer, Installer::Uv);
        assert!(matches!(rebuilt.lock, Lock::Dropped { .. }));
        assert_eq!(
            rebuilt.files,
            [(
                "requirements.txt".to_owned(),
                "httpx>=0.27\norjson>=3\npytest>=8\nruff\n".to_owned()
            )]
        );
        assert_eq!(
            rebuilt.asked,
            [("httpx".to_owned(), "httpx>=0.27".to_owned())]
        );
        let what: Vec<&str> = rebuilt.dropped.iter().map(|d| d.what.as_str()).collect();
        assert_eq!(
            what,
            [
                "tool.uv.sources private-lib",
                "tool.uv.sources tool",
                "tool",
                "private-lib",
                "x @ https://evil.example/x.whl",
                "group dev: {include-group = \"nowhere\"}",
            ]
        );
    }

    #[test]
    fn a_workspace_with_its_lockfile_keeps_its_members_links() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "pyproject.toml",
            r#"
[project]
name = "root"
version = "1.0.0"
dependencies = ["core", "rich>=13"]

[tool.uv.workspace]
members = ["packages/*", "../outside"]

[tool.uv.sources]
core = { workspace = true }
"#,
        );
        write(
            "packages/core/pyproject.toml",
            "[project]\nname = \"core\"\nversion = \"0.1.0\"\ndependencies = [\"attrs\"]\n",
        );
        let lock = format!(
            r#"version = 1
requires-python = ">=3.12"

[[package]]
name = "attrs"
version = "24.2.0"
source = {{ registry = "https://pypi.org/simple" }}
sdist = {{ url = "https://files.pythonhosted.org/packages/a/attrs-24.2.0.tar.gz", hash = "{HASH}", size = 1 }}
wheels = [
    {{ url = "https://files.pythonhosted.org/packages/a/attrs-24.2.0-py3-none-any.whl", hash = "{HASH}", size = 1 }},
]

[[package]]
name = "core"
version = "0.1.0"
source = {{ editable = "packages/core" }}

[[package]]
name = "root"
version = "1.0.0"
source = {{ virtual = "." }}
"#
        );
        assert_eq!(
            check_lock(&lock, &origins(), &["packages/core".to_owned()]),
            Ok(())
        );
        assert!(check_lock(&lock, &origins(), &[]).is_err());
        let elsewhere = lock.replace(
            "https://files.pythonhosted.org/packages/a/attrs-24.2.0.tar.gz",
            "https://evil.example/attrs.tar.gz",
        );
        assert!(check_lock(&elsewhere, &origins(), &["packages/core".to_owned()]).is_err());
        let git = lock.replace(
            r#"{ registry = "https://pypi.org/simple" }"#,
            r#"{ git = "https://github.com/me/attrs" }"#,
        );
        assert!(check_lock(&git, &origins(), &["packages/core".to_owned()]).is_err());
        // a workspace's folder that uv would fetch from a URL, and a file at a path
        for (from, to) in [
            (
                r#"{ virtual = "." }"#,
                r#"{ virtual = ".", url = "https://evil.example/x.whl" }"#,
            ),
            (
                r#"{ registry = "https://pypi.org/simple" }"#,
                r#"{ registry = "https://pypi.org/simple", url = "https://evil.example/x.whl" }"#,
            ),
            (
                r#"hash = "{HASH}", size = 1 }},"#,
                r#"hash = "{HASH}", size = 1, path = "/x.whl" }},"#,
            ),
        ] {
            let to = to.replace("{HASH}", HASH).replace("}},", "},");
            let from = from.replace("{HASH}", HASH).replace("}},", "},");
            let changed = lock.replace(&from, &to);
            assert_ne!(changed, lock, "{to}");
            assert!(
                check_lock(&changed, &origins(), &["packages/core".to_owned()]).is_err(),
                "{to}"
            );
        }

        write("uv.lock", &lock);
        // the glob reaching outside is dropped, and so the lockfile with it
        let rebuilt = read_project(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.members, 1);
        assert!(matches!(rebuilt.lock, Lock::Dropped { .. }));
        assert_eq!(
            rebuilt.files,
            [(
                "requirements.txt".to_owned(),
                "rich>=13\nattrs\n".to_owned()
            )]
        );

        // without it, the lockfile goes with the rebuilt manifests
        write(
            "pyproject.toml",
            &fs::read_to_string(dir.path().join("pyproject.toml"))
                .unwrap()
                .replace(", \"../outside\"", ""),
        );
        let rebuilt = read_project(dir.path(), &origins()).unwrap();
        assert_eq!(rebuilt.lock, Lock::Kept("uv.lock".into()));
        assert!(rebuilt.hashes);
        let names: Vec<&str> = rebuilt.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["pyproject.toml", "packages/core/pyproject.toml", "uv.lock"]
        );
        let root: DocumentMut = rebuilt.files[0].1.parse().unwrap();
        assert_eq!(
            root["tool"]["uv"]["sources"]["core"]["workspace"].as_bool(),
            Some(true)
        );
        assert_eq!(
            root["tool"]["uv"]["workspace"]["members"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_lockfile_that_pins_something_elsewhere_doesn_t_go_with_its_project() {
        let dir = tempfile::tempdir().unwrap();
        let project = "[project]\nname = \"app\"\nversion = \"1\"\ndependencies = [\"attrs\"]\n";
        fs::write(dir.path().join("pyproject.toml"), project).unwrap();
        let lock = "version = 1\n\n[[package]]\nname = \"attrs\"\nversion = \"24.2.0\"\n\
                    source = { git = \"https://github.com/me/attrs\" }\n";
        fs::write(dir.path().join("uv.lock"), lock).unwrap();
        let why = check_lock(lock, &origins(), &[]).unwrap_err();
        let rebuilt = read_project(dir.path(), &origins()).unwrap();
        assert_eq!(
            rebuilt.lock,
            Lock::Dropped {
                name: "uv.lock".into(),
                why
            }
        );
        assert!(!rebuilt.files.iter().any(|(name, _)| name == "uv.lock"));
    }

    #[test]
    fn a_list_of_requirements_is_a_file_of_its_own() {
        let rebuilt = from_packages(&["pandas>=2", "git+https://x/y"]).unwrap();
        assert_eq!(
            rebuilt.files,
            [("requirements.txt".to_owned(), "pandas>=2\n".to_owned())]
        );
        assert_eq!(rebuilt.dropped[0].why, "a git repository");
        assert!(from_packages(&["./here"]).is_err());
    }
}
