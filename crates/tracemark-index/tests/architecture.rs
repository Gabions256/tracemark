//! Architecture-guard scenarios against throwaway git repositories.
//!
//! Each test builds its own repository under the cargo temp directory.
//! The rules are the policy at the baseline commit. A working-tree edit of
//! that file is not the rule set.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tracemark_domain::Evidence;
use tracemark_index::{ArchitectureRelationship, GuardReport, Index};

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
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("arch-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    root
}

fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
}

fn head(root: &Path) -> String {
    git(root, &["rev-parse", "HEAD"]).trim().to_string()
}

fn policy(mode: &str, architecture: &str) -> String {
    format!("version = 1\nmode = \"{mode}\"\nallowed = [\"**\"]\n{architecture}")
}

const UI_DB: &str = "\
architecture = [{ id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\" }]
";

fn guard(root: &Path) -> GuardReport {
    Index::open(root).unwrap().guard(None).unwrap()
}

fn guard_at(root: &Path, base: &str) -> GuardReport {
    Index::open(root).unwrap().guard(Some(base)).unwrap()
}

fn of<'a>(report: &'a GuardReport, status: &str) -> Vec<&'a ArchitectureRelationship> {
    report
        .architecture
        .relationships
        .iter()
        .filter(|row| row.status == status)
        .collect()
}

fn db_and_ui(root: &Path) {
    write(
        root,
        "src/db/query.ts",
        "export const query = 1;\nexport type Row = { id: number };\n",
    );
    write(
        root,
        "src/ui/button.ts",
        "export function button() { return \"ok\"; }\n",
    );
}

#[test]
fn a_permitted_relative_import_is_not_a_violation() {
    let root = repo("permitted");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n// label\n",
    );
    let report = guard(&root);
    assert!(
        of(&report, "violated").is_empty(),
        "{:?}",
        report.architecture.relationships
    );
    let compliant = of(&report, "compliant");
    assert_eq!(compliant.len(), 1);
    assert_eq!(compliant[0].specifier, "./button");
    assert_eq!(compliant[0].resolved.as_deref(), Some("src/ui/button.ts"));
    assert_eq!(compliant[0].evidence, Evidence::StaticAnalysis);
    assert!(!compliant[0].path.contains('\\'));
    assert_eq!(report.architecture.status, "compliant");
    assert!(report.architecture.complete);
    assert!(!report.blocked);
}

#[test]
fn a_restricted_relative_import_names_the_source_line() {
    let root = repo("restricted");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].rule_id, "ui-db");
    assert_eq!(hit[0].comparison, "introduced");
    assert_eq!(hit[0].path, "src/ui/card.ts");
    assert_eq!(hit[0].line, 1);
    assert!(hit[0].column > 0);
    assert_eq!(hit[0].specifier, "../db/query");
    assert_eq!(hit[0].resolved.as_deref(), Some("src/db/query.ts"));
    assert_eq!(hit[0].restriction, "src/db/**");
    assert_eq!(hit[0].severity, "high");
    assert_eq!(hit[0].evidence, Evidence::StaticAnalysis);
    assert!(hit[0].message.contains("Introduced"));
    assert_eq!(report.architecture.status, "violated");
    assert_eq!(report.architecture.introduced, 1);
}

#[test]
fn multiple_rules_both_fire_on_one_import() {
    let root = repo("multi");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [\n\
             { id = \"wide\", description = \"Nothing under src may import the database\", severity = \"medium\", from = \"src/**\", to = \"src/db/**\" },\n\
             { id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\" }\n\
             ]\n",
        ),
    );
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    let mut ids: Vec<_> = of(&report, "violated")
        .iter()
        .map(|row| row.rule_id.as_str())
        .collect();
    ids.sort();
    assert_eq!(ids, ["ui-db", "wide"]);
    assert!(of(&report, "violated")
        .iter()
        .all(|row| row.comparison == "existing"));
}

#[test]
fn only_the_matching_rule_fires_when_rules_overlap() {
    let root = repo("overlap");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [\n\
             { id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\" },\n\
             { id = \"ui-server\", description = \"Presentation must not import server modules\", severity = \"medium\", from = \"src/ui/**\", to = \"src/server/**\" }\n\
             ]\n",
        ),
    );
    db_and_ui(&root);
    write(&root, "src/server/secret.ts", "export const secret = 1;\n");
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].rule_id, "ui-db");
}

#[test]
fn three_example_boundaries_are_independent() {
    let root = repo("examples");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [\n\
             { id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\" },\n\
             { id = \"domain-infra\", description = \"Domain must not import infrastructure\", severity = \"medium\", from = \"src/domain/**\", to = \"src/infra/**\" },\n\
             { id = \"public-server\", description = \"Public modules must not import server-only modules\", severity = \"high\", from = \"src/public/**\", to = \"src/server/**\" }\n\
             ]\n",
        ),
    );
    db_and_ui(&root);
    write(&root, "src/infra/mail.ts", "export const mail = 1;\n");
    write(&root, "src/server/secret.ts", "export const secret = 1;\n");
    write(&root, "src/domain/order.ts", "export const order = 1;\n");
    write(&root, "src/public/home.ts", "export const home = 1;\n");
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    write(
        &root,
        "src/domain/order.ts",
        "import { mail } from \"../infra/mail\";\nexport const order = mail;\n",
    );
    write(
        &root,
        "src/public/home.ts",
        "import { secret } from \"../server/secret\";\nexport const home = secret;\n",
    );
    let report = guard(&root);
    let mut ids: Vec<_> = of(&report, "violated")
        .iter()
        .map(|row| row.rule_id.as_str())
        .collect();
    ids.sort();
    assert_eq!(ids, ["domain-infra", "public-server", "ui-db"]);
    assert!(of(&report, "violated")
        .iter()
        .all(|row| row.comparison == "introduced"));
    assert!(of(&report, "compliant").is_empty());
}

#[test]
fn an_unresolved_relative_import_is_not_a_pass() {
    let root = repo("missing");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { missing } from \"./missing\";\nexport const card = missing;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    let unresolved = of(&report, "unresolved");
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].specifier, "./missing");
    assert!(unresolved[0].resolved.is_none());
    assert_eq!(unresolved[0].evidence, Evidence::Syntax);
    assert!(unresolved[0].message.contains("not a pass"));
    assert_eq!(report.architecture.status, "unresolved");
    assert!(!report.architecture.complete);
    assert_ne!(report.architecture.status, "compliant");
}

#[test]
fn a_parent_relative_path_resolves_across_directories() {
    let root = repo("parent");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/nested/card.ts",
        "import { query } from \"../../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].resolved.as_deref(), Some("src/db/query.ts"));
    assert_eq!(hit[0].path, "src/ui/nested/card.ts");
}

#[test]
fn a_directory_prefix_does_not_match_a_longer_name() {
    let root = repo("prefix");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui-kit/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(
        of(&report, "violated").is_empty(),
        "{:?}",
        report.architecture.relationships
    );
    assert_ne!(report.architecture.status, "violated");
}

#[test]
fn a_type_only_import_is_still_a_dependency() {
    let root = repo("type-only");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import type { Row } from \"../db/query\";\nexport type Card = Row;\n",
    );
    commit(&root);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].kind, "type");
    assert_eq!(hit[0].specifier, "../db/query");
    assert_eq!(hit[0].resolved.as_deref(), Some("src/db/query.ts"));
}

#[test]
fn a_value_reexport_is_a_dependency() {
    let root = repo("reexport");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "export { query } from \"../db/query\";\n",
    );
    commit(&root);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].kind, "reexport");
}

#[test]
fn a_side_effect_import_is_a_dependency() {
    let root = repo("side");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import \"../db/query\";\nexport const card = 1;\n",
    );
    commit(&root);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].kind, "side-effect");
}

#[test]
fn a_dynamic_string_import_is_resolved() {
    let root = repo("dyn");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "export const load = () => import(\"../db/query\");\n",
    );
    commit(&root);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].kind, "dynamic");
    assert_eq!(hit[0].resolved.as_deref(), Some("src/db/query.ts"));
}

#[test]
fn a_non_literal_dynamic_import_is_incomplete() {
    let root = repo("dyn-var");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "export const load = (name: string) => import(name);\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    let gap = of(&report, "incomplete");
    assert!(gap.iter().any(|row| row.kind == "dynamic-unknown"));
    assert_eq!(report.architecture.status, "incomplete");
    assert!(!report.architecture.complete);
}

#[test]
fn a_package_or_alias_specifier_is_unresolved() {
    let root = repo("alias");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"@/db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"@/db/query\";\nexport const card = query;\n// touched\n",
    );
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    let unresolved = of(&report, "unresolved");
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].specifier, "@/db/query");
    assert!(unresolved[0].message.contains("not a pass"));
    assert_ne!(report.architecture.status, "compliant");
}

#[test]
fn an_unchanged_package_import_is_counted_and_not_listed() {
    let root = repo("omitted");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import React from \"react\";\nexport const card = React;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    assert!(report
        .architecture
        .relationships
        .iter()
        .all(|row| row.specifier != "react"));
    assert!(report.architecture.unresolved_omitted >= 1);
    assert_eq!(report.architecture.status, "unresolved");
}

#[test]
fn a_renamed_importer_keeps_an_existing_violation() {
    let root = repo("rename");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/old.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    git(&root, &["mv", "src/ui/old.ts", "src/ui/new.ts"]);
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1, "{:?}", report.architecture.relationships);
    assert_eq!(hit[0].comparison, "existing");
    assert_eq!(hit[0].path, "src/ui/new.ts");
    assert_eq!(report.architecture.introduced, 0);
    assert!(of(&report, "removed").is_empty());
}

#[test]
fn deleting_the_importer_removes_the_violation() {
    let root = repo("delete-importer");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    fs::remove_file(root.join("src/ui/card.ts")).unwrap();
    git(&root, &["add", "-A"]);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    let removed = of(&report, "removed");
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].comparison, "removed");
    assert_eq!(removed[0].rule_id, "ui-db");
    assert_eq!(report.architecture.introduced, 0);
}

#[test]
fn deleting_the_target_is_unresolved_and_not_still_a_violation() {
    let root = repo("delete-target");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    fs::remove_file(root.join("src/db/query.ts")).unwrap();
    git(&root, &["add", "-A"]);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    assert_eq!(of(&report, "removed").len(), 1);
    let unresolved = of(&report, "unresolved");
    assert!(unresolved.iter().any(|row| row.specifier == "../db/query"));
    assert_eq!(report.architecture.status, "unresolved");
}

#[test]
fn a_preexisting_violation_is_not_blamed_on_an_unrelated_edit() {
    let root = repo("preexisting");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/legacy.ts",
        "import { query } from \"../db/query\";\nexport const legacy = query;\n",
    );
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    let report = guard(&root);
    let legacy: Vec<_> = of(&report, "violated")
        .into_iter()
        .filter(|row| row.path == "src/ui/legacy.ts")
        .collect();
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].comparison, "existing");
    assert!(of(&report, "violated")
        .iter()
        .all(|row| row.path != "src/ui/card.ts"));
    assert!(of(&report, "compliant")
        .iter()
        .any(|row| row.path == "src/ui/card.ts"));
    assert_eq!(report.architecture.introduced, 0);
}

#[test]
fn a_new_import_is_an_introduced_violation() {
    let root = repo("introduced");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let report = guard(&root);
    assert_eq!(report.architecture.introduced, 1);
    assert_eq!(report.architecture.existing, 0);
    assert_eq!(of(&report, "violated")[0].comparison, "introduced");
}

#[test]
fn removing_the_import_line_records_a_removed_violation() {
    let root = repo("removed-line");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    git(&root, &["add", "src/ui/card.ts"]);
    let report = guard(&root);
    assert_eq!(of(&report, "removed").len(), 1);
    assert!(of(&report, "violated").is_empty());
    assert!(of(&report, "compliant")
        .iter()
        .any(|row| row.specifier == "./button"));
    assert_eq!(report.architecture.introduced, 0);
}

#[test]
fn an_existing_violation_does_not_block_when_enforcement_is_on() {
    let root = repo("existing-enforce");
    write(&root, ".tracemark/policy.toml", &policy("enforce", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let sha = head(&root);
    let report = guard_at(&root, &sha);
    assert_eq!(report.baseline_trust, "pinned");
    assert!(report.enforcement_applied);
    assert_eq!(report.architecture.existing, 1);
    assert_eq!(report.architecture.introduced, 0);
    assert!(!report.blocked);
}

#[test]
fn the_working_tree_cannot_drop_a_trusted_rule() {
    let root = repo("drop-rule");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    write(
        &root,
        ".tracemark/policy.toml",
        &policy("warn", "architecture = []\n"),
    );
    let report = guard(&root);
    assert_eq!(of(&report, "violated").len(), 1);
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.rule == "policy-changed"));
    assert!(report
        .architecture
        .rules
        .iter()
        .any(|rule| rule.id == "ui-db"));
}

#[test]
fn the_working_tree_cannot_add_an_exception() {
    let root = repo("fake-exception");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [{ id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\", except_from = \"src/ui/**\" }]\n",
        ),
    );
    let report = guard(&root);
    assert_eq!(of(&report, "violated").len(), 1);
    assert!(of(&report, "exception").is_empty());
    assert!(report.architecture.rules[0].except_from.is_none());
}

#[test]
fn the_working_tree_cannot_invent_a_rule_the_baseline_does_not_have() {
    let root = repo("invent-rule");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy("warn", "architecture = []\n"),
    );
    db_and_ui(&root);
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let report = guard(&root);
    assert!(!report.architecture.configured);
    assert!(of(&report, "violated").is_empty());
    assert_eq!(report.architecture.status, "unconfigured");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.rule == "policy-changed"));
}

#[test]
fn a_malformed_baseline_policy_is_an_error() {
    let root = repo("bad-base");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\narchitecture = [{ id = \"ui-db\" }]\n",
    );
    commit(&root);
    let error = Index::open(&root).unwrap().guard(None).unwrap_err();
    let text = error.to_string();
    assert!(text.contains("invalid policy"), "{text}");
    assert!(
        text.contains("missing") || text.contains("architecture"),
        "{text}"
    );
}

#[test]
fn a_malformed_working_tree_policy_is_not_a_pass() {
    let root = repo("bad-work");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\narchitecture = [{ kind = \"layer\" }]\n",
    );
    let report = guard(&root);
    let finding = report
        .findings
        .iter()
        .find(|finding| finding.rule == "policy-changed")
        .expect("the malformed edit is visible");
    assert!(
        finding.message.contains("did not parse"),
        "{}",
        finding.message
    );
    assert!(finding.message.contains("unknown architecture field"));
    assert!(report
        .architecture
        .rules
        .iter()
        .any(|rule| rule.id == "ui-db"));
    assert!(report.architecture.rules[0].except_from.is_none());
}

#[test]
fn an_unknown_architecture_field_is_rejected() {
    let root = repo("unknown-field");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\narchitecture = [{ id = \"ui-db\", description = \"no\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\", kind = \"layer\" }]\n",
    );
    commit(&root);
    let text = Index::open(&root)
        .unwrap()
        .guard(None)
        .unwrap_err()
        .to_string();
    assert!(text.contains("unknown architecture field"), "{text}");
}

#[test]
fn a_rust_file_matching_a_rule_is_not_checked() {
    let root = repo("rust");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [{ id = \"all\", description = \"No module may import the database\", severity = \"high\", from = \"src/**\", to = \"src/db/**\" }]\n",
        ),
    );
    write(&root, "src/lib.rs", "pub fn open() {}\n");
    commit(&root);
    write(&root, "src/lib.rs", "pub fn open() { let _ = 1; }\n");
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    let gaps = of(&report, "not-checked");
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].path, "src/lib.rs");
    assert!(gaps[0].message.contains("not compliant"));
    assert_eq!(report.architecture.status, "not-checked");
    assert!(!report.architecture.complete);
}

#[test]
fn a_python_file_matching_a_rule_is_not_checked() {
    let root = repo("python");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [{ id = \"all\", description = \"No module may import the database\", severity = \"high\", from = \"src/**\", to = \"src/db/**\" }]\n",
        ),
    );
    write(&root, "src/app.py", "def open():\n    return 1\n");
    commit(&root);
    write(&root, "src/app.py", "def open():\n    return 2\n");
    let report = guard(&root);
    assert_eq!(of(&report, "not-checked").len(), 1);
    assert_eq!(of(&report, "not-checked")[0].path, "src/app.py");
    assert_eq!(report.architecture.status, "not-checked");
}

#[test]
fn recorded_path_case_is_matched_sensitively() {
    let root = repo("case");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/UI/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let listed = git(&root, &["ls-files"]);
    let report = guard(&root);
    if listed.lines().any(|line| line.starts_with("src/UI/")) {
        assert!(
            of(&report, "violated").is_empty(),
            "src/ui/** matched a different case: {listed}"
        );
    } else {
        // This filesystem folded the directory case, so the recorded path is
        // the pattern's case. The unit test covers the case-sensitive match.
        assert!(
            listed.contains("src/ui/card.ts") || listed.contains("src/UI/card.ts"),
            "{listed}"
        );
    }
}

#[test]
fn a_specifier_backslash_is_not_a_directory_separator() {
    let root = repo("slash");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"..\\\\db\\\\query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(
        of(&report, "violated").is_empty(),
        "{:?}",
        report.architecture.relationships
    );
    let gaps = of(&report, "incomplete");
    assert!(gaps.iter().any(|row| row.specifier.contains('\\')));
    assert!(gaps.iter().all(|row| row.resolved.is_none()));
    assert!(of(&report, "unresolved").is_empty());
}

#[test]
fn a_discovered_baseline_does_not_enforce_and_a_supplied_one_can() {
    let root = repo("trust");
    write(&root, ".tracemark/policy.toml", &policy("enforce", UI_DB));
    db_and_ui(&root);
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let sha = head(&root);
    let discovered = guard(&root);
    assert_eq!(discovered.baseline_trust, "discovered");
    assert!(!discovered.enforcement_applied);
    assert!(!discovered.blocked);
    assert_eq!(discovered.architecture.introduced, 1);
    let supplied = guard_at(&root, "HEAD");
    assert_eq!(supplied.baseline_trust, "supplied");
    assert!(supplied.enforcement_applied);
    assert!(supplied.blocked);
    let pinned = guard_at(&root, &sha);
    assert_eq!(pinned.baseline_trust, "pinned");
    assert!(pinned.enforcement_applied);
    assert!(pinned.blocked);
}

#[test]
fn warning_mode_lists_an_introduced_violation_and_does_not_block() {
    let root = repo("warn");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let report = guard_at(&root, &head(&root));
    assert_eq!(report.baseline_trust, "pinned");
    assert!(!report.enforcement_applied);
    assert!(!report.blocked);
    assert_eq!(report.architecture.introduced, 1);
    assert_eq!(report.mode.as_str(), "warn");
}

#[test]
fn no_architecture_rules_are_not_a_successful_check() {
    let root = repo("no-rules");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"src/ok/**\"]\nprotected = [\"src/auth/**\"]\n",
    );
    write(&root, "src/ok/app.ts", "export const app = 1;\n");
    write(&root, "src/auth/login.ts", "export const login = 1;\n");
    commit(&root);
    write(&root, "src/auth/login.ts", "export const login = 2;\n");
    let report = guard(&root);
    assert!(!report.architecture.configured);
    assert_eq!(report.architecture.status, "unconfigured");
    assert!(report.architecture.relationships.is_empty());
    assert!(report.architecture.summary().contains("not a pass"));
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.rule == "protected-path"));
    assert!(!report.architecture.complete);
}

#[test]
fn an_empty_architecture_list_checks_nothing() {
    let root = repo("empty-list");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy("warn", "architecture = []\n"),
    );
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    let report = guard(&root);
    assert!(!report.architecture.configured);
    assert_eq!(report.architecture.status, "unconfigured");
}

#[test]
fn rules_with_no_matching_file_are_incomplete() {
    let root = repo("no-file");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    write(&root, "README.md", "# notes\n");
    commit(&root);
    let report = guard(&root);
    assert!(report.architecture.configured);
    assert_eq!(report.architecture.files_checked, 0);
    assert_eq!(report.architecture.status, "incomplete");
    assert!(!report.architecture.complete);
    assert!(report
        .architecture
        .limitations
        .iter()
        .any(|line| line.contains("nothing was checked")));
}

#[test]
fn a_syntax_error_does_not_count_as_a_finished_check() {
    let root = repo("syntax");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nfunction (\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(report.architecture.incomplete >= 1);
    assert!(!report.architecture.complete);
    assert_ne!(report.architecture.status, "compliant");
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].specifier, "../db/query");
}

#[test]
fn a_trusted_exception_suppresses_only_the_excepted_importer() {
    let root = repo("exception");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [{ id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\", except_from = \"src/ui/legacy/**\" }]\n",
        ),
    );
    db_and_ui(&root);
    write(
        &root,
        "src/ui/legacy/old.ts",
        "import { query } from \"../../db/query\";\nexport const old = query;\n",
    );
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    let exceptions = of(&report, "exception");
    assert_eq!(exceptions.len(), 1);
    assert_eq!(exceptions[0].path, "src/ui/legacy/old.ts");
    assert!(exceptions[0].message.contains("not proof"));
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].path, "src/ui/card.ts");
}

#[test]
fn an_exception_target_does_not_cover_a_different_file() {
    let root = repo("except-to");
    write(
        &root,
        ".tracemark/policy.toml",
        &policy(
            "warn",
            "architecture = [{ id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\", except_to = \"src/db/public.ts\" }]\n",
        ),
    );
    db_and_ui(&root);
    write(&root, "src/db/public.ts", "export const open = 1;\n");
    write(
        &root,
        "src/ui/card.ts",
        "import { open } from \"../db/public\";\nimport { query } from \"../db/query\";\nexport const card = query ?? open;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(of(&report, "exception")
        .iter()
        .any(|row| row.resolved.as_deref() == Some("src/db/public.ts")));
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].resolved.as_deref(), Some("src/db/query.ts"));
}

#[test]
fn an_index_file_and_a_js_specifier_resolve_to_typescript() {
    let root = repo("resolve");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    write(&root, "src/db/index.ts", "export const query = 1;\n");
    write(&root, "src/db/row.ts", "export const row = 1;\n");
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db\";\nimport { row } from \"../db/row.js\";\nexport const card = query ?? row;\n",
    );
    commit(&root);
    let report = guard(&root);
    let mut targets: Vec<_> = of(&report, "violated")
        .iter()
        .filter_map(|row| row.resolved.clone())
        .collect();
    targets.sort();
    assert_eq!(targets, ["src/db/index.ts", "src/db/row.ts"]);
}

#[test]
fn change_guard_still_flags_a_protected_path() {
    let root = repo("both");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\nmode = \"warn\"\nallowed = [\"src/ui/**\"]\nprotected = [\"src/auth/**\"]\narchitecture = [{ id = \"ui-db\", description = \"Presentation must not import the database\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\" }]\n",
    );
    db_and_ui(&root);
    write(&root, "src/auth/login.ts", "export const login = 1;\n");
    write(&root, "src/ui/card.ts", "export const card = 1;\n");
    commit(&root);
    write(&root, "src/auth/login.ts", "export const login = 2;\n");
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let report = guard(&root);
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.rule == "protected-path"));
    assert_eq!(report.architecture.introduced, 1);
    assert!(!report.blocked);
}

#[test]
fn a_staged_violation_survives_a_clean_working_tree() {
    let root = repo("staged-hidden");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    git(&root, &["add", "src/ui/card.ts"]);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1, "{:?}", report.architecture.relationships);
    assert_eq!(hit[0].comparison, "introduced");
    assert_eq!(hit[0].specifier, "../db/query");
    assert!(
        hit[0].message.contains("index"),
        "the staged copy must be named: {}",
        hit[0].message
    );
    assert!(of(&report, "compliant")
        .iter()
        .any(|row| row.specifier == "./button"));
}

#[test]
fn a_working_tree_violation_is_kept_when_the_index_is_clean() {
    let root = repo("worktree-only");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { button } from \"./button\";\nexport const card = button;\n",
    );
    commit(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    let report = guard(&root);
    let hit = of(&report, "violated");
    assert_eq!(hit.len(), 1, "{:?}", report.architecture.relationships);
    assert_eq!(hit[0].specifier, "../db/query");
    assert!(
        hit[0].message.contains("working tree"),
        "the working-tree copy must be named: {}",
        hit[0].message
    );
}

#[test]
fn a_file_that_cannot_be_reread_is_not_a_confirmed_removal() {
    let root = repo("uncertain-removal");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    fs::write(root.join("src/ui/card.ts"), [0xff, 0xfe, 0xfd]).unwrap();
    git(&root, &["add", "src/ui/card.ts"]);
    let report = guard(&root);
    assert!(
        of(&report, "removed").is_empty(),
        "unreadable bytes are not a confirmed removal: {:?}",
        report.architecture.relationships
    );
    assert!(
        report
            .architecture
            .relationships
            .iter()
            .any(|row| row.comparison == "uncertain"),
        "{:?}",
        report.architecture.relationships
    );
    assert!(!report.architecture.complete);
    assert_ne!(report.architecture.status, "compliant");
}

#[test]
fn require_is_not_a_silent_pass() {
    let root = repo("require-gap");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "const query = require(\"../db/query\");\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    assert!(
        report.architecture.not_checked >= 1 || report.architecture.incomplete >= 1,
        "{:?}",
        report.architecture.relationships
    );
    assert!(!report.architecture.complete);
    assert_ne!(report.architecture.status, "compliant");
    assert!(report
        .architecture
        .relationships
        .iter()
        .any(|row| { row.specifier == "../db/query" && row.message.contains("not a pass") }));
}

#[test]
fn a_backslash_specifier_is_not_a_resolved_miss() {
    let root = repo("backslash-path");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"..\\\\db\\\\query\";\nexport const card = query;\n",
    );
    commit(&root);
    let report = guard(&root);
    assert!(of(&report, "violated").is_empty());
    assert!(
        of(&report, "unresolved").is_empty(),
        "{:?}",
        report.architecture
    );
    let gaps = of(&report, "incomplete");
    assert!(
        gaps.iter()
            .any(|row| row.specifier.contains('\\') && row.message.contains("not a pass")),
        "{:?}",
        report.architecture.relationships
    );
    assert!(!report.architecture.complete);
}

#[test]
fn a_symlinked_ancestor_directory_is_not_followed() {
    let root = repo("symlink-ancestor");
    write(&root, ".tracemark/policy.toml", &policy("warn", UI_DB));
    db_and_ui(&root);
    write(
        &root,
        "src/ui/card.ts",
        "import { query } from \"../db/query\";\nexport const card = query;\n",
    );
    commit(&root);
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("arch-symlink-ancestor-outside");
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&outside).unwrap();
    fs::write(
        outside.join("card.ts"),
        "import { secret } from \"./SECRET_MARKER_MODULE\";\nexport const card = secret;\n",
    )
    .unwrap();
    fs::remove_dir_all(root.join("src/ui")).unwrap();
    symlink_dir(&outside, &root.join("src/ui"));
    let report = guard(&root);
    let rendered = format!("{:?}", report.architecture.relationships);
    assert!(
        !rendered.contains("SECRET_MARKER_MODULE"),
        "followed the directory symlink: {rendered}"
    );
    assert!(
        report
            .architecture
            .relationships
            .iter()
            .any(|row| { row.message.contains("symlink") && row.message.contains("not") }),
        "{rendered}"
    );
    assert!(of(&report, "removed").is_empty(), "{rendered}");
    assert!(!report.architecture.complete);
}

fn symlink_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link).unwrap();
    #[cfg(not(any(unix, windows)))]
    panic!("no symlink support on this platform");
}

#[test]
fn duplicate_rule_ids_are_rejected() {
    let root = repo("dup-id");
    write(
        &root,
        ".tracemark/policy.toml",
        "version = 1\narchitecture = [\n\
         { id = \"ui-db\", description = \"one\", severity = \"high\", from = \"src/ui/**\", to = \"src/db/**\" },\n\
         { id = \"ui-db\", description = \"two\", severity = \"info\", from = \"src/ui/**\", to = \"src/server/**\" }\n\
         ]\n",
    );
    commit(&root);
    let text = Index::open(&root)
        .unwrap()
        .guard(None)
        .unwrap_err()
        .to_string();
    assert!(text.contains("duplicate architecture rule id"), "{text}");
}
