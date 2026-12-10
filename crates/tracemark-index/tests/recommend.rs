//! Test recommendations against throwaway git repositories.
//!
//! These tests call the same `Index::tests` path the CLI uses. They do not
//! run the project's tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tracemark_index::{render_markdown, Index, TestReport, TestStrength};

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
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tests-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    root
}

fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
}

fn report(root: &Path) -> TestReport {
    Index::open(root).unwrap().tests("HEAD").unwrap()
}

fn one<'a>(report: &'a TestReport, path: &str) -> &'a tracemark_index::TestRecommendation {
    report
        .recommendations
        .iter()
        .find(|row| row.path == path)
        .unwrap_or_else(|| panic!("{path} was not recommended: {report:?}"))
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        assert!(!kind.is_symlink(), "the fixture must not contain a symlink");
        if kind.is_dir() {
            copy_dir(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).unwrap();
        }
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

const CHECKOUT: &str = "export function placeOrder() { return 1; }\n";
const CHECKOUT_NEXT: &str = "export function placeOrder() { return 2; }\n";
const TEST_PLAIN: &str = "it(\"no\", () => {});\n";
const TEST_IMPORT: &str = "import { placeOrder } from \"./checkout\";\n";

#[test]
fn a_direct_import_in_git_is_linked() {
    let root = repo("direct");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    commit(&root);
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    let report = report(&root);
    let row = one(&report, "src/billing.test.ts");
    assert_eq!(row.class, TestStrength::Linked);
    assert!(row.test_name.is_none());
    assert!(row.reasons.iter().any(|reason| {
        reason.relationship == "direct-import"
            && reason.source == "both"
            && reason.changed_path == "src/checkout.ts"
            && reason.chain == ["src/billing.test.ts", "src/checkout.ts"]
    }));
    assert!(row.reasons.iter().any(|reason| reason
        .changed_symbols
        .iter()
        .any(|s| s.contains("placeOrder"))));
    assert_eq!(report.tests_executed, 0);
    assert_eq!(report.test_results, "not available");
    assert_eq!(report.runtime_coverage, "not measured");
    assert!(report
        .recommendations
        .iter()
        .all(|row| !row.path.contains('\\')));
}

#[test]
fn a_staged_import_survives_a_clean_worktree() {
    let root = repo("staged");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_PLAIN);
    commit(&root);
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    git(&root, &["add", "src/checkout.ts", "src/billing.test.ts"]);
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_PLAIN);
    let report = report(&root);
    let row = one(&report, "src/billing.test.ts");
    assert!(row.reasons.iter().any(|reason| {
        reason.relationship == "direct-import" && reason.source == "index" && reason.staged
    }));
    assert!(row
        .reasons
        .iter()
        .filter(|reason| reason.relationship == "direct-import")
        .all(|reason| reason.source != "both"));
}

#[test]
fn a_worktree_import_survives_a_clean_index() {
    let root = repo("worktree");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_PLAIN);
    commit(&root);
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    let report = report(&root);
    let row = one(&report, "src/billing.test.ts");
    assert!(row.reasons.iter().any(|reason| {
        reason.relationship == "direct-import" && reason.source == "working-tree" && !reason.staged
    }));
}

#[test]
fn a_deleted_module_keeps_the_historical_link() {
    let root = repo("deleted");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    commit(&root);
    git(&root, &["rm", "-q", "src/checkout.ts"]);
    let report = report(&root);
    let row = one(&report, "src/billing.test.ts");
    assert!(row.reasons.iter().any(|reason| {
        reason.relationship == "historical-import"
            && reason.resolution == "historical"
            && reason.message.contains("not in this copy")
    }));
    assert_eq!(report.tests_executed, 0);
}

#[test]
fn a_renamed_module_names_the_new_path() {
    let root = repo("renamed");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(
        &root,
        "src/pay.test.ts",
        "import { placeOrder } from \"./checkout\";\n",
    );
    commit(&root);
    git(&root, &["mv", "src/checkout.ts", "src/cart.ts"]);
    let report = report(&root);
    let row = one(&report, "src/pay.test.ts");
    assert!(row.reasons.iter().any(|reason| {
        reason.changed_path == "src/cart.ts" && reason.message.contains("renamed")
    }));
}

#[test]
fn a_changed_test_file_is_linked() {
    let root = repo("changed-test");
    write(&root, "src/checkout.test.ts", TEST_PLAIN);
    commit(&root);
    write(&root, "src/checkout.test.ts", "it(\"pays\", () => {});\n");
    let report = report(&root);
    let row = one(&report, "src/checkout.test.ts");
    assert_eq!(row.class, TestStrength::Linked);
    assert!(row
        .reasons
        .iter()
        .any(|reason| reason.relationship == "changed-test"));
    assert_eq!(report.tests_executed, 0);
}

#[test]
fn a_symlinked_test_file_is_not_followed() {
    let root = repo("symlink");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    commit(&root);
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tests-symlink-secret.ts");
    fs::write(
        &outside,
        "tracemark-do-not-follow\nimport { placeOrder } from \"./checkout\";\n",
    )
    .unwrap();
    let link = root.join("src/billing.test.ts");
    fs::remove_file(&link).unwrap();
    symlink_file(&outside, &link);
    let report = report(&root);
    let rendered = serde_json::to_string(&report).unwrap();
    assert!(
        !rendered.contains("tracemark-do-not-follow"),
        "the symlink target was read: {rendered}"
    );
    assert!(!report.complete);
    assert!(rendered.contains("symlink"));
    assert_eq!(report.tests_executed, 0);
}

#[test]
fn a_gitignored_test_is_not_listed() {
    let root = repo("ignored");
    write(&root, ".gitignore", "hidden.test.ts\n");
    write(&root, "src/checkout.ts", CHECKOUT);
    commit(&root);
    write(
        &root,
        "hidden.test.ts",
        "import { placeOrder } from \"./src/checkout\";\n",
    );
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    let report = report(&root);
    assert!(report
        .discovered
        .iter()
        .all(|row| row.path != "hidden.test.ts"));
    assert!(report
        .recommendations
        .iter()
        .all(|row| row.path != "hidden.test.ts"));
}

#[test]
fn the_same_git_tree_produces_the_same_json() {
    let root = repo("stable");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    commit(&root);
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    let index = Index::open(&root).unwrap();
    let left = serde_json::to_string(&index.tests("HEAD").unwrap()).unwrap();
    let right = serde_json::to_string(&index.tests("HEAD").unwrap()).unwrap();
    assert_eq!(left, right);
    assert!(left.contains("\"tests_executed\": 0") || left.contains("\"tests_executed\":0"));
    assert!(!left.contains('\\'));
}

#[test]
fn review_markdown_reports_zero_tests_executed() {
    let root = repo("markdown");
    write(&root, "src/checkout.ts", CHECKOUT);
    write(&root, "src/billing.test.ts", TEST_IMPORT);
    commit(&root);
    write(&root, "src/checkout.ts", CHECKOUT_NEXT);
    let mut index = Index::open(&root).unwrap();
    let review = index.review("HEAD", 2).unwrap();
    let markdown = render_markdown(&review);
    assert!(markdown.contains("0 executed"), "{markdown}");
    assert!(markdown.contains("src/billing.test.ts"), "{markdown}");
    assert_eq!(review.tests.tests_executed, 0);
}

#[test]
fn checkout_assignment_recommends_the_labelled_tests() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/test-intelligence");
    let root = repo("checkout-demo");
    copy_dir(&example.join("before"), &root);
    commit(&root);
    let changed = fs::read(example.join("changed/src/checkout/CheckoutService.ts")).unwrap();
    fs::write(root.join("src/checkout/CheckoutService.ts"), changed).unwrap();

    let mut index = Index::open(&root).unwrap();
    let tests = index.tests("HEAD").unwrap();
    let guard = index.guard(Some("HEAD")).unwrap();
    let review = index.review("HEAD", 2).unwrap();

    assert_eq!(tests.tests_executed, 0);
    assert_eq!(tests.test_results, "not available");
    assert_eq!(tests.runtime_coverage, "not measured");
    assert!(!tests.complete);
    assert_eq!(tests.outcome, "recommendations");
    assert!(tests.outcome_note.contains("were not executed"));
    assert!(tests.limitations.iter().any(|line| {
        line.contains("not proof that no test is relevant")
            || line.contains("does not mean no tests are necessary")
    }));

    let service = one(&tests, "src/checkout/CheckoutService.test.ts");
    assert_eq!(service.class, TestStrength::Linked);
    assert!(service.test_name.is_none());
    assert!(service
        .cases
        .iter()
        .any(|case| case.name == "places an order"));
    assert!(service.reasons.iter().any(|reason| {
        reason.relationship == "direct-import"
            && reason.changed_path == "src/checkout/CheckoutService.ts"
            && reason
                .changed_symbols
                .iter()
                .any(|symbol| symbol.contains("placeOrder"))
            && reason.chain.windows(2).any(|pair| {
                pair == [
                    "src/checkout/CheckoutService.test.ts",
                    "src/checkout/CheckoutService.ts",
                ]
            })
    }));

    let flow = one(&tests, "src/checkout/flow.test.ts");
    assert_eq!(flow.class, TestStrength::Inferred);
    assert!(flow.reasons.iter().any(|reason| {
        reason.relationship == "indirect-import"
            && reason.chain.iter().any(|step| step.ends_with("flow.ts"))
            && reason
                .chain
                .iter()
                .any(|step| step.ends_with("CheckoutService.ts"))
    }));

    let payment = one(&tests, "tests/payment.test.ts");
    assert_eq!(payment.class, TestStrength::Linked);
    assert!(payment
        .reasons
        .iter()
        .any(|reason| reason.relationship == "direct-import"));

    assert!(tests
        .recommendations
        .iter()
        .all(|row| row.path != "src/checkout/DiscountCalculator.test.ts"));
    assert!(tests
        .recommendations
        .iter()
        .all(|row| row.path != "src/db/DatabaseRepository.test.ts"));
    assert!(tests.rejections.iter().any(|row| {
        row.path == "src/checkout/CheckoutServiceHelper.test.ts"
            && row.message.contains("not a recommendation")
    }));
    assert!(tests
        .unsupported
        .iter()
        .any(|row| row.specifier == "@app/audit"));
    assert!(tests
        .unsupported
        .iter()
        .any(|row| row.kind == "dynamic-unknown"));
    assert!(tests
        .recommendations
        .iter()
        .all(|row| !row.path.contains('\\')));

    assert_eq!(guard.violations, 0);
    assert!(!guard.blocked);
    assert!(guard.architecture.introduced >= 1);
    assert!(guard.architecture.relationships.iter().any(|row| {
        row.status == "violated"
            && row.comparison == "introduced"
            && row.specifier.contains("DatabaseRepository")
    }));

    assert_eq!(review.tests.tests_executed, 0);
    let markdown = render_markdown(&review);
    assert!(markdown.contains("0 executed"), "{markdown}");
    assert!(
        markdown.contains("CheckoutServiceHelper.test.ts"),
        "{markdown}"
    );
}
