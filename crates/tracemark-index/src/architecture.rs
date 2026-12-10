//! Architecture guard: compare script imports with the trusted policy.
//!
//! Rules come from the baseline policy, never from the working-tree copy.
//! Only relative JavaScript and TypeScript imports are resolved, and only by
//! the same path candidates the index already uses. An unresolved specifier
//! is not a verified relationship and is not a pass.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde::Serialize;
use tracemark_domain::{Evidence, ImportKind};
use tracemark_parser::adapter_for;

use crate::changes::{git_blob, list_index_files, list_tree, GitPath, TreeEntry};
use crate::policy::{ArchRule, Policy};
use crate::{relative_script_candidates, Error, Result};

/// A working-tree path from the change-guard diff.
pub(crate) struct PathChange {
    pub status: &'static str,
    pub path: String,
    pub old_path: Option<String>,
}

/// One rule as it was read from the trusted policy.
#[derive(Debug, Clone, Serialize)]
pub struct ArchitectureRule {
    pub id: String,
    pub description: String,
    pub severity: String,
    pub from: String,
    pub to: String,
    pub except_from: Option<String>,
    pub except_to: Option<String>,
}

/// One import, or one file the check could not finish.
#[derive(Debug, Clone, Serialize)]
pub struct ArchitectureRelationship {
    /// Trusted rule id. Empty when the row is not a rule hit.
    pub rule_id: String,
    /// `violated`, `removed`, `unresolved`, `not-checked`, `incomplete`,
    /// `exception` or `compliant`.
    pub status: String,
    /// `introduced`, `existing`, `removed`, `unchanged` or `new`.
    /// `introduced` with status `unresolved` is a new unresolved import,
    /// not a new violation.
    pub comparison: String,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    /// Specifier as written, without quotes. Empty for a file-level gap.
    pub specifier: String,
    pub kind: String,
    /// Resolved project path when the existing resolver found one.
    pub resolved: Option<String>,
    /// The trusted `to` pattern, when a rule matched the resolved path.
    pub restriction: String,
    pub evidence: Evidence,
    pub severity: String,
    pub message: String,
    /// True when this path, or the path it was renamed from, is in the diff.
    pub in_change: bool,
}

/// Result of architecture guard. `configured` is false when the trusted
/// policy has no architecture rules: that is not a successful check.
#[derive(Debug, Clone, Serialize)]
pub struct ArchitectureReport {
    pub configured: bool,
    /// `unconfigured`, `violated`, `unresolved`, `not-checked`, `incomplete`
    /// or `compliant`. The first matching word wins. `compliant` is not
    /// proof the software is correct or secure.
    pub status: String,
    /// True only when rules exist, every matching file was read, and no
    /// import was left unresolved, omitted or cut short.
    pub complete: bool,
    pub rules: Vec<ArchitectureRule>,
    pub relationships: Vec<ArchitectureRelationship>,
    pub introduced: usize,
    pub existing: usize,
    pub removed: usize,
    pub unresolved: usize,
    /// Package and alias imports in unchanged files. They are counted and
    /// not listed one by one.
    pub unresolved_omitted: usize,
    pub not_checked: usize,
    pub incomplete: usize,
    pub compliant: usize,
    pub files_checked: usize,
    pub truncated: bool,
    pub limitations: Vec<String>,
}

impl ArchitectureReport {
    pub fn summary(&self) -> String {
        if !self.configured {
            return "no architecture rules in the trusted policy. No import was checked. This is not a pass".into();
        }
        format!(
            "status {}, {} introduced, {} existing, {} removed, {} unresolved, {} not checked, {} incomplete. A passing rule is not proof the software is correct or secure. No violation does not mean every import was checked",
            self.status,
            self.introduced,
            self.existing,
            self.removed,
            self.unresolved + self.unresolved_omitted,
            self.not_checked,
            self.incomplete
        )
    }
}

const MAX_BYTES: u64 = 1_048_576;
/// shortcut: raise this if a real review needs every row on screen.
const MAX_ROWS: usize = 500;
const CHECKED: &[&str] = &[
    "Architecture rules come from the trusted baseline policy. A working-tree edit cannot remove a restriction or add an exception.",
    "Only relative JavaScript and TypeScript imports are resolved, using the same file-path candidates as the index. This is not the TypeScript compiler, tsconfig paths or package exports.",
    "An unresolved specifier is not a verified architectural relationship and is not a pass. Package names and aliases stay unresolved.",
    "Rust and Python imports are not resolved. A file in those languages is not checked when a rule's source pattern matches it, and it is not counted as compliant.",
    "Type-only imports and re-exports are still dependencies. `import(expr)` without a string literal is incomplete.",
    "The comparison key is the importer path (the pre-rename path, when the file was renamed), the specifier and the import kind. The same specifier on a new line is the same edge. A resolved path that newly matches a rule is a newly introduced violation.",
    "A pre-existing violation is listed and is not attributed to an unrelated edit. Only a newly introduced violation can block, and only when enforcement is applied. A removed violation is the baseline edge that is no longer present.",
    "Files outside every rule's source pattern are not listed. A path match is case-sensitive and uses `/`. `src/ui/**` does not match `src/ui-kit`.",
    "No violation is not proof every import was checked. A passing rule is not proof the software is correct or secure.",
];

pub(crate) fn evaluate(
    root: &Path,
    commit: &str,
    policy: Option<&Policy>,
    changes: &[PathChange],
) -> Result<ArchitectureReport> {
    let Some(policy) = policy else {
        return Ok(unconfigured(
            "No trusted policy. No architecture rule was applied. This is not a pass.",
        ));
    };
    if policy.architecture.is_empty() {
        return Ok(unconfigured(
            "The trusted policy has no architecture rules. No import was checked. This is not a pass.",
        ));
    }
    check(root, commit, &policy.architecture, changes)
}

fn unconfigured(message: &str) -> ArchitectureReport {
    ArchitectureReport {
        configured: false,
        status: "unconfigured".into(),
        complete: false,
        rules: Vec::new(),
        relationships: Vec::new(),
        introduced: 0,
        existing: 0,
        removed: 0,
        unresolved: 0,
        unresolved_omitted: 0,
        not_checked: 0,
        incomplete: 0,
        compliant: 0,
        files_checked: 0,
        truncated: false,
        limitations: vec![message.into()],
    }
}

#[derive(Clone)]
struct Fact {
    key_path: String,
    display_path: String,
    specifier: String,
    kind: String,
    rule_id: String,
    bucket: &'static str,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
    resolved: Option<String>,
    restriction: String,
    evidence: Evidence,
    severity: String,
    description: String,
    in_change: bool,
    note: String,
}

#[derive(Hash, Eq, PartialEq)]
struct Key {
    path: String,
    specifier: String,
    kind: String,
    rule_id: String,
    bucket: &'static str,
}

fn check(
    root: &Path,
    commit: &str,
    rules: &[ArchRule],
    changes: &[PathChange],
) -> Result<ArchitectureReport> {
    let tree = list_tree(root, commit)?;
    let index = list_index_files(root)?;
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut deleted = HashSet::new();
    let mut changed = HashSet::new();
    for change in changes {
        changed.insert(change.path.clone());
        if let Some(old) = &change.old_path {
            changed.insert(old.clone());
            if change.status == "renamed" {
                renamed.insert(change.path.clone(), old.clone());
            }
        }
        if change.status == "deleted" {
            deleted.insert(change.path.clone());
        }
    }

    let mut baseline_exists = HashSet::new();
    let mut baseline_link = HashSet::new();
    for entry in &tree {
        if entry.path.utf8 && safe_path(&entry.path.text) {
            baseline_exists.insert(entry.path.text.clone());
            if entry.symlink {
                baseline_link.insert(entry.path.text.clone());
            }
        }
    }
    let mut current_paths = BTreeSet::new();
    for path in index {
        if path.utf8 && safe_path(&path.text) && !deleted.contains(&path.text) {
            current_paths.insert(path.text);
        }
    }
    for change in changes {
        if change.status != "deleted" && safe_path(&change.path) {
            current_paths.insert(change.path.clone());
        }
    }
    let mut current_exists = HashSet::new();
    let mut current_link = HashSet::new();
    for path in &current_paths {
        match disk_kind(root, path) {
            Disk::Absent => {}
            Disk::Symlink => {
                current_exists.insert(path.clone());
                current_link.insert(path.clone());
            }
            Disk::File { .. } => {
                current_exists.insert(path.clone());
            }
        }
    }

    let mut baseline_facts = Vec::new();
    let mut current_facts = Vec::new();
    let mut files_checked = 0usize;
    let mut not_checked_unchanged = 0usize;
    let mut unresolved_omitted = 0usize;
    let mut non_utf8 = false;

    for entry in &tree {
        if !entry.path.utf8 {
            non_utf8 = true;
            continue;
        }
        consider(
            root,
            Some((commit, entry)),
            &entry.path,
            rules,
            &baseline_exists,
            &baseline_link,
            &changed,
            &renamed,
            true,
            !current_paths.contains(&entry.path.text),
            &mut baseline_facts,
            &mut files_checked,
            &mut not_checked_unchanged,
            &mut unresolved_omitted,
        )?;
    }
    for path in &current_paths {
        let git_path = GitPath {
            text: path.clone(),
            utf8: true,
        };
        consider(
            root,
            None,
            &git_path,
            rules,
            &current_exists,
            &current_link,
            &changed,
            &renamed,
            false,
            true,
            &mut current_facts,
            &mut files_checked,
            &mut not_checked_unchanged,
            &mut unresolved_omitted,
        )?;
    }

    let mut relationships = merge(&baseline_facts, &current_facts);
    let truncated = if relationships.len() > MAX_ROWS {
        relationships.truncate(MAX_ROWS);
        true
    } else {
        false
    };
    let introduced = relationships
        .iter()
        .filter(|row| row.status == "violated" && row.comparison == "introduced")
        .count();
    let existing = relationships
        .iter()
        .filter(|row| row.status == "violated" && row.comparison == "existing")
        .count();
    let removed = relationships
        .iter()
        .filter(|row| row.status == "removed")
        .count();
    let unresolved = relationships
        .iter()
        .filter(|row| row.status == "unresolved")
        .count();
    let not_checked_rows = relationships
        .iter()
        .filter(|row| row.status == "not-checked")
        .count();
    let not_checked = not_checked_rows + not_checked_unchanged;
    let incomplete = relationships
        .iter()
        .filter(|row| row.status == "incomplete")
        .count();
    let compliant = relationships
        .iter()
        .filter(|row| row.status == "compliant")
        .count();
    let status = if introduced + existing > 0 {
        "violated"
    } else if unresolved + unresolved_omitted > 0 {
        "unresolved"
    } else if not_checked > 0 {
        "not-checked"
    } else if incomplete > 0 || truncated || files_checked == 0 {
        "incomplete"
    } else {
        "compliant"
    };
    let complete = status != "incomplete"
        && status != "unresolved"
        && status != "not-checked"
        && incomplete == 0
        && not_checked == 0
        && unresolved == 0
        && unresolved_omitted == 0
        && !truncated
        && files_checked > 0;
    let mut limitations: Vec<String> = CHECKED.iter().map(|line| (*line).to_string()).collect();
    if files_checked == 0 && not_checked == 0 {
        limitations.push(
            "No supported file matched an architecture rule's source pattern, so nothing was checked."
                .into(),
        );
    }
    if unresolved_omitted > 0 {
        limitations.push(format!(
            "{unresolved_omitted} package or alias import(s) in unchanged files are unresolved and were not listed one by one."
        ));
    }
    if not_checked_unchanged > 0 {
        limitations.push(format!(
            "{not_checked_unchanged} unchanged Rust or Python file(s) match a rule source and were not checked."
        ));
    }
    if non_utf8 {
        limitations
            .push("A path that is not valid UTF-8 was not matched to an architecture rule.".into());
    }
    if truncated {
        limitations.push(format!(
            "Architecture output was cut short at {MAX_ROWS} relationships."
        ));
    }
    Ok(ArchitectureReport {
        configured: true,
        status: status.into(),
        complete,
        rules: rules.iter().map(rule_view).collect(),
        relationships,
        introduced,
        existing,
        removed,
        unresolved,
        unresolved_omitted,
        not_checked,
        incomplete,
        compliant,
        files_checked,
        truncated,
        limitations,
    })
}

fn rule_view(rule: &ArchRule) -> ArchitectureRule {
    ArchitectureRule {
        id: rule.id.clone(),
        description: rule.description.clone(),
        severity: rule.severity.as_str().into(),
        from: rule.from.raw().into(),
        to: rule.to.raw().into(),
        except_from: rule.except_from.as_ref().map(|p| p.raw().to_string()),
        except_to: rule.except_to.as_ref().map(|p| p.raw().to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
fn consider(
    root: &Path,
    baseline: Option<(&str, &TreeEntry)>,
    path: &GitPath,
    rules: &[ArchRule],
    exists: &HashSet<String>,
    links: &HashSet<String>,
    changed: &HashSet<String>,
    renamed: &HashMap<String, String>,
    is_baseline: bool,
    count_file: bool,
    out: &mut Vec<Fact>,
    files_checked: &mut usize,
    not_checked_unchanged: &mut usize,
    unresolved_omitted: &mut usize,
) -> Result<()> {
    if !path.utf8 || !safe_path(&path.text) {
        return Ok(());
    }
    if baseline.is_some_and(|(_, entry)| entry.symlink) || links.contains(&path.text) {
        if matches_from(rules, &path.text) {
            out.push(gap(
                path,
                renamed,
                changed,
                "the file is a symlink and was not followed",
            ));
        }
        return Ok(());
    }
    let Some(role) = role(&path.text) else {
        return Ok(());
    };
    if !matches_from(rules, &path.text) {
        return Ok(());
    }
    let in_change = changed.contains(&path.text)
        || renamed
            .get(&path.text)
            .is_some_and(|old| changed.contains(old));
    match role {
        Role::Unchecked(language) => {
            if is_baseline {
                return Ok(());
            }
            if in_change {
                out.push(Fact {
                    key_path: key_path(&path.text, renamed),
                    display_path: path.text.clone(),
                    specifier: String::new(),
                    kind: language.into(),
                    rule_id: String::new(),
                    bucket: "not-checked",
                    line: 0,
                    column: 0,
                    end_line: 0,
                    end_column: 0,
                    resolved: None,
                    restriction: String::new(),
                    evidence: Evidence::StaticAnalysis,
                    severity: "info".into(),
                    description: String::new(),
                    in_change: true,
                    note: language.into(),
                });
            } else {
                *not_checked_unchanged += 1;
            }
            Ok(())
        }
        Role::Script => {
            let body = if let Some((commit, _)) = baseline {
                baseline_text(root, commit, &path.text)?
            } else {
                current_text(root, &path.text)?
            };
            match body {
                Body::Missing => Ok(()),
                Body::Gap(reason) => {
                    out.push(gap(path, renamed, changed, reason));
                    Ok(())
                }
                Body::Text(text) => {
                    if count_file {
                        *files_checked += 1;
                    }
                    parse_text(
                        &path.text,
                        &text,
                        rules,
                        exists,
                        links,
                        renamed,
                        in_change,
                        is_baseline,
                        out,
                        unresolved_omitted,
                    );
                    Ok(())
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_text(
    path: &str,
    text: &str,
    rules: &[ArchRule],
    exists: &HashSet<String>,
    links: &HashSet<String>,
    renamed: &HashMap<String, String>,
    in_change: bool,
    is_baseline: bool,
    out: &mut Vec<Fact>,
    unresolved_omitted: &mut usize,
) {
    let Some(ext) = extension(path) else {
        return;
    };
    let Some(adapter) = adapter_for(ext) else {
        return;
    };
    let key = key_path(path, renamed);
    let analysis = match adapter.analyze(path, text) {
        Ok(analysis) => analysis,
        Err(_) => {
            out.push(gap_at(
                path,
                &key,
                in_change,
                "the parser could not read this file",
            ));
            return;
        }
    };
    if !analysis.diagnostics.is_empty() {
        out.push(gap_at(
            path,
            &key,
            in_change,
            "the parser reported a syntax error, so this file's import list may be incomplete",
        ));
    }
    for import in &analysis.imports {
        let kind = import.kind.as_str();
        if import.kind == ImportKind::DynamicUnknown {
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                specifier: import.source.clone(),
                kind: kind.into(),
                rule_id: String::new(),
                bucket: "incomplete",
                line: import.range.start_line,
                column: import.range.start_column,
                end_line: import.range.end_line,
                end_column: import.range.end_column,
                resolved: None,
                restriction: String::new(),
                evidence: Evidence::Syntax,
                severity: "info".into(),
                description: String::new(),
                in_change,
                note: "the dynamic import is not a string literal, so it has no resolved path"
                    .into(),
            });
            continue;
        }
        let resolved = relative_script_candidates(path, &import.source).and_then(|candidates| {
            candidates
                .into_iter()
                .find(|candidate| exists.contains(candidate))
        });
        let Some(target) = resolved else {
            let relative = import.source.starts_with('.');
            if !relative && !in_change {
                if !is_baseline {
                    *unresolved_omitted += 1;
                }
                continue;
            }
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                specifier: import.source.clone(),
                kind: kind.into(),
                rule_id: String::new(),
                bucket: "unresolved",
                line: import.range.start_line,
                column: import.range.start_column,
                end_line: import.range.end_line,
                end_column: import.range.end_column,
                resolved: None,
                restriction: String::new(),
                evidence: Evidence::Syntax,
                severity: "info".into(),
                description: String::new(),
                in_change,
                note: if relative {
                    "This relative import did not resolve to a project file".into()
                } else {
                    "Package names and aliases are not resolved".into()
                },
            });
            continue;
        };
        let link_note = if links.contains(&target) {
            " The target path is a symlink and was not followed."
        } else {
            ""
        };
        let mut restricted = false;
        for rule in rules {
            if !rule.from.matches(path) || !rule.to.matches(&target) {
                continue;
            }
            restricted = true;
            let excepted = exception_applies(rule, path, &target);
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                specifier: import.source.clone(),
                kind: kind.into(),
                rule_id: rule.id.clone(),
                bucket: if excepted { "exception" } else { "violated" },
                line: import.range.start_line,
                column: import.range.start_column,
                end_line: import.range.end_line,
                end_column: import.range.end_column,
                resolved: Some(target.clone()),
                restriction: rule.to.raw().into(),
                evidence: Evidence::StaticAnalysis,
                severity: rule.severity.as_str().into(),
                description: rule.description.clone(),
                in_change,
                note: link_note.into(),
            });
        }
        if !restricted && in_change {
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                specifier: import.source.clone(),
                kind: kind.into(),
                rule_id: String::new(),
                bucket: "compliant",
                line: import.range.start_line,
                column: import.range.start_column,
                end_line: import.range.end_line,
                end_column: import.range.end_column,
                resolved: Some(target),
                restriction: String::new(),
                evidence: Evidence::StaticAnalysis,
                severity: "info".into(),
                description: String::new(),
                in_change: true,
                note: link_note.into(),
            });
        }
    }
}

fn exception_applies(rule: &ArchRule, source: &str, target: &str) -> bool {
    if rule.except_from.is_none() && rule.except_to.is_none() {
        return false;
    }
    let from_ok = rule
        .except_from
        .as_ref()
        .is_none_or(|pattern| pattern.matches(source));
    let to_ok = rule
        .except_to
        .as_ref()
        .is_none_or(|pattern| pattern.matches(target));
    from_ok && to_ok
}

fn merge(baseline: &[Fact], current: &[Fact]) -> Vec<ArchitectureRelationship> {
    let mut base_map = HashMap::new();
    let mut current_map = HashMap::new();
    for fact in baseline {
        base_map.entry(key_of(fact)).or_insert(fact);
    }
    for fact in current {
        current_map.entry(key_of(fact)).or_insert(fact);
    }
    let mut rows = Vec::new();
    for (key, fact) in &current_map {
        if fact.bucket == "compliant" && !fact.in_change {
            continue;
        }
        let comparison = if base_map.contains_key(key) {
            if fact.bucket == "violated" {
                "existing"
            } else {
                "unchanged"
            }
        } else if fact.bucket == "violated" || fact.bucket == "unresolved" {
            "introduced"
        } else {
            "new"
        };
        rows.push(row(fact, comparison));
    }
    for (key, fact) in &base_map {
        if fact.bucket == "violated" && !current_map.contains_key(key) {
            rows.push(row(fact, "removed"));
        }
    }
    rows.sort_by(|a, b| {
        (
            rank(&a.status, &a.comparison),
            a.path.as_str(),
            a.line,
            a.rule_id.as_str(),
            a.specifier.as_str(),
        )
            .cmp(&(
                rank(&b.status, &b.comparison),
                b.path.as_str(),
                b.line,
                b.rule_id.as_str(),
                b.specifier.as_str(),
            ))
    });
    rows
}

fn key_of(fact: &Fact) -> Key {
    Key {
        path: fact.key_path.clone(),
        specifier: fact.specifier.clone(),
        kind: fact.kind.clone(),
        rule_id: fact.rule_id.clone(),
        bucket: fact.bucket,
    }
}

fn row(fact: &Fact, comparison: &str) -> ArchitectureRelationship {
    let status = if comparison == "removed" {
        "removed"
    } else {
        fact.bucket
    };
    ArchitectureRelationship {
        rule_id: fact.rule_id.clone(),
        status: status.into(),
        comparison: comparison.into(),
        path: fact.display_path.clone(),
        line: fact.line,
        column: fact.column,
        end_line: fact.end_line,
        end_column: fact.end_column,
        specifier: fact.specifier.clone(),
        kind: fact.kind.clone(),
        resolved: fact.resolved.clone(),
        restriction: fact.restriction.clone(),
        evidence: fact.evidence,
        severity: fact.severity.clone(),
        message: explain(fact, status, comparison),
        in_change: fact.in_change,
    }
}

fn explain(fact: &Fact, status: &str, comparison: &str) -> String {
    let place = if fact.line == 0 {
        fact.display_path.clone()
    } else {
        format!("{}:{}:{}", fact.display_path, fact.line, fact.column)
    };
    match status {
        "violated" => format!(
            "{} violation of `{}` ({}). {} imports `{}` ({}) which resolves to `{}`, matching `{}`. Evidence: static analysis. This is not proof the software is correct or secure.{}",
            if comparison == "introduced" { "Introduced" } else { "Existing" },
            fact.rule_id,
            fact.description,
            place,
            fact.specifier,
            fact.kind,
            fact.resolved.as_deref().unwrap_or(""),
            fact.restriction,
            fact.note
        ),
        "removed" => format!(
            "Removed violation of `{}` ({}). The baseline import `{}` ({}) at {} resolved to `{}` and matched `{}`. It is not in the working tree as that same edge. This is not proof the software is correct.",
            fact.rule_id,
            fact.description,
            fact.specifier,
            fact.kind,
            place,
            fact.resolved.as_deref().unwrap_or(""),
            fact.restriction
        ),
        "unresolved" => format!(
            "Unresolved import `{specifier}` ({kind}) at {place}. {note}. It was not treated as a verified architectural relationship and it is not a pass.",
            specifier = fact.specifier,
            kind = fact.kind,
            note = fact.note
        ),
        "not-checked" => format!(
            "{place} is {language}. Architecture guard does not resolve {language} imports, so a matching rule was not checked and this file is not compliant.",
            language = fact.note
        ),
        "incomplete" => format!(
            "Incomplete check at {place}. {note}. Missing imports were not treated as compliant.",
            note = fact.note
        ),
        "exception" => format!(
            "Trusted exception for `{id}` ({description}). {place} imports `{specifier}` ({kind}) which resolves to `{target}` and matches `{restriction}`. The exception is in the baseline policy. This is not proof the change is correct.{note}",
            id = fact.rule_id,
            description = fact.description,
            specifier = fact.specifier,
            kind = fact.kind,
            target = fact.resolved.as_deref().unwrap_or(""),
            restriction = fact.restriction,
            note = fact.note
        ),
        _ => format!(
            "Resolved import `{specifier}` ({kind}) at {place} to `{target}`. No trusted rule restricts that path. This is not proof the software is correct or secure.{note}",
            specifier = fact.specifier,
            kind = fact.kind,
            target = fact.resolved.as_deref().unwrap_or(""),
            note = fact.note
        ),
    }
}

fn rank(status: &str, comparison: &str) -> u8 {
    match (status, comparison) {
        ("violated", "introduced") => 0,
        ("violated", _) => 1,
        ("removed", _) => 2,
        ("unresolved", _) => 3,
        ("incomplete", _) => 4,
        ("not-checked", _) => 5,
        ("exception", _) => 6,
        ("compliant", _) => 7,
        _ => 8,
    }
}

fn gap(
    path: &GitPath,
    renamed: &HashMap<String, String>,
    changed: &HashSet<String>,
    note: &str,
) -> Fact {
    let in_change = changed.contains(&path.text);
    gap_at(&path.text, &key_path(&path.text, renamed), in_change, note)
}

fn gap_at(path: &str, key: &str, in_change: bool, note: &str) -> Fact {
    Fact {
        key_path: key.into(),
        display_path: path.into(),
        specifier: String::new(),
        kind: "file".into(),
        rule_id: String::new(),
        bucket: "incomplete",
        line: 0,
        column: 0,
        end_line: 0,
        end_column: 0,
        resolved: None,
        restriction: String::new(),
        evidence: Evidence::Syntax,
        severity: "info".into(),
        description: String::new(),
        in_change,
        note: note.into(),
    }
}

fn key_path(path: &str, renamed: &HashMap<String, String>) -> String {
    renamed
        .get(path)
        .cloned()
        .unwrap_or_else(|| path.to_string())
}

fn matches_from(rules: &[ArchRule], path: &str) -> bool {
    rules.iter().any(|rule| rule.from.matches(path))
}

enum Role {
    Script,
    Unchecked(&'static str),
}

fn role(path: &str) -> Option<Role> {
    let ext = extension(path)?;
    let adapter = adapter_for(ext)?;
    match adapter.language_id() {
        "typescript" | "javascript" => Some(Role::Script),
        "rust" | "python" => Some(Role::Unchecked(adapter.language_id())),
        _ => None,
    }
}

fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        None
    } else {
        Some(ext)
    }
}

enum Body {
    Missing,
    Gap(&'static str),
    Text(String),
}

fn baseline_text(root: &Path, commit: &str, path: &str) -> Result<Body> {
    match git_blob(root, commit, path)? {
        None => Ok(Body::Missing),
        Some(bytes) if bytes.len() as u64 > MAX_BYTES => Ok(Body::Gap(
            "the file is larger than 1 MiB and was not parsed",
        )),
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(Body::Text(text)),
            Err(_) => Ok(Body::Gap("the file is not UTF-8 and was not parsed")),
        },
    }
}

fn current_text(root: &Path, path: &str) -> Result<Body> {
    match disk_kind(root, path) {
        Disk::Absent => Ok(Body::Missing),
        Disk::Symlink => Ok(Body::Gap("the file is a symlink and was not followed")),
        Disk::File { large: true } => Ok(Body::Gap(
            "the file is larger than 1 MiB and was not parsed",
        )),
        Disk::File { large: false } => {
            let full = root.join(path);
            match fs::read(&full) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => Ok(Body::Text(text)),
                    Err(_) => Ok(Body::Gap("the file is not UTF-8 and was not parsed")),
                },
                Err(error) => Err(Error(format!("cannot read {path}: {error}"))),
            }
        }
    }
}

enum Disk {
    Absent,
    Symlink,
    File { large: bool },
}

fn disk_kind(root: &Path, rel: &str) -> Disk {
    let Ok(meta) = fs::symlink_metadata(root.join(rel)) else {
        return Disk::Absent;
    };
    if meta.file_type().is_symlink() {
        return Disk::Symlink;
    }
    if !meta.is_file() {
        return Disk::Absent;
    }
    Disk::File {
        large: meta.len() > MAX_BYTES,
    }
}

fn safe_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains('\\')
        || path.as_bytes().get(1) == Some(&b':')
    {
        return false;
    }
    path.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.contains('\0')
    })
}
