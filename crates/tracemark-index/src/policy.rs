//! The change-guard policy file, `.tracemark/policy.toml`.
//!
//! This is a TOML subset: assignments, double-quoted strings, integers and
//! arrays of strings, plus `#` comments. The `architecture` value may be an
//! array of inline tables. Other tables, single quotes and other forms are
//! rejected. A file this parser does not understand must not be read as an
//! empty allow-list or as a passed architecture check.

use std::collections::{BTreeMap, BTreeSet};

/// Path of the policy, relative to the project root, `/` separated.
pub const POLICY_PATH: &str = ".tracemark/policy.toml";
/// The only policy version this build applies.
pub const POLICY_VERSION: u64 = 1;
/// Upper bound so a huge pattern list cannot dominate the check.
/// shortcut: raise this if a real policy needs more rules.
const MAX_PATTERNS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Warn,
    Enforce,
}

#[derive(Debug, Clone)]
pub(crate) struct Pattern {
    raw: String,
    segments: Vec<String>,
    /// A trailing `/` matches the path itself and anything under it.
    directory: bool,
}

/// Severity written on an architecture rule. The policy mode still decides
/// whether a new violation blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchSeverity {
    High,
    Medium,
    Info,
}

impl ArchSeverity {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Info => "info",
        }
    }
}

/// One architecture restriction from the trusted policy.
/// `from` is the importer path. `to` is the resolved target path.
#[derive(Debug, Clone)]
pub(crate) struct ArchRule {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) severity: ArchSeverity,
    pub(crate) from: Pattern,
    pub(crate) to: Pattern,
    pub(crate) except_from: Option<Pattern>,
    pub(crate) except_to: Option<Pattern>,
}

impl Pattern {
    pub(crate) fn raw(&self) -> &str {
        &self.raw
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Policy {
    pub(crate) version: u64,
    pub(crate) mode: Mode,
    pub(crate) baseline: Option<String>,
    allowed: Vec<Pattern>,
    protected: Vec<Pattern>,
    exclude: Vec<Pattern>,
    exceptions: Vec<Pattern>,
    pub(crate) architecture: Vec<ArchRule>,
}

/// How one path relates to the trusted policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Class {
    /// The policy file. It is never allowed, excluded or excepted.
    Policy,
    Protected {
        pattern: String,
    },
    Excepted {
        protected: String,
        exception: String,
    },
    Excluded {
        pattern: String,
    },
    Allowed {
        pattern: String,
    },
    Outside,
    /// Not a relative path inside the project. `collapsed_protected` is set
    /// when folding `.` and `..` stays inside the root and hits a protected
    /// pattern. The path is still not treated as allowed.
    Unsafe {
        collapsed_protected: Option<String>,
    },
    /// No trusted policy. The path was not authorised.
    NotAuthorised,
}

impl Class {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Protected { .. } => "protected",
            Self::Excepted { .. } => "excepted",
            Self::Excluded { .. } => "excluded",
            Self::Allowed { .. } => "in-scope",
            Self::Outside => "outside-scope",
            Self::Unsafe { .. } => "unsafe",
            Self::NotAuthorised => "not-authorised",
        }
    }
}

pub(crate) fn parse_policy(text: &str) -> Result<Policy, String> {
    if text.starts_with('\u{feff}') {
        return Err("a byte order mark is not supported".into());
    }
    if text.contains('\0') {
        return Err("a NUL byte is not supported".into());
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut line = 1usize;
    let mut saw_newline = true;
    let mut values: Vec<(String, Value)> = Vec::new();
    loop {
        let crossed = skip_gap(bytes, &mut i, &mut line)?;
        saw_newline |= crossed;
        if i >= bytes.len() {
            break;
        }
        if !saw_newline {
            return Err(format!(
                "line {line}: expected a new line before the next key"
            ));
        }
        saw_newline = false;
        let key = parse_key(bytes, &mut i, line)?;
        skip_spaces(bytes, &mut i);
        if i >= bytes.len() || bytes[i] != b'=' {
            return Err(format!("line {line}: expected `=` after `{key}`"));
        }
        i += 1;
        skip_spaces(bytes, &mut i);
        let value = parse_value(bytes, &mut i, &mut line)?;
        values.push((key, value));
    }
    build(values)
}

pub(crate) fn judge(policy: Option<&Policy>, raw: &str) -> Class {
    // Windows file names cannot contain `\`, so it is a separator there.
    // Elsewhere it is one character of the name. This does not read the filesystem.
    judge_with(policy, raw, cfg!(windows))
}

pub(crate) fn judge_with(
    policy: Option<&Policy>,
    raw: &str,
    backslash_is_separator: bool,
) -> Class {
    if raw.chars().any(|c| c.is_control()) || (!backslash_is_separator && raw.contains('\\')) {
        return Class::Unsafe {
            collapsed_protected: None,
        };
    }
    let normalized;
    let path = if backslash_is_separator {
        normalized = raw.replace('\\', "/");
        normalized.as_str()
    } else {
        raw
    };
    if !is_safe_relative(path) {
        return unsafe_class(policy, path);
    }
    if path == POLICY_PATH {
        return Class::Policy;
    }
    let Some(policy) = policy else {
        return Class::NotAuthorised;
    };
    classify(policy, path)
}

fn build(values: Vec<(String, Value)>) -> Result<Policy, String> {
    let mut seen = BTreeSet::new();
    let mut version = None;
    let mut mode = Mode::Warn;
    let mut baseline = None;
    let mut allowed = Vec::new();
    let mut protected = Vec::new();
    let mut exclude = Vec::new();
    let mut exceptions = Vec::new();
    let mut architecture = Vec::new();
    for (key, value) in values {
        if !seen.insert(key.clone()) {
            return Err(format!("duplicate key `{key}`"));
        }
        match key.as_str() {
            "version" => {
                let Value::Integer(n) = value else {
                    return Err("`version` must be an integer".into());
                };
                version = Some(n);
            }
            "mode" => {
                let Value::String(text) = value else {
                    return Err("`mode` must be a string, \"warn\" or \"enforce\"".into());
                };
                mode = match text.as_str() {
                    "warn" => Mode::Warn,
                    "enforce" => Mode::Enforce,
                    other => {
                        return Err(format!(
                            "unsupported mode `{other}`; expected \"warn\" or \"enforce\""
                        ));
                    }
                };
            }
            "baseline" => {
                let Value::String(text) = value else {
                    return Err("`baseline` must be a string".into());
                };
                validate_ref(&text)?;
                baseline = Some(text);
            }
            "allowed" => allowed = patterns("allowed", value)?,
            "protected" => protected = patterns("protected", value)?,
            "exclude" => exclude = patterns("exclude", value)?,
            "exceptions" => exceptions = patterns("exceptions", value)?,
            "architecture" => architecture = architecture_rules(value)?,
            other => return Err(format!("unknown key `{other}`")),
        }
    }
    let Some(version) = version else {
        return Err("`version` is required".into());
    };
    if version != POLICY_VERSION {
        return Err(format!(
            "unsupported policy version {version}; this build reads version {POLICY_VERSION} only"
        ));
    }
    let arch_patterns = architecture
        .iter()
        .map(|rule| {
            2 + usize::from(rule.except_from.is_some()) + usize::from(rule.except_to.is_some())
        })
        .sum::<usize>();
    let total = allowed.len() + protected.len() + exclude.len() + exceptions.len() + arch_patterns;
    if total > MAX_PATTERNS {
        return Err(format!("a policy may name at most {MAX_PATTERNS} patterns"));
    }
    conflict(&allowed, &protected, "allowed", "protected")?;
    conflict(&exclude, &protected, "exclude", "protected")?;
    conflict(&allowed, &exclude, "allowed", "exclude")?;
    for pattern in &exceptions {
        if pattern.matches(POLICY_PATH) {
            return Err(format!(
                "exception `{}` matches {POLICY_PATH}; the policy file cannot be excepted",
                pattern.raw
            ));
        }
    }
    Ok(Policy {
        version,
        mode,
        baseline,
        allowed,
        protected,
        exclude,
        exceptions,
        architecture,
    })
}

fn conflict(
    left: &[Pattern],
    right: &[Pattern],
    left_name: &str,
    right_name: &str,
) -> Result<(), String> {
    for pattern in left {
        if right.iter().any(|other| other.raw == pattern.raw) {
            return Err(format!(
                "pattern `{}` is both {left_name} and {right_name}",
                pattern.raw
            ));
        }
    }
    Ok(())
}

fn patterns(name: &str, value: Value) -> Result<Vec<Pattern>, String> {
    let Value::Array(items) = value else {
        return Err(format!("`{name}` must be an array of strings"));
    };
    let mut compiled = Vec::with_capacity(items.len());
    let mut seen = BTreeSet::new();
    for item in items {
        if !seen.insert(item.clone()) {
            return Err(format!("duplicate pattern `{item}` in `{name}`"));
        }
        compiled.push(compile(&item)?);
    }
    Ok(compiled)
}

fn validate_ref(text: &str) -> Result<(), String> {
    if text.is_empty()
        || text.starts_with('-')
        || text.len() > 256
        || text.contains("..")
        || !text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '@'))
    {
        return Err(format!("baseline `{text}` is not a supported git ref"));
    }
    Ok(())
}

fn compile(raw: &str) -> Result<Pattern, String> {
    if raw.is_empty() || raw.len() > 256 {
        return Err(format!("pattern `{raw}` is empty or longer than 256 bytes"));
    }
    if raw.contains('\\') {
        return Err(format!("pattern `{raw}` must use `/`, not `\\`"));
    }
    if raw.starts_with('/') || raw.as_bytes().get(1) == Some(&b':') {
        return Err(format!("pattern `{raw}` must be a relative path"));
    }
    if raw.contains('?') || raw.contains('[') || raw.contains(']') {
        return Err(format!(
            "pattern `{raw}` uses a glob this policy does not support"
        ));
    }
    let directory = raw.ends_with('/');
    let body = raw.trim_end_matches('/');
    if body.is_empty() {
        return Err(format!("pattern `{raw}` is not a path"));
    }
    if directory && body.split('/').any(|segment| segment == "**") {
        return Err(format!(
            "pattern `{raw}` cannot combine a trailing `/` with `**`"
        ));
    }
    let mut segments = Vec::new();
    for segment in body.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(format!("pattern `{raw}` must stay inside the project"));
        }
        if segment.contains("**") && segment != "**" {
            return Err(format!(
                "pattern `{raw}` may use `**` only as a whole segment"
            ));
        }
        if segment.chars().filter(|c| *c == '*').count() > 8 {
            return Err(format!("pattern `{raw}` has too many `*` wildcards"));
        }
        segments.push(segment.to_string());
    }
    Ok(Pattern {
        raw: raw.to_string(),
        segments,
        directory,
    })
}

fn classify(policy: &Policy, path: &str) -> Class {
    if let Some(pattern) = first(&policy.protected, path) {
        if let Some(exception) = first(&policy.exceptions, path) {
            return Class::Excepted {
                protected: pattern.to_string(),
                exception: exception.to_string(),
            };
        }
        return Class::Protected {
            pattern: pattern.to_string(),
        };
    }
    if let Some(pattern) = first(&policy.exclude, path) {
        return Class::Excluded {
            pattern: pattern.to_string(),
        };
    }
    if let Some(pattern) = first(&policy.allowed, path) {
        return Class::Allowed {
            pattern: pattern.to_string(),
        };
    }
    Class::Outside
}

fn unsafe_class(policy: Option<&Policy>, path: &str) -> Class {
    let collapsed_protected = lexical_inside(path).and_then(|collapsed| {
        if collapsed == POLICY_PATH {
            return Some(POLICY_PATH.to_string());
        }
        let policy = policy?;
        match classify(policy, &collapsed) {
            Class::Protected { pattern }
            | Class::Excepted {
                protected: pattern, ..
            } => Some(pattern),
            _ => None,
        }
    });
    Class::Unsafe {
        collapsed_protected,
    }
}

/// Fold `.` and `..`. `None` when the path would leave the project root.
fn lexical_inside(path: &str) -> Option<String> {
    let mut out = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            out.pop()?;
            continue;
        }
        if segment.contains('\0') || segment.contains(':') {
            return None;
        }
        out.push(segment);
    }
    if out.is_empty() {
        return None;
    }
    Some(out.join("/"))
}

fn is_safe_relative(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        return false;
    }
    path.split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn first<'a>(patterns: &'a [Pattern], path: &str) -> Option<&'a str> {
    patterns
        .iter()
        .find(|pattern| pattern.matches(path))
        .map(|pattern| pattern.raw.as_str())
}

impl Pattern {
    pub(crate) fn matches(&self, path: &str) -> bool {
        let parts: Vec<&str> = path.split('/').collect();
        if self.directory {
            return parts.len() >= self.segments.len()
                && self
                    .segments
                    .iter()
                    .zip(&parts)
                    .all(|(pattern, part)| segment_match(part, pattern));
        }
        full_match(&self.segments, &parts)
    }
}

fn full_match(pattern: &[String], parts: &[&str]) -> bool {
    let n = parts.len();
    let m = pattern.len();
    let mut dp = vec![vec![false; m + 1]; n + 1];
    dp[0][0] = true;
    for j in 1..=m {
        if pattern[j - 1] == "**" && dp[0][j - 1] {
            dp[0][j] = true;
        }
    }
    for i in 1..=n {
        for (j, segment) in pattern.iter().enumerate() {
            let j = j + 1;
            if segment == "**" {
                dp[i][j] = dp[i][j - 1] || dp[i - 1][j];
            } else if segment_match(parts[i - 1], segment) {
                dp[i][j] = dp[i - 1][j - 1];
            }
        }
    }
    dp[n][m]
}

fn segment_match(text: &str, pattern: &str) -> bool {
    fn rec(text: &[u8], pattern: &[u8]) -> bool {
        let mut text = text;
        let mut pattern = pattern;
        loop {
            if pattern.is_empty() {
                return text.is_empty();
            }
            if pattern[0] == b'*' {
                if rec(text, &pattern[1..]) {
                    return true;
                }
                if text.is_empty() {
                    return false;
                }
                text = &text[1..];
                continue;
            }
            if text.is_empty() || text[0] != pattern[0] {
                return false;
            }
            text = &text[1..];
            pattern = &pattern[1..];
        }
    }
    rec(text.as_bytes(), pattern.as_bytes())
}

enum Value {
    Integer(u64),
    String(String),
    Array(Vec<String>),
    Rules(Vec<BTreeMap<String, String>>),
}

fn skip_gap(bytes: &[u8], i: &mut usize, line: &mut usize) -> Result<bool, String> {
    let mut newline = false;
    loop {
        while *i < bytes.len() && matches!(bytes[*i], b' ' | b'\t' | b'\n' | b'\r') {
            if bytes[*i] == b'\n' || bytes[*i] == b'\r' {
                newline = true;
                if bytes[*i] == b'\r' && bytes.get(*i + 1) == Some(&b'\n') {
                    *i += 1;
                }
                *line += 1;
            }
            *i += 1;
        }
        if *i < bytes.len() && bytes[*i] == b'#' {
            newline = true;
            while *i < bytes.len() && bytes[*i] != b'\n' && bytes[*i] != b'\r' {
                *i += 1;
            }
            continue;
        }
        break;
    }
    Ok(newline)
}

fn skip_spaces(bytes: &[u8], i: &mut usize) {
    while *i < bytes.len() && matches!(bytes[*i], b' ' | b'\t') {
        *i += 1;
    }
}

fn parse_key(bytes: &[u8], i: &mut usize, line: usize) -> Result<String, String> {
    let start = *i;
    if *i >= bytes.len() || !bytes[*i].is_ascii_alphabetic() && bytes[*i] != b'_' {
        return Err(format!("line {line}: expected a key"));
    }
    *i += 1;
    while *i < bytes.len() && (bytes[*i].is_ascii_alphanumeric() || bytes[*i] == b'_') {
        *i += 1;
    }
    Ok(String::from_utf8_lossy(&bytes[start..*i]).into_owned())
}

fn parse_value(bytes: &[u8], i: &mut usize, line: &mut usize) -> Result<Value, String> {
    if *i >= bytes.len() {
        return Err(format!("line {line}: expected a value"));
    }
    match bytes[*i] {
        b'"' => Ok(Value::String(parse_string(bytes, i, *line)?)),
        b'\'' => Err(format!(
            "line {line}: single-quoted strings are not supported"
        )),
        b'[' => parse_bracket(bytes, i, line),
        b'0'..=b'9' => Ok(Value::Integer(parse_integer(bytes, i, *line)?)),
        found => Err(format!(
            "line {line}: unsupported value starting with '{}'",
            found as char
        )),
    }
}

fn parse_string(bytes: &[u8], i: &mut usize, line: usize) -> Result<String, String> {
    *i += 1;
    let mut out = String::new();
    while *i < bytes.len() {
        let byte = bytes[*i];
        if byte == b'"' {
            *i += 1;
            return Ok(out);
        }
        if byte == b'\n' || byte == b'\r' {
            return Err(format!("line {line}: a string cannot contain a new line"));
        }
        if byte == b'\\' {
            let next = bytes
                .get(*i + 1)
                .copied()
                .ok_or_else(|| format!("line {line}: a string ends in a backslash"))?;
            let decoded = match next {
                b'\\' => '\\',
                b'"' => '"',
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                _ => {
                    return Err(format!("line {line}: unsupported string escape"));
                }
            };
            out.push(decoded);
            *i += 2;
            continue;
        }
        let ch = bytes[*i..]
            .utf8_chunks()
            .next()
            .and_then(|chunk| chunk.valid().chars().next())
            .ok_or_else(|| format!("line {line}: a string is not UTF-8"))?;
        out.push(ch);
        *i += ch.len_utf8();
    }
    Err(format!("line {line}: a string is not closed"))
}

fn parse_bracket(bytes: &[u8], i: &mut usize, line: &mut usize) -> Result<Value, String> {
    *i += 1;
    skip_gap(bytes, i, line)?;
    if *i < bytes.len() && bytes[*i] == b']' {
        *i += 1;
        return Ok(Value::Array(Vec::new()));
    }
    if *i < bytes.len() && bytes[*i] == b'{' {
        return Ok(Value::Rules(parse_rule_tables(bytes, i, line)?));
    }
    Ok(Value::Array(parse_string_items(bytes, i, line)?))
}

/// `[` is already consumed. The next byte is a string or the end.
fn parse_string_items(
    bytes: &[u8],
    i: &mut usize,
    line: &mut usize,
) -> Result<Vec<String>, String> {
    let mut items = Vec::new();
    loop {
        skip_gap(bytes, i, line)?;
        if *i < bytes.len() && bytes[*i] == b']' {
            *i += 1;
            return Ok(items);
        }
        if *i >= bytes.len() || bytes[*i] != b'"' {
            return Err(format!("line {line}: an array may contain only strings"));
        }
        items.push(parse_string(bytes, i, *line)?);
        skip_gap(bytes, i, line)?;
        if *i < bytes.len() && bytes[*i] == b',' {
            *i += 1;
            continue;
        }
        if *i < bytes.len() && bytes[*i] == b']' {
            *i += 1;
            return Ok(items);
        }
        return Err(format!("line {line}: expected `,` or `]` in an array"));
    }
}

/// `[` is already consumed and the next byte is `{`.
fn parse_rule_tables(
    bytes: &[u8],
    i: &mut usize,
    line: &mut usize,
) -> Result<Vec<BTreeMap<String, String>>, String> {
    let mut rules = Vec::new();
    loop {
        skip_gap(bytes, i, line)?;
        if *i < bytes.len() && bytes[*i] == b']' {
            *i += 1;
            return Ok(rules);
        }
        if *i >= bytes.len() || bytes[*i] != b'{' {
            return Err(format!(
                "line {line}: an architecture rule must be an inline table"
            ));
        }
        rules.push(parse_inline_table(bytes, i, line)?);
        skip_gap(bytes, i, line)?;
        if *i < bytes.len() && bytes[*i] == b',' {
            *i += 1;
            continue;
        }
        if *i < bytes.len() && bytes[*i] == b']' {
            *i += 1;
            return Ok(rules);
        }
        return Err(format!(
            "line {line}: expected `,` or `]` after an architecture rule"
        ));
    }
}

fn parse_inline_table(
    bytes: &[u8],
    i: &mut usize,
    line: &mut usize,
) -> Result<BTreeMap<String, String>, String> {
    *i += 1;
    let mut fields = BTreeMap::new();
    loop {
        skip_gap(bytes, i, line)?;
        if *i < bytes.len() && bytes[*i] == b'}' {
            *i += 1;
            return Ok(fields);
        }
        let key = parse_key(bytes, i, *line)?;
        skip_spaces(bytes, i);
        if *i >= bytes.len() || bytes[*i] != b'=' {
            return Err(format!("line {line}: expected `=` after `{key}`"));
        }
        *i += 1;
        skip_spaces(bytes, i);
        if *i >= bytes.len() || bytes[*i] != b'"' {
            return Err(format!(
                "line {line}: architecture field `{key}` must be a string"
            ));
        }
        let value = parse_string(bytes, i, *line)?;
        if fields.insert(key.clone(), value).is_some() {
            return Err(format!("line {line}: duplicate architecture field `{key}`"));
        }
        skip_gap(bytes, i, line)?;
        if *i < bytes.len() && bytes[*i] == b',' {
            *i += 1;
            continue;
        }
        if *i < bytes.len() && bytes[*i] == b'}' {
            *i += 1;
            return Ok(fields);
        }
        return Err(format!(
            "line {line}: expected `,` or `}}` in an architecture rule"
        ));
    }
}

fn architecture_rules(value: Value) -> Result<Vec<ArchRule>, String> {
    let rows = match value {
        Value::Rules(rows) => rows,
        Value::Array(items) if items.is_empty() => return Ok(Vec::new()),
        _ => {
            return Err("`architecture` must be an array of inline tables".into());
        }
    };
    // shortcut: raise this if a real policy needs more architecture rules.
    const MAX_RULES: usize = 100;
    if rows.len() > MAX_RULES {
        return Err(format!(
            "a policy may name at most {MAX_RULES} architecture rules"
        ));
    }
    let mut rules = Vec::with_capacity(rows.len());
    let mut ids = BTreeSet::new();
    for mut row in rows {
        rules.push(one_rule(&mut row, &mut ids)?);
    }
    Ok(rules)
}

fn one_rule(
    row: &mut BTreeMap<String, String>,
    ids: &mut BTreeSet<String>,
) -> Result<ArchRule, String> {
    const KNOWN: &[&str] = &[
        "id",
        "description",
        "severity",
        "from",
        "to",
        "except_from",
        "except_to",
    ];
    if let Some(key) = row.keys().find(|key| !KNOWN.contains(&key.as_str())) {
        return Err(format!("unknown architecture field `{key}`"));
    }
    let id = required_field(row, "id")?;
    let description = required_field(row, "description")?;
    let severity = required_field(row, "severity")?;
    let from = required_field(row, "from")?;
    let to = required_field(row, "to")?;
    let except_from = optional_field(row, "except_from")?;
    let except_to = optional_field(row, "except_to")?;
    if let Some(key) = row.keys().next() {
        return Err(format!("unknown architecture field `{key}`"));
    }
    if !valid_rule_id(&id) {
        return Err(format!(
            "architecture rule id `{id}` must be 1 to 64 letters, digits, `.`, `_` or `-`, starting with a letter or digit"
        ));
    }
    if !ids.insert(id.clone()) {
        return Err(format!("duplicate architecture rule id `{id}`"));
    }
    if description.chars().count() > 200 || description.chars().any(|c| c.is_control()) {
        return Err(format!(
            "architecture rule `{id}` description must be 1 to 200 characters without control characters"
        ));
    }
    let severity = match severity.as_str() {
        "high" => ArchSeverity::High,
        "medium" => ArchSeverity::Medium,
        "info" => ArchSeverity::Info,
        other => {
            return Err(format!(
                "architecture rule `{id}` has unsupported severity `{other}`; expected \"high\", \"medium\" or \"info\""
            ));
        }
    };
    Ok(ArchRule {
        id,
        description,
        severity,
        from: compile(&from)?,
        to: compile(&to)?,
        except_from: except_from.as_deref().map(compile).transpose()?,
        except_to: except_to.as_deref().map(compile).transpose()?,
    })
}

fn required_field(row: &mut BTreeMap<String, String>, key: &str) -> Result<String, String> {
    match row.remove(key) {
        Some(text) if !text.is_empty() => Ok(text),
        _ => Err(format!("architecture rule is missing `{key}`")),
    }
}

fn optional_field(row: &mut BTreeMap<String, String>, key: &str) -> Result<Option<String>, String> {
    match row.remove(key) {
        Some(text) if !text.is_empty() => Ok(Some(text)),
        Some(_) => Err(format!("architecture field `{key}` must not be empty")),
        None => Ok(None),
    }
}

fn valid_rule_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn parse_integer(bytes: &[u8], i: &mut usize, line: usize) -> Result<u64, String> {
    let start = *i;
    while *i < bytes.len() && bytes[*i].is_ascii_digit() {
        *i += 1;
    }
    if *i < bytes.len() && matches!(bytes[*i], b'.' | b'_' | b'e' | b'E') {
        return Err(format!("line {line}: unsupported number"));
    }
    let text = std::str::from_utf8(&bytes[start..*i]).unwrap_or("");
    if text.len() > 1 && text.starts_with('0') {
        return Err(format!("line {line}: a leading zero is not supported"));
    }
    text.parse::<u64>()
        .map_err(|_| format!("line {line}: integer is out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "\
version = 1
mode = \"warn\"
allowed = [\"src/**\"]
protected = [\"src/auth/**\", \"db/**\"]
exclude = [\"dist/**\"]
exceptions = [\"src/auth/README.md\"]
";

    fn policy(text: &str) -> Policy {
        parse_policy(text).unwrap()
    }

    #[test]
    fn stars_do_not_cross_a_slash_and_double_star_does() {
        let one = policy("version = 1\nallowed = [\"src/*\"]\n");
        assert!(matches!(
            judge(Some(&one), "src/a.ts"),
            Class::Allowed { .. }
        ));
        assert!(matches!(judge(Some(&one), "src/a/b.ts"), Class::Outside));
        let nested = policy("version = 1\nallowed = [\"**/*.sql\", \"src/**\"]\n");
        assert!(matches!(
            judge(Some(&nested), "db/permissions.sql"),
            Class::Allowed { .. }
        ));
        assert!(matches!(
            judge(Some(&nested), "a.sql"),
            Class::Allowed { .. }
        ));
        assert!(matches!(
            judge(Some(&nested), "src/nested/a.ts"),
            Class::Allowed { .. }
        ));
    }

    #[test]
    fn a_trailing_slash_matches_the_directory_and_its_children() {
        let parsed = policy("version = 1\nallowed = [\"src/\"]\n");
        assert!(matches!(judge(Some(&parsed), "src"), Class::Allowed { .. }));
        assert!(matches!(
            judge(Some(&parsed), "src/a.ts"),
            Class::Allowed { .. }
        ));
        assert!(matches!(judge(Some(&parsed), "src2"), Class::Outside));
    }

    #[test]
    fn a_traversal_pattern_is_rejected() {
        let error = parse_policy("version = 1\nallowed = [\"../secret\"]\n").unwrap_err();
        assert!(error.contains("inside the project"), "{error}");
    }

    #[test]
    fn an_absolute_pattern_is_rejected() {
        let error = parse_policy("version = 1\nprotected = [\"/etc/passwd\"]\n").unwrap_err();
        assert!(error.contains("relative"), "{error}");
    }

    #[test]
    fn a_backslash_pattern_is_rejected() {
        let error =
            parse_policy("version = 1\nprotected = [\"src\\\\auth\\\\a.ts\"]\n").unwrap_err();
        assert!(error.contains("`/`"), "{error}");
    }

    #[test]
    fn unsupported_glob_forms_are_rejected() {
        for pattern in ["src/?.ts", "src/[ab].ts", "src/**.ts", "src/**/"] {
            let text = format!("version = 1\nallowed = [\"{pattern}\"]\n");
            assert!(parse_policy(&text).is_err(), "{pattern}");
        }
    }

    #[test]
    fn the_same_pattern_cannot_be_allowed_and_protected() {
        let error =
            parse_policy("version = 1\nallowed = [\"src/a.ts\"]\nprotected = [\"src/a.ts\"]\n")
                .unwrap_err();
        assert!(error.contains("allowed and protected"), "{error}");
    }

    #[test]
    fn the_same_pattern_cannot_be_excluded_and_protected() {
        let error = parse_policy("version = 1\nexclude = [\"db/**\"]\nprotected = [\"db/**\"]\n")
            .unwrap_err();
        assert!(error.contains("exclude and protected"), "{error}");
    }

    #[test]
    fn an_unknown_key_is_rejected() {
        let error = parse_policy("version = 1\nallows = [\"src/**\"]\n").unwrap_err();
        assert!(error.contains("unknown key `allows`"), "{error}");
    }

    #[test]
    fn an_unsupported_version_is_rejected() {
        let error = parse_policy("version = 2\n").unwrap_err();
        assert!(error.contains("unsupported policy version 2"), "{error}");
    }

    #[test]
    fn an_exception_that_covers_the_policy_file_is_rejected() {
        let error = parse_policy("version = 1\nexceptions = [\"**\"]\n").unwrap_err();
        assert!(error.contains("cannot be excepted"), "{error}");
    }

    #[test]
    fn a_duplicate_pattern_is_rejected() {
        let error = parse_policy("version = 1\nallowed = [\"src/**\", \"src/**\"]\n").unwrap_err();
        assert!(error.contains("duplicate pattern"), "{error}");
    }

    #[test]
    fn an_unknown_mode_is_rejected() {
        let error = parse_policy("version = 1\nmode = \"off\"\n").unwrap_err();
        assert!(error.contains("unsupported mode"), "{error}");
    }

    #[test]
    fn path_traversal_is_not_allowed_and_a_folded_protected_path_still_is() {
        let parsed = policy(BASE);
        assert!(matches!(
            judge(Some(&parsed), "src/../src/checkout/a.ts"),
            Class::Unsafe {
                collapsed_protected: None
            }
        ));
        match judge(Some(&parsed), "src/../src/auth/login.ts") {
            Class::Unsafe {
                collapsed_protected: Some(pattern),
            } => assert_eq!(pattern, "src/auth/**"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            judge(Some(&parsed), "/etc/passwd"),
            Class::Unsafe { .. }
        ));
    }

    #[test]
    fn matching_is_case_sensitive() {
        let parsed = policy("version = 1\nallowed = [\"Src/**\"]\n");
        assert!(matches!(judge(Some(&parsed), "src/a.ts"), Class::Outside));
        assert!(matches!(
            judge(Some(&parsed), "Src/a.ts"),
            Class::Allowed { .. }
        ));
    }

    #[test]
    fn a_protected_path_beats_a_broad_exclusion_and_a_broad_allow() {
        let parsed = policy(
            "version = 1\nallowed = [\"src/**\"]\nexclude = [\"src/checkout/**\", \"dist/**\"]\nprotected = [\"src/auth/**\"]\n",
        );
        match judge(Some(&parsed), "src/auth/login.ts") {
            Class::Protected { pattern } => assert_eq!(pattern, "src/auth/**"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            judge(Some(&parsed), "src/checkout/a.ts"),
            Class::Excluded { .. }
        ));
    }

    #[test]
    fn a_trusted_exception_is_visible_and_does_not_cover_a_sibling() {
        let parsed = policy(BASE);
        match judge(Some(&parsed), "src/auth/README.md") {
            Class::Excepted { exception, .. } => assert_eq!(exception, "src/auth/README.md"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            judge(Some(&parsed), "src/auth/login.ts"),
            Class::Protected { .. }
        ));
    }

    #[test]
    fn the_policy_path_is_never_in_scope() {
        let parsed = policy("version = 1\nallowed = [\"**\"]\nexclude = [\".tracemark/**\"]\n");
        assert_eq!(judge(Some(&parsed), POLICY_PATH), Class::Policy);
    }

    #[test]
    fn broken_text_does_not_become_an_empty_allow_list() {
        let error = parse_policy("version = 1\nallowed = \n").unwrap_err();
        assert!(error.contains("line "), "{error}");
        assert!(parse_policy("this is not a policy\n").is_err());
        assert!(parse_policy("version = \"1\"\n").is_err());
        assert!(parse_policy("[allowed]\nversion = 1\n").is_err());
    }

    #[test]
    fn a_missing_version_is_rejected() {
        let error = parse_policy("mode = \"enforce\"\n").unwrap_err();
        assert!(error.contains("`version` is required"), "{error}");
    }

    #[test]
    fn crlf_comments_and_trailing_commas_parse() {
        let text = "version = 1\r\n# comment\r\nmode = \"enforce\"\r\nallowed = [\r\n  \"src/**\",\r\n]\r\n";
        let parsed = policy(text);
        assert_eq!(parsed.mode, Mode::Enforce);
        assert!(matches!(
            judge(Some(&parsed), "src/a.ts"),
            Class::Allowed { .. }
        ));
    }

    #[test]
    fn an_empty_allow_list_leaves_a_file_outside_scope() {
        let parsed = policy("version = 1\n");
        assert!(matches!(judge(Some(&parsed), "src/a.ts"), Class::Outside));
        assert_eq!(parsed.mode, Mode::Warn);
    }

    #[test]
    fn a_double_star_allow_does_not_override_protection() {
        let parsed =
            policy("version = 1\nallowed = [\"**\"]\nprotected = [\"db/permissions.sql\"]\n");
        assert!(matches!(
            judge(Some(&parsed), "db/permissions.sql"),
            Class::Protected { .. }
        ));
        assert!(matches!(
            judge(Some(&parsed), "src/a.ts"),
            Class::Allowed { .. }
        ));
    }

    #[test]
    fn a_drive_prefix_and_a_dot_segment_are_rejected() {
        assert!(parse_policy("version = 1\nallowed = [\"C:/secret\"]\n").is_err());
        assert!(parse_policy("version = 1\nallowed = [\"./src/**\"]\n").is_err());
        assert!(parse_policy("version = 1\nbaseline = \"-rf\"\n").is_err());
    }

    #[test]
    fn without_a_policy_a_normal_path_is_not_authorised() {
        assert_eq!(judge(None, "src/a.ts"), Class::NotAuthorised);
        assert_eq!(judge(None, POLICY_PATH), Class::Policy);
    }

    #[test]
    fn a_backslash_is_a_separator_only_when_asked_and_never_authorises_itself() {
        let parsed = policy(BASE);
        match judge_with(Some(&parsed), r"src\auth\login.ts", true) {
            Class::Protected { pattern } => assert_eq!(pattern, "src/auth/**"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            judge_with(Some(&parsed), r"src\authentication\login.ts", true),
            Class::Allowed { .. }
        ));
        assert!(matches!(
            judge_with(Some(&parsed), "src/auth/login.ts", false),
            Class::Protected { .. }
        ));
        let broad = policy("version = 1\nallowed = [\"**\", \"foo/**\"]\n");
        assert!(matches!(
            judge_with(Some(&broad), r"foo\bar.ts", false),
            Class::Unsafe {
                collapsed_protected: None
            }
        ));
        assert!(matches!(
            judge_with(Some(&broad), "foo/bar.ts", false),
            Class::Allowed { .. }
        ));
        assert!(matches!(
            judge_with(Some(&parsed), r"src\auth\..\..\etc\passwd", true),
            Class::Unsafe { .. }
        ));
        assert!(matches!(
            judge_with(Some(&parsed), r"C:\src\auth\login.ts", true),
            Class::Unsafe { .. }
        ));
    }

    #[test]
    fn control_characters_and_prefix_collisions_are_not_authorised() {
        let parsed = policy(BASE);
        assert!(matches!(
            judge_with(Some(&parsed), "src/auth/a\nb.ts", false),
            Class::Unsafe {
                collapsed_protected: None
            }
        ));
        assert!(matches!(
            judge_with(Some(&parsed), "src/auth/a\u{7f}.ts", true),
            Class::Unsafe {
                collapsed_protected: None
            }
        ));
        let only = policy("version = 1\nprotected = [\"src/auth/**\"]\n");
        assert!(matches!(
            judge(Some(&only), "src/authentication/login.ts"),
            Class::Outside
        ));
        assert!(matches!(
            judge(Some(&only), "src/auth/login.ts"),
            Class::Protected { .. }
        ));
    }

    #[test]
    fn architecture_rules_parse_and_old_policies_stay_valid() {
        let old = policy(BASE);
        assert!(old.architecture.is_empty());
        let parsed = policy(
            "version = 1\n\
             architecture = [\n\
             { id = \"ui-db\", description = \"UI must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\", except_from = \"src/ui/legacy/**\" },\n\
             ]\n",
        );
        assert_eq!(parsed.architecture.len(), 1);
        assert_eq!(parsed.architecture[0].id, "ui-db");
        assert!(parsed.architecture[0].from.matches("src/ui/a.ts"));
        assert!(!parsed.architecture[0].from.matches("src/ui-kit/a.ts"));
        assert!(!parsed.architecture[0].from.matches("src/UI/a.ts"));
        assert!(parsed.architecture[0].to.matches("src/db/q.ts"));
        let err = parse_policy("version = 1\narchitecture = [{ id = \"x\", kind = \"layer\" }]\n")
            .unwrap_err();
        assert!(
            err.contains("unknown architecture field") || err.contains("missing"),
            "{err}"
        );
        let err = parse_policy("version = 1\narchitecture = [\"src/**\"]\n").unwrap_err();
        assert!(err.contains("inline table"), "{err}");
    }
}
