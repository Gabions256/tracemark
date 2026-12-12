//! One engineering evidence report.
//!
//! This module does not parse source and does not apply a second set of
//! rules. It calls `Index::review`, which already composes change analysis,
//! change guard, architecture guard and test recommendations, then records
//! the source identity of that observation.
//!
//! A digest names bytes that were read. It does not authenticate a person
//! and it is not a signature. Two reads are not an atomic snapshot.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use tracemark_domain::fnv1a_hex;

use crate::changes::{
    self, diff_name_status, git, git_blob, resolve_commit, untracked_paths, GitPath,
};
use crate::policy::POLICY_PATH;
use crate::{
    Index, IndexFreshness, Recommendation, Result, Review, Severity, INDEX_SCHEMA_VERSION,
};

/// Report contract. Independent of [`INDEX_SCHEMA_VERSION`] and of the package version.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

const ALGORITHM: &str = "fnv1a-64";
const OMITTED_UNTRACKED: &[&str] = &[
    ".tracemark/index.db",
    ".tracemark/index.db-journal",
    ".tracemark/index.db-wal",
    ".tracemark/index.db-shm",
    ".tracemark/index.db.recovering",
    ".tracemark/.gitignore",
];

/// The composed report. JSON is this value. Markdown is [`render_engineering_markdown`].
#[derive(Debug, Serialize)]
pub struct EngineeringReport {
    pub schema_version: u32,
    pub tracemark_version: &'static str,
    pub baseline: BaselineIdentity,
    pub source: SourceIdentity,
    pub tree: TreeState,
    pub policy: PolicyIdentity,
    pub index: IndexState,
    pub configuration: AnalysisConfiguration,
    pub outcome: Outcome,
    pub attention: Attention,
    /// The existing review, unchanged. Findings, guards and tests live here.
    pub review: Review,
    pub verification: Verification,
    pub privacy: ReportPrivacy,
    pub limitations: Vec<String>,
    pub next_actions: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct BaselineIdentity {
    pub requested: String,
    pub commit: String,
    pub source: String,
    pub trust: String,
    pub head: Option<String>,
    pub head_tree: Option<String>,
    /// HEAD names the last commit. It does not describe staged or uncommitted bytes.
    pub head_describes_worktree: bool,
}

#[derive(Debug, Serialize)]
pub struct Fingerprint {
    pub algorithm: &'static str,
    /// Absent when the bytes could not be read at all.
    pub digest: Option<String>,
    /// `complete`, `incomplete` or `unavailable`.
    pub status: &'static str,
    pub note: String,
}

#[derive(Debug, Serialize)]
pub struct SourceIdentity {
    pub committed: Fingerprint,
    pub staged: Fingerprint,
    pub worktree: Fingerprint,
    pub untracked: Fingerprint,
    pub policy_baseline: Fingerprint,
    pub policy_worktree: Fingerprint,
    pub configuration: Fingerprint,
    pub combined: Fingerprint,
    /// Combined digest from the read taken before analysis. Equal digests are
    /// not proof the tree was still during the whole read.
    pub combined_before: Option<String>,
    pub changed_during_generation: bool,
    pub authenticates_owner: bool,
    pub atomic_snapshot: bool,
}

#[derive(Debug, Serialize)]
pub struct TreeState {
    /// Index paths that differ from the baseline commit.
    pub staged_against_baseline: Vec<String>,
    /// Worktree paths that differ from the index.
    pub worktree_against_index: Vec<String>,
    pub untracked_included: Vec<String>,
    /// Cache files this tool writes. They are not source identity.
    pub untracked_omitted: Vec<String>,
    pub dirty: bool,
}

#[derive(Debug, Serialize)]
pub struct PolicyIdentity {
    pub path: &'static str,
    pub applied: &'static str,
    pub baseline_digest: Option<String>,
    pub worktree_digest: Option<String>,
    pub worktree_differs: bool,
    pub version: Option<u64>,
    pub mode: String,
    pub trusted: bool,
}

#[derive(Debug, Serialize)]
pub struct IndexState {
    pub schema: i64,
    /// True when the index did not match the tree before this report rescanned.
    pub was_stale: bool,
    pub rescanned: bool,
    /// True only when the rescan finished, nothing was unreadable, and the
    /// two source reads matched. Still not proof the bytes were still the
    /// whole time.
    pub current: bool,
    pub freshness: IndexFreshness,
}

#[derive(Debug, Serialize)]
pub struct AnalysisConfiguration {
    pub base: String,
    pub depth: u32,
    pub report_schema: u32,
    pub index_schema: i64,
    pub tests_executed: u32,
    pub runtime_coverage: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    /// `request_changes`, `review_carefully`, `approve_after_checks` or `no_rule_flagged`.
    pub code: &'static str,
    pub label: &'static str,
    pub reason: String,
    /// Always false. This report does not approve a change.
    pub approval: bool,
    pub means: &'static str,
    /// True only when a trusted policy was applied, architecture rules were
    /// configured and fully read, and neither guard reported a violation.
    /// This is not approval and not proof the software is correct.
    pub no_violation_in_checked_scope: bool,
    pub enforcement_applied: bool,
}

#[derive(Debug, Serialize)]
pub struct Attention {
    pub blocking: Vec<AttentionItem>,
    pub review_required: Vec<AttentionItem>,
    pub informational: Vec<AttentionItem>,
    pub incomplete: Vec<AttentionItem>,
    pub unconfigured: Vec<AttentionItem>,
}

#[derive(Debug, Serialize)]
pub struct AttentionItem {
    pub id: String,
    pub path: String,
    pub line: u32,
    pub summary: String,
}

#[derive(Debug, Serialize)]
pub struct Verification {
    pub tests_executed: u32,
    pub test_results: &'static str,
    pub runtime_coverage: &'static str,
    pub tests_recommended: usize,
    pub tests_gaps: usize,
    pub change_guard: &'static str,
    pub architecture_guard: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ReportPrivacy {
    pub file_contents_included: bool,
    pub environment_included: bool,
    /// This build does not scan reports for secrets.
    pub secret_scan: &'static str,
    pub may_contain: &'static [&'static str],
}

struct Observation {
    head: Option<String>,
    head_tree: Option<String>,
    committed: Fingerprint,
    staged: Fingerprint,
    worktree: Fingerprint,
    untracked: Fingerprint,
    policy_baseline: Fingerprint,
    policy_worktree: Fingerprint,
    configuration: Fingerprint,
    combined: Fingerprint,
    staged_paths: Vec<String>,
    worktree_paths: Vec<String>,
    untracked_included: Vec<String>,
    untracked_omitted: Vec<String>,
    /// The index differs from HEAD. A later commit than the baseline does not set this.
    index_differs_from_head: bool,
    baseline_policy_bytes: Option<Vec<u8>>,
    worktree_policy_bytes: Option<Vec<u8>>,
    policy_differs: bool,
}

impl Index {
    /// Write the Markdown and JSON the caller already rendered. Only the two fixed names under `.tracemark/`.
    pub fn save_engineering_files(&self, markdown: &str, json: &str) -> Result<PathBuf> {
        save_engineering_report(&self.root, markdown, json)
    }

    /// Rescan, review, and attach the source identity of that review.
    pub fn engineering_report(&mut self, base: &str, depth: u32) -> Result<EngineeringReport> {
        let depth = depth.max(1);
        let before_fresh = self.freshness()?;
        let before = observe(&self.root, base, depth)?;
        let review = self.review(base, depth)?;
        let after_fresh = self.freshness()?;
        let after = observe(&self.root, base, depth)?;
        Ok(compose(
            review,
            before_fresh,
            after_fresh,
            before,
            after,
            depth,
        ))
    }
}

/// Write the two renderings under `.tracemark/`. The names are fixed.
/// A symbolic link is refused and not followed.
pub fn save_engineering_report(root: &Path, markdown: &str, json: &str) -> Result<PathBuf> {
    let dir = root.join(".tracemark");
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(crate::Error(format!(
                "index directory {} is a symbolic link, so the report was not written",
                dir.display()
            )));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(crate::Error(format!(
                "index directory {} is not a directory",
                dir.display()
            )));
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    fs::create_dir_all(&dir)?;
    let markdown_path = dir.join("engineering-report.md");
    let json_path = dir.join("engineering-report.json");
    for path in [&markdown_path, &json_path] {
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(crate::Error(format!(
                "report file {} is a symbolic link, so it was not written",
                path.display()
            )));
        }
    }
    write_new(&markdown_path, markdown.as_bytes())?;
    write_new(&json_path, json.as_bytes())?;
    Ok(markdown_path)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    Ok(())
}

fn compose(
    review: Review,
    before_fresh: IndexFreshness,
    after_fresh: IndexFreshness,
    before: Observation,
    after: Observation,
    depth: u32,
) -> EngineeringReport {
    let changed = before.combined.digest != after.combined.digest;
    let identity_complete = after.combined.status == "complete";
    let index_current = after_fresh.scanned
        && !after_fresh.stale
        && after_fresh.unreadable.is_empty()
        && !changed
        && identity_complete;
    let was_stale = before_fresh.stale || !before_fresh.scanned;
    let attention = attention_of(&review, &after, &after_fresh, changed, identity_complete);
    let no_violation = review.guard.trusted_policy
        && review.guard.violations == 0
        && review.guard.architecture.configured
        && review.guard.architecture.complete
        && review.guard.architecture.status == "compliant";
    let outcome = outcome_of(&review, no_violation);
    let mut limitations = limitations_of(&review, &after, changed, was_stale, index_current);
    limitations.sort();
    limitations.dedup();
    let next_actions = next_actions_of(&outcome, &attention, &review);
    // A commit that is not the baseline still has a clean tree when the index
    // matches HEAD and the worktree matches the index. The baseline diff is
    // `staged_against_baseline`, not an uncommitted change.
    let dirty = after.index_differs_from_head
        || !after.worktree_paths.is_empty()
        || !after.untracked_included.is_empty();
    let verification = Verification {
        tests_executed: review.tests.tests_executed,
        test_results: review.tests.test_results,
        runtime_coverage: review.tests.runtime_coverage,
        tests_recommended: review.tests.tests_recommended,
        tests_gaps: review.tests.tests_gaps,
        change_guard: if review.guard.trusted_policy {
            "configured"
        } else {
            "unconfigured"
        },
        architecture_guard: if review.guard.architecture.configured {
            "configured"
        } else {
            "unconfigured"
        },
    };
    EngineeringReport {
        schema_version: REPORT_SCHEMA_VERSION,
        tracemark_version: env!("CARGO_PKG_VERSION"),
        baseline: BaselineIdentity {
            requested: review.guard.base.clone(),
            commit: review.guard.base_commit.clone(),
            source: review.guard.baseline_source.to_string(),
            trust: review.guard.baseline_trust.to_string(),
            head: after.head.clone(),
            head_tree: after.head_tree.clone(),
            head_describes_worktree: false,
        },
        source: SourceIdentity {
            committed: after.committed,
            staged: after.staged,
            worktree: after.worktree,
            untracked: after.untracked,
            policy_baseline: after.policy_baseline,
            policy_worktree: after.policy_worktree,
            configuration: after.configuration,
            combined: after.combined,
            combined_before: before.combined.digest,
            changed_during_generation: changed,
            authenticates_owner: false,
            atomic_snapshot: false,
        },
        tree: TreeState {
            staged_against_baseline: after.staged_paths,
            worktree_against_index: after.worktree_paths,
            untracked_included: after.untracked_included,
            untracked_omitted: after.untracked_omitted,
            dirty,
        },
        policy: PolicyIdentity {
            path: POLICY_PATH,
            applied: "baseline",
            baseline_digest: digest_of(&after.baseline_policy_bytes),
            worktree_digest: digest_of(&after.worktree_policy_bytes),
            worktree_differs: after.policy_differs,
            version: review.guard.version,
            mode: review.guard.mode.as_str().to_string(),
            trusted: review.guard.trusted_policy,
        },
        index: IndexState {
            schema: INDEX_SCHEMA_VERSION,
            was_stale,
            rescanned: true,
            current: index_current,
            freshness: after_fresh,
        },
        configuration: AnalysisConfiguration {
            base: review.changes.base.clone(),
            depth,
            report_schema: REPORT_SCHEMA_VERSION,
            index_schema: INDEX_SCHEMA_VERSION,
            tests_executed: review.tests.tests_executed,
            runtime_coverage: review.tests.runtime_coverage,
        },
        outcome,
        attention,
        verification,
        privacy: ReportPrivacy {
            file_contents_included: false,
            environment_included: false,
            secret_scan: "not performed",
            may_contain: &[
                "file paths",
                "symbol names",
                "import specifiers",
                "test titles",
                "diagnostic messages",
                "policy descriptions",
            ],
        },
        limitations,
        next_actions,
        review,
    }
}

fn digest_of(bytes: &Option<Vec<u8>>) -> Option<String> {
    bytes.as_ref().map(|bytes| fnv1a_hex(bytes))
}

fn outcome_of(review: &Review, no_violation: bool) -> Outcome {
    let (code, means) = match review.recommendation {
        Recommendation::RequestChanges => (
            "request_changes",
            "At least one blocking finding. This is not a measure of overall quality.",
        ),
        Recommendation::ReviewCarefully => (
            "review_carefully",
            "At least one high finding and no blocker. This is not approval.",
        ),
        Recommendation::ApproveAfterChecks => (
            "approve_after_checks",
            "The highest finding is medium. The listed checks are still open. This is not unconditional approval.",
        ),
        Recommendation::NoRuleFlagged => (
            "no_rule_flagged",
            "No rule flagged a risk. The code was not run, built or tested. This is not proof the change is correct.",
        ),
    };
    Outcome {
        code,
        label: review.recommendation.label(),
        reason: review.reason.clone(),
        approval: false,
        means,
        no_violation_in_checked_scope: no_violation,
        enforcement_applied: review.guard.enforcement_applied,
    }
}

fn attention_of(
    review: &Review,
    observed: &Observation,
    fresh: &IndexFreshness,
    changed: bool,
    identity_complete: bool,
) -> Attention {
    let mut blocking = Vec::new();
    let mut review_required = Vec::new();
    let mut informational = Vec::new();
    for finding in &review.findings {
        let item = AttentionItem {
            id: finding.rule.to_string(),
            path: finding.path.clone(),
            line: finding.line,
            summary: finding.message.clone(),
        };
        match finding.severity {
            Severity::Blocker => blocking.push(item),
            Severity::High | Severity::Medium => review_required.push(item),
            Severity::Info => informational.push(item),
        }
    }
    sort_items(&mut blocking);
    sort_items(&mut review_required);
    sort_items(&mut informational);

    let mut unconfigured = Vec::new();
    if !review.guard.trusted_policy {
        unconfigured.push(item(
            "change-guard",
            "",
            "No trusted policy. Nothing was authorised. This is not a pass.",
        ));
    }
    if !review.guard.architecture.configured {
        unconfigured.push(item(
            "architecture-guard",
            "",
            "No architecture rules were applied. No import was checked. This is not a pass.",
        ));
    }
    sort_items(&mut unconfigured);

    let mut incomplete = Vec::new();
    if !identity_complete {
        incomplete.push(item(
            "source-identity",
            "",
            "A source-state digest is incomplete or unavailable. The report does not cover every relevant byte.",
        ));
    }
    if changed {
        incomplete.push(item(
            "source-changed-during-generation",
            "",
            "The source digest changed between the read before analysis and the read after it. This report is not one snapshot.",
        ));
    }
    if !fresh.unreadable.is_empty() || fresh.stale || !fresh.scanned {
        incomplete.push(item(
            "index",
            "",
            "The index is not a current complete scan. Missing or unreadable paths were not treated as checked.",
        ));
    }
    if review.guard.architecture.configured && !review.guard.architecture.complete {
        incomplete.push(item(
            "architecture",
            "",
            "Architecture guard did not finish every file it selected. That is not a pass.",
        ));
    }
    if !review.tests.complete || review.tests.truncated {
        incomplete.push(item(
            "tests",
            "",
            "Test recommendations are incomplete or were cut short. A missing recommendation is not proof that no test is needed.",
        ));
    }
    if review.tests.tests_gaps > 0 {
        incomplete.push(item(
            "test-gaps",
            "",
            "At least one recommended test file is deleted or unreadable. It is not a test that can be run.",
        ));
    }
    if review
        .changes
        .files
        .iter()
        .any(|file| file.symbols.iter().any(|symbol| symbol.truncated))
        || review.guard.architecture.truncated
    {
        incomplete.push(item(
            "truncated",
            "",
            "A list of callers or architecture rows was cut short. The omitted rows are not a pass.",
        ));
    }
    if observed.committed.status != "complete"
        || observed.staged.status != "complete"
        || observed.worktree.status != "complete"
    {
        // The source-identity row already covers a failed digest. This note
        // names a symlink or an unread path when one was seen.
        if observed.worktree.note.contains("symlink") || observed.untracked.note.contains("symlink")
        {
            incomplete.push(item(
                "symlink",
                "",
                "A symbolic link was not followed. Its target is not part of this report.",
            ));
        }
    }
    sort_items(&mut incomplete);
    Attention {
        blocking,
        review_required,
        informational,
        incomplete,
        unconfigured,
    }
}

fn item(id: &str, path: &str, summary: &str) -> AttentionItem {
    AttentionItem {
        id: id.to_string(),
        path: path.to_string(),
        line: 0,
        summary: summary.to_string(),
    }
}

fn sort_items(items: &mut [AttentionItem]) {
    items.sort_by(|a, b| (&a.id, &a.path, a.line).cmp(&(&b.id, &b.path, b.line)));
}

fn limitations_of(
    review: &Review,
    observed: &Observation,
    changed: bool,
    was_stale: bool,
    index_current: bool,
) -> Vec<String> {
    let mut out: Vec<String> = review
        .limitations
        .iter()
        .map(|line| (*line).to_string())
        .collect();
    out.push(
        "This digest is FNV-1a of bytes this process read. It does not authenticate an owner and it is not a signature."
            .into(),
    );
    out.push(
        "The two source reads are not an atomic snapshot. A change that is made and undone between them is not detected."
            .into(),
    );
    out.push(
        "HEAD is the current commit. It does not describe staged content, uncommitted edits or untracked files."
            .into(),
    );
    out.push(
        "Tests executed: 0. A recommended test was not run. An executed test would still not, by itself, prove the change is correct. Runtime coverage was not measured."
            .into(),
    );
    out.push(
        "A missing finding is not proof of correctness. An unconfigured guard is not a successful guard."
            .into(),
    );
    out.push(
        "The report does not include file contents or environment variables. Paths, symbol names, import specifiers, test titles, diagnostics and policy text can still contain sensitive strings. Secrets are not scanned."
            .into(),
    );
    if changed {
        out.push(
            "The source digest changed while this report was being built. Do not treat it as evidence of one moment."
                .into(),
        );
    }
    if was_stale {
        out.push(
            "The index did not match the tree when this report started. The review rescanned. The result describes that rescan, not the stale index."
                .into(),
        );
    }
    if !index_current {
        out.push(
            "The index is not described as current. Unreadable paths, an unfinished scan, or a source change during the report keeps it incomplete."
                .into(),
        );
    }
    if observed.combined.status != "complete" {
        out.push(observed.combined.note.clone());
    }
    out
}

fn next_actions_of(outcome: &Outcome, attention: &Attention, review: &Review) -> Vec<String> {
    let mut actions = vec![outcome.means.to_string()];
    if !attention.blocking.is_empty() {
        actions.push(
            "A person should look at the blocking findings before approving the change.".into(),
        );
    }
    if !attention.review_required.is_empty() {
        actions.push(
            "A person should review the high and medium findings. They are not an unconditional approval."
                .into(),
        );
    }
    if !attention.unconfigured.is_empty() {
        actions.push(
            "A guard that is not configured did not check its scope. Configure it before treating that scope as verified."
                .into(),
        );
    }
    if !attention.incomplete.is_empty() {
        actions.push(
            "Incomplete evidence is not a pass. Read the gaps before treating the report as finished."
                .into(),
        );
    }
    if review.tests.tests_recommended > 0 || review.tests.tests_gaps > 0 {
        actions.push(format!(
            "Tests executed: 0. {} present test file(s) were recommended and {} verification gap(s) were listed. Run the present tests separately if a person wants that evidence.",
            review.tests.tests_recommended, review.tests.tests_gaps
        ));
    }
    if outcome.no_violation_in_checked_scope {
        actions.push(
            "No change-guard or architecture violation was detected in the scope those checks finished. That is not proof the change is correct."
                .into(),
        );
    }
    actions
}

fn observe(root: &Path, base: &str, depth: u32) -> Result<Observation> {
    let commit = resolve_commit(root, base)?;
    let head = resolve_commit(root, "HEAD").ok();
    let head_tree = git_text_ok(root, &["rev-parse", "--verify", "--quiet", "HEAD^{tree}"]);
    let committed = committed_fingerprint(head.as_deref(), head_tree.as_deref());
    let (staged, staged_paths) = staged_fingerprint(root, &commit)?;
    let (worktree, worktree_paths) = worktree_fingerprint(root)?;
    let (untracked, included, omitted) = untracked_fingerprint(root)?;
    let baseline_policy = match git_blob(root, &commit, POLICY_PATH)? {
        Some(bytes) => PolicySeen::Bytes(bytes),
        None => PolicySeen::Absent,
    };
    let worktree_policy = read_policy_worktree(root);
    let policy_baseline = policy_fingerprint(
        "baseline policy",
        &baseline_policy,
        "The baseline has no policy file. That absence was observed.",
    );
    let policy_worktree = policy_fingerprint(
        "working-tree policy",
        &worktree_policy,
        "The working tree has no policy file. That absence was observed.",
    );
    let index_differs_from_head = match &head {
        Some(_) => !diff_name_status(root, "HEAD", true)?.is_empty(),
        None => true,
    };
    let configuration = config_fingerprint(base, &commit, depth);
    let combined = combine(&[
        &committed,
        &staged,
        &worktree,
        &untracked,
        &policy_baseline,
        &policy_worktree,
        &configuration,
    ]);
    Ok(Observation {
        head,
        head_tree,
        committed,
        staged,
        worktree,
        untracked,
        policy_baseline,
        policy_worktree,
        configuration,
        combined,
        staged_paths,
        worktree_paths,
        untracked_included: included,
        untracked_omitted: omitted,
        index_differs_from_head,
        baseline_policy_bytes: policy_bytes(&baseline_policy),
        worktree_policy_bytes: policy_bytes(&worktree_policy),
        policy_differs: policy_differs(&baseline_policy, &worktree_policy),
    })
}

fn git_text_ok(root: &Path, args: &[&str]) -> Option<String> {
    git(root, args)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
        .filter(|text| !text.is_empty())
}

fn committed_fingerprint(head: Option<&str>, tree: Option<&str>) -> Fingerprint {
    match (head, tree) {
        (Some(head), Some(tree)) => Fingerprint {
            algorithm: ALGORITHM,
            digest: Some(fnv1a_hex(
                format!("commit\0{head}\0tree\0{tree}").as_bytes(),
            )),
            status: "complete",
            note: "The commit id and its tree id. This is not the working tree.".into(),
        },
        _ => Fingerprint {
            algorithm: ALGORITHM,
            digest: None,
            status: "unavailable",
            note: "HEAD could not be resolved, so the committed state has no digest.".into(),
        },
    }
}

fn staged_fingerprint(root: &Path, commit: &str) -> Result<(Fingerprint, Vec<String>)> {
    let listing = git(root, &["ls-files", "-z", "-s", "--"])?;
    let mut conflict = false;
    for part in listing
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
    {
        let Some(tab) = part.iter().position(|byte| *byte == b'\t') else {
            return Ok((
                incomplete(
                    "staged index",
                    "git ls-files returned a record this check does not understand",
                ),
                Vec::new(),
            ));
        };
        let meta = std::str::from_utf8(&part[..tab]).unwrap_or("");
        let stage = meta.split(' ').nth(2).unwrap_or("0");
        if stage != "0" {
            conflict = true;
        }
    }
    let mut paths = Vec::new();
    for (status, old, path) in diff_name_status(root, commit, true)? {
        let label = match old {
            Some(old) => format!("{status} {} -> {}", old.text, path.text),
            None => format!("{status} {}", path.text),
        };
        paths.push(label);
    }
    paths.sort();
    // `-s` carries blob ids. It does not carry assume-unchanged or skip-worktree.
    // Those tags change the change-guard result, so they belong in this digest.
    let flags = git(root, &["ls-files", "-z", "-v", "--"])?;
    let mut digest_bytes = listing;
    digest_bytes.extend_from_slice(b"\0flags\0");
    digest_bytes.extend_from_slice(&flags);
    if conflict {
        digest_bytes.extend_from_slice(b"\0conflict");
    }
    let status = if conflict { "incomplete" } else { "complete" };
    let note = if conflict {
        "The index has a conflict stage. Those paths were not treated as a clean staged tree. Assume-unchanged and skip-worktree tags are included."
    } else {
        "FNV-1a of `git ls-files -s` and the assume-unchanged and skip-worktree tags from `git ls-files -v`. The blob ids are the staged content. This does not read the working tree."
    };
    Ok((
        Fingerprint {
            algorithm: ALGORITHM,
            digest: Some(fnv1a_hex(&digest_bytes)),
            status,
            note: note.into(),
        },
        paths,
    ))
}

fn worktree_fingerprint(root: &Path) -> Result<(Fingerprint, Vec<String>)> {
    let (entries, conflicts) = changes::list_index_entries(root)?;
    let (worktree_modes, mode_note) = worktree_mode_overrides(root)?;
    // `core.filemode=false` means Git does not read the executable bit from
    // the worktree. Copying the index mode into this digest would make a
    // staged `chmod` look like a worktree change.
    let filemode = git_tracks_filemode(root)?;
    let mut records = Vec::new();
    let mut incomplete_note = None;
    if !conflicts.is_empty() {
        incomplete_note = Some(
            "The index has a conflict, so the worktree digest does not cover those paths."
                .to_string(),
        );
    }
    if incomplete_note.is_none() {
        incomplete_note = mode_note;
    }
    let mut entries = entries;
    entries.sort_by(|a, b| a.path.text.cmp(&b.path.text));
    for entry in entries {
        if omitted_cache(&entry.path.text) {
            continue;
        }
        let (status, digest) = hash_project_path(root, &entry.path.text, entry.path.utf8);
        if status != "file" && incomplete_note.is_none() && status != "absent" {
            incomplete_note = Some(format!(
                "Worktree path `{}` is {status} and was not fully hashed.",
                entry.path.text
            ));
        }
        let reported = worktree_modes.get(&entry.path.text).map(String::as_str);
        let mode = worktree_identity_mode(&entry.mode, reported, filemode);
        records.push(format!(
            "{}\0{}\0{}\0{}",
            entry.path.text, status, mode, digest
        ));
    }
    records.sort();
    let body = records.join("\n");
    let paths = worktree_names(root)?;
    let fingerprint = match incomplete_note {
        Some(note) => Fingerprint {
            algorithm: ALGORITHM,
            digest: Some(fnv1a_hex(body.as_bytes())),
            status: "incomplete",
            note,
        },
        None => Fingerprint {
            algorithm: ALGORITHM,
            digest: Some(fnv1a_hex(body.as_bytes())),
            status: "complete",
            note: "FNV-1a of each tracked file that was read, including the mode Git uses for that worktree file. Symbolic links were not followed. A mode Git does not track is not a separate identity."
                .into(),
        },
    };
    Ok((fingerprint, paths))
}

/// Worktree modes that differ from the index. `git diff-files` is what change
/// guard will treat as a change. The second mode is the worktree side of that
/// record. The map key is the Git path with no rewrite: a literal `\` is part
/// of the file name, not a directory separator.
fn worktree_mode_overrides(root: &Path) -> Result<(HashMap<String, String>, Option<String>)> {
    let out = git(root, &["diff-files", "-z", "--raw", "--"])?;
    Ok(parse_worktree_mode_overrides(&out))
}

fn parse_worktree_mode_overrides(out: &[u8]) -> (HashMap<String, String>, Option<String>) {
    let mut modes = HashMap::new();
    let mut note = None;
    let mut parts = out.split(|byte| *byte == 0).filter(|part| !part.is_empty());
    while let Some(meta) = parts.next() {
        let Some(path) = parts.next() else {
            note = Some(
                "git diff-files returned a record this check does not understand, so the worktree mode was not fully hashed."
                    .to_string(),
            );
            break;
        };
        let (Ok(meta), Ok(path)) = (std::str::from_utf8(meta), std::str::from_utf8(path)) else {
            note = Some(
                "A worktree path was not valid UTF-8, so its Git mode is not in this digest."
                    .to_string(),
            );
            continue;
        };
        let mode = meta.split_whitespace().nth(1).unwrap_or("");
        if mode.len() != 6 || !mode.chars().all(|ch| ch.is_ascii_hexdigit()) {
            note = Some(
                "git diff-files returned a mode this check does not understand, so the worktree mode was not fully hashed."
                    .to_string(),
            );
            continue;
        }
        modes.insert(path.to_string(), mode.to_string());
    }
    (modes, note)
}

/// Mode string that belongs in the worktree digest.
///
/// `reported` is the worktree side of `git diff-files` when Git saw a
/// difference. With `core.filemode=false`, Git copies the index executable
/// bit into that field instead of reading the working tree, so `100755` is
/// not a separate worktree identity. The staged digest still has the index mode.
fn worktree_identity_mode(index_mode: &str, reported: Option<&str>, filemode: bool) -> String {
    let mode = reported.unwrap_or(index_mode);
    if !filemode && mode == "100755" {
        "100644".to_string()
    } else {
        mode.to_string()
    }
}

fn git_tracks_filemode(root: &Path) -> Result<bool> {
    // A missing key is Git's default: honour the executable bit. `--default`
    // makes that a successful read instead of an empty failure.
    let out = git(
        root,
        &[
            "config",
            "--default",
            "true",
            "--type=bool",
            "core.filemode",
        ],
    )?;
    match std::str::from_utf8(&out).unwrap_or("").trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(crate::Error(format!(
            "git config core.filemode returned {other:?}, so the worktree mode was not read"
        ))),
    }
}

fn untracked_fingerprint(root: &Path) -> Result<(Fingerprint, Vec<String>, Vec<String>)> {
    let mut included = Vec::new();
    let mut omitted = Vec::new();
    let mut records = Vec::new();
    let mut note = None;
    let mut candidates = untracked_paths(root)?;
    // The scanner does not read `.git/info/exclude` or the global git
    // excludes file. `git ls-files --exclude-standard` does. A file hidden
    // only by those excludes is still indexed, so it belongs in this digest.
    let (tracked, tracked_non_utf8) = tracked_index_paths(root)?;
    if tracked_non_utf8 {
        note = Some(
            "A tracked path was not valid UTF-8, so this digest cannot show that every scanner file was classified."
                .to_string(),
        );
    }
    let mut seen = HashSet::new();
    for path in &candidates {
        if path.utf8 {
            seen.insert(path.text.replace('\\', "/"));
        }
    }
    let discovered = crate::discover(root)?;
    for relative in discovered
        .found
        .iter()
        .map(|(relative, _, _)| relative.clone())
        .chain(discovered.unsupported_paths)
    {
        let relative = relative.replace('\\', "/");
        if tracked.contains(&relative) || !seen.insert(relative.clone()) {
            continue;
        }
        candidates.push(GitPath {
            text: relative,
            utf8: true,
        });
    }
    for path in candidates {
        if !path.utf8 || path.text.split('/').any(|part| part == ".git") {
            note = Some(
                "An untracked path was not valid UTF-8, so its bytes are not in this digest."
                    .to_string(),
            );
            continue;
        }
        if omitted_cache(&path.text) {
            omitted.push(path.text);
            continue;
        }
        if path.text.split('/').any(|part| {
            matches!(
                part,
                ".git"
                    | "node_modules"
                    | "target"
                    | "dist"
                    | "build"
                    | "__pycache__"
                    | ".venv"
                    | "venv"
            )
        }) {
            omitted.push(path.text);
            continue;
        }
        let (status, digest) = hash_project_path(root, &path.text, true);
        if status != "file" && note.is_none() {
            note = Some(format!(
                "Untracked path `{}` is {status} and was not fully hashed.",
                path.text
            ));
        }
        records.push(format!("{}\0{}\0{}", path.text, status, digest));
        included.push(path.text);
    }
    included.sort();
    omitted.sort();
    records.sort();
    let fingerprint = Fingerprint {
        algorithm: ALGORITHM,
        digest: Some(fnv1a_hex(records.join("\n").as_bytes())),
        status: if note.is_some() {
            "incomplete"
        } else {
            "complete"
        },
        note: note.unwrap_or_else(|| {
            "FNV-1a of untracked files included in the analysis. A file the scanner indexes is included even when .git/info/exclude or the global git excludes file hides it from git. Index cache files are omitted."
                .into()
        }),
    };
    Ok((fingerprint, included, omitted))
}

fn omitted_cache(path: &str) -> bool {
    OMITTED_UNTRACKED.contains(&path)
}

fn worktree_names(root: &Path) -> Result<Vec<String>> {
    let out = git(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--relative",
        ],
    )?;
    let mut names = Vec::new();
    let parts: Vec<&[u8]> = out
        .split(|byte| *byte == 0)
        .filter(|p| !p.is_empty())
        .collect();
    let mut index = 0;
    while index + 1 < parts.len() {
        let status = String::from_utf8_lossy(parts[index]);
        if status.starts_with('R') || status.starts_with('C') {
            if index + 2 >= parts.len() {
                break;
            }
            let old = String::from_utf8_lossy(parts[index + 1]);
            let new = String::from_utf8_lossy(parts[index + 2]);
            names.push(format!("{status} {old} -> {new}"));
            index += 3;
        } else {
            names.push(format!(
                "{status} {}",
                String::from_utf8_lossy(parts[index + 1])
            ));
            index += 2;
        }
    }
    names.sort();
    Ok(names)
}

/// Paths in the Git index. These are tracked, so the worktree digest covers them.
fn tracked_index_paths(root: &Path) -> Result<(HashSet<String>, bool)> {
    let out = git(root, &["ls-files", "-z", "--"])?;
    let mut paths = HashSet::new();
    let mut non_utf8 = false;
    for part in out.split(|byte| *byte == 0).filter(|part| !part.is_empty()) {
        let Ok(text) = std::str::from_utf8(part) else {
            non_utf8 = true;
            continue;
        };
        paths.insert(text.replace('\\', "/"));
    }
    Ok((paths, non_utf8))
}

fn hash_project_path(root: &Path, rel: &str, utf8: bool) -> (&'static str, String) {
    if !utf8 || !safe_rel(rel) {
        return ("skipped", fnv1a_hex(rel.as_bytes()));
    }
    match classify(root, rel) {
        PathKind::File => match hash_file(&joined(root, rel)) {
            Ok(digest) => ("file", digest),
            Err(_) => ("unreadable", fnv1a_hex(b"unreadable")),
        },
        PathKind::Absent => ("absent", fnv1a_hex(b"absent")),
        PathKind::Symlink => ("symlink", fnv1a_hex(b"symlink")),
        PathKind::Unreadable => ("unreadable", fnv1a_hex(b"unreadable")),
    }
}

#[derive(PartialEq, Eq)]
enum PathKind {
    File,
    Absent,
    Symlink,
    Unreadable,
}

fn classify(root: &Path, rel: &str) -> PathKind {
    let mut current = root.to_path_buf();
    let segments: Vec<&str> = rel.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        current.push(segment);
        let meta = match fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return PathKind::Absent,
            Err(_) => return PathKind::Unreadable,
        };
        if meta.file_type().is_symlink() {
            return PathKind::Symlink;
        }
        let last = index + 1 == segments.len();
        if last {
            return if meta.is_file() {
                PathKind::File
            } else {
                PathKind::Unreadable
            };
        }
        if !meta.is_dir() {
            return PathKind::Unreadable;
        }
    }
    PathKind::Absent
}

fn joined(root: &Path, rel: &str) -> PathBuf {
    let mut full = root.to_path_buf();
    for segment in rel.split('/') {
        full.push(segment);
    }
    full
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = [0_u8; 8192];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        for byte in &buf[..read] {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    Ok(format!("{hash:016x}"))
}

fn safe_rel(path: &str) -> bool {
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

enum PolicySeen {
    Bytes(Vec<u8>),
    /// The path was confirmed missing. That is a complete observation.
    Absent,
    Unread(&'static str),
}

fn read_policy_worktree(root: &Path) -> PolicySeen {
    match classify(root, POLICY_PATH) {
        PathKind::Absent => PolicySeen::Absent,
        PathKind::File => match fs::read(joined(root, POLICY_PATH)) {
            Ok(bytes) => PolicySeen::Bytes(bytes),
            Err(_) => PolicySeen::Unread("The working-tree policy could not be read."),
        },
        PathKind::Symlink => {
            PolicySeen::Unread("The working-tree policy is a symbolic link and was not followed.")
        }
        PathKind::Unreadable => PolicySeen::Unread("The working-tree policy could not be read."),
    }
}

fn policy_bytes(seen: &PolicySeen) -> Option<Vec<u8>> {
    match seen {
        PolicySeen::Bytes(bytes) => Some(bytes.clone()),
        PolicySeen::Absent | PolicySeen::Unread(_) => None,
    }
}

fn policy_differs(baseline: &PolicySeen, work: &PolicySeen) -> bool {
    match (baseline, work) {
        (PolicySeen::Bytes(left), PolicySeen::Bytes(right)) => left != right,
        (PolicySeen::Absent, PolicySeen::Absent) => false,
        (PolicySeen::Bytes(_), PolicySeen::Absent) | (PolicySeen::Absent, PolicySeen::Bytes(_)) => {
            true
        }
        _ => false,
    }
}

fn policy_fingerprint(name: &str, seen: &PolicySeen, absent_note: &str) -> Fingerprint {
    match seen {
        PolicySeen::Bytes(bytes) => Fingerprint {
            algorithm: ALGORITHM,
            digest: Some(fnv1a_hex(bytes)),
            status: "complete",
            note: format!("FNV-1a of the {name} bytes that were read."),
        },
        PolicySeen::Absent => Fingerprint {
            algorithm: ALGORITHM,
            digest: Some(fnv1a_hex(format!("absent\0{name}").as_bytes())),
            status: "complete",
            note: absent_note.into(),
        },
        PolicySeen::Unread(note) => Fingerprint {
            algorithm: ALGORITHM,
            digest: None,
            status: "unavailable",
            note: (*note).into(),
        },
    }
}

fn config_fingerprint(base: &str, resolved: &str, depth: u32) -> Fingerprint {
    let body = format!(
        "schema\0{REPORT_SCHEMA_VERSION}\0base\0{base}\0resolved\0{resolved}\0depth\0{depth}"
    );
    Fingerprint {
        algorithm: ALGORITHM,
        digest: Some(fnv1a_hex(body.as_bytes())),
        status: "complete",
        note: "The report schema, the requested baseline, the resolved baseline commit and the caller depth. Not a source file."
            .into(),
    }
}

fn combine(parts: &[&Fingerprint]) -> Fingerprint {
    let mut body = String::new();
    let mut incomplete = false;
    let mut unavailable = false;
    for part in parts {
        body.push_str(part.status);
        body.push('\0');
        body.push_str(part.digest.as_deref().unwrap_or("none"));
        body.push('\n');
        match part.status {
            "complete" => {}
            "unavailable" => unavailable = true,
            _ => incomplete = true,
        }
    }
    let status =
        if incomplete || (unavailable && parts.iter().any(|part| part.status != "unavailable")) {
            "incomplete"
        } else if unavailable {
            "unavailable"
        } else {
            "complete"
        };
    let note = match status {
        "complete" => "FNV-1a of the component digests, in a fixed order.".to_string(),
        "unavailable" => "A component had no digest, so the combined identity is not complete.".into(),
        _ => "At least one component is incomplete or unavailable. The digest covers only the bytes that were read.".into(),
    };
    Fingerprint {
        algorithm: ALGORITHM,
        digest: Some(fnv1a_hex(body.as_bytes())),
        status,
        note,
    }
}

fn incomplete(name: &str, note: &str) -> Fingerprint {
    Fingerprint {
        algorithm: ALGORITHM,
        digest: None,
        status: "incomplete",
        note: format!("{name}: {note}"),
    }
}

/// Markdown for a person. Project text is placed in code spans.
pub fn render_engineering_markdown(report: &EngineeringReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "### Tracemark review: {}\n\n",
        report.outcome.label
    ));
    out.push_str(&format!(
        "Outcome `{}`. {}\n\n{}\n\nApproval: no. Tests executed: {}. Runtime coverage: {}.\n\n",
        report.outcome.code,
        report.outcome.means,
        report.outcome.reason,
        report.verification.tests_executed,
        report.verification.runtime_coverage
    ));

    out.push_str("## Review summary\n\n");
    out.push_str(&format!(
        "Blocking findings: {}. Review-required findings: {}. Informational findings: {}. Incomplete checks: {}. Unconfigured checks: {}.\n\n",
        report.attention.blocking.len(),
        report.attention.review_required.len(),
        report.attention.informational.len(),
        report.attention.incomplete.len(),
        report.attention.unconfigured.len()
    ));
    if report.outcome.no_violation_in_checked_scope {
        out.push_str("No change-guard or architecture violation was detected in the scope those checks finished. That is not proof the change is correct.\n\n");
    } else {
        out.push_str("This is not a statement that the checked scope is clear.\n\n");
    }
    out.push_str(&format!(
        "Enforcement applied: {}. Change guard: {}. Architecture guard: {}.\n\n",
        if report.outcome.enforcement_applied {
            "yes"
        } else {
            "no"
        },
        report.verification.change_guard,
        report.verification.architecture_guard
    ));

    out.push_str("## Source and baseline identity\n\n");
    out.push_str(&format!(
        "Report schema {} for Tracemark {}. Index schema {}. Requested baseline {}, resolved commit {}, source `{}`, trust `{}`.\n\n",
        report.schema_version,
        report.tracemark_version,
        report.index.schema,
        code(&report.baseline.requested),
        code(&report.baseline.commit),
        report.baseline.source,
        report.baseline.trust
    ));
    let head = report.baseline.head.as_deref().unwrap_or("unavailable");
    out.push_str(&format!(
        "HEAD is {}. HEAD does not describe the working tree. Source digest `{}` ({}, {}). Changed during generation: {}. Authenticates an owner: no. Atomic snapshot: no.\n\n",
        code(head),
        report.source.combined.digest.as_deref().unwrap_or("none"),
        report.source.combined.algorithm,
        report.source.combined.status,
        if report.source.changed_during_generation {
            "yes"
        } else {
            "no"
        }
    ));
    out.push_str(&format!(
        "Policy `{}` applied from the baseline. Baseline digest {}. Working-tree digest {}. Working-tree policy differs: {}.\n\n",
        report.policy.path,
        report.policy.baseline_digest.as_deref().unwrap_or("none"),
        report.policy.worktree_digest.as_deref().unwrap_or("none"),
        if report.policy.worktree_differs { "yes" } else { "no" }
    ));
    out.push_str(&format!(
        "Tree dirty: {}. Index current: {}. The index was stale at the start: {}.\n\n",
        if report.tree.dirty { "yes" } else { "no" },
        if report.index.current { "yes" } else { "no" },
        if report.index.was_stale { "yes" } else { "no" }
    ));

    out.push_str("## Changed files and symbols\n\n");
    if report.review.changes.files.is_empty() {
        out.push_str("No changed file was listed.\n\n");
    } else {
        for file in &report.review.changes.files {
            let title = match &file.old_path {
                Some(old) => format!("{} {} -> {}", file.status, old, file.path),
                None => format!("{} {}", file.status, file.path),
            };
            out.push_str(&format!("- {}\n", code(&title)));
            for symbol in file.symbols.iter().take(20) {
                out.push_str(&format!(
                    "  - {} {} at line {} [{}]\n",
                    symbol.change.label(),
                    code(&symbol.qualified_name),
                    symbol.line,
                    symbol.evidence.label()
                ));
            }
            if file.symbols.len() > 20 {
                out.push_str(
                    "  - Further symbols were cut short in this rendering. JSON has the rest.\n",
                );
            }
        }
        out.push('\n');
    }

    out.push_str("## Change scope verification\n\n");
    out.push_str(&format!("{}\n\n", report.review.guard.summary()));
    push_items(
        &mut out,
        "Blocking",
        &report.attention.blocking,
        &report.review,
    );
    push_items(
        &mut out,
        "Review required",
        &report.attention.review_required,
        &report.review,
    );
    push_items(
        &mut out,
        "Informational",
        &report.attention.informational,
        &report.review,
    );

    out.push_str("## Architecture verification\n\n");
    out.push_str(&format!(
        "{}\n\n",
        report.review.guard.architecture.summary()
    ));
    let rows: Vec<_> = report
        .review
        .guard
        .architecture
        .relationships
        .iter()
        .filter(|row| row.status != "compliant" && row.status != "exception")
        .take(20)
        .collect();
    for row in &rows {
        let place = if row.line > 0 {
            format!("{}:{}:{}", row.path, row.line, row.column)
        } else {
            row.path.clone()
        };
        let mut bits = vec![code(&row.status), code(&row.comparison)];
        if !plain(&row.rule_id).is_empty() {
            bits.push(code(&row.rule_id));
        }
        bits.push(code(&place));
        bits.retain(|bit| !bit.is_empty());
        out.push_str(&format!(
            "- {} [{}]\n",
            bits.join(" "),
            row.evidence.label()
        ));
    }
    if report
        .review
        .guard
        .architecture
        .relationships
        .iter()
        .filter(|row| row.status != "compliant" && row.status != "exception")
        .count()
        > rows.len()
    {
        out.push_str("\nArchitecture rows were cut short in this rendering. JSON has the rest.\n");
    }
    out.push('\n');

    out.push_str("## Dependency and impact analysis\n\n");
    let mut impacts = 0;
    for file in &report.review.changes.files {
        for symbol in &file.symbols {
            if symbol.may_affect.is_empty() {
                continue;
            }
            impacts += 1;
            if impacts > 20 {
                continue;
            }
            out.push_str(&format!(
                "- {} may affect {} linked caller(s). Each caller below has its own evidence class. The list is name matching, not a type check.\n",
                code(&symbol.qualified_name),
                symbol.may_affect.len()
            ));
            for edge in symbol.may_affect.iter().take(8) {
                out.push_str(&format!(
                    "  - {} calls {} at {} [{}]\n",
                    code(&edge.from),
                    code(&edge.to),
                    code(&format!("{}:{}:{}", edge.path, edge.line, edge.column)),
                    edge.evidence.label()
                ));
            }
            if symbol.may_affect.len() > 8 || symbol.truncated {
                out.push_str(
                    "  - Further callers were cut short in this rendering. JSON has the rest.\n",
                );
            }
        }
    }
    if impacts == 0 {
        out.push_str("No linked caller was listed for the changed symbols.\n");
    }
    if impacts > 20 {
        out.push_str("Further impact rows were cut short in this rendering. JSON has the rest.\n");
    }
    out.push('\n');

    out.push_str("## Recommended tests\n\n");
    out.push_str(&format!(
        "{}\n\n{}\n\n",
        report.review.tests.summary(),
        report.review.tests.outcome_note
    ));
    for item in report.review.tests.recommendations.iter().take(20) {
        let why = item
            .reasons
            .first()
            .map(|reason| reason.message.as_str())
            .unwrap_or("No reason was recorded.");
        out.push_str(&format!(
            "- {} {} ({}) {}\n",
            item.class.label(),
            code(&item.path),
            item.availability,
            one_line(why)
        ));
    }
    if report.review.tests.recommendations.len() > 20 {
        out.push_str("\nTest rows were cut short in this rendering. JSON has the rest.\n");
    }
    out.push('\n');

    out.push_str("## Verification gaps\n\n");
    if report.attention.incomplete.is_empty() && report.attention.unconfigured.is_empty() {
        out.push_str("No incomplete or unconfigured check was recorded. That is not proof the change is correct.\n\n");
    } else {
        push_items(
            &mut out,
            "Incomplete",
            &report.attention.incomplete,
            &report.review,
        );
        push_items(
            &mut out,
            "Unconfigured",
            &report.attention.unconfigured,
            &report.review,
        );
    }
    out.push_str(&format!(
        "Tests executed: {}. Test results: {}. Runtime coverage: {}.\n\n",
        report.verification.tests_executed,
        report.verification.test_results,
        report.verification.runtime_coverage
    ));

    out.push_str("## Limitations\n\n");
    for line in &report.limitations {
        out.push_str(&format!("- {}\n", one_line(line)));
    }
    out.push('\n');

    out.push_str("## Recommended next actions\n\n");
    for action in &report.next_actions {
        out.push_str(&format!("- {}\n", one_line(action)));
    }
    out.push('\n');
    out
}

fn push_items(out: &mut String, title: &str, items: &[AttentionItem], review: &Review) {
    if items.is_empty() {
        return;
    }
    out.push_str(&format!("{title}:\n\n"));
    for item in items.iter().take(30) {
        let place = if item.line > 0 {
            format!("{}:{}", item.path, item.line)
        } else if !item.path.is_empty() && item.path != item.id {
            item.path.clone()
        } else {
            String::new()
        };
        let located = if place.is_empty() {
            code(&item.id)
        } else {
            format!("{} {}", code(&item.id), code(&place))
        };
        let finding = review.findings.iter().find(|finding| {
            finding.rule == item.id
                && finding.path == item.path
                && finding.line == item.line
                && finding.message == item.summary
        });
        let evidence = finding
            .map(|finding| format!(" [{}]", finding.evidence.label()))
            .unwrap_or_default();
        out.push_str(&format!(
            "- {}{evidence} {}\n",
            located,
            one_line(&item.summary)
        ));
        if let Some(finding) = finding {
            for site in finding.sites.iter().take(20) {
                out.push_str(&format!(
                    "  - {} calls {} at {} [{}]\n",
                    code(&site.from),
                    code(&site.to),
                    code(&format!("{}:{}:{}", site.path, site.line, site.column)),
                    site.evidence.label()
                ));
            }
            if finding.sites.len() > 20 {
                out.push_str(
                    "  - Further call sites were cut short in this rendering. JSON has the rest.\n",
                );
            }
        }
    }
    if items.len() > 30 {
        out.push_str("- Further rows were cut short in this rendering. JSON has the rest.\n");
    }
    out.push('\n');
}

fn code(text: &str) -> String {
    let body = plain(text);
    if body.is_empty() {
        String::new()
    } else {
        format!("`{body}`")
    }
}

/// Project text is one line. `<` and `>` become HTML entities so a Markdown
/// viewer does not treat them as a tag. Backticks and pipes cannot open a
/// code span or a table cell.
fn plain(text: &str) -> String {
    let replaced = text
        .replace(['`', '\n', '\r', '|'], " ")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut out = String::with_capacity(replaced.len());
    let mut space = false;
    for ch in replaced.chars() {
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() && !matches!(ch, ',' | ';' | ':' | ')' | '(') {
            out.push(' ');
        }
        space = false;
        out.push(ch);
    }
    out
}

fn one_line(text: &str) -> String {
    plain(text)
}

impl EngineeringReport {
    /// Pretty JSON of this report. The same bytes `--format json` prints.
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Same exit decision as `tracemark review`: enforcement, or a finding at or above `threshold`.
    pub fn fails(&self, threshold: Option<Severity>) -> bool {
        self.review.guard.blocked
            || threshold.is_some_and(|level| {
                self.review
                    .findings
                    .iter()
                    .any(|finding| finding.severity >= level)
            })
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(root: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("tracemark-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join(".tracemark")).unwrap();
        git(&root, &["init", "-q"]);
        fs::write(
            root.join(".tracemark/policy.toml"),
            "version = 1\nmode = \"warn\"\nallowed = [\"src/**\"]\nprotected = []\n",
        )
        .unwrap();
        fs::write(root.join("src/a.ts"), "export function a() { return 1; }\n").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "base"]);
        root
    }

    #[test]
    fn an_edit_between_the_two_reads_is_not_one_snapshot() {
        let root = fixture("evidence-during");
        let mut index = Index::open(&root).unwrap();
        let before_fresh = index.freshness().unwrap();
        let before = observe(&root, "HEAD", 2).unwrap();
        fs::write(root.join("src/a.ts"), "export function a() { return 2; }\n").unwrap();
        let review = index.review("HEAD", 2).unwrap();
        let after_fresh = index.freshness().unwrap();
        let after = observe(&root, "HEAD", 2).unwrap();
        let report = compose(review, before_fresh, after_fresh, before, after, 2);
        assert!(report.source.changed_during_generation);
        assert!(!report.index.current);
        assert!(report
            .attention
            .incomplete
            .iter()
            .any(|item| item.id == "source-changed-during-generation"));
        assert!(!report.outcome.approval);
    }

    #[test]
    fn a_literal_backslash_stays_the_git_path_in_a_worktree_mode() {
        let raw = b":100644 100755 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb M\0foo\\bar.ts\0:100644 100644 cccccccccccccccccccccccccccccccccccccccc cccccccccccccccccccccccccccccccccccccccc M\0foo/bar.ts\0";
        let (modes, note) = parse_worktree_mode_overrides(raw);
        assert!(note.is_none(), "{note:?}");
        assert_eq!(
            modes.get("foo\\bar.ts").map(String::as_str),
            Some("100755"),
            "the literal backslash path was rewritten: {modes:?}"
        );
        assert_eq!(modes.get("foo/bar.ts").map(String::as_str), Some("100644"));
        let reported = modes.get("foo\\bar.ts").map(String::as_str);
        assert_eq!(worktree_identity_mode("100644", reported, true), "100755");
        assert_eq!(
            worktree_identity_mode("100644", modes.get("foo/bar.ts").map(String::as_str), true),
            "100644"
        );
    }

    #[test]
    fn an_unobserved_executable_bit_is_not_a_worktree_mode() {
        assert_eq!(worktree_identity_mode("100755", None, false), "100644");
        assert_eq!(
            worktree_identity_mode("100644", Some("100755"), false),
            "100644"
        );
        assert_eq!(
            worktree_identity_mode("100644", Some("100755"), true),
            "100755"
        );
        assert_eq!(
            worktree_identity_mode("100755", Some("100644"), true),
            "100644"
        );
        assert_eq!(worktree_identity_mode("120000", None, false), "120000");
        assert_eq!(worktree_identity_mode("100644", None, false), "100644");
    }

    #[test]
    fn truncation_is_incomplete_evidence() {
        let root = fixture("evidence-truncated");
        let mut index = Index::open(&root).unwrap();
        let mut review = index.review("HEAD", 2).unwrap();
        review.guard.architecture.truncated = true;
        let observed = observe(&root, "HEAD", 2).unwrap();
        let fresh = index.freshness().unwrap();
        let attention = attention_of(&review, &observed, &fresh, false, true);
        assert!(attention
            .incomplete
            .iter()
            .any(|item| item.id == "truncated"));
    }
}
