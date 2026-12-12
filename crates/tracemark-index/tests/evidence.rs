//! Engineering evidence reports against throwaway git repositories.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tracemark_index::{
    render_engineering_markdown, save_engineering_report, EngineeringReport, Index,
    REPORT_SCHEMA_VERSION,
};

fn git(root: &Path, args: &[&str]) -> String {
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
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn write(root: &Path, path: &str, content: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
}

fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("evidence-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    root
}

fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
}

const POLICY: &str = "\
version = 1
mode = \"warn\"
allowed = [\"src/checkout/**\", \"tests/**\"]
protected = [\"src/auth/**\", \"src/db/**\"]
exclude = [\"dist/**\"]
architecture = [{ id = \"checkout-db\", description = \"Checkout must not import the database\", severity = \"high\", from = \"src/checkout/**\", to = \"src/db/**\" }]
";

fn project(name: &str) -> PathBuf {
    let root = repo(name);
    write(&root, ".tracemark/policy.toml", POLICY);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 1; }\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &root,
        "src/db/store.ts",
        "export function save() { return 1; }\n",
    );
    commit(&root);
    root
}

fn report(root: &Path, base: &str) -> EngineeringReport {
    let mut index = Index::open(root).unwrap();
    index.engineering_report(base, 2).unwrap()
}

fn head(root: &Path) -> String {
    git(root, &["rev-parse", "HEAD"]).trim().to_string()
}

#[test]
fn schema_is_independent_of_the_index_and_the_package() {
    let root = project("schema");
    let report = report(&root, "HEAD");
    assert_eq!(report.schema_version, REPORT_SCHEMA_VERSION);
    assert_eq!(report.schema_version, 1);
    assert_eq!(report.index.schema, 5);
    assert_eq!(report.tracemark_version, "0.5.0");
    assert_ne!(report.schema_version.to_string(), report.tracemark_version);
    assert_ne!(report.index.schema, report.schema_version as i64);
}

#[test]
fn attention_items_are_ordered_by_id_path_and_line() {
    let root = project("order");
    write(&root, "notes/b.txt", "b\n");
    write(&root, "notes/a.txt", "a\n");
    let report = report(&root, "HEAD");
    let paths: Vec<_> = report
        .attention
        .informational
        .iter()
        .filter(|item| item.id == "not-analysed")
        .map(|item| item.path.clone())
        .collect();
    assert_eq!(paths, ["notes/a.txt", "notes/b.txt"]);
}

#[test]
fn supplied_head_does_not_describe_the_worktree() {
    let root = project("supplied");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    let report = report(&root, "HEAD");
    assert_eq!(report.baseline.trust, "supplied");
    assert_eq!(report.baseline.source, "argument");
    assert_eq!(report.baseline.commit, head(&root));
    assert_eq!(
        report.baseline.head.as_deref(),
        Some(report.baseline.commit.as_str())
    );
    assert!(!report.baseline.head_describes_worktree);
    assert!(report.tree.dirty);
}

#[test]
fn a_full_commit_id_is_a_pinned_baseline() {
    let root = project("pinned");
    let sha = head(&root);
    let report = report(&root, &sha);
    assert_eq!(report.baseline.trust, "pinned");
    assert_eq!(report.baseline.commit, sha);
    assert_eq!(report.baseline.requested, sha);
}

#[test]
fn a_worktree_policy_edit_is_not_the_applied_policy() {
    let root = project("policy");
    let before = report(&root, "HEAD");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"**\"]\nprotected = []\n",
    );
    let after = report(&root, "HEAD");
    assert_eq!(before.policy.baseline_digest, after.policy.baseline_digest);
    assert_ne!(before.policy.worktree_digest, after.policy.worktree_digest);
    assert!(after.policy.worktree_differs);
    assert_eq!(after.policy.applied, "baseline");
    assert!(after
        .review
        .findings
        .iter()
        .any(|finding| finding.rule == "policy-changed"));
}

#[test]
fn staging_changes_the_staged_digest() {
    let root = project("stage");
    let clean = report(&root, "HEAD");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    git(&root, &["add", "src/checkout/cart.ts"]);
    let staged = report(&root, "HEAD");
    assert_ne!(clean.source.staged.digest, staged.source.staged.digest);
    assert!(staged
        .tree
        .staged_against_baseline
        .iter()
        .any(|row| row.contains("src/checkout/cart.ts")));
}

#[test]
fn a_later_worktree_edit_keeps_the_staged_digest() {
    let root = project("split");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    git(&root, &["add", "src/checkout/cart.ts"]);
    let staged = report(&root, "HEAD");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 3; }\n",
    );
    let both = report(&root, "HEAD");
    assert_eq!(staged.source.staged.digest, both.source.staged.digest);
    assert_ne!(staged.source.worktree.digest, both.source.worktree.digest);
    assert!(both
        .tree
        .worktree_against_index
        .iter()
        .any(|row| row.contains("src/checkout/cart.ts")));
    assert!(both
        .tree
        .staged_against_baseline
        .iter()
        .any(|row| row.contains("src/checkout/cart.ts")));
}

#[test]
fn an_untracked_file_changes_its_own_digest() {
    let root = project("untracked");
    let before = report(&root, "HEAD");
    write(
        &root,
        "src/checkout/extra.ts",
        "export function extra() { return 1; }\n",
    );
    let after = report(&root, "HEAD");
    assert_ne!(
        before.source.untracked.digest,
        after.source.untracked.digest
    );
    assert!(after
        .tree
        .untracked_included
        .iter()
        .any(|path| path == "src/checkout/extra.ts"));
    assert!(after.tree.dirty);
}

#[test]
fn a_scanner_file_hidden_by_git_exclude_stays_in_the_digest() {
    let root = project("exclude-info");
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/exclude"), "src/hidden.ts\n").unwrap();
    write(
        &root,
        "src/hidden.ts",
        "export function hidden() { return 1; }\n",
    );
    let listed = git(&root, &["ls-files", "-z", "--others", "--exclude-standard"]);
    assert!(
        !listed.contains("src/hidden.ts"),
        "git exclude-standard listed the file, so this test does not cover the gap"
    );
    let first = report(&root, "HEAD");
    assert!(
        first
            .tree
            .untracked_included
            .iter()
            .any(|path| path == "src/hidden.ts"),
        "the scanner indexes this file, but the digest omitted it"
    );
    assert_eq!(first.source.untracked.status, "complete");
    assert!(first.tree.dirty);
    write(
        &root,
        "src/hidden.ts",
        "export function hidden() { return 2; }\n",
    );
    let second = report(&root, "HEAD");
    assert_ne!(
        first.source.untracked.digest, second.source.untracked.digest,
        "editing an indexed file left the untracked digest unchanged"
    );
    assert_ne!(first.source.combined.digest, second.source.combined.digest);
}

#[test]
fn a_clean_committed_tree_is_not_dirty() {
    let root = project("clean");
    let report = report(&root, "HEAD");
    assert!(!report.tree.dirty);
    assert!(report.tree.staged_against_baseline.is_empty());
    assert!(report.tree.worktree_against_index.is_empty());
    assert!(report.tree.untracked_included.is_empty());
    assert!(!report.source.changed_during_generation);
    assert_eq!(report.source.combined.status, "complete");
}

#[test]
fn a_later_commit_is_not_a_dirty_tree() {
    let root = project("later");
    let base = head(&root);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    commit(&root);
    let report = report(&root, &base);
    assert_ne!(
        report.baseline.commit,
        report.baseline.head.as_deref().unwrap()
    );
    assert!(report
        .tree
        .staged_against_baseline
        .iter()
        .any(|row| row.contains("src/checkout/cart.ts")));
    assert!(report.tree.worktree_against_index.is_empty());
    assert!(!report.tree.dirty);
    assert_eq!(report.source.combined.status, "complete");
    assert!(report.index.current);
}

#[test]
fn the_same_tree_keeps_one_digest() {
    let root = project("stable");
    let first = report(&root, "HEAD");
    let second = report(&root, "HEAD");
    assert_eq!(first.source.combined.digest, second.source.combined.digest);
    assert_eq!(first.baseline.head, second.baseline.head);
}

#[test]
fn editing_a_file_changes_the_digest_and_not_head() {
    let root = project("identity");
    let before = report(&root, "HEAD");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 9; }\n",
    );
    let after = report(&root, "HEAD");
    assert_eq!(before.baseline.head, after.baseline.head);
    assert_ne!(before.source.combined.digest, after.source.combined.digest);
    assert_ne!(before.source.worktree.digest, after.source.worktree.digest);
}

#[test]
fn the_first_report_rescans_and_does_not_describe_the_old_index() {
    let root = project("stale");
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 4; }\n",
    );
    let fresh = index.freshness().unwrap();
    assert!(fresh.stale);
    let report = index.engineering_report("HEAD", 2).unwrap();
    assert!(report.index.was_stale);
    assert!(report.index.rescanned);
    assert!(report.index.current);
    assert!(report
        .limitations
        .iter()
        .any(|line| line.contains("rescanned")));
}

#[test]
fn no_policy_is_unconfigured_and_not_a_pass() {
    let root = repo("nopolicy");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 1; }\n",
    );
    commit(&root);
    let report = report(&root, "HEAD");
    assert!(!report.outcome.approval);
    assert!(!report.outcome.no_violation_in_checked_scope);
    assert_eq!(report.verification.change_guard, "unconfigured");
    assert_eq!(report.verification.architecture_guard, "unconfigured");
    let ids: Vec<_> = report
        .attention
        .unconfigured
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(ids, ["architecture-guard", "change-guard"]);
    assert_eq!(report.source.policy_baseline.status, "complete");
    assert_eq!(report.source.policy_worktree.status, "complete");
    assert!(report.policy.baseline_digest.is_none());
    assert_eq!(report.source.combined.status, "complete");
    assert!(!report
        .attention
        .incomplete
        .iter()
        .any(|item| item.id == "source-identity"));
}

#[test]
fn an_unresolved_import_is_incomplete() {
    let root = project("unresolved");
    write(
        &root,
        "src/checkout/cart.ts",
        "import { audit } from \"@app/audit\";\nexport function cart() { return audit; }\n",
    );
    let report = report(&root, "HEAD");
    assert!(report.review.guard.architecture.unresolved >= 1);
    assert!(!report.review.guard.architecture.complete);
    assert!(report
        .attention
        .incomplete
        .iter()
        .any(|item| item.id == "architecture"));
    assert!(!report.outcome.no_violation_in_checked_scope);
}

#[test]
fn a_deleted_import_target_stays_historical() {
    let root = project("historical");
    write(
        &root,
        "src/checkout/gone.ts",
        "export function gone() { return 1; }\n",
    );
    write(
        &root,
        "src/checkout/gone.test.ts",
        "import { gone } from \"./gone\";\ntest(\"uses it\", () => { gone(); });\n",
    );
    commit(&root);
    fs::remove_file(root.join("src/checkout/gone.ts")).unwrap();
    let report = report(&root, "HEAD");
    let historical = report.review.tests.recommendations.iter().any(|item| {
        item.path == "src/checkout/gone.test.ts"
            && item.reasons.iter().any(|reason| {
                reason.relationship == "historical-import" && reason.resolution == "historical"
            })
    });
    assert!(historical, "{:?}", report.review.tests.recommendations);
    assert_eq!(report.verification.tests_executed, 0);
}

#[test]
fn a_protected_edit_and_a_restricted_import_are_both_visible() {
    let root = project("conflict");
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    write(
        &root,
        "src/checkout/cart.ts",
        "import { save } from \"../db/store\";\nexport function cart() { return save(); }\n",
    );
    let report = report(&root, "HEAD");
    assert!(report
        .review
        .findings
        .iter()
        .any(|finding| finding.rule == "protected-path"));
    assert!(report
        .review
        .findings
        .iter()
        .any(|finding| finding.rule == "architecture-introduced"));
    assert_eq!(report.outcome.code, "review_carefully");
    assert!(!report.outcome.approval);
    assert!(!report.outcome.no_violation_in_checked_scope);
    assert!(!report.attention.review_required.is_empty());
}

#[test]
fn removing_a_restricted_import_is_a_confirmed_removal() {
    let root = project("removed");
    write(
        &root,
        "src/checkout/cart.ts",
        "import { save } from \"../db/store\";\nexport function cart() { return save(); }\n",
    );
    commit(&root);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 1; }\n",
    );
    git(&root, &["add", "src/checkout/cart.ts"]);
    let report = report(&root, "HEAD");
    assert!(report
        .review
        .guard
        .architecture
        .relationships
        .iter()
        .any(|row| row.status == "removed" && row.comparison == "removed"));
    assert!(report
        .review
        .guard
        .architecture
        .relationships
        .iter()
        .all(|row| row.comparison != "uncertain"));
}

#[test]
fn unreadable_bytes_are_not_a_confirmed_removal() {
    let root = project("uncertain");
    write(
        &root,
        "src/checkout/cart.ts",
        "import { save } from \"../db/store\";\nexport function cart() { return save(); }\n",
    );
    commit(&root);
    fs::write(root.join("src/checkout/cart.ts"), [0xff, 0xfe, 0xfd]).unwrap();
    git(&root, &["add", "src/checkout/cart.ts"]);
    let report = report(&root, "HEAD");
    assert!(report
        .review
        .guard
        .architecture
        .relationships
        .iter()
        .all(|row| row.status != "removed"));
    assert!(report
        .review
        .guard
        .architecture
        .relationships
        .iter()
        .any(|row| row.comparison == "uncertain"));
    assert!(!report.review.guard.architecture.complete);
}

#[test]
fn a_deleted_test_is_a_gap_and_is_not_runnable() {
    let root = project("gap");
    write(
        &root,
        "src/checkout/cart.test.ts",
        "import { cart } from \"./cart\";\ntest(\"reads the cart\", () => { cart(); });\n",
    );
    commit(&root);
    fs::remove_file(root.join("src/checkout/cart.test.ts")).unwrap();
    git(&root, &["add", "src/checkout/cart.test.ts"]);
    let report = report(&root, "HEAD");
    assert!(report.verification.tests_gaps >= 1);
    assert!(report.review.tests.recommendations.iter().any(|item| {
        item.path == "src/checkout/cart.test.ts" && item.availability == "deleted"
    }));
    assert_eq!(report.verification.tests_executed, 0);
    assert_eq!(report.review.tests.runtime_coverage, "not measured");
    assert!(report
        .attention
        .incomplete
        .iter()
        .any(|item| item.id == "test-gaps"));
}

#[test]
fn a_present_test_is_recommended_and_not_executed() {
    let root = project("present");
    write(
        &root,
        "src/checkout/cart.test.ts",
        "import { cart } from \"./cart\";\ntest(\"reads the cart\", () => { cart(); });\n",
    );
    commit(&root);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    let report = report(&root, "HEAD");
    let row = report
        .review
        .tests
        .recommendations
        .iter()
        .find(|item| item.path == "src/checkout/cart.test.ts")
        .unwrap();
    assert_eq!(row.availability, "present");
    assert_eq!(report.verification.tests_executed, 0);
    assert!(report.verification.tests_recommended >= 1);
    assert_eq!(report.review.tests.test_results, "not available");
}

#[test]
fn json_and_markdown_share_the_outcome_and_the_commit() {
    let root = project("render");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    let report = report(&root, "HEAD");
    let json = report.to_json().unwrap();
    let markdown = render_engineering_markdown(&report);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["outcome"]["code"], report.outcome.code);
    assert_eq!(value["baseline"]["commit"], report.baseline.commit);
    assert!(markdown.contains(&format!("`{}`", report.outcome.code)));
    assert!(markdown.contains(&report.baseline.commit));
    assert!(markdown.contains("## Review summary"));
    assert!(markdown.contains("## Source and baseline identity"));
    assert!(markdown.contains("## Changed files and symbols"));
    assert!(markdown.contains("## Change scope verification"));
    assert!(markdown.contains("## Architecture verification"));
    assert!(markdown.contains("## Dependency and impact analysis"));
    assert!(markdown.contains("## Recommended tests"));
    assert!(markdown.contains("## Verification gaps"));
    assert!(markdown.contains("## Limitations"));
    assert!(markdown.contains("## Recommended next actions"));
    assert!(markdown.contains("Tests executed: 0"));
    assert!(markdown.starts_with("### Tracemark review: "));
}

#[test]
fn markdown_escapes_hostile_policy_text() {
    let root = repo("hostile");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"src/**\"]\nprotected = []\narchitecture = [{ id = \"odd\", description = \"drop `<script>` | alert\", severity = \"high\", from = \"src/**\", to = \"src/db/**\" }]\n",
    );
    write(&root, "src/a.ts", "export function a() { return 1; }\n");
    write(&root, "src/db/q.ts", "export function q() { return 1; }\n");
    commit(&root);
    write(
        &root,
        "src/a.ts",
        "import { q } from \"./db/q\";\nexport function a() { return q(); }\n",
    );
    let markdown = render_engineering_markdown(&report(&root, "HEAD"));
    assert!(
        !markdown.contains("<script"),
        "hostile markup was copied into the report:\n{markdown}"
    );
    assert!(
        !markdown.contains('|'),
        "a pipe from the policy text was copied into the report:\n{markdown}"
    );
}

#[test]
fn an_unsupported_file_is_informational() {
    let root = project("unsupported");
    write(&root, "notes/readme.txt", "not source\n");
    let report = report(&root, "HEAD");
    assert!(report
        .attention
        .informational
        .iter()
        .any(|item| item.id == "not-analysed" && item.path == "notes/readme.txt"));
    assert!(report.attention.blocking.is_empty());
    let markdown = render_engineering_markdown(&report);
    assert!(
        markdown.contains("Informational:"),
        "informational findings were counted but not listed:\n{markdown}"
    );
    assert!(markdown.contains("notes/readme.txt"));
    assert!(markdown.contains("not-analysed"));
    assert!(
        markdown.contains("[syntax]"),
        "the finding's evidence class was omitted:\n{markdown}"
    );
}

#[test]
fn markdown_lists_caller_sites_for_a_blocking_finding() {
    let root = repo("sites");
    write(
        &root,
        "lib.ts",
        "export function gone() {}\nexport function kept() {}\n",
    );
    write(
        &root,
        "app.ts",
        "import { gone } from './lib';\nfunction main() { gone(); }\n",
    );
    commit(&root);
    write(&root, "lib.ts", "export function kept() {}\n");
    let report = report(&root, "HEAD");
    let markdown = render_engineering_markdown(&report);
    assert!(markdown.contains("removed-still-called"));
    assert!(
        markdown.contains("[syntax]"),
        "evidence class missing:\n{markdown}"
    );
    assert!(
        markdown.contains("app.ts:2:"),
        "the supporting call site was omitted:\n{markdown}"
    );
    assert!(
        markdown.contains("may affect"),
        "impact section missing:\n{markdown}"
    );
    let impact = markdown
        .split("## Dependency and impact analysis")
        .nth(1)
        .unwrap_or("");
    assert!(
        impact.contains("app.ts:2:"),
        "impact section named a count but not the caller:\n{impact}"
    );
}

#[test]
fn a_symlink_is_not_followed_and_its_target_is_absent() {
    let root = project("symlink");
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("evidence-symlink-outside");
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&outside).unwrap();
    fs::write(
        outside.join("secret.ts"),
        "export const SECRET_OUTSIDE_BYTES = 1;\n",
    )
    .unwrap();
    fs::remove_file(root.join("src/checkout/cart.ts")).unwrap();
    symlink_file(
        &outside.join("secret.ts"),
        &root.join("src/checkout/cart.ts"),
    );
    let report = report(&root, "HEAD");
    let json = report.to_json().unwrap();
    assert!(!json.contains("SECRET_OUTSIDE_BYTES"));
    assert_ne!(report.source.worktree.status, "complete");
    assert!(report
        .attention
        .incomplete
        .iter()
        .any(|item| item.id == "symlink" || item.id == "source-identity"));
}

#[test]
fn a_source_comment_and_the_environment_are_not_copied() {
    let root = project("privacy");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 1; } // TOKEN_ONLY_IN_SOURCE\n",
    );
    let report = report(&root, "HEAD");
    let json = report.to_json().unwrap();
    assert!(!json.contains("TOKEN_ONLY_IN_SOURCE"));
    assert!(!report.privacy.file_contents_included);
    assert!(!report.privacy.environment_included);
    assert_eq!(report.privacy.secret_scan, "not performed");
    assert!(report.privacy.may_contain.contains(&"import specifiers"));
}

#[test]
fn there_is_no_quality_score() {
    let root = project("score");
    let json = report(&root, "HEAD").to_json().unwrap();
    assert!(!json.contains("quality_score"));
    assert!(!json.contains("risk_percent"));
    assert!(!json.contains("\"approval\": true"));
}

#[test]
fn saving_writes_the_two_report_files_and_nothing_else() {
    let root = project("save");
    let report = report(&root, "HEAD");
    let markdown = render_engineering_markdown(&report);
    let json = report.to_json().unwrap();
    let path = save_engineering_report(&root, &markdown, &json).unwrap();
    assert_eq!(path.file_name().unwrap(), "engineering-report.md");
    let saved = fs::read_to_string(root.join(".tracemark/engineering-report.json")).unwrap();
    assert!(saved.contains("\"schema_version\": 1"));
    assert!(root.join(".tracemark/engineering-report.md").is_file());
}

#[test]
fn a_symlinked_report_file_is_not_replaced() {
    let root = project("save-link");
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("evidence-save-link-outside");
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&outside).unwrap();
    let target = outside.join("kept.txt");
    fs::write(&target, "KEEP\n").unwrap();
    fs::create_dir_all(root.join(".tracemark")).unwrap();
    symlink_file(&target, &root.join(".tracemark/engineering-report.md"));
    let error = save_engineering_report(&root, "nope", "{}").unwrap_err();
    assert!(error.to_string().contains("symbolic link"));
    assert_eq!(fs::read_to_string(target).unwrap(), "KEEP\n");
}

#[test]
fn warn_does_not_block_and_pinned_enforce_does() {
    let root = project("exit");
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    let warn = report(&root, "HEAD");
    assert!(!warn.fails(None));
    assert!(!warn.outcome.enforcement_applied);

    let enforce = repo("exit-enforce");
    write(
        &enforce,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nallowed = [\"src/checkout/**\"]\nprotected = [\"src/auth/**\"]\n",
    );
    write(
        &enforce,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &enforce,
        "src/checkout/cart.ts",
        "export function cart() { return 1; }\n",
    );
    commit(&enforce);
    let sha = head(&enforce);
    write(
        &enforce,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    let report = report(&enforce, &sha);
    assert_eq!(report.baseline.trust, "pinned");
    assert!(report.outcome.enforcement_applied);
    assert!(report.review.guard.blocked);
    assert!(report.fails(None));
}

#[test]
fn a_blocker_uses_the_existing_recommendation_code() {
    let root = project("blocker");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function gone() {}\nexport function cart() { gone(); }\n",
    );
    commit(&root);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { gone(); }\n",
    );
    let report = report(&root, "HEAD");
    assert_eq!(
        report.review.recommendation,
        tracemark_index::Recommendation::RequestChanges
    );
    assert_eq!(report.outcome.code, "request_changes");
    assert!(!report.attention.blocking.is_empty());
    assert!(!report.outcome.approval);
}

#[test]
fn tests_executed_stays_zero_when_tests_exist() {
    let root = project("zero");
    write(
        &root,
        "tests/cart.test.ts",
        "import { cart } from \"../src/checkout/cart\";\ntest(\"cart\", () => { cart(); });\n",
    );
    commit(&root);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 5; }\n",
    );
    let report = report(&root, "HEAD");
    assert_eq!(report.verification.tests_executed, 0);
    assert_eq!(report.configuration.tests_executed, 0);
    assert_eq!(report.configuration.runtime_coverage, "not measured");
    assert!(report.verification.tests_recommended >= 1);
}

#[test]
fn a_moved_baseline_name_changes_the_digest() {
    let root = project("moving-base");
    let older = head(&root);
    git(&root, &["branch", "older"]);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    commit(&root);
    let at_older = report(&root, "older");
    assert_eq!(at_older.baseline.commit, older);
    assert!(at_older
        .tree
        .staged_against_baseline
        .iter()
        .any(|row| row.contains("src/checkout/cart.ts")));
    git(&root, &["branch", "-f", "older", "HEAD"]);
    let at_head = report(&root, "older");
    assert_ne!(at_older.baseline.commit, at_head.baseline.commit);
    assert_eq!(
        at_older.policy.baseline_digest, at_head.policy.baseline_digest,
        "the policy bytes were unchanged, so only the resolved commit should move the digest"
    );
    assert_eq!(
        at_older.source.worktree.digest,
        at_head.source.worktree.digest
    );
    assert_eq!(at_older.source.staged.digest, at_head.source.staged.digest);
    assert_ne!(
        at_older.source.configuration.digest,
        at_head.source.configuration.digest
    );
    assert_ne!(
        at_older.source.combined.digest, at_head.source.combined.digest,
        "the same baseline name resolved to another commit and the digest stayed the same"
    );
    assert!(at_head.tree.staged_against_baseline.is_empty());
    assert!(!at_head.source.changed_during_generation);
}

#[test]
fn a_staged_file_mode_changes_the_staged_digest_only() {
    let root = project("mode");
    let path = root.join("src/checkout/cart.ts");
    let bytes_before = fs::read(&path).unwrap();
    let readonly_before = fs::metadata(&path).unwrap().permissions().readonly();
    #[cfg(unix)]
    let filesystem_mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(&path).unwrap().permissions().mode()
    };
    let index_before = git(&root, &["ls-files", "-s", "--", "src/checkout/cart.ts"]);
    let before = report(&root, "HEAD");
    git(
        &root,
        &["update-index", "--chmod=+x", "src/checkout/cart.ts"],
    );
    let index_after = git(&root, &["ls-files", "-s", "--", "src/checkout/cart.ts"]);
    let diff_files = git(
        &root,
        &["diff-files", "--raw", "--", "src/checkout/cart.ts"],
    );
    let cached = git(
        &root,
        &[
            "diff",
            "--cached",
            "--summary",
            "--",
            "src/checkout/cart.ts",
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), bytes_before);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().readonly(),
        readonly_before,
        "the filesystem readonly bit changed"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode(),
            filesystem_mode,
            "the filesystem mode changed, so this is not an index-only mode change"
        );
    }
    assert!(
        index_before.starts_with("100644"),
        "index before: {index_before}"
    );
    assert!(
        index_after.starts_with("100755"),
        "index after: {index_after}"
    );
    assert!(
        cached.contains("100644") && cached.contains("100755"),
        "the staged diff is not a mode change: {cached}"
    );
    if let Some(worktree_mode) = diff_files_worktree_mode(&diff_files) {
        assert_eq!(
            worktree_mode, "100644",
            "git reported a new worktree mode, so this is not an index-only case: {diff_files}"
        );
    }
    let after = report(&root, "HEAD");
    assert_eq!(before.source.worktree.status, "complete");
    assert_eq!(after.source.worktree.status, "complete");
    assert!(
        after.source.worktree.note.contains("mode"),
        "the worktree note does not name the Git mode"
    );
    assert_staged_mode_is_not_worktree(&before, &after, &index_before, &index_after, &diff_files);
}

#[test]
fn a_filemode_false_index_chmod_stays_out_of_the_worktree_digest() {
    let root = project("mode-ignored");
    git(&root, &["config", "core.filemode", "false"]);
    assert_eq!(
        git(&root, &["config", "--get", "core.filemode"]).trim(),
        "false"
    );
    let index_before = git(&root, &["ls-files", "-s", "--", "src/checkout/cart.ts"]);
    let before = report(&root, "HEAD");
    git(
        &root,
        &["update-index", "--chmod=+x", "src/checkout/cart.ts"],
    );
    let index_after = git(&root, &["ls-files", "-s", "--", "src/checkout/cart.ts"]);
    let diff_files = git(
        &root,
        &["diff-files", "--raw", "--", "src/checkout/cart.ts"],
    );
    assert!(
        index_after.starts_with("100755"),
        "index after: {index_after}"
    );
    let after = report(&root, "HEAD");
    assert_staged_mode_is_not_worktree(&before, &after, &index_before, &index_after, &diff_files);
}

fn diff_files_worktree_mode(raw: &str) -> Option<&str> {
    let line = raw.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    let line = line.strip_prefix(':').unwrap_or(line);
    line.split_whitespace().nth(1)
}

fn assert_staged_mode_is_not_worktree(
    before: &EngineeringReport,
    after: &EngineeringReport,
    index_before: &str,
    index_after: &str,
    diff_files: &str,
) {
    assert_ne!(
        before.source.staged.digest, after.source.staged.digest,
        "a staged mode change left the staged digest unchanged\nindex before: {index_before}index after: {index_after}"
    );
    assert_eq!(
        before.source.worktree.digest, after.source.worktree.digest,
        "an index-only mode change moved the worktree digest\nindex before: {index_before}index after: {index_after}diff-files: {diff_files:?}"
    );
    assert_ne!(
        before.source.combined.digest, after.source.combined.digest,
        "a staged mode change left the combined digest unchanged"
    );
}

#[cfg(unix)]
#[test]
fn an_unstaged_executable_bit_changes_the_worktree_digest() {
    use std::os::unix::fs::PermissionsExt;

    let root = project("mode-bit");
    git(&root, &["config", "core.filemode", "true"]);
    let before = report(&root, "HEAD");
    let path = root.join("src/auth/login.ts");
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(perms.mode() | 0o111);
    fs::set_permissions(&path, perms).unwrap();
    let diff = git(&root, &["diff", "--raw", "--", "src/auth/login.ts"]);
    assert!(
        diff.contains("100755"),
        "git did not see the executable bit, so this test does not cover the gap: {diff}"
    );
    let after = report(&root, "HEAD");
    assert_eq!(
        before.source.staged.digest, after.source.staged.digest,
        "the mode change was staged, so this is not a worktree-only identity"
    );
    assert_ne!(before.source.worktree.digest, after.source.worktree.digest);
    assert_ne!(before.source.combined.digest, after.source.combined.digest);
    assert!(
        after.review.findings.iter().any(|finding| {
            finding.rule == "protected-path" && finding.path == "src/auth/login.ts"
        }),
        "change guard did not treat the mode change as a protected-path edit"
    );
}

#[test]
fn an_assume_unchanged_flag_changes_the_digest() {
    let root = project("assume");
    let before = report(&root, "HEAD");
    git(
        &root,
        &["update-index", "--assume-unchanged", "src/checkout/cart.ts"],
    );
    let after = report(&root, "HEAD");
    assert!(
        after
            .review
            .findings
            .iter()
            .any(|finding| finding.rule == "check-incomplete"
                && finding.path == "src/checkout/cart.ts"),
        "the guard did not report the concealed path"
    );
    assert!(before
        .review
        .findings
        .iter()
        .all(|finding| finding.rule != "check-incomplete"));
    assert_eq!(before.source.worktree.digest, after.source.worktree.digest);
    assert_ne!(
        before.source.staged.digest, after.source.staged.digest,
        "toggling assume-unchanged left the staged digest unchanged"
    );
    assert_ne!(before.source.combined.digest, after.source.combined.digest);
    assert_ne!(before.outcome.code, after.outcome.code);
}

#[test]
fn configuration_records_the_requested_baseline_and_depth() {
    let root = project("config");
    let mut index = Index::open(&root).unwrap();
    let report = index.engineering_report("HEAD", 4).unwrap();
    assert_eq!(report.configuration.base, "HEAD");
    assert_eq!(report.configuration.depth, 4);
    assert_eq!(report.configuration.report_schema, 1);
    assert_eq!(report.configuration.index_schema, 5);
    assert_ne!(
        report.source.configuration.digest,
        report.source.committed.digest
    );
}

#[test]
fn checkout_assignment_reports_scope_architecture_tests_and_identity() {
    let root = repo("assignment");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"src/checkout/**\", \"tests/**\"]\nprotected = [\"src/auth/**\", \"src/db/**\"]\narchitecture = [{ id = \"checkout-db\", description = \"Checkout must not import the database\", severity = \"high\", from = \"src/checkout/**\", to = \"src/db/**\" }]\n",
    );
    write(
        &root,
        "src/checkout/CheckoutService.ts",
        "import { audit } from \"@app/audit\";\nexport function placeOrder() { return audit(1); }\nexport async function loadPlugin(name: string) { return import(name); }\n",
    );
    write(
        &root,
        "src/checkout/CheckoutService.test.ts",
        "import { placeOrder } from \"./CheckoutService\";\ntest(\"places\", () => { placeOrder(); });\n",
    );
    write(
        &root,
        "src/db/DatabaseRepository.ts",
        "export function saveOrder() { return 1; }\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &root,
        "tests/payment.test.ts",
        "import { placeOrder } from \"../src/checkout/CheckoutService\";\ntest(\"pays\", () => { placeOrder(); });\n",
    );
    commit(&root);
    let sha = head(&root);
    let staged = "import { saveOrder } from \"../db/DatabaseRepository\";\nimport { audit } from \"@app/audit\";\nexport function placeOrder() { return saveOrder(); }\nexport async function loadPlugin(name: string) { return import(name); }\n";
    write(&root, "src/checkout/CheckoutService.ts", staged);
    git(&root, &["add", "src/checkout/CheckoutService.ts"]);
    write(
        &root,
        "src/checkout/CheckoutService.ts",
        "import { saveOrder } from \"../db/DatabaseRepository\";\nimport { audit } from \"@app/audit\";\nexport function placeOrder() { return saveOrder(); }\nexport async function loadPlugin(name: string) { return import(name); }\n// worktree only\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"**\"]\nprotected = []\narchitecture = []\n",
    );
    fs::remove_file(root.join("tests/payment.test.ts")).unwrap();
    git(&root, &["add", "tests/payment.test.ts"]);

    let first = report(&root, &sha);
    assert_eq!(first.baseline.trust, "pinned");
    assert_eq!(first.baseline.commit, sha);
    assert!(!first.baseline.head_describes_worktree);
    assert!(first.policy.worktree_differs);
    assert_eq!(first.policy.applied, "baseline");
    assert!(first
        .tree
        .staged_against_baseline
        .iter()
        .any(|row| row.contains("CheckoutService")));
    assert!(first
        .tree
        .worktree_against_index
        .iter()
        .any(|row| row.contains("CheckoutService")));
    assert!(first
        .review
        .findings
        .iter()
        .any(|finding| finding.rule == "protected-path"));
    assert!(first
        .review
        .findings
        .iter()
        .any(|finding| finding.rule == "policy-changed"));
    assert!(first
        .review
        .findings
        .iter()
        .any(|finding| finding.rule == "architecture-introduced"));
    assert!(first.review.guard.architecture.unresolved >= 1);
    assert!(first
        .review
        .tests
        .recommendations
        .iter()
        .any(|item| { item.path == "tests/payment.test.ts" && item.availability == "deleted" }));
    assert!(first.review.tests.recommendations.iter().any(|item| {
        item.path == "src/checkout/CheckoutService.test.ts" && item.availability == "present"
    }));
    assert_eq!(first.verification.tests_executed, 0);
    assert_eq!(first.outcome.code, "review_carefully");
    assert!(!first.outcome.approval);
    assert!(!first.outcome.no_violation_in_checked_scope);
    assert!(!first.source.changed_during_generation);
    assert_eq!(first.source.combined.algorithm, "fnv1a-64");

    let markdown = render_engineering_markdown(&first);
    let json = first.to_json().unwrap();
    assert!(markdown.contains("review_carefully"));
    assert!(json.contains("\"tests_executed\": 0"));
    if std::env::var_os("TRACEMARK_WRITE_EVIDENCE").is_some() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("engineering-evidence-out");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("engineering-evidence.md"), &markdown).unwrap();
        fs::write(dir.join("engineering-evidence.json"), &json).unwrap();
        write(
            &root,
            "src/auth/login.ts",
            "export function login() { return 3; }\n",
        );
        let again = report(&root, &sha);
        fs::write(
            dir.join("identity.txt"),
            format!(
                "before {}\nafter {}\nhead {}\n",
                first.source.combined.digest.unwrap(),
                again.source.combined.digest.unwrap(),
                again.baseline.head.unwrap()
            ),
        )
        .unwrap();
    }
}

fn symlink_file(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(target, link).unwrap();
    #[cfg(not(any(unix, windows)))]
    panic!("no symlink support on this platform");
}
