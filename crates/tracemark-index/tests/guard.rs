//! Change-guard scenarios against throwaway git repositories.
//!
//! Each test builds its own repository under the cargo temp directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tracemark_domain::Evidence;
use tracemark_index::{GuardReport, Index, Recommendation, Severity};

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
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("guard-{name}"));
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
baseline = \"HEAD\"
allowed = [\"src/checkout/**\"]
protected = [\"src/auth/**\", \"db/**\"]
exclude = [\"dist/**\"]
exceptions = []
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
    write(&root, "db/permissions.sql", "GRANT SELECT TO app;\n");
    write(&root, "dist/app.js", "/* built */\n");
    commit(&root);
    root
}

fn guard(root: &Path) -> GuardReport {
    Index::open(root).unwrap().guard(None).unwrap()
}

fn head(root: &Path) -> String {
    git(root, &["rev-parse", "HEAD"]).trim().to_string()
}

fn rules(report: &GuardReport) -> Vec<&str> {
    report.findings.iter().map(|finding| finding.rule).collect()
}

fn has(report: &GuardReport, rule: &str, path: &str) -> bool {
    report
        .findings
        .iter()
        .any(|finding| finding.rule == rule && finding.path == path)
}

#[test]
fn a_missing_policy_does_not_authorise_changes() {
    let root = repo("missing");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 1; }\n",
    );
    commit(&root);
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    let report = guard(&root);
    assert!(!report.trusted_policy);
    assert!(!report.blocked);
    assert_eq!(report.mode.as_str(), "unconfigured");
    assert!(rules(&report).contains(&"no-trusted-policy"));
    assert_eq!(report.files[0].classification, "not-authorised");
    assert!(report.summary().contains("nothing was authorised"));
    assert!(report
        .findings
        .iter()
        .all(|finding| finding.evidence == Evidence::StaticAnalysis));
}

#[test]
fn a_malformed_committed_policy_is_an_error() {
    let root = repo("malformed-base");
    write(&root, ".tracemark/policy.toml", "version = 2\n");
    commit(&root);
    let error = Index::open(&root).unwrap().guard(None).unwrap_err();
    assert!(
        error.to_string().contains("unsupported policy version"),
        "{error}"
    );
}

#[test]
fn a_malformed_working_tree_policy_is_not_treated_as_absent() {
    let root = repo("malformed-worktree");
    write(&root, "src/a.ts", "export function a() {}\n");
    commit(&root);
    write(&root, ".tracemark/policy.toml", "this is not a policy\n");
    let error = Index::open(&root).unwrap().guard(None).unwrap_err();
    assert!(error.to_string().contains("malformed"), "{error}");
    assert!(
        error.to_string().contains("not treated as an absent"),
        "{error}"
    );
}

#[test]
fn an_untrusted_policy_cannot_widen_scope_or_drop_protection() {
    let root = project("untrusted");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"**\"]\nprotected = []\nexclude = [\"**\"]\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    write(&root, "db/permissions.sql", "GRANT ALL TO app;\n");
    let report = guard(&root);
    assert!(report.summary().contains("not proof"));
    assert!(has(&report, "policy-changed", ".tracemark/policy.toml"));
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    assert!(has(&report, "protected-path", "db/permissions.sql"));
    assert!(!report.blocked);
    let policy = report
        .findings
        .iter()
        .find(|finding| finding.rule == "policy-changed")
        .unwrap();
    assert!(policy.message.contains("was not applied"), "{policy:?}");
    assert_eq!(policy.evidence, Evidence::StaticAnalysis);
}

#[test]
fn a_working_tree_exception_does_not_authorise_a_protected_path() {
    let root = project("fake-exception");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nbaseline = \"HEAD\"\nallowed = [\"**\"]\nprotected = [\"src/auth/**\"]\nexceptions = [\"src/auth/**\"]\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    let report = guard(&root);
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    assert!(!rules(&report).contains(&"protected-exception"));
}

#[test]
fn a_trusted_exception_is_visible_and_is_not_a_violation() {
    let root = repo("exception");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nbaseline = \"HEAD\"\nprotected = [\"src/auth/**\"]\nexceptions = [\"src/auth/README.md\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    write(&root, "src/auth/README.md", "notes\n");
    commit(&root);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(&root, "src/auth/README.md", "edited notes\n");
    let report = guard(&root);
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    assert!(has(&report, "protected-exception", "src/auth/README.md"));
    assert_eq!(report.violations, 1);
    let exception = report
        .findings
        .iter()
        .find(|finding| finding.rule == "protected-exception")
        .unwrap();
    assert_eq!(exception.severity, Severity::Info);
    assert_eq!(exception.pattern.as_deref(), Some("src/auth/README.md"));
}

#[test]
fn an_exclusion_and_an_allow_do_not_hide_a_protected_path() {
    let root = repo("overlap");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nbaseline = \"HEAD\"\nallowed = [\"**\"]\nexclude = [\"src/**\", \"dist/**\"]\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    write(&root, "src/checkout/cart.ts", "export function cart() {}\n");
    write(&root, "dist/app.js", "/* built */\n");
    commit(&root);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 1; }\n",
    );
    write(&root, "dist/app.js", "/* rebuilt */\n");
    let report = guard(&root);
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    assert_eq!(report.excluded, 2);
    assert!(!has(&report, "outside-scope", "src/checkout/cart.ts"));
    assert!(!has(&report, "outside-scope", "dist/app.js"));
}

#[test]
fn a_rename_into_a_protected_path_and_out_of_one_are_both_reported() {
    let root = project("rename");
    git(&root, &["mv", "src/checkout/cart.ts", "src/auth/cart.ts"]);
    let into = guard(&root);
    assert!(has(&into, "protected-path", "src/auth/cart.ts"));
    assert!(into.files.iter().any(|file| {
        file.path == "src/auth/cart.ts" && file.old_path.as_deref() == Some("src/checkout/cart.ts")
    }));

    let root = project("rename-out");
    git(&root, &["mv", "src/auth/login.ts", "src/checkout/login.ts"]);
    let out = guard(&root);
    assert!(has(&out, "protected-path", "src/auth/login.ts"));
    assert!(out
        .files
        .iter()
        .any(|file| file.classification == "in-scope" && file.path == "src/checkout/login.ts"));
}

#[test]
fn a_rename_inside_the_allowed_scope_is_not_a_violation() {
    let root = project("rename-ok");
    git(
        &root,
        &["mv", "src/checkout/cart.ts", "src/checkout/basket.ts"],
    );
    let report = guard(&root);
    assert_eq!(report.violations, 0);
    assert_eq!(report.in_scope, 1);
    assert!(report.summary().contains("not proof"));
}

#[test]
fn deleting_the_policy_does_not_drop_baseline_rules() {
    let root = project("delete-policy");
    fs::remove_file(root.join(".tracemark/policy.toml")).unwrap();
    write(&root, "db/permissions.sql", "GRANT ALL TO app;\n");
    let report = guard(&root);
    assert!(has(&report, "policy-changed", ".tracemark/policy.toml"));
    assert!(has(&report, "protected-path", "db/permissions.sql"));
    assert!(report.trusted_policy);
}

#[test]
fn adding_a_policy_does_not_authorise_the_change_that_added_it() {
    let root = repo("add-policy");
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nallowed = [\"**\"]\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    let report = guard(&root);
    assert!(!report.trusted_policy);
    assert!(has(&report, "policy-changed", ".tracemark/policy.toml"));
    assert_eq!(
        report
            .files
            .iter()
            .find(|file| file.path == "src/auth/login.ts")
            .unwrap()
            .classification,
        "not-authorised"
    );
}

#[test]
fn a_malformed_edit_of_a_valid_policy_does_not_weaken_it() {
    let root = project("malformed-edit");
    write(&root, ".tracemark/policy.toml", "version =\n");
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 9; }\n",
    );
    let report = guard(&root);
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    let policy = report
        .findings
        .iter()
        .find(|finding| finding.rule == "policy-changed")
        .unwrap();
    assert!(policy.message.contains("did not parse"), "{policy:?}");
}

#[test]
fn staged_protected_edits_and_untracked_files_are_classified() {
    let root = project("staged");
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 3; }\n",
    );
    git(&root, &["add", "src/auth/login.ts"]);
    write(
        &root,
        "src/checkout/extra.ts",
        "export function extra() {}\n",
    );
    write(&root, "src/sneak.ts", "export function sneak() {}\n");
    let report = guard(&root);
    let login = report
        .files
        .iter()
        .find(|file| file.path == "src/auth/login.ts")
        .unwrap();
    assert!(login.staged);
    assert_eq!(login.classification, "protected");
    let extra = report
        .files
        .iter()
        .find(|file| file.path == "src/checkout/extra.ts")
        .unwrap();
    assert_eq!(extra.status, "untracked");
    assert!(!extra.staged);
    assert_eq!(extra.classification, "in-scope");
    assert!(has(&report, "outside-scope", "src/sneak.ts"));
}

#[test]
fn a_deleted_and_an_added_protected_file_are_both_findings() {
    let root = project("add-delete");
    fs::remove_file(root.join("db/permissions.sql")).unwrap();
    write(
        &root,
        "src/auth/session.ts",
        "export function session() {}\n",
    );
    let report = guard(&root);
    assert!(has(&report, "protected-path", "db/permissions.sql"));
    assert!(has(&report, "protected-path", "src/auth/session.ts"));
    assert!(report
        .files
        .iter()
        .any(|file| file.path == "db/permissions.sql" && file.status == "deleted"));
}

#[test]
fn enforcement_follows_the_trusted_policy_not_the_working_tree() {
    let root = repo("enforce");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nbaseline = \"HEAD\"\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nbaseline = \"HEAD\"\nallowed = [\"**\"]\n",
    );
    let enforced = guard(&root);
    assert_eq!(enforced.baseline_trust, "discovered");
    assert!(!enforced.enforcement_applied);
    assert!(!enforced.blocked);
    assert_eq!(enforced.mode.as_str(), "enforce");
    assert!(has(&enforced, "protected-path", "src/auth/login.ts"));
    assert!(has(
        &enforced,
        "baseline-unpinned",
        ".tracemark/policy.toml"
    ));
    let pin = head(&root);
    let pinned = Index::open(&root).unwrap().guard(Some(&pin)).unwrap();
    assert_eq!(pinned.baseline_trust, "pinned");
    assert!(pinned.enforcement_applied);
    assert!(pinned.blocked);
    assert!(has(&pinned, "protected-path", "src/auth/login.ts"));
    let supplied = Index::open(&root).unwrap().guard(Some("HEAD")).unwrap();
    assert_eq!(supplied.baseline_trust, "supplied");
    assert!(supplied.enforcement_applied);
    assert!(supplied.blocked);

    let root = project("warn-stays-warn");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nallowed = [\"**\"]\n",
    );
    write(&root, "src/sneak.ts", "export function sneak() {}\n");
    let warned = guard(&root);
    assert!(!warned.blocked);
    assert_eq!(warned.mode.as_str(), "warn");
    assert!(has(&warned, "outside-scope", "src/sneak.ts"));
}

#[test]
fn a_named_baseline_includes_later_commits_and_an_explicit_head_does_not() {
    let root = repo("named");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nbaseline = \"assignment-start\"\nprotected = [\"src/auth/**\"]\nallowed = [\"src/checkout/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    write(&root, "src/checkout/cart.ts", "export function cart() {}\n");
    commit(&root);
    git(&root, &["branch", "-M", "assignment-start"]);
    git(&root, &["checkout", "-q", "-b", "agent"]);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    commit(&root);
    let followed = guard(&root);
    assert_eq!(followed.baseline_source, "policy");
    assert_eq!(followed.baseline_trust, "discovered");
    assert!(!followed.enforcement_applied);
    assert_eq!(followed.base, "assignment-start");
    assert!(has(&followed, "protected-path", "src/auth/login.ts"));

    let at_head = Index::open(&root).unwrap().guard(Some("HEAD")).unwrap();
    assert_eq!(at_head.baseline_source, "argument");
    assert_eq!(at_head.baseline_trust, "supplied");
    assert!(!has(&at_head, "protected-path", "src/auth/login.ts"));
}

#[test]
fn a_baseline_that_has_no_policy_is_refused() {
    let root = repo("unconfirmed");
    write(&root, "src/a.ts", "export function a() {}\n");
    commit(&root);
    // `anchor` stays on this commit, which has no policy file.
    git(&root, &["branch", "anchor"]);
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nbaseline = \"anchor\"\nallowed = [\"**\"]\n",
    );
    commit(&root);
    let error = Index::open(&root).unwrap().guard(None).unwrap_err();
    assert!(
        error.to_string().contains("no .tracemark/policy.toml"),
        "{error}"
    );
}

#[test]
fn review_includes_a_protected_path_and_does_not_call_it_correct() {
    let root = project("review");
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 4; }\n",
    );
    let review = Index::open(&root).unwrap().review("HEAD", 1).unwrap();
    assert_eq!(review.recommendation, Recommendation::ReviewCarefully);
    assert!(review
        .findings
        .iter()
        .any(|finding| finding.rule == "protected-path" && finding.path == "src/auth/login.ts"));
    assert!(review.guard.trusted_policy);
    assert!(review
        .limitations
        .iter()
        .any(|line| line.contains("not proof")));
    let markdown = tracemark_index::render_markdown(&review);
    assert!(markdown.contains("protected-path"));
    assert!(markdown.contains("not proof the change is correct"));
}

#[test]
fn the_assignment_demo_separates_authorised_protected_and_policy_edits() {
    let root = project("demo");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 2; }\n",
    );
    write(&root, "db/permissions.sql", "GRANT ALL TO public;\n");
    write(&root, "dist/app.js", "/* rebuilt */\n");
    write(&root, "notes.md", "an extra file\n");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"**\"]\nprotected = []\nexclude = [\"**\"]\n",
    );
    let report = guard(&root);
    assert_eq!(report.in_scope, 1);
    assert_eq!(report.excluded, 1);
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    assert!(has(&report, "protected-path", "db/permissions.sql"));
    assert!(has(&report, "policy-changed", ".tracemark/policy.toml"));
    assert!(has(&report, "outside-scope", "notes.md"));
    assert!(!report.blocked);
    let cart = report
        .files
        .iter()
        .find(|file| file.path == "src/checkout/cart.ts")
        .unwrap();
    assert_eq!(cart.classification, "in-scope");
    assert!(cart.note.contains("not proof the change is correct"));
}

#[test]
fn index_files_created_by_opening_the_engine_are_not_findings() {
    let root = project("index-files");
    write(
        &root,
        "src/checkout/cart.ts",
        "export function cart() { return 2; }\n",
    );
    let report = guard(&root);
    assert!(report
        .files
        .iter()
        .all(|file| !file.path.ends_with("index.db") && !file.path.ends_with(".gitignore")));
    assert_eq!(report.violations, 0);
}

#[test]
fn a_committed_change_is_invisible_to_a_discovered_baseline() {
    let root = repo("committed-protected");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nbaseline = \"HEAD\"\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    let pin = head(&root);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    commit(&root);
    let discovered = guard(&root);
    assert_eq!(discovered.baseline_trust, "discovered");
    assert!(!discovered.enforcement_applied);
    assert!(!has(&discovered, "protected-path", "src/auth/login.ts"));
    let pinned = Index::open(&root).unwrap().guard(Some(&pin)).unwrap();
    assert_eq!(pinned.baseline_trust, "pinned");
    assert!(pinned.enforcement_applied);
    assert!(pinned.blocked);
    assert!(has(&pinned, "protected-path", "src/auth/login.ts"));
    let short = &pin[..12];
    let supplied = Index::open(&root).unwrap().guard(Some(short)).unwrap();
    assert_eq!(supplied.baseline_trust, "supplied");
    assert!(supplied.enforcement_applied);
    assert!(supplied.blocked);
}

#[test]
fn a_committed_weaker_policy_is_not_owner_approval() {
    let root = repo("weaker-policy");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    let pin = head(&root);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"**\"]\n",
    );
    commit(&root);
    let discovered = guard(&root);
    assert_eq!(discovered.baseline_trust, "discovered");
    assert_eq!(discovered.mode.as_str(), "warn");
    assert!(!has(
        &discovered,
        "policy-changed",
        ".tracemark/policy.toml"
    ));
    assert!(!has(&discovered, "protected-path", "src/auth/login.ts"));
    assert!(!discovered.blocked);
    let pinned = Index::open(&root).unwrap().guard(Some(&pin)).unwrap();
    assert_eq!(pinned.mode.as_str(), "enforce");
    assert!(pinned.blocked);
    assert!(has(&pinned, "policy-changed", ".tracemark/policy.toml"));
    assert!(has(&pinned, "protected-path", "src/auth/login.ts"));
}

#[test]
fn retargeting_the_recorded_baseline_does_not_approve_the_commit() {
    let root = repo("retarget");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nbaseline = \"start\"\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    git(&root, &["branch", "-M", "start"]);
    let pin = head(&root);
    git(&root, &["checkout", "-q", "-b", "agent"]);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nbaseline = \"HEAD\"\nallowed = [\"**\"]\n",
    );
    commit(&root);
    let discovered = guard(&root);
    assert_eq!(discovered.baseline_trust, "discovered");
    assert!(!has(&discovered, "protected-path", "src/auth/login.ts"));
    let pinned = Index::open(&root).unwrap().guard(Some(&pin)).unwrap();
    assert!(pinned.blocked);
    assert!(has(&pinned, "protected-path", "src/auth/login.ts"));
    assert!(has(&pinned, "policy-changed", ".tracemark/policy.toml"));
}

#[test]
fn a_moved_baseline_branch_is_not_a_pin() {
    let root = repo("moved-branch");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nbaseline = \"assignment-start\"\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    git(&root, &["branch", "-M", "assignment-start"]);
    let pin = head(&root);
    git(&root, &["checkout", "-q", "-b", "agent"]);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    commit(&root);
    git(&root, &["branch", "-f", "assignment-start", "HEAD"]);
    let discovered = guard(&root);
    assert_eq!(discovered.base, "assignment-start");
    assert_eq!(discovered.baseline_trust, "discovered");
    assert!(!discovered.enforcement_applied);
    assert!(!has(&discovered, "protected-path", "src/auth/login.ts"));
    let pinned = Index::open(&root).unwrap().guard(Some(&pin)).unwrap();
    assert_eq!(pinned.baseline_trust, "pinned");
    assert!(pinned.blocked);
    assert!(has(&pinned, "protected-path", "src/auth/login.ts"));
}

#[test]
fn an_explicit_parent_commit_still_enforces() {
    let root = repo("supplied-parent");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/auth/login.ts", "export function login() {}\n");
    commit(&root);
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 1; }\n",
    );
    commit(&root);
    let supplied = Index::open(&root).unwrap().guard(Some("HEAD^1")).unwrap();
    assert_eq!(supplied.baseline_trust, "supplied");
    assert!(supplied.enforcement_applied);
    assert!(supplied.blocked);
    assert!(has(&supplied, "protected-path", "src/auth/login.ts"));
    let mut index = Index::open(&root).unwrap();
    let review = index.review("HEAD^1", 1).unwrap();
    assert_eq!(review.guard.baseline_trust, "supplied");
    assert!(review.guard.enforcement_applied);
    assert!(review.guard.blocked);
}

#[test]
fn staged_and_unstaged_renames_to_one_destination_keep_both_sources() {
    let root = project("rename-both");
    git(&root, &["mv", "src/auth/login.ts", "src/moved.ts"]);
    fs::rename(root.join("src/moved.ts"), root.join("src/auth/login.ts")).unwrap();
    fs::rename(root.join("src/checkout/cart.ts"), root.join("src/moved.ts")).unwrap();
    let report = guard(&root);
    let sources: Vec<_> = report
        .files
        .iter()
        .filter(|file| file.path == "src/moved.ts")
        .filter_map(|file| file.old_path.clone())
        .collect();
    assert!(
        sources.iter().any(|path| path == "src/auth/login.ts"),
        "{sources:?}"
    );
    assert!(
        sources.iter().any(|path| path == "src/checkout/cart.ts"),
        "{sources:?}"
    );
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
}

#[test]
fn assume_unchanged_and_skip_worktree_are_not_a_pass() {
    let root = project("concealed");
    write(
        &root,
        "src/auth/login.ts",
        "export function login() { return 9; }\n",
    );
    git(
        &root,
        &["update-index", "--assume-unchanged", "src/auth/login.ts"],
    );
    let report = guard(&root);
    assert!(has(&report, "check-incomplete", "src/auth/login.ts"));
    assert!(report
        .files
        .iter()
        .any(|file| { file.path == "src/auth/login.ts" && file.classification == "incomplete" }));
    assert!(report
        .files
        .iter()
        .all(|file| file.path != "src/auth/login.ts" || file.classification != "in-scope"));
    assert!(report.violations >= 1);
    assert!(report
        .limitations
        .iter()
        .any(|line| line.contains("assume-unchanged")));
    assert!(report
        .limitations
        .iter()
        .any(|line| line.contains("not a filesystem sandbox")));

    git(
        &root,
        &["update-index", "--no-assume-unchanged", "src/auth/login.ts"],
    );
    git(
        &root,
        &["update-index", "--skip-worktree", "src/auth/login.ts"],
    );
    let report = guard(&root);
    let finding = report
        .findings
        .iter()
        .find(|finding| finding.rule == "check-incomplete" && finding.path == "src/auth/login.ts")
        .unwrap();
    assert!(
        finding.message.contains("skip-worktree"),
        "{}",
        finding.message
    );
}

#[test]
fn internal_artifacts_are_exact_and_a_protected_pattern_still_matches() {
    let root = project("artifacts");
    write(&root, ".tracemark/.gitignore", "# do not ignore\n");
    write(&root, ".tracemark/index.db", "not the engine\n");
    let visible = guard(&root);
    assert!(
        visible
            .files
            .iter()
            .all(|file| file.path != ".tracemark/index.db"),
        "an untracked generated cache file stays omitted"
    );

    write(&root, ".tracemark/nested/index.db", "nested\n");
    git(&root, &["add", "-f", ".tracemark/nested/index.db"]);
    let nested = guard(&root);
    assert!(
        nested
            .files
            .iter()
            .any(|file| file.path == ".tracemark/nested/index.db"),
        "a nested file that shares the cache basename is not omitted"
    );

    let root = repo("protect-cache");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nprotected = [\".tracemark/index.db\", \".tracemark/nested/index.db\"]\n",
    );
    write(&root, ".tracemark/.gitignore", "# do not ignore\n");
    write(&root, "src/a.ts", "export const a = 1;\n");
    commit(&root);
    write(&root, ".tracemark/nested/index.db", "nested\n");
    let protected = guard(&root);
    assert!(
        has(&protected, "protected-path", ".tracemark/index.db"),
        "a protected pattern is not dropped because the path is a generated cache file"
    );
    assert!(has(
        &protected,
        "protected-path",
        ".tracemark/nested/index.db"
    ));

    let root = repo("tracked-cache");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"src/**\"]\n",
    );
    write(&root, ".tracemark/index.db", "tracked cache\n");
    write(&root, ".tracemark/.gitignore", "# tracked ignore\n");
    write(&root, "src/a.ts", "export const a = 1;\n");
    git(&root, &["add", "-A"]);
    git(&root, &["add", "-f", ".tracemark/index.db"]);
    git(&root, &["add", "-f", ".tracemark/.gitignore"]);
    git(&root, &["commit", "-q", "-m", "base"]);
    write(&root, ".tracemark/index.db", "tracked cache changed\n");
    write(
        &root,
        ".tracemark/.gitignore",
        "# tracked ignore\nchanged\n",
    );
    let tracked = guard(&root);
    assert!(
        tracked
            .files
            .iter()
            .any(|file| file.path == ".tracemark/index.db"),
        "a tracked cache edit is reported"
    );
    assert!(
        tracked
            .files
            .iter()
            .any(|file| file.path == ".tracemark/.gitignore"),
        "a tracked ignore-file edit is reported"
    );
}

#[test]
fn a_rename_onto_an_internal_artifact_keeps_the_protected_source() {
    let root = project("rename-internal");
    fs::rename(
        root.join("src/auth/login.ts"),
        root.join(".tracemark/index.db"),
    )
    .unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["add", "-f", ".tracemark/index.db"]);
    let report = guard(&root);
    assert!(has(&report, "protected-path", "src/auth/login.ts"));
    assert!(report.files.iter().any(|file| {
        file.path == ".tracemark/index.db" || file.old_path.as_deref() == Some("src/auth/login.ts")
    }));
}

#[cfg(unix)]
#[test]
fn a_literal_backslash_filename_is_not_another_directory() {
    use std::os::unix::ffi::OsStrExt;
    let root = repo("backslash-name");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"enforce\"\nallowed = [\"foo/**\"]\n",
    );
    write(&root, "foo/bar.ts", "export const bar = 1;\n");
    let literal = root.join(std::ffi::OsStr::from_bytes(br"foo\bar.ts"));
    fs::write(&literal, "export const literal = 1;\n").unwrap();
    commit(&root);
    fs::write(root.join("foo/bar.ts"), "export const bar = 2;\n").unwrap();
    fs::write(&literal, "export const literal = 2;\n").unwrap();
    let report = guard(&root);
    let file = report
        .files
        .iter()
        .find(|file| file.path.contains('\\'))
        .expect("literal backslash path");
    assert_ne!(file.path, "foo/bar.ts");
    assert_eq!(file.classification, "unsafe");
    assert!(has(&report, "unsafe-path", &file.path));
    let normal = report
        .files
        .iter()
        .find(|file| file.path == "foo/bar.ts")
        .unwrap();
    assert_eq!(normal.classification, "in-scope");
}

// APFS rejects a file name that is not UTF-8 (EILSEQ). The fixture cannot be
// created there, so it runs on other Unix systems. Linux CI is that run.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_non_utf8_filename_is_not_authorised_by_a_broad_pattern() {
    use std::os::unix::ffi::OsStrExt;
    let root = repo("non-utf8-name");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nallowed = [\"**\"]\n",
    );
    commit(&root);
    let path = root
        .join("src")
        .join(std::ffi::OsStr::from_bytes(b"\xff.ts"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "export const x = 1;\n").unwrap();
    let report = guard(&root);
    let file = report
        .files
        .iter()
        .find(|file| file.path.starts_with("<non-utf8:"))
        .expect("non-utf8 path");
    assert_eq!(file.classification, "unsafe");
    assert!(has(&report, "unsafe-path", &file.path));
    assert_eq!(report.in_scope, 0);
}

#[cfg(unix)]
#[test]
fn a_control_character_in_a_filename_is_not_a_protected_match() {
    use std::os::unix::ffi::OsStrExt;
    let root = repo("control-name");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nallowed = [\"**\"]\nprotected = [\"src/auth/**\"]\n",
    );
    commit(&root);
    let path = root.join(std::ffi::OsStr::from_bytes(b"src/auth/a\nb.ts"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "export const x = 1;\n").unwrap();
    let report = guard(&root);
    let file = report
        .files
        .iter()
        .find(|file| file.path.contains('\n'))
        .expect("control-character path");
    assert_eq!(file.classification, "unsafe");
    assert!(has(&report, "unsafe-path", &file.path));
    assert_ne!(file.classification, "in-scope");
}
