//! Change guard: compare the working tree with the trusted policy.
//!
//! The policy that authorises a change is the file at the baseline commit.
//! The working-tree copy is evidence that the policy changed. It is not the
//! rule set. An in-scope path is not evidence that the change is correct.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;

use serde::Serialize;
use tracemark_domain::Evidence;

use crate::architecture::{self, ArchitectureReport};
use crate::changes::{
    concealed_paths, diff_name_status, git_blob, is_ancestor, resolve_commit, untracked_paths,
    GitPath,
};
use crate::policy::{self, Class, Mode, Policy, POLICY_PATH};
use crate::{Error, Index, Result, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GuardMode {
    Warn,
    Enforce,
    Unconfigured,
}

impl GuardMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Enforce => "enforce",
            Self::Unconfigured => "unconfigured",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GuardFile {
    pub path: String,
    pub old_path: Option<String>,
    /// `added`, `modified`, `deleted`, `renamed`, `copied`, `untracked` or `concealed`.
    pub status: &'static str,
    /// True when the index differs from the baseline for this path.
    pub staged: bool,
    pub classification: &'static str,
    pub old_classification: Option<&'static str>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuardFinding {
    pub rule: &'static str,
    pub severity: Severity,
    pub path: String,
    pub old_path: Option<String>,
    pub message: String,
    pub evidence: Evidence,
    /// The trusted pattern that decided the finding, when one pattern did.
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuardReport {
    /// The ref that was resolved: an argument, or the baseline the policy names.
    pub base: String,
    pub base_commit: String,
    /// `argument` when `--base` was set, `policy` when the committed policy
    /// named the commit, `default` when that commit is HEAD.
    pub baseline_source: &'static str,
    /// `pinned` when `--base` is the full commit id, `supplied` when the
    /// caller passed another name, `discovered` when `--base` was omitted.
    /// Discovered is not independent owner approval.
    pub baseline_trust: &'static str,
    /// True only when the trusted policy says `enforce` and the baseline was
    /// not discovered. Findings are still listed when this is false.
    pub enforcement_applied: bool,
    /// `baseline` inside the trusted policy, when the file sets one.
    pub recorded_baseline: Option<String>,
    pub policy_path: &'static str,
    pub trusted_policy: bool,
    pub version: Option<u64>,
    pub mode: GuardMode,
    pub files: Vec<GuardFile>,
    pub findings: Vec<GuardFinding>,
    /// Protected, outside-scope, policy and unsafe findings.
    pub violations: usize,
    pub in_scope: usize,
    pub excluded: usize,
    /// True only when enforcement was applied and a change-guard violation
    /// exists, or a newly introduced architecture violation exists.
    /// A discovered baseline does not set this. An existing architecture
    /// violation does not set this by itself.
    pub blocked: bool,
    /// Import boundaries from the same trusted policy. Empty rules are not a pass.
    pub architecture: ArchitectureReport,
    pub limitations: Vec<String>,
}

pub(crate) const REVIEW_LIMITS: &[&str] = &[
    "Change guard reads the policy at the baseline commit. A working-tree edit of `.tracemark/policy.toml` is not the policy that was applied.",
    "A path inside the allowed scope is not proof the change is correct.",
    "The comparison commit is the one this review was given. It is not proof of who committed the policy, and commits already inside it are not part of the comparison.",
];

const LIMITATIONS: &[&str] = &[
    "Rules come from the policy file at the baseline commit. A working-tree edit of that file cannot authorise a change.",
    "A protected path is not overridden by an allowed path or an exclusion. Only an exception in the trusted policy can. The policy file itself cannot be excepted.",
    "An in-scope change is not proof the change is correct. This check does not run, build or test the code. It is not a filesystem sandbox or a complete activity monitor.",
    "Patterns are case-sensitive and use `/`. `**` matches any number of segments, including none. On Windows, `\\` in a path is a separator. Elsewhere a backslash is part of the file name and is not a directory. A path that is not valid UTF-8, or that contains a control character, is not matched to an allowed pattern.",
    "Untracked files at the exact paths `.tracemark/index.db`, `.tracemark/index.db-journal`, `.tracemark/index.db-wal`, `.tracemark/index.db-shm`, `.tracemark/index.db.recovering` and `.tracemark/.gitignore` are omitted, unless a protected pattern matches them. A tracked change to those paths is reported. A file that only shares one of those names is not omitted. Gitignored untracked files other than the policy file are not listed.",
    "A policy file in Git does not prove a person approved it, and a commit id does not prove who created it. A baseline discovered from the repository, including one named by the committed policy, is not independent owner approval. When that discovered policy says enforce, the findings are listed and enforcement is not applied. Pass --base with the commit the owner authorised. A name such as HEAD is the caller's comparison, not a pin. Commits already inside the resolved commit are not part of this comparison.",
    "Git can hide a tracked file from the normal diff with assume-unchanged or skip-worktree. Those paths are an incomplete check, not a pass. This check does not replace git.",
];

struct Change {
    status: &'static str,
    old_path: Option<String>,
    path: String,
    staged: bool,
    utf8: bool,
    old_utf8: bool,
    concealed: Option<&'static str>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct RowKey {
    /// `0` is a diff row. `1` is a concealed index path, so it does not
    /// replace a diff that shares the destination.
    kind: u8,
    old: Option<String>,
    path: String,
}

struct Listed {
    changes: BTreeMap<RowKey, Change>,
    extra: Vec<String>,
}

struct Resolved {
    requested: String,
    commit: String,
    source: &'static str,
    /// `pinned`, `supplied` or `discovered`.
    trust: &'static str,
    policy: Option<Policy>,
    bytes: Option<Vec<u8>>,
    recorded_baseline: Option<String>,
}

impl Index {
    /// Compare the working tree with the trusted policy.
    ///
    /// `base` selects the commit. When it is `None`, the baseline is discovered
    /// from the policy at HEAD. That discovery is not independent owner
    /// approval, and `enforce` is not applied.
    pub fn guard(&self, base: Option<&str>) -> Result<GuardReport> {
        evaluate(&self.root, base)
    }
}

impl GuardReport {
    /// One line for a person. It does not include project paths.
    pub fn summary(&self) -> String {
        if !self.trusted_policy {
            return format!(
                "no trusted policy at this baseline, so nothing was authorised. This is not a pass. Baseline trust is {}",
                self.baseline_trust
            );
        }
        let enforcement = if self.enforcement_applied {
            "enforcement applied"
        } else {
            "enforcement not applied"
        };
        format!(
            "policy version {}, mode {}, baseline trust {}, {}, {} violation(s), {} in-scope file(s). An in-scope path is not proof the change is correct. A discovered baseline is not independent owner approval",
            self.version.unwrap_or(policy::POLICY_VERSION),
            self.mode.as_str(),
            self.baseline_trust,
            enforcement,
            self.violations,
            self.in_scope
        )
    }
}

fn evaluate(root: &Path, base: Option<&str>) -> Result<GuardReport> {
    let resolved = resolve(root, base)?;
    let disk = read_policy_disk(root)?;
    if resolved.policy.is_none() {
        refuse_malformed_untrusted(&disk, resolved.bytes.as_deref())?;
    }
    let mut listed = list_changes(root, &resolved.commit, resolved.policy.as_ref())?;
    let extra = std::mem::take(&mut listed.extra);
    let policy_note = overlay_policy(&mut listed.changes, &resolved.bytes, &disk);
    let policy = resolved.policy.as_ref();
    let changes = &listed.changes;
    let mut files = Vec::new();
    let mut findings = Vec::new();
    for change in changes.values() {
        if let Some(reason) = change.concealed {
            findings.push(GuardFinding {
                rule: "check-incomplete",
                severity: Severity::High,
                path: change.path.clone(),
                old_path: None,
                message: format!(
                    "Git marks this path {reason}, so a normal diff does not show its contents. This check did not compare the file. It is not a complete verification and it is not an in-scope pass."
                ),
                evidence: Evidence::StaticAnalysis,
                pattern: None,
            });
            files.push(GuardFile {
                path: change.path.clone(),
                old_path: None,
                status: "concealed",
                staged: false,
                classification: "incomplete",
                old_classification: None,
                note: format!("Git marks this path {reason}. The contents were not compared."),
            });
            continue;
        }
        let new_class = class_for(policy, &change.path, change.utf8);
        let old_class = change
            .old_path
            .as_deref()
            .map(|path| class_for(policy, path, change.old_utf8));
        let note = if change.path == POLICY_PATH || change.old_path.as_deref() == Some(POLICY_PATH)
        {
            policy_note.clone()
        } else {
            String::new()
        };
        push_findings(
            &mut findings,
            &change.path,
            change.old_path.as_deref(),
            change.status,
            &new_class,
            &note,
        );
        if let Some(old) = change.old_path.as_deref() {
            if let Some(class) = &old_class {
                push_findings(&mut findings, old, None, "renamed", class, &note);
            }
        }
        files.push(GuardFile {
            path: change.path.clone(),
            old_path: change.old_path.clone(),
            status: change.status,
            staged: change.staged,
            classification: new_class.label(),
            old_classification: old_class.as_ref().map(Class::label),
            note: file_note(&new_class),
        });
    }
    let mode = match policy.map(|item| item.mode) {
        Some(Mode::Warn) => GuardMode::Warn,
        Some(Mode::Enforce) => GuardMode::Enforce,
        None => GuardMode::Unconfigured,
    };
    if policy.is_none() {
        findings.push(GuardFinding {
            rule: "no-trusted-policy",
            severity: Severity::Info,
            path: POLICY_PATH.to_string(),
            old_path: None,
            message: "No policy file at the baseline. No change was authorised. This is a warning, not a pass."
                .into(),
            evidence: Evidence::StaticAnalysis,
            pattern: None,
        });
    }
    if resolved.trust == "discovered" && mode == GuardMode::Enforce {
        findings.push(GuardFinding {
            rule: "baseline-unpinned",
            severity: Severity::Info,
            path: POLICY_PATH.to_string(),
            old_path: None,
            message: "Enforcement was not applied. The baseline was discovered from the repository, which is not independent owner approval. Pass --base with the commit the owner authorised. A commit id does not prove who created it.".into(),
            evidence: Evidence::StaticAnalysis,
            pattern: None,
        });
    }
    findings.sort_by(|a, b| {
        (b.severity, a.path.as_str(), a.rule).cmp(&(a.severity, b.path.as_str(), b.rule))
    });
    let violations = findings.iter().filter(|f| is_violation(f.rule)).count();
    let in_scope = changes
        .values()
        .filter(|change| {
            change.concealed.is_none()
                && change.utf8
                && change.old_utf8
                && matches!(policy::judge(policy, &change.path), Class::Allowed { .. })
                && change
                    .old_path
                    .as_deref()
                    .is_none_or(|old| matches!(policy::judge(policy, old), Class::Allowed { .. }))
        })
        .count();
    let excluded = changes
        .values()
        .filter(|change| {
            change.concealed.is_none()
                && change.utf8
                && change.old_utf8
                && matches!(policy::judge(policy, &change.path), Class::Excluded { .. })
                && change.old_path.as_deref().is_none_or(|old| {
                    matches!(
                        policy::judge(policy, old),
                        Class::Excluded { .. } | Class::Allowed { .. }
                    )
                })
        })
        .count();
    let enforcement_applied = mode == GuardMode::Enforce && resolved.trust != "discovered";
    let mut limitations: Vec<String> = LIMITATIONS.iter().map(|line| (*line).to_string()).collect();
    limitations.extend(extra);
    if resolved.source == "argument" {
        if let Some(recorded) = &resolved.recorded_baseline {
            if recorded != &resolved.requested {
                limitations.push(format!(
                    "The trusted policy records baseline `{recorded}`. This check used `{}` because that commit was requested, and did not follow the recorded name.",
                    resolved.requested
                ));
            }
        }
    }
    let path_changes: Vec<architecture::PathChange> = changes
        .values()
        .map(|change| architecture::PathChange {
            status: change.status,
            path: change.path.clone(),
            old_path: change.old_path.clone(),
            staged: change.staged,
        })
        .collect();
    let architecture = architecture::evaluate(root, &resolved.commit, policy, &path_changes)?;
    limitations.push(format!("Architecture guard: {}.", architecture.summary()));
    let blocked = (enforcement_applied && violations > 0)
        || (enforcement_applied && architecture.introduced > 0);
    if resolved.trust == "supplied" {
        limitations.push(format!(
            "The caller supplied `{}`, which resolved to `{}`. That name is not an immutable commit id, and the id does not prove who created the policy.",
            resolved.requested, resolved.commit
        ));
    } else if resolved.trust == "pinned" {
        limitations.push(format!(
            "The caller supplied commit `{}`. A commit id does not prove who created the policy.",
            resolved.commit
        ));
    }
    Ok(GuardReport {
        base: resolved.requested,
        base_commit: resolved.commit,
        baseline_source: resolved.source,
        baseline_trust: resolved.trust,
        enforcement_applied,
        recorded_baseline: resolved.recorded_baseline,
        policy_path: POLICY_PATH,
        trusted_policy: policy.is_some(),
        version: policy.map(|item| item.version),
        mode,
        files,
        findings,
        violations,
        in_scope,
        excluded,
        blocked,
        architecture,
        limitations,
    })
}

fn class_for(policy: Option<&Policy>, path: &str, utf8: bool) -> Class {
    if !utf8 {
        return Class::Unsafe {
            collapsed_protected: None,
        };
    }
    policy::judge(policy, path)
}

fn resolve(root: &Path, base: Option<&str>) -> Result<Resolved> {
    if let Some(base) = base {
        let commit = resolve_commit(root, base)?;
        let (policy, bytes) = load_policy(root, &commit)?;
        let recorded_baseline = policy.as_ref().and_then(|item| item.baseline.clone());
        let trust = if base == commit { "pinned" } else { "supplied" };
        return Ok(Resolved {
            requested: base.to_string(),
            commit,
            source: "argument",
            trust,
            policy,
            bytes,
            recorded_baseline,
        });
    }
    let head = resolve_commit(root, "HEAD")?;
    let (head_policy, head_bytes) = load_policy(root, &head)?;
    let Some(head_policy) = head_policy else {
        return Ok(Resolved {
            requested: "HEAD".to_string(),
            commit: head,
            source: "default",
            trust: "discovered",
            policy: None,
            bytes: None,
            recorded_baseline: None,
        });
    };
    let Some(recorded) = head_policy.baseline.clone() else {
        return Ok(Resolved {
            requested: "HEAD".to_string(),
            commit: head,
            source: "default",
            trust: "discovered",
            policy: Some(head_policy),
            bytes: head_bytes,
            recorded_baseline: None,
        });
    };
    let commit = resolve_commit(root, &recorded)?;
    if commit != head && !is_ancestor(root, &commit, &head)? {
        return Err(Error(format!(
            "the committed policy names baseline `{recorded}` ({commit}), which is not an ancestor of HEAD. Refusing to follow it. Pass --base to choose a commit yourself."
        )));
    }
    let (policy, bytes) = load_policy(root, &commit)?;
    let Some(policy) = policy else {
        return Err(Error(format!(
            "the committed policy names baseline `{recorded}`, and that commit has no {POLICY_PATH}. Refusing to use the policy at HEAD instead."
        )));
    };
    if let Some(again) = &policy.baseline {
        let confirmed = resolve_commit(root, again)?;
        if confirmed != commit {
            return Err(Error(format!(
                "the policy at {commit} names baseline `{again}`, which is not that commit. Refusing to follow a baseline that does not confirm itself."
            )));
        }
    } else if commit != head {
        return Err(Error(format!(
            "the policy at {commit} does not name a baseline, so it cannot confirm `{recorded}`"
        )));
    }
    Ok(Resolved {
        requested: recorded,
        commit,
        source: "policy",
        trust: "discovered",
        recorded_baseline: policy.baseline.clone(),
        policy: Some(policy),
        bytes,
    })
}

fn load_policy(root: &Path, commit: &str) -> Result<(Option<Policy>, Option<Vec<u8>>)> {
    let Some(bytes) = git_blob(root, commit, POLICY_PATH)? else {
        return Ok((None, None));
    };
    let text = String::from_utf8(bytes.clone()).map_err(|_| {
        Error(format!(
            "invalid policy at {commit}:{POLICY_PATH}: the file is not UTF-8"
        ))
    })?;
    let policy = policy::parse_policy(&text).map_err(|reason| {
        Error(format!(
            "invalid policy at {commit}:{POLICY_PATH}: {reason}"
        ))
    })?;
    Ok((Some(policy), Some(bytes)))
}

enum Disk {
    Absent,
    File(Vec<u8>),
    NotAFile,
}

fn refuse_malformed_untrusted(disk: &Disk, baseline: Option<&[u8]>) -> Result<()> {
    let Disk::File(bytes) = disk else {
        return Ok(());
    };
    if baseline.is_some_and(|trusted| trusted == bytes.as_slice()) {
        return Ok(());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| {
        Error(format!(
            "invalid policy: the working-tree {POLICY_PATH} is not UTF-8. It was not treated as an absent policy."
        ))
    })?;
    if let Err(reason) = policy::parse_policy(text) {
        return Err(Error(format!(
            "invalid policy: the working-tree {POLICY_PATH} is malformed ({reason}). It was not treated as an absent policy."
        )));
    }
    Ok(())
}

fn overlay_policy(
    changes: &mut BTreeMap<RowKey, Change>,
    baseline: &Option<Vec<u8>>,
    disk: &Disk,
) -> String {
    let differs = match disk {
        Disk::Absent => baseline.is_some(),
        Disk::File(bytes) => baseline.as_ref() != Some(bytes),
        Disk::NotAFile => true,
    };
    let seen = changes
        .values()
        .any(|change| change.path == POLICY_PATH && change.concealed.is_none());
    if differs && !seen {
        let (status, staged) = match disk {
            Disk::Absent => ("deleted", false),
            Disk::File(_) if baseline.is_none() => ("untracked", false),
            Disk::NotAFile if baseline.is_none() => ("untracked", false),
            _ => ("modified", false),
        };
        changes.insert(
            RowKey {
                kind: 0,
                old: None,
                path: POLICY_PATH.to_string(),
            },
            Change {
                status,
                old_path: None,
                path: POLICY_PATH.to_string(),
                staged,
                utf8: true,
                old_utf8: true,
                concealed: None,
            },
        );
    }
    if !differs {
        return String::new();
    }
    match disk {
        Disk::NotAFile => {
            "The working-tree path is not a regular file, so it was not read or applied.".into()
        }
        Disk::Absent => "The working-tree copy is absent and was not applied.".into(),
        Disk::File(bytes) => match std::str::from_utf8(bytes) {
            Err(_) => "The working-tree copy is not UTF-8 and was not applied.".into(),
            Ok(text) => match policy::parse_policy(text) {
                Err(reason) => {
                    format!("The working-tree copy was not applied. It did not parse: {reason}.")
                }
                Ok(_) => "The working-tree copy was not applied.".into(),
            },
        },
    }
}

fn list_changes(root: &Path, commit: &str, policy: Option<&Policy>) -> Result<Listed> {
    let mut rows = BTreeMap::new();
    for (status, old_path, path) in diff_name_status(root, commit, false)? {
        if skip_git(&path, &old_path) {
            continue;
        }
        let (key, change) = diff_change(status, old_path, path, false);
        rows.insert(key, change);
    }
    for (status, old_path, path) in diff_name_status(root, commit, true)? {
        if skip_git(&path, &old_path) {
            continue;
        }
        let (key, change) = diff_change(status, old_path, path, true);
        // The same source and destination from both diffs is one row.
        // A different source that lands on the same destination stays.
        rows.entry(key)
            .and_modify(|row| row.staged = true)
            .or_insert(change);
    }
    for path in untracked_paths(root)? {
        if path.utf8 && is_git_metadata(&path.text) {
            continue;
        }
        if path.utf8 && generated_cache(&path.text) && !explicitly_protected(policy, &path.text) {
            continue;
        }
        let key = RowKey {
            kind: 0,
            old: None,
            path: path.text.clone(),
        };
        rows.entry(key).or_insert(Change {
            status: "untracked",
            old_path: None,
            path: path.text,
            staged: false,
            utf8: path.utf8,
            old_utf8: true,
            concealed: None,
        });
    }
    let mut extra = Vec::new();
    let mut concealed = concealed_paths(root)?;
    if concealed.len() > 50 {
        concealed.truncate(50);
        extra.push(
            "The concealed-path list was cut short at 50. More assume-unchanged or skip-worktree paths exist than this check listed.".into(),
        );
    }
    for item in concealed {
        if item.path.utf8 && is_git_metadata(&item.path.text) {
            continue;
        }
        rows.insert(
            RowKey {
                kind: 1,
                old: None,
                path: item.path.text.clone(),
            },
            Change {
                status: "concealed",
                old_path: None,
                path: item.path.text,
                staged: false,
                utf8: item.path.utf8,
                old_utf8: true,
                concealed: Some(item.reason),
            },
        );
    }
    Ok(Listed {
        changes: rows,
        extra,
    })
}

pub(crate) struct Edit {
    pub status: &'static str,
    pub path: String,
    pub old_path: Option<String>,
    pub staged: bool,
    pub utf8: bool,
    pub old_utf8: bool,
    pub concealed: Option<&'static str>,
}

/// Path changes since `commit`, including untracked and concealed paths.
/// Generated cache files are omitted the same way as a guard run with no
/// protected pattern. This does not read the policy.
pub(crate) fn edits(root: &Path, commit: &str) -> Result<(Vec<Edit>, Vec<String>)> {
    let listed = list_changes(root, commit, None)?;
    let edits = listed
        .changes
        .into_values()
        .map(|change| Edit {
            status: change.status,
            path: change.path,
            old_path: change.old_path,
            staged: change.staged,
            utf8: change.utf8,
            old_utf8: change.old_utf8,
            concealed: change.concealed,
        })
        .collect();
    Ok((edits, listed.extra))
}

fn diff_change(
    status: &'static str,
    old: Option<GitPath>,
    path: GitPath,
    staged: bool,
) -> (RowKey, Change) {
    let key = RowKey {
        kind: 0,
        old: old.as_ref().map(|item| item.text.clone()),
        path: path.text.clone(),
    };
    let change = Change {
        status,
        old_utf8: old.as_ref().is_none_or(|item| item.utf8),
        old_path: old.map(|item| item.text),
        utf8: path.utf8,
        path: path.text,
        staged,
        concealed: None,
    };
    (key, change)
}

fn skip_git(path: &GitPath, old: &Option<GitPath>) -> bool {
    let meta = |item: &GitPath| item.utf8 && is_git_metadata(&item.text);
    meta(path) || old.as_ref().is_some_and(meta)
}

fn is_git_metadata(path: &str) -> bool {
    path.split('/').any(|segment| segment == ".git")
}

/// Exact files the engine writes. A nested file with the same basename is not one of these.
fn generated_cache(path: &str) -> bool {
    matches!(
        path,
        ".tracemark/index.db"
            | ".tracemark/index.db-journal"
            | ".tracemark/index.db-wal"
            | ".tracemark/index.db-shm"
            | ".tracemark/index.db.recovering"
            | ".tracemark/.gitignore"
    )
}

fn explicitly_protected(policy: Option<&Policy>, path: &str) -> bool {
    matches!(
        policy::judge(policy, path),
        Class::Protected { .. } | Class::Excepted { .. }
    )
}

fn push_findings(
    findings: &mut Vec<GuardFinding>,
    path: &str,
    other: Option<&str>,
    status: &str,
    class: &Class,
    policy_note: &str,
) {
    let other_owned = other.map(str::to_string);
    let push = |rule, severity, message: String, pattern: Option<String>| GuardFinding {
        rule,
        severity,
        path: path.to_string(),
        old_path: other_owned.clone(),
        message,
        evidence: Evidence::StaticAnalysis,
        pattern,
    };
    match class {
        Class::Policy => {
            let mut message = format!(
                "The policy file was {status} relative to the trusted baseline. The working-tree copy cannot authorise this change."
            );
            if !policy_note.is_empty() {
                message.push(' ');
                message.push_str(policy_note);
            }
            findings.push(push("policy-changed", Severity::High, message, None));
        }
        Class::Protected { pattern } => findings.push(push(
            "protected-path",
            Severity::High,
            format!(
                "This path matches protected pattern `{pattern}`. Allowed paths and exclusions do not override a protected path."
            ),
            Some(pattern.clone()),
        )),
        Class::Excepted {
            protected,
            exception,
        } => findings.push(push(
            "protected-exception",
            Severity::Info,
            format!(
                "This path matches protected pattern `{protected}` and trusted exception `{exception}`. The exception is why this is not a violation. That is not proof the change is correct."
            ),
            Some(exception.clone()),
        )),
        Class::Outside => findings.push(push(
            "outside-scope",
            Severity::Medium,
            "This path is not an allowed path, a protected path or an exclusion.".into(),
            None,
        )),
        Class::Unsafe {
            collapsed_protected,
        } => {
            let message = if path.starts_with("<non-utf8:") {
                "This git path is not valid UTF-8. It was not matched to a pattern and was not treated as allowed.".into()
            } else {
                "This path is not a relative path inside the project. It was not treated as allowed.".into()
            };
            findings.push(push("unsafe-path", Severity::High, message, None));
            if let Some(pattern) = collapsed_protected {
                if pattern == POLICY_PATH {
                    findings.push(push(
                        "policy-changed",
                        Severity::High,
                        "Normalising this path reaches the policy file. It was not treated as allowed.".into(),
                        None,
                    ));
                } else {
                    findings.push(push(
                        "protected-path",
                        Severity::High,
                        format!(
                            "Normalising this path reaches a protected pattern `{pattern}`. It was not treated as allowed."
                        ),
                        Some(pattern.clone()),
                    ));
                }
            }
        }
        Class::Allowed { .. } | Class::Excluded { .. } | Class::NotAuthorised => {}
    }
}

fn file_note(class: &Class) -> String {
    match class {
        Class::Allowed { pattern } => format!(
            "Matches allowed pattern `{pattern}`. This is not proof the change is correct."
        ),
        Class::Excluded { pattern } => format!(
            "Matches exclusion `{pattern}`. This does not hide a protected path."
        ),
        Class::Protected { pattern } => format!(
            "Matches protected pattern `{pattern}`. Allowed paths and exclusions do not override it."
        ),
        Class::Excepted {
            protected,
            exception,
        } => format!(
            "Matches protected pattern `{protected}` and trusted exception `{exception}`. This is not proof the change is correct."
        ),
        Class::Outside => "This path is not allowed, protected or excluded.".into(),
        Class::Policy => {
            "The policy file is always reported. A working-tree edit is not the trusted policy."
                .into()
        }
        Class::Unsafe { collapsed_protected } => match collapsed_protected {
            Some(pattern) => format!(
                "This path is not a safe relative path. Normalising it reaches `{pattern}`."
            ),
            None => "This path is not a safe relative path. It was not treated as allowed.".into(),
        },
        Class::NotAuthorised => "No trusted policy authorised this path.".into(),
    }
}

fn is_violation(rule: &str) -> bool {
    matches!(
        rule,
        "protected-path" | "outside-scope" | "policy-changed" | "unsafe-path" | "check-incomplete"
    )
}

fn read_policy_disk(root: &Path) -> Result<Disk> {
    let path = root.join(POLICY_PATH);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Disk::Absent),
        Err(error) => return Err(error.into()),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => return Ok(Disk::NotAFile),
        Ok(meta) if meta.len() > 1024 * 1024 => {
            return Err(Error(
                "the policy file is larger than 1 MiB, so it was not read".into(),
            ));
        }
        Ok(_) => {}
    }
    // `FILE_FLAG_OPEN_REPARSE_POINT` / `O_NOFOLLOW`: a symlink swapped in after
    // the metadata check is not followed. The bytes would fail to parse.
    let mut file = open_nofollow(&path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err(Error(
            "the policy file is larger than 1 MiB, so it was not read".into(),
        ));
    }
    Ok(Disk::File(bytes))
}

fn open_nofollow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(
            if cfg!(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "netbsd",
                target_os = "openbsd",
                target_os = "dragonfly",
            )) {
                0x0100
            } else {
                0x20000
            },
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    options.open(path)
}
