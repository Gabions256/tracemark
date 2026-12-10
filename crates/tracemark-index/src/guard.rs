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

use crate::changes::{diff_name_status, git_blob, is_ancestor, resolve_commit, untracked_paths};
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
    /// `added`, `modified`, `deleted`, `renamed`, `copied` or `untracked`.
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
    /// True only when the trusted policy sets `enforce` and a violation exists.
    /// Enforcement is a failed check, not a statement that any file is correct.
    pub blocked: bool,
    pub limitations: Vec<String>,
}

pub(crate) const REVIEW_LIMITS: &[&str] = &[
    "Change guard reads the policy at the baseline commit. A working-tree edit of `.tracemark/policy.toml` is not the policy that was applied.",
    "A path inside the allowed scope is not proof the change is correct.",
];

const LIMITATIONS: &[&str] = &[
    "Rules come from the policy file at the baseline commit. A working-tree edit of that file cannot authorise a change.",
    "A protected path is not overridden by an allowed path or an exclusion. Only an exception in the trusted policy can. The policy file itself cannot be excepted.",
    "An in-scope change is not proof the change is correct. This check does not run, build or test the code.",
    "Patterns are case-sensitive and use `/`. `**` matches any number of segments, including none. Gitignored untracked files other than the policy file are not listed. The index database and `.tracemark/.gitignore` are not evaluated.",
    "A policy committed at the baseline is trusted. To judge commits that may have retargeted that baseline, pass --base explicitly.",
];

struct Change {
    status: &'static str,
    old_path: Option<String>,
    path: String,
    staged: bool,
}

struct Resolved {
    requested: String,
    commit: String,
    source: &'static str,
    policy: Option<Policy>,
    bytes: Option<Vec<u8>>,
    recorded_baseline: Option<String>,
}

impl Index {
    /// Compare the working tree with the trusted policy.
    ///
    /// `base` selects the commit. When it is `None`, the committed policy's
    /// `baseline` is used, or `HEAD` when that file does not name one.
    pub fn guard(&self, base: Option<&str>) -> Result<GuardReport> {
        evaluate(&self.root, base)
    }
}

impl GuardReport {
    /// One line for a person. It does not include project paths.
    pub fn summary(&self) -> String {
        if !self.trusted_policy {
            return "no trusted policy at this baseline, so nothing was authorised. This is not a pass"
                .to_string();
        }
        format!(
            "policy version {}, mode {}, {} violation(s), {} in-scope file(s). An in-scope path is not proof the change is correct",
            self.version.unwrap_or(policy::POLICY_VERSION),
            self.mode.as_str(),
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
    let mut changes = list_changes(root, &resolved.commit)?;
    let policy_note = overlay_policy(&mut changes, &resolved.bytes, &disk);
    let policy = resolved.policy.as_ref();
    let mut files = Vec::new();
    let mut findings = Vec::new();
    for change in changes.values() {
        let new_class = policy::judge(policy, &change.path);
        let old_class = change
            .old_path
            .as_deref()
            .map(|path| policy::judge(policy, path));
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
    findings.sort_by(|a, b| {
        (b.severity, a.path.as_str(), a.rule).cmp(&(a.severity, b.path.as_str(), b.rule))
    });
    let violations = findings.iter().filter(|f| is_violation(f.rule)).count();
    let in_scope = changes
        .values()
        .filter(|change| {
            matches!(policy::judge(policy, &change.path), Class::Allowed { .. })
                && change
                    .old_path
                    .as_deref()
                    .is_none_or(|old| matches!(policy::judge(policy, old), Class::Allowed { .. }))
        })
        .count();
    let excluded = changes
        .values()
        .filter(|change| {
            matches!(policy::judge(policy, &change.path), Class::Excluded { .. })
                && change.old_path.as_deref().is_none_or(|old| {
                    matches!(
                        policy::judge(policy, old),
                        Class::Excluded { .. } | Class::Allowed { .. }
                    )
                })
        })
        .count();
    let mode = match policy.map(|item| item.mode) {
        Some(Mode::Warn) => GuardMode::Warn,
        Some(Mode::Enforce) => GuardMode::Enforce,
        None => GuardMode::Unconfigured,
    };
    let mut limitations: Vec<String> = LIMITATIONS.iter().map(|line| (*line).to_string()).collect();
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
    Ok(GuardReport {
        base: resolved.requested,
        base_commit: resolved.commit,
        baseline_source: resolved.source,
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
        blocked: mode == GuardMode::Enforce && violations > 0,
        limitations,
    })
}

fn resolve(root: &Path, base: Option<&str>) -> Result<Resolved> {
    if let Some(base) = base {
        let commit = resolve_commit(root, base)?;
        let (policy, bytes) = load_policy(root, &commit)?;
        let recorded_baseline = policy.as_ref().and_then(|item| item.baseline.clone());
        return Ok(Resolved {
            requested: base.to_string(),
            commit,
            source: "argument",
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
    changes: &mut BTreeMap<String, Change>,
    baseline: &Option<Vec<u8>>,
    disk: &Disk,
) -> String {
    let differs = match disk {
        Disk::Absent => baseline.is_some(),
        Disk::File(bytes) => baseline.as_ref() != Some(bytes),
        Disk::NotAFile => true,
    };
    if differs && !changes.contains_key(POLICY_PATH) {
        let (status, staged) = match disk {
            Disk::Absent => ("deleted", false),
            Disk::File(_) if baseline.is_none() => ("untracked", false),
            Disk::NotAFile if baseline.is_none() => ("untracked", false),
            _ => ("modified", false),
        };
        changes.insert(
            POLICY_PATH.to_string(),
            Change {
                status,
                old_path: None,
                path: POLICY_PATH.to_string(),
                staged,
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

fn list_changes(root: &Path, commit: &str) -> Result<BTreeMap<String, Change>> {
    let mut rows = BTreeMap::new();
    for (status, old_path, path) in diff_name_status(root, commit, false)? {
        if keep(&path, &old_path) {
            rows.insert(
                path.clone(),
                Change {
                    status,
                    old_path,
                    path,
                    staged: false,
                },
            );
        }
    }
    for (status, old_path, path) in diff_name_status(root, commit, true)? {
        if !keep(&path, &old_path) {
            continue;
        }
        rows.entry(path.clone())
            .and_modify(|row| {
                row.staged = true;
                if row.old_path.is_none() && old_path.is_some() {
                    row.status = status;
                    row.old_path = old_path.clone();
                }
            })
            .or_insert(Change {
                status,
                old_path,
                path,
                staged: true,
            });
    }
    for path in untracked_paths(root)? {
        if hidden(&path) {
            continue;
        }
        rows.entry(path.clone()).or_insert(Change {
            status: "untracked",
            old_path: None,
            path,
            staged: false,
        });
    }
    Ok(rows)
}

fn keep(path: &str, old: &Option<String>) -> bool {
    !hidden(path) || old.as_ref().is_some_and(|old| !hidden(old))
}

fn hidden(path: &str) -> bool {
    if path.split('/').any(|segment| segment == ".git") {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with(".tracemark/")
        && matches!(
            name,
            "index.db"
                | "index.db-journal"
                | "index.db-wal"
                | "index.db-shm"
                | "index.db.recovering"
                | ".gitignore"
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
    if hidden(path) {
        return;
    }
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
            findings.push(push(
                "unsafe-path",
                Severity::High,
                "This path is not a relative path inside the project. It was not treated as allowed.".into(),
                None,
            ));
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
        "protected-path" | "outside-scope" | "policy-changed" | "unsafe-path"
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
