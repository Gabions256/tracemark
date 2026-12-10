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

use crate::changes::{git_blob, index_blob, list_index_entries, list_tree, GitPath, TreeEntry};
use crate::policy::{ArchRule, Policy};
use crate::{relative_script_candidates, Error, Result};

/// A working-tree path from the change-guard diff.
pub(crate) struct PathChange {
    pub status: &'static str,
    pub path: String,
    pub old_path: Option<String>,
    /// True when this path is part of the staged diff against the baseline.
    pub staged: bool,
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
    /// `introduced`, `existing`, `removed`, `uncertain`, `unchanged` or `new`.
    /// `introduced` with status `unresolved` is a new unresolved import,
    /// not a new violation. `uncertain` means a baseline violation could not
    /// be confirmed gone, because a copy could not be read. That is not a pass.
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
    /// `both` when the index and the working tree have the same bytes.
    /// `index` is the staged blob. `working-tree` is the file on disk.
    pub source: String,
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
    /// True only when rules exist, every representable matching file was
    /// read, and no import was left unresolved, omitted or cut short.
    /// A skipped non-UTF-8 path or an index conflict keeps this false.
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
    "CommonJS require() is not evaluated. A backslash or absolute specifier is an unsupported path, not a resolved miss. Either one is not a pass.",
    "The index and the working tree are read separately. A staged violation is reported even when the working tree is clean, and a working-tree violation is reported even when the index is clean.",
    "A removal is confirmed only when the index and the working tree were both read, or confirmed absent, and the edge is gone from both. Permission denied and any other I/O error are not confirmed absence. A copy that could not be read makes the removal uncertain. That is not a pass. A path that is not valid UTF-8 was skipped, so the check is not complete.",
    "A symbolic link is not followed, including when an ancestor directory is a link. The check does not read the target.",
    "Rust and Python imports are not resolved. A file in those languages is not checked when a rule's source pattern matches it, and it is not counted as compliant.",
    "Type-only imports and re-exports are still dependencies. `import(expr)` without a string literal is incomplete.",
    "The comparison key is the importer path (the pre-rename path, when the file was renamed), the specifier and the import kind. The same specifier on a new line is the same edge. A resolved path that newly matches a rule is a newly introduced violation.",
    "A pre-existing violation is listed and is not attributed to an unrelated edit. Only a newly introduced violation can block, and only when enforcement is applied. A confirmed removal means both copies lack the baseline edge. It is not proof the software is correct.",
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
    /// `baseline`, `index`, `working-tree` or `both`.
    source: &'static str,
    /// True when this path is in the staged diff. Only the index copy uses it.
    staged: bool,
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
    let (index, conflict_paths) = list_index_entries(root)?;
    let index_conflict = !conflict_paths.is_empty();
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut changed = HashSet::new();
    let mut staged = HashSet::new();
    for change in changes {
        changed.insert(change.path.clone());
        if change.staged {
            staged.insert(change.path.clone());
        }
        if let Some(old) = &change.old_path {
            changed.insert(old.clone());
            if change.status == "renamed" {
                renamed.insert(change.path.clone(), old.clone());
            }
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
    let mut non_utf8 = false;
    let mut index_exists = HashSet::new();
    let mut index_link = HashSet::new();
    let mut index_paths = BTreeSet::new();
    for entry in &index {
        if !entry.path.utf8 {
            non_utf8 = true;
            continue;
        }
        if !safe_path(&entry.path.text) {
            continue;
        }
        index_paths.insert(entry.path.text.clone());
        // A symlink is present for resolution, and is never opened.
        index_exists.insert(entry.path.text.clone());
        if entry.symlink {
            index_link.insert(entry.path.text.clone());
        }
    }
    let mut conflicted = HashSet::new();
    for path in &conflict_paths {
        if path.utf8 && safe_path(&path.text) {
            conflicted.insert(path.text.clone());
        }
    }
    let mut evaluate = index_paths.clone();
    for path in &conflicted {
        evaluate.insert(path.clone());
    }
    for change in changes {
        if safe_path(&change.path) {
            evaluate.insert(change.path.clone());
        }
        if let Some(old) = &change.old_path {
            if safe_path(old) {
                evaluate.insert(old.clone());
            }
        }
    }
    let mut work_exists = HashSet::new();
    let mut work_link = HashSet::new();
    for path in &evaluate {
        match classify_worktree(root, path) {
            Work::File { .. } => {
                work_exists.insert(path.clone());
            }
            Work::Link => {
                work_exists.insert(path.clone());
                work_link.insert(path.clone());
            }
            Work::Absent | Work::Blocked(_) | Work::Unreadable(_) => {}
        }
    }
    let current_paths = evaluate;

    let mut baseline_facts = Vec::new();
    let mut current_facts = Vec::new();
    let mut files_checked = 0usize;
    let mut counted = HashSet::new();
    let mut not_checked_unchanged = 0usize;
    let mut unresolved_omitted = 0usize;
    let mut inconclusive: HashMap<String, String> = HashMap::new();

    for entry in &tree {
        if !entry.path.utf8 {
            non_utf8 = true;
            continue;
        }
        consider_baseline(
            root,
            commit,
            entry,
            rules,
            &baseline_exists,
            &baseline_link,
            &changed,
            &renamed,
            &mut baseline_facts,
            &mut files_checked,
            &mut counted,
        )?;
    }
    for path in &current_paths {
        read_current(
            root,
            path,
            rules,
            &index_paths,
            &index_exists,
            &index_link,
            &work_exists,
            &work_link,
            &conflicted,
            &changed,
            &renamed,
            &staged,
            &mut current_facts,
            &mut files_checked,
            &mut counted,
            &mut not_checked_unchanged,
            &mut unresolved_omitted,
            &mut inconclusive,
        )?;
    }

    let mut relationships = merge(&baseline_facts, &current_facts, &inconclusive);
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
            .push("A path that is not valid UTF-8 was skipped and was not matched to an architecture rule. This check is not complete and it is not a pass.".into());
    }
    if truncated {
        limitations.push(format!(
            "Architecture output was cut short at {MAX_ROWS} relationships."
        ));
    }
    if index_conflict {
        limitations.push(
            "The Git index has a conflict stage. Those paths were not read as architecture evidence, so this check is not a pass."
                .into(),
        );
    }
    let (complete, status) = seal_completeness(complete, status, index_conflict, non_utf8);
    Ok(ArchitectureReport {
        configured: true,
        status,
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
fn consider_baseline(
    root: &Path,
    commit: &str,
    entry: &TreeEntry,
    rules: &[ArchRule],
    exists: &HashSet<String>,
    links: &HashSet<String>,
    changed: &HashSet<String>,
    renamed: &HashMap<String, String>,
    out: &mut Vec<Fact>,
    files_checked: &mut usize,
    counted: &mut HashSet<String>,
) -> Result<()> {
    if !entry.path.utf8 || !safe_path(&entry.path.text) {
        return Ok(());
    }
    if !matches_from(rules, &entry.path.text) {
        return Ok(());
    }
    if entry.symlink || links.contains(&entry.path.text) {
        out.push(gap(
            &entry.path,
            renamed,
            changed,
            "baseline",
            false,
            "the file is a symlink and was not followed",
        ));
        return Ok(());
    }
    if !matches!(role(&entry.path.text), Some(Role::Script)) {
        return Ok(());
    }
    let in_change = in_change_set(&entry.path.text, changed, renamed);
    match baseline_text(root, commit, &entry.path.text)? {
        Body::Missing => Ok(()),
        Body::Gap(reason) => {
            out.push(gap(
                &entry.path,
                renamed,
                changed,
                "baseline",
                false,
                reason,
            ));
            Ok(())
        }
        Body::Text(text) => {
            count_file(&entry.path.text, counted, files_checked);
            let _ = parse_text(
                &entry.path.text,
                &text,
                rules,
                exists,
                links,
                renamed,
                in_change,
                "baseline",
                false,
                false,
                out,
                &mut 0,
            );
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn read_current(
    root: &Path,
    path: &str,
    rules: &[ArchRule],
    index_paths: &BTreeSet<String>,
    index_exists: &HashSet<String>,
    index_link: &HashSet<String>,
    work_exists: &HashSet<String>,
    work_link: &HashSet<String>,
    conflicted: &HashSet<String>,
    changed: &HashSet<String>,
    renamed: &HashMap<String, String>,
    staged: &HashSet<String>,
    out: &mut Vec<Fact>,
    files_checked: &mut usize,
    counted: &mut HashSet<String>,
    not_checked_unchanged: &mut usize,
    unresolved_omitted: &mut usize,
    inconclusive: &mut HashMap<String, String>,
) -> Result<()> {
    if !safe_path(path) || !path_is_relevant(rules, path) {
        return Ok(());
    }
    let in_change = in_change_set(path, changed, renamed);
    let staged_path = staged.contains(path);
    let git_path = GitPath {
        text: path.to_string(),
        utf8: true,
    };
    if let Some(Role::Unchecked(language)) = role(path) {
        let work = classify_worktree(root, path);
        if let Work::Unreadable(note) = work {
            out.push(gap(&git_path, renamed, changed, "both", staged_path, note));
            inconclusive.insert(path.to_string(), note.to_string());
            return Ok(());
        }
        let linked = index_link.contains(path) || matches!(work, Work::Link | Work::Blocked(_));
        if linked {
            let note = match work {
                Work::Blocked(note) => note,
                _ => "the file is a symlink and was not followed",
            };
            out.push(gap(&git_path, renamed, changed, "both", staged_path, note));
            inconclusive.insert(path.to_string(), note.to_string());
            return Ok(());
        }
        if in_change {
            out.push(Fact {
                key_path: key_path(path, renamed),
                display_path: path.to_string(),
                source: "both",
                staged: staged_path,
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
        return Ok(());
    }

    let index_body = if conflicted.contains(path) {
        Body::Gap("the index entry is a conflict and was not read")
    } else {
        load_index(root, path, index_paths, index_link)?
    };
    let work_body = load_work(root, path)?;
    let mut index_facts = Vec::new();
    let mut work_facts = Vec::new();
    let mut index_gap = None;
    let mut work_gap = None;
    let mut blocked = None;
    let mut count_omitted = true;

    match &index_body {
        Body::Missing => {}
        Body::Gap(note) => {
            index_gap = Some(*note);
            blocked = Some(*note);
        }
        Body::Text(text) => {
            count_file(path, counted, files_checked);
            if parse_text(
                path,
                text,
                rules,
                index_exists,
                index_link,
                renamed,
                in_change,
                "index",
                staged_path,
                count_omitted,
                &mut index_facts,
                unresolved_omitted,
            ) {
                blocked = Some("the index copy could not be fully read");
            }
            count_omitted = false;
        }
    }
    match &work_body {
        Body::Missing => {}
        Body::Gap(note) => {
            work_gap = Some(*note);
            blocked = Some(*note);
        }
        Body::Text(text) => {
            count_file(path, counted, files_checked);
            if parse_text(
                path,
                text,
                rules,
                work_exists,
                work_link,
                renamed,
                in_change,
                "working-tree",
                false,
                count_omitted,
                &mut work_facts,
                unresolved_omitted,
            ) {
                blocked = Some("the working-tree copy could not be fully read");
            }
        }
    }
    if let Some(note) = blocked {
        inconclusive.insert(path.to_string(), note.to_string());
    }
    absorb(out, index_facts, work_facts);
    match (index_gap, work_gap) {
        (Some(note), Some(other)) if note == other => {
            out.push(gap(&git_path, renamed, changed, "both", staged_path, note));
        }
        (Some(note), Some(other)) => {
            let combined = format!("{note}. {other}");
            out.push(gap(
                &git_path,
                renamed,
                changed,
                "both",
                staged_path,
                &combined,
            ));
        }
        (Some(note), None) => {
            out.push(gap(&git_path, renamed, changed, "index", staged_path, note));
        }
        (None, Some(note)) => {
            out.push(gap(
                &git_path,
                renamed,
                changed,
                "working-tree",
                false,
                note,
            ));
        }
        (None, None) => {}
    }
    Ok(())
}

fn absorb(out: &mut Vec<Fact>, index_facts: Vec<Fact>, work_facts: Vec<Fact>) {
    let work_keys: HashSet<Key> = work_facts.iter().map(key_of).collect();
    let index_keys: HashSet<Key> = index_facts.iter().map(key_of).collect();
    for mut fact in index_facts {
        if work_keys.contains(&key_of(&fact)) {
            fact.source = "both";
            out.push(fact);
        } else if fact.bucket != "compliant" {
            // A permitted import that survives only in the index is the
            // baseline copy of a file the working tree has already edited.
            // Violations, gaps and unresolved specifiers from that copy stay.
            out.push(fact);
        }
    }
    for fact in work_facts {
        if !index_keys.contains(&key_of(&fact)) {
            out.push(fact);
        }
    }
}

fn in_change_set(path: &str, changed: &HashSet<String>, renamed: &HashMap<String, String>) -> bool {
    changed.contains(path) || renamed.get(path).is_some_and(|old| changed.contains(old))
}

fn path_is_relevant(rules: &[ArchRule], path: &str) -> bool {
    matches_from(rules, path) && role(path).is_some()
}

fn count_file(path: &str, counted: &mut HashSet<String>, files_checked: &mut usize) {
    if counted.insert(path.to_string()) {
        *files_checked += 1;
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
    source: &'static str,
    staged: bool,
    count_omitted: bool,
    out: &mut Vec<Fact>,
    unresolved_omitted: &mut usize,
) -> bool {
    let Some(ext) = extension(path) else {
        return false;
    };
    let Some(adapter) = adapter_for(ext) else {
        return false;
    };
    let key = key_path(path, renamed);
    let analysis = match adapter.analyze(path, text) {
        Ok(analysis) => analysis,
        Err(_) => {
            out.push(gap_at(
                path,
                &key,
                in_change,
                source,
                staged,
                "the parser could not read this file",
            ));
            return true;
        }
    };
    let inconclusive = !analysis.diagnostics.is_empty();
    if inconclusive {
        out.push(gap_at(
            path,
            &key,
            in_change,
            source,
            staged,
            "the parser reported a syntax error, so this file's import list may be incomplete",
        ));
    }
    for import in &analysis.imports {
        let kind = import.kind.as_str();
        if import.kind == ImportKind::RequireUnknown {
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                source,
                staged,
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
                note: "the require() argument is not a string literal, so it was not checked. This is not a pass."
                    .into(),
            });
            continue;
        }
        if import.kind == ImportKind::Require {
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                source,
                staged,
                specifier: import.source.clone(),
                kind: kind.into(),
                rule_id: String::new(),
                bucket: "not-checked",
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
                note: "CommonJS require()".into(),
            });
            continue;
        }
        if unsupported_specifier(&import.source) {
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                source,
                staged,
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
                note: "This specifier uses a backslash or an absolute path, which this resolver does not support. It was not checked and it is not a pass."
                    .into(),
            });
            continue;
        }
        if import.kind == ImportKind::DynamicUnknown {
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                source,
                staged,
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
                if count_omitted {
                    *unresolved_omitted += 1;
                }
                continue;
            }
            out.push(Fact {
                key_path: key.clone(),
                display_path: path.into(),
                source,
                staged,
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
                source,
                staged,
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
                source,
                staged,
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
    inconclusive
}

fn unsupported_specifier(source: &str) -> bool {
    source.contains('\\') || source.starts_with('/') || source.contains(':')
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

fn merge(
    baseline: &[Fact],
    current: &[Fact],
    inconclusive: &HashMap<String, String>,
) -> Vec<ArchitectureRelationship> {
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
            let reason = inconclusive
                .get(&fact.display_path)
                .or_else(|| inconclusive.get(&fact.key_path));
            if let Some(reason) = reason {
                let mut copy = (*fact).clone();
                copy.bucket = "incomplete";
                copy.note =
                    format!("This is not a confirmed removal and it is not a pass. {reason}");
                rows.push(row(&copy, "uncertain"));
            } else {
                rows.push(row(fact, "removed"));
            }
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
    let status = match comparison {
        "removed" => "removed",
        "uncertain" => "incomplete",
        _ => fact.bucket,
    };
    let source = match comparison {
        "removed" | "uncertain" => "both",
        _ => fact.source,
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
        source: source.into(),
    }
}

fn explain(fact: &Fact, status: &str, comparison: &str) -> String {
    let place = if fact.line == 0 {
        fact.display_path.clone()
    } else {
        format!("{}:{}:{}", fact.display_path, fact.line, fact.column)
    };
    let body = match status {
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
            "Confirmed removal of `{}` ({}). The baseline import `{}` ({}) at {} resolved to `{}` and matched `{}`. The index and the working tree were both read, or confirmed absent, and this edge is gone from both. This is not proof the software is correct.",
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
            "{place} is {language}. Architecture guard does not resolve {language} imports, so a matching rule was not checked and this file is not compliant. This is not a pass.",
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
    };
    format!("{body}{}", copy_note(fact, comparison))
}

fn copy_note(fact: &Fact, comparison: &str) -> &'static str {
    if comparison == "removed" || comparison == "uncertain" {
        return "";
    }
    match (fact.source, fact.staged) {
        ("index", true) => " Evidence copy: index (staged).",
        ("index", false) => " Evidence copy: index.",
        ("working-tree", _) => " Evidence copy: working tree.",
        _ => "",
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
    source: &'static str,
    staged: bool,
    note: &str,
) -> Fact {
    let in_change = changed.contains(&path.text)
        || renamed
            .get(&path.text)
            .is_some_and(|old| changed.contains(old));
    gap_at(
        &path.text,
        &key_path(&path.text, renamed),
        in_change,
        source,
        staged,
        note,
    )
}

fn gap_at(
    path: &str,
    key: &str,
    in_change: bool,
    source: &'static str,
    staged: bool,
    note: &str,
) -> Fact {
    Fact {
        key_path: key.into(),
        display_path: path.into(),
        source,
        staged,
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

fn load_index(
    root: &Path,
    path: &str,
    index_paths: &BTreeSet<String>,
    index_link: &HashSet<String>,
) -> Result<Body> {
    if !index_paths.contains(path) {
        return Ok(Body::Missing);
    }
    if index_link.contains(path) {
        return Ok(Body::Gap("the file is a symlink and was not followed"));
    }
    match index_blob(root, path)? {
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

fn load_work(root: &Path, path: &str) -> Result<Body> {
    match classify_worktree(root, path) {
        Work::File { large: false } => {
            let full = work_path(root, path);
            match fs::read(&full) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => Ok(Body::Text(text)),
                    Err(_) => Ok(Body::Gap("the file is not UTF-8 and was not parsed")),
                },
                Err(error) => Err(Error(format!("cannot read {path}: {error}"))),
            }
        }
        other => Ok(unread_body(other)),
    }
}

/// A file the walk did not open. Only `Absent` is confirmed absence.
/// Every other unread result is a gap, so it cannot confirm a removal.
fn unread_body(work: Work) -> Body {
    match work {
        Work::Absent => Body::Missing,
        Work::Link => Body::Gap("the file is a symlink and was not followed"),
        Work::Blocked(note) | Work::Unreadable(note) => Body::Gap(note),
        Work::File { large: true } => Body::Gap("the file is larger than 1 MiB and was not parsed"),
        // The caller reads a small regular file itself. If this arm is
        // reached, the bytes were not read, so the path is not absent.
        Work::File { large: false } => Body::Gap("the file was not read"),
    }
}

enum Work {
    Absent,
    File {
        large: bool,
    },
    Link,
    Blocked(&'static str),
    /// `symlink_metadata` failed for a reason other than confirmed absence.
    Unreadable(&'static str),
}

/// Walk each path component with `symlink_metadata`. A symlink component
/// stops the walk, so an ancestor directory link is not followed and the
/// bytes beyond it are not read.
fn classify_worktree(root: &Path, rel: &str) -> Work {
    if !safe_path(rel) {
        return Work::Absent;
    }
    let mut current = root.to_path_buf();
    let segments: Vec<&str> = rel.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        current.push(segment);
        let meta = match fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(error) => return work_from_metadata_error(&error),
        };
        let last = index + 1 == segments.len();
        if meta.file_type().is_symlink() {
            return if last {
                Work::Link
            } else {
                Work::Blocked("an ancestor directory is a symlink and was not followed")
            };
        }
        if last {
            if !meta.is_file() {
                return Work::Absent;
            }
            return Work::File {
                large: meta.len() > MAX_BYTES,
            };
        }
        if !meta.is_dir() {
            return Work::Absent;
        }
    }
    Work::Absent
}

fn work_path(root: &Path, rel: &str) -> std::path::PathBuf {
    let mut full = root.to_path_buf();
    for segment in rel.split('/') {
        full.push(segment);
    }
    full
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

/// `NotFound` is the only confirmed absence. Permission errors and any
/// other I/O failure stay unread, so they cannot confirm a removal.
/// shortcut: a platform that reports a denied path as `NotFound` is still
/// treated as absent, because that is the kind the operating system returned.
fn work_from_metadata_error(error: &std::io::Error) -> Work {
    match error.kind() {
        std::io::ErrorKind::NotFound => Work::Absent,
        std::io::ErrorKind::PermissionDenied => {
            Work::Unreadable("permission was denied, so the path was not read")
        }
        _ => Work::Unreadable("an unexpected I/O error occurred, so the path was not read"),
    }
}

/// A skipped non-UTF-8 path, or an index conflict, means the check did not
/// see every path. `complete` is then false. A report that would have said
/// `compliant` becomes `incomplete`. A violation already found stays listed.
fn seal_completeness(
    complete: bool,
    status: &str,
    index_conflict: bool,
    non_utf8: bool,
) -> (bool, String) {
    let skipped = index_conflict || non_utf8;
    let status = if status == "compliant" && skipped {
        "incomplete"
    } else {
        status
    };
    (complete && !skipped, status.to_string())
}

pub(crate) enum ReadText {
    Missing,
    Gap(&'static str),
    Text(String),
}

fn to_read(body: Body) -> ReadText {
    match body {
        Body::Missing => ReadText::Missing,
        Body::Gap(note) => ReadText::Gap(note),
        Body::Text(text) => ReadText::Text(text),
    }
}

pub(crate) fn read_baseline_text(root: &Path, commit: &str, path: &str) -> Result<ReadText> {
    Ok(to_read(baseline_text(root, commit, path)?))
}

/// The staged blob. The caller has already decided the path is a regular
/// index file. A missing blob is absence, not a permission error.
pub(crate) fn read_index_blob_text(root: &Path, path: &str) -> Result<ReadText> {
    match index_blob(root, path)? {
        None => Ok(ReadText::Missing),
        Some(bytes) if bytes.len() as u64 > MAX_BYTES => Ok(ReadText::Gap(
            "the file is larger than 1 MiB and was not parsed",
        )),
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(ReadText::Text(text)),
            Err(_) => Ok(ReadText::Gap("the file is not UTF-8 and was not parsed")),
        },
    }
}

pub(crate) fn read_worktree_text(root: &Path, path: &str) -> Result<ReadText> {
    Ok(to_read(load_work(root, path)?))
}

#[cfg(test)]
mod tests {
    use super::{seal_completeness, unread_body, work_from_metadata_error, Body};
    use std::io::{Error, ErrorKind};

    fn gap_note(work: super::Work) -> &'static str {
        match unread_body(work) {
            Body::Gap(note) => note,
            Body::Missing => panic!("the path was treated as confirmed absence"),
            Body::Text(_) => panic!("the path was treated as file text"),
        }
    }

    #[test]
    fn not_found_is_confirmed_absence() {
        let work = work_from_metadata_error(&Error::new(ErrorKind::NotFound, "missing"));
        assert!(matches!(unread_body(work), Body::Missing));
    }

    #[test]
    fn permission_denied_is_not_a_confirmed_removal() {
        let work = work_from_metadata_error(&Error::new(ErrorKind::PermissionDenied, "denied"));
        let note = gap_note(work);
        assert!(note.contains("permission"), "{note}");
    }

    #[test]
    fn an_unexpected_io_error_is_not_a_confirmed_removal() {
        let work = work_from_metadata_error(&Error::new(ErrorKind::Interrupted, "signal"));
        let note = gap_note(work);
        assert!(
            note.contains("I/O") || note.contains("unexpected"),
            "{note}"
        );
    }

    #[test]
    fn a_skipped_non_utf8_path_is_not_a_complete_check() {
        let (complete, status) = seal_completeness(true, "compliant", false, true);
        assert!(!complete);
        assert_eq!(status, "incomplete");
    }

    #[test]
    fn a_representable_tree_can_still_be_complete() {
        let (complete, status) = seal_completeness(true, "compliant", false, false);
        assert!(complete);
        assert_eq!(status, "compliant");
    }

    #[test]
    fn a_violation_stays_visible_when_a_path_cannot_be_represented() {
        let (complete, status) = seal_completeness(true, "violated", false, true);
        assert!(!complete);
        assert_eq!(status, "violated");
    }

    #[test]
    fn an_index_conflict_still_blocks_a_complete_pass() {
        let (complete, status) = seal_completeness(true, "compliant", true, false);
        assert!(!complete);
        assert_eq!(status, "incomplete");
    }
}
