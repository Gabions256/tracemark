//! Foundation corpus. Each case states what the engine can establish and
//! what it must leave unknown. These are executable fixtures: a comment
//! that drifts from the code fails in CI.

use std::fs;
use std::path::{Path, PathBuf};

use tracemark_domain::Evidence;
use tracemark_index::{Direction, Index};

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("corpus-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for (path, content) in files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    root
}

fn scan(name: &str, files: &[(&str, &str)]) -> (PathBuf, Index) {
    let root = project(name, files);
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    (root, index)
}

#[test]
fn nested_relative_import_resolves_and_the_call_stays_inferred() {
    let (_root, index) = scan(
        "nested",
        &[
            ("src/nested/leaf.ts", "export function leaf() { return 1; }\n"),
            (
                "src/app.ts",
                "import { leaf } from \"./nested/leaf\";\nexport function main() { return leaf(); }\n",
            ),
        ],
    );
    let report = index.report().unwrap();
    let app = report
        .files
        .iter()
        .find(|f| f.path == "src/app.ts")
        .unwrap();
    assert_eq!(
        app.imports[0].resolved_path.as_deref(),
        Some("src/nested/leaf.ts")
    );
    assert_eq!(app.imports[0].evidence, Evidence::StaticAnalysis);
    let edge = &index
        .graph(Some("main"), Direction::Dependencies, 1)
        .unwrap()
        .edges[0];
    assert_eq!(edge.to, "leaf");
    assert_eq!(edge.status, "Inferred");
    assert_eq!(edge.evidence, Evidence::Inferred);
    assert!(edge.note.contains("only symbol"));
}

#[test]
fn import_alias_does_not_rename_the_call_target() {
    let (_root, index) = scan(
        "alias",
        &[
            ("a.ts", "export function helper() {}\n"),
            (
                "b.ts",
                "import { helper as h } from \"./a\";\nexport function use() { h(); helper(); }\n",
            ),
        ],
    );
    let report = index.report().unwrap();
    let importer = report.files.iter().find(|f| f.path == "b.ts").unwrap();
    assert_eq!(importer.imports[0].source, "./a");
    assert_eq!(importer.imports[0].evidence, Evidence::StaticAnalysis);
    let edges = index
        .graph(Some("use"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(edges[0].to, "h");
    assert_eq!(edges[0].status, "Unresolved");
    assert!(edges[0].note.contains("no project symbol"));
    assert_eq!(edges[1].to, "helper");
    assert_eq!(edges[1].status, "Inferred");
}

#[test]
fn a_relative_reexport_is_a_resolved_import_and_the_call_stays_inferred() {
    let (_root, index) = scan(
        "reexport",
        &[
            ("a.ts", "export function helper() {}\n"),
            (
                "mid.ts",
                "export { helper } from \"./a\";\nexport function use() { helper(); }\n",
            ),
        ],
    );
    let report = index.report().unwrap();
    let mid = report.files.iter().find(|f| f.path == "mid.ts").unwrap();
    assert_eq!(mid.imports.len(), 1);
    assert_eq!(mid.imports[0].source, "./a");
    assert_eq!(mid.imports[0].resolved_path.as_deref(), Some("a.ts"));
    assert_eq!(mid.imports[0].evidence, Evidence::StaticAnalysis);
    let edge = &index
        .graph(Some("use"), Direction::Dependencies, 1)
        .unwrap()
        .edges[0];
    // The call still links by the unique name. The re-export is not a type binding.
    assert_eq!(edge.status, "Inferred");
    assert!(edge.note.contains("name"));
}

#[test]
fn a_dynamic_string_import_resolves_and_is_not_a_call_link() {
    let (_root, index) = scan(
        "dynamic",
        &[
            ("dep.ts", "export function dep() { return 1; }\n"),
            (
                "caller.ts",
                "export function caller() { return import(\"./dep\"); }\n",
            ),
        ],
    );
    let report = index.report().unwrap();
    let caller = report.files.iter().find(|f| f.path == "caller.ts").unwrap();
    assert_eq!(caller.imports.len(), 1);
    assert_eq!(caller.imports[0].source, "./dep");
    assert_eq!(caller.imports[0].resolved_path.as_deref(), Some("dep.ts"));
    assert_eq!(caller.imports[0].evidence, Evidence::StaticAnalysis);
    let edges = index
        .graph(Some("caller"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert!(
        edges.iter().all(|edge| edge.to_id.is_none()),
        "a dynamic import is not a call to dep: {edges:?}"
    );
    assert!(!index.find("dep").unwrap().is_empty());
}

#[test]
fn circular_calls_are_linked_in_both_directions() {
    let (_root, index) = scan(
        "cycle",
        &[
            (
                "a.ts",
                "import { b } from \"./b\";\nexport function a() { b(); }\n",
            ),
            (
                "b.ts",
                "import { a } from \"./a\";\nexport function b() { a(); }\n",
            ),
        ],
    );
    let from_a = &index
        .graph(Some("a"), Direction::Dependencies, 2)
        .unwrap()
        .edges;
    assert_eq!(from_a[0].to, "b");
    assert_eq!(from_a[0].status, "Inferred");
    assert_eq!(from_a[1].to, "a");
    assert!(
        !index
            .graph(Some("a"), Direction::Dependencies, 5)
            .unwrap()
            .truncated
    );
    let report = index.report().unwrap();
    assert!(report.files.iter().all(|file| {
        file.imports.iter().all(|import| {
            import.resolved_path.is_some() && import.evidence == Evidence::StaticAnalysis
        })
    }));
}

#[test]
fn monorepo_duplicate_names_stay_ambiguous_even_when_the_import_resolves() {
    let (_root, index) = scan(
        "monorepo",
        &[
            ("packages/web/src/run.ts", "export function run() {}\n"),
            ("packages/api/src/run.ts", "export function run() {}\n"),
            (
                "packages/web/src/main.ts",
                "import { run } from \"./run\";\nexport function main() { run(); }\n",
            ),
        ],
    );
    let report = index.report().unwrap();
    let main = report
        .files
        .iter()
        .find(|f| f.path == "packages/web/src/main.ts")
        .unwrap();
    assert_eq!(
        main.imports[0].resolved_path.as_deref(),
        Some("packages/web/src/run.ts")
    );
    assert_eq!(main.imports[0].evidence, Evidence::StaticAnalysis);
    let edge = &index
        .graph(Some("main"), Direction::Dependencies, 1)
        .unwrap()
        .edges[0];
    assert_eq!(edge.status, "Unresolved");
    assert!(edge.to_id.is_none());
    assert!(edge.note.contains("ambiguous: 2 candidates"));
}

#[test]
fn renamed_and_deleted_symbols_are_not_left_in_the_index() {
    let (root, mut index) = scan(
        "rename-delete",
        &[(
            "a.ts",
            "export function alpha() {}\nexport function kept() { alpha(); }\n",
        )],
    );
    let before = index.find("alpha").unwrap()[0].id.clone();
    fs::write(
        root.join("a.ts"),
        "export function beta() {}\nexport function kept() { alpha(); }\n",
    )
    .unwrap();
    index.scan().unwrap();
    assert!(index.find("alpha").unwrap().is_empty());
    let beta = &index.find("beta").unwrap()[0];
    assert_ne!(beta.id, before);
    let dangling = &index
        .graph(Some("kept"), Direction::Dependencies, 1)
        .unwrap()
        .edges[0];
    assert_eq!(dangling.to, "alpha");
    assert_eq!(dangling.status, "Unresolved");

    fs::remove_file(root.join("a.ts")).unwrap();
    let summary = index.scan().unwrap();
    assert_eq!(summary.removed, 1);
    assert!(index.find("beta").unwrap().is_empty());
    assert!(index.find("kept").unwrap().is_empty());
}

#[test]
fn unsupported_syntax_and_malformed_files_are_reported() {
    let (root, mut index) = scan(
        "partial",
        &[
            ("ok.ts", "export function ok() {}\n"),
            ("bad.ts", "export function still() {}\nfunction broken( {\n"),
            ("notes.go", "package p\nfunc Ignored() {}\n"),
            ("readme.md", "# notes\n"),
        ],
    );
    let summary_files = index.report().unwrap();
    let paths: Vec<_> = summary_files
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(paths, ["bad.ts", "ok.ts"]);
    let bad = summary_files
        .files
        .iter()
        .find(|f| f.path == "bad.ts")
        .unwrap();
    assert_eq!(bad.parse_status, "ParsedWithErrors");
    assert!(bad.symbols.iter().any(|s| s.name == "still"));
    assert!(!bad.diagnostics.is_empty());
    // The first scan's unsupported count is not stored. Rescan reports it.
    let summary = index.scan().unwrap();
    assert_eq!(summary.unsupported, 2, "go and markdown have no adapter");
    assert!(index.find("Ignored").unwrap().is_empty());
    let _ = root;
}
