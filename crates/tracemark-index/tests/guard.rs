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
    assert!(enforced.blocked);
    assert_eq!(enforced.mode.as_str(), "enforce");
    assert!(has(&enforced, "protected-path", "src/auth/login.ts"));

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
    assert_eq!(followed.base, "assignment-start");
    assert!(has(&followed, "protected-path", "src/auth/login.ts"));

    let at_head = Index::open(&root).unwrap().guard(Some("HEAD")).unwrap();
    assert_eq!(at_head.baseline_source, "argument");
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
