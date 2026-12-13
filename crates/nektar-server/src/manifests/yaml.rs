//! The YAML of pnpm's and yarn's files: `pnpm-workspace.yaml`, `pnpm-lock.yaml` and yarn 2+'s
//! `yarn.lock`. Block mappings and sequences, plain and quoted scalars, and flow mappings and
//! sequences on one line, which is all those files are written with. Anything else (anchors,
//! tags, multi-line strings) is an error: the file is then read as one that can't be checked,
//! and left out.

/// A value.
#[derive(Debug, Clone, PartialEq)]
pub enum Yaml {
    Null,
    Str(String),
    Seq(Vec<Yaml>),
    /// its entries in their order
    Map(Vec<(String, Yaml)>),
}

impl Yaml {
    /// The value of `key`, in a mapping.
    pub fn get(&self, key: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Yaml::Str(text) => Some(text),
            _ => None,
        }
    }

    /// A mapping's entries; none for anything else.
    pub fn entries(&self) -> &[(String, Yaml)] {
        match self {
            Yaml::Map(entries) => entries,
            _ => &[],
        }
    }

    /// A sequence's items; none for anything else.
    pub fn items(&self) -> &[Yaml] {
        match self {
            Yaml::Seq(items) => items,
            _ => &[],
        }
    }
}

/// A line that says something: how far it is indented, and what it says, without a comment.
struct Line {
    indent: usize,
    text: String,
}

/// Reads a document.
pub fn parse(text: &str) -> Result<Yaml, String> {
    let mut lines: Vec<Line> = Vec::new();
    for line in text.lines() {
        if line[..line.len() - line.trim_start().len()].contains('\t') {
            return Err("a tab in an indentation".to_owned());
        }
        let text = without_comment(line).trim_end().to_owned();
        let trimmed = text.trim_start();
        if trimmed.is_empty() || trimmed == "---" {
            continue;
        }
        if trimmed.starts_with(['&', '*', '!', '|', '>', '%']) {
            return Err(format!("unsupported: {trimmed}"));
        }
        lines.push(Line {
            indent: text.len() - trimmed.len(),
            text: trimmed.to_owned(),
        });
    }
    let mut at = 0;
    let value = block(&mut lines, &mut at, 0)?;
    if at < lines.len() {
        return Err(format!("unexpected: {}", lines[at].text));
    }
    Ok(value)
}

/// A line without its comment: a `#` at its start, or after a space, outside quotes.
fn without_comment(line: &str) -> &str {
    let mut quote = None;
    let mut before = ' ';
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && before.is_whitespace() => return &line[..i],
            None => {}
        }
        before = c;
    }
    line
}

/// The block that starts at line `at`, indented at least `indent`.
fn block(lines: &mut [Line], at: &mut usize, indent: usize) -> Result<Yaml, String> {
    let Some(first) = lines.get(*at) else {
        return Ok(Yaml::Null);
    };
    if first.indent < indent {
        return Ok(Yaml::Null);
    }
    let indent = first.indent;
    if is_item(&first.text) {
        sequence(lines, at, indent)
    } else {
        mapping(lines, at, indent)
    }
}

fn is_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn sequence(lines: &mut [Line], at: &mut usize, indent: usize) -> Result<Yaml, String> {
    let mut items = Vec::new();
    while let Some(line) = lines.get(*at) {
        if line.indent != indent || !is_item(&line.text) {
            break;
        }
        let rest = line.text[1..].trim_start().to_owned();
        if rest.is_empty() {
            *at += 1;
            items.push(block(lines, at, indent + 1)?);
        } else if split_key(&rest).is_some() && !rest.starts_with(['{', '[']) {
            // a mapping that starts on the item's line: read as if it began on a line of its own
            let offset = lines[*at].text.len() - rest.len();
            lines[*at] = Line {
                indent: indent + offset,
                text: rest,
            };
            let inner = lines[*at].indent;
            items.push(mapping(lines, at, inner)?);
        } else {
            items.push(scalar(&rest)?);
            *at += 1;
        }
    }
    Ok(Yaml::Seq(items))
}

fn mapping(lines: &mut [Line], at: &mut usize, indent: usize) -> Result<Yaml, String> {
    let mut entries = Vec::new();
    while let Some(line) = lines.get(*at) {
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err(format!("unexpected indentation: {}", line.text));
        }
        let (key, rest) =
            split_key(&line.text).ok_or_else(|| format!("not a key: {}", line.text))?;
        *at += 1;
        let value = if !rest.is_empty() {
            scalar(&rest)?
        } else {
            match lines.get(*at) {
                Some(next) if next.indent > indent => block(lines, at, indent + 1)?,
                // a sequence may sit at its key's indentation
                Some(next) if next.indent == indent && is_item(&next.text) => {
                    sequence(lines, at, indent)?
                }
                _ => Yaml::Null,
            }
        };
        entries.push((key, value));
    }
    Ok(Yaml::Map(entries))
}

/// A line's key, and what follows it, when it is `key: value` or `key:`.
fn split_key(text: &str) -> Option<(String, String)> {
    if let Some(quote) = text.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let (key, used) = quoted(text, quote).ok()?;
        let rest = text[used..].strip_prefix(':')?;
        if !rest.is_empty() && !rest.starts_with(' ') {
            return None;
        }
        return Some((key, rest.trim().to_owned()));
    }
    let end = text
        .char_indices()
        .find(|&(i, c)| c == ':' && text[i + 1..].chars().next().is_none_or(|n| n == ' '))
        .map(|(i, _)| i)?;
    Some((
        text[..end].trim().to_owned(),
        text[end + 1..].trim().to_owned(),
    ))
}

/// A quoted string at the start of `text`, and how many bytes it took.
fn quoted(text: &str, quote: char) -> Result<(String, usize), String> {
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' if quote == '\'' => {
                if chars.peek().is_some_and(|&(_, n)| n == '\'') {
                    chars.next();
                    value.push('\'');
                } else {
                    return Ok((value, i + 1));
                }
            }
            '"' if quote == '"' => return Ok((value, i + 1)),
            '\\' if quote == '"' => {
                let (_, escaped) = chars.next().ok_or("an escape at the end")?;
                value.push(match escaped {
                    'n' => '\n',
                    't' => '\t',
                    '0' => '\0',
                    other => other,
                });
            }
            c => value.push(c),
        }
    }
    Err("a quote not closed".to_owned())
}

/// A value on one line: quoted, a flow mapping or sequence, or plain.
fn scalar(text: &str) -> Result<Yaml, String> {
    let mut flow = Flow { text, at: 0 };
    let value = flow.value()?;
    if flow.text[flow.at..].trim().is_empty() {
        Ok(value)
    } else {
        Err(format!("unexpected: {text}"))
    }
}

/// Reads flow values: `{a: b, c: [d, e]}`.
struct Flow<'a> {
    text: &'a str,
    at: usize,
}

impl Flow<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn skip_spaces(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    fn value(&mut self) -> Result<Yaml, String> {
        self.skip_spaces();
        match self.rest().chars().next() {
            Some('{') => self.mapping(),
            Some('[') => self.sequence(),
            Some(quote @ ('"' | '\'')) => {
                let (value, used) = quoted(self.rest(), quote)?;
                self.at += used;
                Ok(Yaml::Str(value))
            }
            _ => {
                // plain, to a comma or a closing bracket
                let end = self
                    .rest()
                    .find([',', '}', ']'])
                    .unwrap_or(self.rest().len());
                let plain = self.rest()[..end].trim().to_owned();
                // an anchor, an alias, a tag or a block scalar
                if plain.starts_with(['&', '*', '!', '|', '>']) {
                    return Err(format!("unsupported: {plain}"));
                }
                self.at += end;
                Ok(match plain.as_str() {
                    "" | "~" | "null" => Yaml::Null,
                    _ => Yaml::Str(plain),
                })
            }
        }
    }

    /// A flow mapping's key: quoted, or plain to a `:` and a space (a plain value may have a
    /// `:` in it, as a URL does).
    fn key(&mut self) -> Result<String, String> {
        self.skip_spaces();
        if self.rest().starts_with(['"', '\'']) {
            return match self.value()? {
                Yaml::Str(key) => Ok(key),
                _ => Err("a key that isn't a string".to_owned()),
            };
        }
        let rest = self.rest();
        let bytes = rest.as_bytes();
        let end = (0..bytes.len())
            .find(|&i| match bytes[i] {
                b',' | b'}' | b']' => true,
                b':' => bytes
                    .get(i + 1)
                    .is_none_or(|c| matches!(c, b' ' | b',' | b'}')),
                _ => false,
            })
            .unwrap_or(rest.len());
        let key = rest[..end].trim().to_owned();
        if key.is_empty() || key.starts_with(['&', '*', '!', '{', '[']) {
            return Err(format!("unsupported key: {key}"));
        }
        self.at += end;
        Ok(key)
    }

    fn mapping(&mut self) -> Result<Yaml, String> {
        self.at += 1;
        let mut entries = Vec::new();
        loop {
            self.skip_spaces();
            if self.rest().starts_with('}') {
                self.at += 1;
                return Ok(Yaml::Map(entries));
            }
            let key = self.key()?;
            self.skip_spaces();
            let value = if let Some(after) = self.rest().strip_prefix(':') {
                self.at += self.rest().len() - after.len();
                self.value()?
            } else {
                Yaml::Null
            };
            entries.push((key, value));
            self.skip_spaces();
            match self.rest().chars().next() {
                Some(',') => self.at += 1,
                Some('}') => {}
                _ => return Err("a flow mapping not closed".to_owned()),
            }
        }
    }

    fn sequence(&mut self) -> Result<Yaml, String> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.skip_spaces();
            if self.rest().starts_with(']') {
                self.at += 1;
                return Ok(Yaml::Seq(items));
            }
            items.push(self.value()?);
            self.skip_spaces();
            match self.rest().chars().next() {
                Some(',') => self.at += 1,
                Some(']') => {}
                _ => return Err("a flow sequence not closed".to_owned()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Yaml {
        Yaml::Str(text.to_owned())
    }

    #[test]
    fn a_pnpm_lockfile_reads_as_written() {
        let lock = "lockfileVersion: '9.0'\n\
                    \n\
                    settings:\n  autoInstallPeers: true\n\
                    importers:\n\
                    \n  .:\n    dependencies:\n      '@nektar/greet':\n        specifier: ^2.0.0\n\
                    \x20       version: 2.0.0\n\
                    packages:\n\
                    \n  '@nektar/greet@2.0.0':\n    resolution: {integrity: sha512-abc==}\n\
                    \n  left-pad@1.0.0:  # a comment\n    resolution: {integrity: sha512-x/y+z=}\n\
                    \x20   engines: {node: '>=8'}\n";
        let yaml = parse(lock).unwrap();
        assert_eq!(yaml.get("lockfileVersion"), Some(&s("9.0")));
        let greet = &yaml.get("importers").unwrap().get(".").unwrap();
        assert_eq!(
            greet
                .get("dependencies")
                .unwrap()
                .get("@nektar/greet")
                .unwrap()
                .get("version"),
            Some(&s("2.0.0"))
        );
        let packages = yaml.get("packages").unwrap().entries();
        assert_eq!(packages.len(), 2);
        assert_eq!(
            packages[1].1.get("resolution"),
            Some(&Yaml::Map(vec![("integrity".into(), s("sha512-x/y+z="))]))
        );
        assert_eq!(
            packages[1].1.get("engines").unwrap().get("node"),
            Some(&s(">=8"))
        );
    }

    #[test]
    fn sequences_and_a_yarn_lockfile_read_too() {
        let workspace = "packages:\n  - 'apps/*'\n  - \"!**/test/**\"\n  - libs/core\n\
                         catalog:\n  react: ^19.0.0\n\
                         list:\n- a\n- b: 1\n  c: 2\n";
        let yaml = parse(workspace).unwrap();
        assert_eq!(
            yaml.get("packages").unwrap().items(),
            [s("apps/*"), s("!**/test/**"), s("libs/core")]
        );
        assert_eq!(
            yaml.get("list").unwrap().items()[1],
            Yaml::Map(vec![("b".into(), s("1")), ("c".into(), s("2"))])
        );
        let yarn = "__metadata:\n  version: 8\n  cacheKey: 10c0\n\n\
                    \"@nektar/greet@npm:^2.0.0\":\n  version: 2.0.0\n\
                    \x20 resolution: \"@nektar/greet@npm:2.0.0\"\n\
                    \x20 dependencies:\n    nektar-left-pad: \"npm:^1.0.0\"\n\
                    \x20 checksum: 10c0/abcdef\n  languageName: node\n  linkType: hard\n";
        let yaml = parse(yarn).unwrap();
        let entry = yaml.get("@nektar/greet@npm:^2.0.0").unwrap();
        assert_eq!(entry.get("resolution"), Some(&s("@nektar/greet@npm:2.0.0")));
        assert_eq!(entry.get("checksum"), Some(&s("10c0/abcdef")));
    }

    #[test]
    fn what_isn_t_the_subset_is_an_error() {
        for text in [
            "a: &anchor 1\nb: *anchor\n",
            "a: |\n  text\n",
            "a: 1\n    b: 2\n",
            "a: {b: 1\n",
            "a: 'open\n",
            "a:\n\t- b\n",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }
}
