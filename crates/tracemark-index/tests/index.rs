use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use tracemark_domain::Evidence;
use tracemark_index::{render_html, Direction, Edge, Index};

/// Fresh project directory under the cargo test tmpdir.
fn project(name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for (path, content) in files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    root
}

/// `Index` does not implement `Debug`, so `Result::unwrap_err` does not compile.
#[cfg(unix)]
fn open_refusal(root: &Path) -> String {
    match Index::open(root) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("index open was expected to fail"),
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Scratch copy of a fixture, so tests never write an index into the repo.
fn fixture(language: &str) -> PathBuf {
    let root = project(&format!("fixture-{language}"), &[]);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(language)
        .join("sample");
    copy_dir(&source, &root);
    root
}

fn links(edges: &[Edge]) -> Vec<(&str, &str, &str)> {
    edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.status.as_str()))
        .collect()
}

#[test]
fn scans_sample_repository() {
    let root = fixture("typescript");
    let mut index = Index::open(&root).unwrap();
    let summary = index.scan().unwrap();
    assert_eq!(summary.files, 4);
    assert_eq!(summary.reparsed, 4);
    // README.md has no adapter; node_modules is never entered.
    assert_eq!(summary.unsupported, 1);
    assert!(summary.warnings.is_empty());

    let report = index.report().unwrap();
    let paths: Vec<_> = report.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "src/broken.ts",
            "src/cart.ts",
            "src/checkout.ts",
            "src/types.ts"
        ]
    );
    assert_eq!(report.files[0].parse_status, "ParsedWithErrors");
    assert!(!report.files[0].diagnostics.is_empty());

    let cart = &report.files[1];
    assert_eq!(cart.parse_status, "Parsed");
    assert_eq!(cart.imports[0].source, "./types");
    assert_eq!(
        cart.imports[0].resolved_path.as_deref(),
        Some("src/types.ts")
    );
    let symbols: Vec<_> = cart
        .symbols
        .iter()
        .map(|s| (s.qualified_name.as_str(), s.kind.as_str(), s.start_line))
        .collect();
    assert_eq!(
        symbols,
        [
            ("Cart", "Interface", 3),
            ("Total", "TypeAlias", 5),
            ("Status", "Enum", 7),
            ("handleCheckout", "Function", 9),
            ("applyDiscount", "Function", 13),
            ("CartService", "Class", 15),
            ("CartService.add", "Method", 16),
        ]
    );

    let dependents = index
        .graph(Some("handleCheckout"), Direction::Dependents, 1)
        .unwrap()
        .edges;
    assert_eq!(
        links(&dependents),
        [("payNow", "handleCheckout", "Inferred")]
    );
    // The evidence for the link is the call site.
    assert_eq!(
        (dependents[0].path.as_str(), dependents[0].line),
        ("src/checkout.ts", 4)
    );

    let dependencies = index
        .graph(Some("payNow"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(
        links(&dependencies),
        [
            ("payNow", "handleCheckout", "Inferred"),
            ("payNow", "log", "Unresolved"),
            ("payNow", "applyDiscount", "Inferred"),
        ]
    );

    // The report serializes.
    serde_json::to_string(&report).unwrap();
}

#[test]
fn rescans_only_changed_files_and_relinks_the_rest() {
    let root = project(
        "incremental",
        &[
            ("a.ts", b"export function helper() {}\n"),
            (
                "b.ts",
                b"import { helper } from './a';\nfunction main() { helper(); }\n",
            ),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    let first = index.scan().unwrap();
    assert_eq!((first.reparsed, first.unchanged, first.removed), (2, 0, 0));
    assert_eq!(first.calls_inferred, 1);
    assert_eq!(first.imports_resolved, 1);
    let helper_id = index.find("helper").unwrap()[0].id.clone();

    let second = index.scan().unwrap();
    assert_eq!((second.reparsed, second.unchanged), (0, 2));

    // Editing a body reparses that file only and keeps the symbol id.
    fs::write(
        root.join("a.ts"),
        "export function helper() { return 1; }\n",
    )
    .unwrap();
    let third = index.scan().unwrap();
    assert_eq!((third.reparsed, third.unchanged), (1, 1));
    assert_eq!(index.find("helper").unwrap()[0].id, helper_id);
    assert_eq!(third.calls_inferred, 1);

    // Deleting a.ts unlinks the call in b.ts, which is not reparsed.
    fs::remove_file(root.join("a.ts")).unwrap();
    let fourth = index.scan().unwrap();
    assert_eq!(
        (fourth.reparsed, fourth.unchanged, fourth.removed),
        (0, 1, 1)
    );
    assert_eq!((fourth.calls_inferred, fourth.imports_resolved), (0, 0));
    assert!(index.find("helper").unwrap().is_empty());

    // The index persists across opens.
    drop(index);
    let reopened = Index::open(&root).unwrap();
    assert_eq!(reopened.find("main").unwrap().len(), 1);
}

#[test]
fn ambiguous_names_are_not_linked() {
    let root = project(
        "ambiguous",
        &[
            ("a.ts", b"export function run() {}\n"),
            ("b.ts", b"export function run() {}\n"),
            ("c.ts", b"function main() { run(); obj.run(); }\n"),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let edges = index
        .graph(Some("main"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(edges.len(), 2);
    assert!(edges.iter().all(|e| e.to_id.is_none()));
    assert!(edges[0].note.contains("ambiguous: 2 candidates"));
    // `obj.run()` is a member call; the only `run`s are plain functions.
    assert!(edges[1].note.contains("no project symbol"));
}

#[test]
fn rust_and_python_calls_follow_declared_rules() {
    let root = fixture("rust");
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let edges = index
        .graph(Some("check"), Direction::Dependencies, 2)
        .unwrap()
        .edges;
    assert_eq!(
        links(&edges),
        [
            ("check", "Cart.new", "Inferred"),
            // `cart.size()`: the receiver is a variable, so it is not linked.
            ("check", "size", "Unresolved"),
            ("Cart.new", "check", "Inferred"),
        ]
    );
    assert!(edges[1].note.contains("1 method(s) have this name"));
    // Rust's flag is the modifier, not reachability.
    let explain = |name: &str| index.explain_function(name).unwrap().remove(0).summary;
    assert!(explain("new").contains("(method, has a `pub` modifier)"));
    assert!(explain("size").contains("(method, no `pub` modifier)"));
    assert_eq!(edges[2].depth, 2);

    let root = fixture("python");
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let explained = index.explain_function("total").unwrap();
    assert_eq!(explained.len(), 1);
    let total = &explained[0];
    assert_eq!(links(&total.called_by), [("Shop.pay", "total", "Inferred")]);
    assert_eq!(links(&total.calls), [("total", "len", "Unresolved")]);
    assert!(total.summary.contains("shop.py at lines 14-15"));
    assert!(total.summary.contains("1 parameter(s): cart"));
    assert!(!total.limitations.is_empty());
    // Python declares no import resolution.
    let report = index.report().unwrap();
    assert!(report.files[0]
        .imports
        .iter()
        .all(|i| i.resolved_path.is_none()));
    // Not a function: nothing to explain.
    assert!(index.explain_function("Shop").unwrap().is_empty());
}

#[test]
fn every_row_carries_its_evidence_class() {
    let root = project(
        "evidence",
        &[
            ("a.ts", b"export function helper() {}\n" as &[u8]),
            (
                "b.ts",
                b"import { helper } from './a';\nimport React from 'react';\n\
                  function main() { helper(); missing(); }\n",
            ),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let report = index.report().unwrap();
    assert!(report
        .files
        .iter()
        .flat_map(|f| &f.symbols)
        .all(|s| s.evidence == Evidence::Syntax));
    let imports: Vec<_> = report.files[1]
        .imports
        .iter()
        .map(|i| (i.source.as_str(), i.evidence))
        .collect();
    assert_eq!(
        imports,
        [
            ("./a", Evidence::StaticAnalysis),
            ("react", Evidence::Syntax)
        ]
    );
    let calls: Vec<_> = report
        .calls
        .iter()
        .map(|e| (e.to.as_str(), e.evidence))
        .collect();
    assert_eq!(
        calls,
        [
            ("helper", Evidence::Inferred),
            ("missing", Evidence::Syntax)
        ]
    );

    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains("\"evidence\":\"StaticAnalysis\""));
    let html = render_html(&report);
    for label in ["syntax", "static analysis", "inferred"] {
        assert!(html.contains(&format!("title=\"evidence class\">{label}</span>")));
    }
}

#[test]
fn member_calls_link_only_through_this_or_self() {
    let root = project(
        "receivers",
        &[(
            "a.ts",
            b"class K { log() {} push() {} run() { this.log(); } }\n\
              function main() { console.log(1); [].push(2); new K(); }\n" as &[u8],
        )],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let main = index
        .graph(Some("main"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(
        links(&main),
        [
            ("main", "log", "Unresolved"),
            ("main", "push", "Unresolved"),
            ("main", "K", "Inferred"),
        ]
    );
    assert!(main[0].note.contains("receiver is not this/self"));
    let run = index
        .graph(Some("K.run"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(links(&run), [("K.run", "K.log", "Inferred")]);
}

#[test]
fn commonjs_symbols_are_not_called_not_exported() {
    let root = project(
        "commonjs",
        &[(
            "x.js",
            b"function used() {}\nmodule.exports = { used };\n" as &[u8],
        )],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let explained = index.explain_function("used").unwrap();
    assert_eq!(explained[0].symbol.exported, None);
    assert!(explained[0]
        .summary
        .contains("`used` (function) is declared"));
}

#[test]
fn graph_says_when_it_was_cut_and_survives_cycles() {
    let mut source = String::from("function f() {}\nfunction main() {\n");
    source.push_str(&"f();\n".repeat(5001));
    source.push_str("}\nfunction a() { b(); }\nfunction b() { a(); }\n");
    let root = project("truncated", &[("big.ts", source.as_bytes())]);
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let cut = index
        .graph(Some("main"), Direction::Dependencies, 1)
        .unwrap();
    assert_eq!(cut.edges.len(), 5000);
    assert!(cut.truncated);

    let cycle = index.graph(Some("a"), Direction::Dependencies, 50).unwrap();
    assert_eq!(
        links(&cycle.edges),
        [("a", "b", "Inferred"), ("b", "a", "Inferred")]
    );
    assert!(!cycle.truncated);
}

#[test]
fn moved_file_gets_new_ids_and_links_are_recomputed() {
    let root = project(
        "moved",
        &[
            ("a.ts", b"export function helper() {}\n" as &[u8]),
            (
                "b.ts",
                b"import { helper } from './a';\nfunction main() { helper(); }\n",
            ),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let old_id = index.find("helper").unwrap()[0].id.clone();

    fs::create_dir_all(root.join("lib")).unwrap();
    fs::rename(root.join("a.ts"), root.join("lib/a.ts")).unwrap();
    let summary = index.scan().unwrap();
    assert_eq!(
        (summary.reparsed, summary.unchanged, summary.removed),
        (1, 1, 1)
    );
    let helper = &index.find("helper").unwrap()[0];
    assert_eq!(helper.path, "lib/a.ts");
    assert_ne!(helper.id, old_id);
    // `./a` no longer exists; the call still matches the one `helper` by name.
    assert_eq!(summary.imports_resolved, 0);
    let edges = index
        .graph(Some("main"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(edges[0].to_id.as_deref(), Some(helper.id.as_str()));
}

#[test]
fn index_from_an_older_schema_is_rebuilt() {
    let root = project("schema", &[("a.ts", b"function a() {}\n" as &[u8])]);
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    drop(index);

    let db = rusqlite::Connection::open(root.join(".tracemark/index.db")).unwrap();
    db.execute_batch("PRAGMA user_version = 1;").unwrap();
    drop(db);

    let index = Index::open(&root).unwrap();
    let fresh = index.freshness().unwrap();
    assert!(!fresh.scanned, "a schema rebuild is not a completed scan");
    assert!(fresh.stale);
    assert!(index.find("a").unwrap().is_empty());
    drop(index);
    let mut index = Index::open(&root).unwrap();
    let summary = index.scan().unwrap();
    assert_eq!((summary.reparsed, summary.unchanged), (1, 0));
    assert!(index.freshness().unwrap().scanned);
}

#[test]
fn html_report_escapes_project_content() {
    let root = project(
        "html",
        &[(
            "x.ts",
            // A literal type is kept verbatim (not a default), so the hostile
            // text reaches the report; the default is redacted.
            b"export function x(a: \"<script>alert(1)</script>\" = \"<b>\") { x(); }\n" as &[u8],
        )],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let html = render_html(&index.report().unwrap());
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("= &quot;&lt;redacted&gt;&quot;"));
    assert!(!html.contains("<b>"));
    assert!(!html.contains("<script"));
    let id = &index.find("x").unwrap()[0].id;
    assert!(html.contains(&format!("id=\"s-{id}\"")));
    assert!(html.contains(&format!("href=\"#s-{id}\"")));
}

#[test]
fn unreadable_and_unknown_inputs_are_reported_not_fatal() {
    let root = project(
        "bad-input",
        &[
            ("ok.py", b"def ok():\n    pass\n" as &[u8]),
            ("binary.ts", &[0xff, 0xfe, 0x00, 0x41]),
            ("notes.txt", b"hello"),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    let summary = index.scan().unwrap();
    assert_eq!(summary.files, 1);
    assert_eq!(summary.unsupported, 1);
    assert_eq!(summary.warnings, ["binary.ts: not UTF-8"]);
    assert!(index
        .graph(Some("missing"), Direction::Dependencies, 1)
        .is_err());
    assert!(Index::open(&root.join("nope")).is_err());
}

#[test]
fn ignore_files_exclude_paths_and_bad_rules_are_reported() {
    let root = project(
        "ignore-rules",
        &[
            (".gitignore", b"generated/\n*.gen.ts\n" as &[u8]),
            (".tracemarkignore", b"vendor/\n!vendor/keep.ts\n"),
            ("src/main.ts", b"export function main() {}\n"),
            ("src/api.gen.ts", b"export function generatedApi() {}\n"),
            ("generated/out.ts", b"export function out() {}\n"),
            ("vendor/lib.ts", b"export function vendored() {}\n"),
            // Nested .gitignore applies below its own directory only.
            ("pkg/.gitignore", b"local.py\n"),
            ("pkg/local.py", b"def local():\n    pass\n"),
            ("pkg/kept.py", b"def kept():\n    pass\n"),
            ("local.py", b"def top_local():\n    pass\n"),
            // Re-including a fixed skip directory has no effect.
            ("node_modules/dep/index.ts", b"export function dep() {}\n"),
        ],
    );
    fs::write(
        root.join(".gitignore"),
        "generated/\n*.gen.ts\n!node_modules/\n",
    )
    .unwrap();
    let mut index = Index::open(&root).unwrap();
    let summary = index.scan().unwrap();
    assert!(summary.warnings.is_empty(), "{:?}", summary.warnings);

    let mut files: Vec<_> = index
        .symbols(None, None)
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    files.sort();
    assert_eq!(files, ["kept", "main", "top_local"]);
    // Only the three ignore files themselves count as unsupported; ignored
    // files are not counted at all.
    assert_eq!(summary.unsupported, 3);

    // Un-ignoring a file and rescanning picks it up; ignoring one drops it.
    fs::write(root.join(".tracemarkignore"), "src/main.ts\n").unwrap();
    let summary = index.scan().unwrap();
    assert_eq!(summary.removed, 1);
    let mut names: Vec<_> = index
        .symbols(None, None)
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    names.sort();
    assert_eq!(names, ["kept", "top_local", "vendored"]);

    // A malformed rule is skipped with a warning, not silently or fatally.
    fs::write(root.join(".tracemarkignore"), "src/{a\n").unwrap();
    let summary = index.scan().unwrap();
    assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
    assert!(
        summary.warnings[0].contains(".tracemarkignore"),
        "{:?}",
        summary.warnings
    );
    assert!(!summary.warnings[0].contains(&*root.to_string_lossy()));
}

const SECRET: &str = "sk-live-123";

fn db_contains(root: &Path, needle: &str) -> bool {
    let bytes = fs::read(root.join(".tracemark/index.db")).unwrap();
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn secret_defaults_never_reach_index_json_explain_or_html() {
    let root = project(
        "secrets",
        &[
            (
                "pay.py",
                b"def pay(api_key=\"sk-live-123\", tip=0):\n    return tip\n" as &[u8],
            ),
            (
                "pay.ts",
                b"export function charge(token = 'sk-live-123') {}\n",
            ),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();

    let report = index.report().unwrap();
    assert!(!serde_json::to_string(&report).unwrap().contains(SECRET));
    assert!(!render_html(&report).contains(SECRET));
    for name in ["pay", "charge"] {
        let explained = index.explain_function(name).unwrap();
        assert_eq!(explained.len(), 1);
        assert!(!serde_json::to_string(&explained).unwrap().contains(SECRET));
        let limits = &explained[0].limitations;
        assert!(limits.iter().any(|l| l.contains("<redacted>")));
        assert!(limits.iter().any(|l| l.starts_with("Python `K()`")));
    }
    let pay = &index.find("pay").unwrap()[0];
    assert_eq!(
        pay.signature.as_deref(),
        Some("def pay(api_key=\"<redacted>\", tip=0)")
    );
    drop(index);
    assert!(!db_contains(&root, SECRET));
}

#[test]
fn secret_stored_by_schema_2_is_wiped_on_upgrade() {
    let root = project(
        "secrets-upgrade",
        &[("a.py", b"def a():\n    pass\n" as &[u8])],
    );
    Index::open(&root).unwrap().scan().unwrap();

    // Simulate what version 2 stored: the default value verbatim.
    let db = rusqlite::Connection::open(root.join(".tracemark/index.db")).unwrap();
    db.execute_batch(
        "UPDATE symbols SET signature = 'def a(key=\"sk-live-123\")'; PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(db);
    assert!(db_contains(&root, SECRET));

    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    drop(index);
    assert!(!db_contains(&root, SECRET));
}

#[test]
fn secret_removed_by_a_rescan_is_not_left_in_the_file() {
    let root = project(
        "secrets-rescan",
        &[("a.py", b"def a(k=\"x\"):\n    pass\n" as &[u8])],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    // A secret that slips into a stored row (here a call name) must be
    // overwritten, not just unlinked, when the file changes.
    fs::write(root.join("a.py"), "def a():\n    sk_live_123()\n").unwrap();
    index.scan().unwrap();
    fs::write(root.join("a.py"), "def a():\n    pass\n").unwrap();
    index.scan().unwrap();
    drop(index);
    assert!(!db_contains(&root, "sk_live_123"));
}

/// Unix only: Windows has no `chmod 000`, and ACL-based denial is not tested.
#[cfg(unix)]
#[test]
fn unreadable_directory_is_skipped_and_reported() {
    use std::os::unix::fs::PermissionsExt;

    let root = project(
        "unreadable-dir",
        &[
            ("ok.py", b"def ok():\n    pass\n" as &[u8]),
            ("locked/hidden.py", b"def hidden():\n    pass\n"),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    assert_eq!(index.scan().unwrap().files, 2);

    let locked = root.join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // Running as root ignores permissions; nothing to test then.
    if fs::read_dir(&locked).is_ok() {
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let summary = index.scan();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let summary = summary.unwrap();

    assert_eq!(summary.files, 1);
    assert_eq!(summary.removed, 1);
    assert_eq!(summary.skipped.len(), 1, "{:?}", summary.skipped);
    assert!(
        summary.skipped[0].starts_with("locked: "),
        "{:?}",
        summary.skipped
    );
    assert!(!index.find("ok").unwrap().is_empty());
    assert!(index.find("hidden").unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn unreadable_root_is_an_error() {
    use std::os::unix::fs::PermissionsExt;

    let root = project(
        "unreadable-root",
        &[("a.py", b"def a():\n    pass\n" as &[u8])],
    );
    let mut index = Index::open(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = fs::read_dir(&root).is_err();
    let result = index.scan();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    if denied {
        assert!(result.unwrap_err().to_string().contains("cannot read"));
    }
}

/// Documented blind spot: a Python class call is not linked to the class.
#[test]
fn python_class_call_stays_unresolved() {
    let root = project(
        "py-class-call",
        &[(
            "a.py",
            b"class K:\n    pass\n\ndef make():\n    return K()\n" as &[u8],
        )],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let edges = index
        .graph(Some("make"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(links(&edges), [("make", "K", "Unresolved")]);
    assert_eq!(edges[0].to_id, None);
}

fn at_line(edges: &[Edge], line: u32) -> &Edge {
    edges
        .iter()
        .find(|edge| edge.line == line)
        .unwrap_or_else(|| panic!("no call at line {line}: {edges:?}"))
}

#[test]
fn rust_path_calls_require_the_indexed_owner() {
    let root = project(
        "rust-paths",
        &[(
            "lib.rs",
            b"pub struct Cart { n: u32 }\n\
impl Cart {\n\
    pub fn new(n: u32) -> Self {\n\
        let _ = Self::size();\n\
        Cart { n: 0 }\n\
    }\n\
    fn size(&self) -> u32 { self.n }\n\
}\n\
fn new() -> u32 { 1 }\n\
fn check() {\n\
    let _ = Cart::new(1);\n\
    let _ = Vec::new();\n\
    let _ = new();\n\
    let _ = Cart::<u8>::new(1);\n\
}\n\
mod inner {\n\
    pub fn check() -> u32 { 1 }\n\
    pub struct Bag;\n\
    impl Bag {\n\
        pub fn make() -> Self { Bag }\n\
    }\n\
}\n\
fn use_inner() {\n\
    let _ = inner::check();\n\
    let _ = crate::inner::check();\n\
    let _ = inner::Bag::make();\n\
}\n\
fn aliased() {\n\
    let _ = Basket::new(1);\n\
}\n" as &[u8],
        )],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let edges = index.graph(None, Direction::Dependencies, 1).unwrap().edges;

    let self_size = at_line(&edges, 4);
    assert_eq!(self_size.to.as_str(), "Cart.size");
    assert_eq!(self_size.status, "Inferred");
    assert_eq!(self_size.qualifier.as_deref(), Some("Self"));
    assert_eq!(self_size.evidence, Evidence::Inferred);

    let cart_new = at_line(&edges, 11);
    assert_eq!(cart_new.to.as_str(), "Cart.new");
    assert_eq!(cart_new.status, "Inferred");
    assert!(cart_new.note.contains("path `Cart` matches the owner"));

    let vec_new = at_line(&edges, 12);
    assert_eq!(vec_new.status, "Unresolved");
    assert!(vec_new.to_id.is_none());
    assert_eq!(vec_new.qualifier.as_deref(), Some("Vec"));
    assert!(vec_new.note.contains("does not name the owner"));
    assert_eq!(vec_new.evidence, Evidence::Syntax);

    let bare_new = at_line(&edges, 13);
    assert_eq!(bare_new.to.as_str(), "new");
    assert_eq!(bare_new.status, "Inferred");
    assert!(bare_new.qualifier.is_none());

    let turbofish = at_line(&edges, 14);
    assert_eq!(turbofish.to.as_str(), "Cart.new");
    assert_eq!(turbofish.status, "Inferred");
    assert_eq!(turbofish.qualifier.as_deref(), Some("Cart::<u8>"));

    let inner = at_line(&edges, 24);
    assert_eq!(inner.to.as_str(), "inner.check");
    assert_eq!(inner.status, "Inferred");

    let crate_path = at_line(&edges, 25);
    assert_eq!(crate_path.status, "Unresolved");
    assert!(crate_path.note.contains("crate::inner"));

    let bag = at_line(&edges, 26);
    assert_eq!(bag.to.as_str(), "inner.Bag.make");
    assert_eq!(bag.status, "Inferred");

    let alias = at_line(&edges, 29);
    assert_eq!(alias.status, "Unresolved");
    assert_eq!(alias.qualifier.as_deref(), Some("Basket"));
}

#[test]
fn duplicate_rust_owners_stay_ambiguous() {
    let root = project(
        "rust-ambiguous-path",
        &[
            (
                "a.rs",
                b"struct Cart;\nimpl Cart { fn new() {} }\nfn local() { Cart::new(); }\n"
                    as &[u8],
            ),
            (
                "b.rs",
                b"struct Cart;\nimpl Cart { fn new() {} }\nfn other() { Cart::new(); }\n",
            ),
            ("c.rs", b"fn far() { Cart::new(); }\n"),
            (
                "d.rs",
                b"struct Item;\nimpl Item { fn make() {} }\nimpl Item { fn make() {} }\n\
                  fn here() { Item::make(); }\n",
            ),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    let local = index
        .graph(Some("local"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(local[0].status, "Inferred");
    assert_eq!(local[0].to, "Cart.new");
    assert!(local[0].note.contains("same file"));

    let far = index
        .graph(Some("far"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(far[0].status, "Unresolved");
    assert!(far[0]
        .note
        .contains("ambiguous: 2 candidates in the project"));

    let here = index
        .graph(Some("here"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(here[0].status, "Unresolved");
    assert!(here[0]
        .note
        .contains("ambiguous: 2 candidates in the same file"));
}

#[test]
fn freshness_reports_adds_edits_and_deletes() {
    let root = project(
        "freshness",
        &[
            ("a.ts", b"function a() {}\n" as &[u8]),
            ("b.ts", b"function b() {}\n"),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    let before = index.freshness().unwrap();
    assert!(before.stale);
    assert_eq!(before.indexed_files, 0);
    assert_eq!(before.added, ["a.ts", "b.ts"]);

    index.scan().unwrap();
    let fresh = index.freshness().unwrap();
    assert!(!fresh.stale);
    assert_eq!(fresh.indexed_files, 2);

    fs::write(root.join("a.ts"), "function a() { return 1; }\n").unwrap();
    fs::remove_file(root.join("b.ts")).unwrap();
    fs::write(root.join("c.ts"), "function c() {}\n").unwrap();
    let stale = index.freshness().unwrap();
    assert!(stale.stale);
    assert_eq!(stale.changed, ["a.ts"]);
    assert_eq!(stale.removed, ["b.ts"]);
    assert_eq!(stale.added, ["c.ts"]);

    index.scan().unwrap();
    let fresh = index.freshness().unwrap();
    assert!(!fresh.stale);
    assert!(fresh.added.is_empty());
    assert!(fresh.changed.is_empty());
    assert!(fresh.removed.is_empty());
}

#[test]
fn corrupt_index_file_is_rebuilt() {
    let root = project("corrupt", &[("a.ts", b"function a() {}\n" as &[u8])]);
    Index::open(&root).unwrap().scan().unwrap();
    fs::write(root.join(".tracemark/index.db"), b"this is not sqlite").unwrap();

    let source = fs::read(root.join("a.ts")).unwrap();
    let mut index = Index::open(&root).unwrap();
    let fresh = index.freshness().unwrap();
    assert!(!fresh.scanned);
    assert!(index.find("a").unwrap().is_empty());
    let summary = index.scan().unwrap();
    assert_eq!(summary.reparsed, 1);
    assert_eq!(index.find("a").unwrap().len(), 1);
    let fresh = index.freshness().unwrap();
    assert!(fresh.scanned);
    assert!(!fresh.stale);
    assert_eq!(fs::read(root.join("a.ts")).unwrap(), source);
}

#[test]
fn an_unscanned_index_is_not_a_finished_empty_project() {
    let with_files = project(
        "unscanned-files",
        &[("a.ts", b"function a() {}\n" as &[u8])],
    );
    let opened = Index::open(&with_files).unwrap();
    let fresh = opened.freshness().unwrap();
    assert!(!fresh.scanned);
    assert!(fresh.stale);
    assert_eq!(fresh.indexed_files, 0);
    assert_eq!(fresh.added, ["a.ts"]);

    let empty = project("unscanned-empty", &[("README.md", b"notes\n" as &[u8])]);
    let opened = Index::open(&empty).unwrap();
    let fresh = opened.freshness().unwrap();
    assert!(!fresh.scanned);
    assert!(
        !fresh.stale,
        "no supported files, so nothing is added or removed"
    );
    assert_eq!(fresh.indexed_files, 0);
    drop(opened);

    let mut scanned = Index::open(&empty).unwrap();
    scanned.scan().unwrap();
    let fresh = scanned.freshness().unwrap();
    assert!(fresh.scanned);
    assert!(!fresh.stale);
    assert_eq!(fresh.indexed_files, 0);

    // Schema rebuild drops the scan marker along with the tables.
    drop(scanned);
    let db = rusqlite::Connection::open(empty.join(".tracemark/index.db")).unwrap();
    db.execute_batch("PRAGMA user_version = 4;").unwrap();
    drop(db);
    let rebuilt = Index::open(&empty).unwrap();
    assert!(!rebuilt.freshness().unwrap().scanned);
}

#[test]
fn a_locked_database_is_not_replaced() {
    let root = project("locked", &[("a.ts", b"function a() {}\n" as &[u8])]);
    Index::open(&root).unwrap().scan().unwrap();
    let db_path = root.join(".tracemark/index.db");
    let holder = rusqlite::Connection::open(&db_path).unwrap();
    holder.busy_timeout(Duration::from_secs(0)).unwrap();
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let before: i64 = holder
        .query_row("SELECT COUNT(*) FROM symbols", [], |row| row.get(0))
        .unwrap();
    assert!(before >= 1);

    let message = match Index::open(&root) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a locked index must not open as a new database"),
    };
    assert!(
        message.contains("locked") || message.contains("busy"),
        "{message}"
    );
    let after: i64 = holder
        .query_row("SELECT COUNT(*) FROM symbols", [], |row| row.get(0))
        .unwrap();
    assert_eq!(before, after);
    assert!(root.join("a.ts").is_file());
    holder.execute_batch("COMMIT").unwrap();
    drop(holder);

    let index = Index::open(&root).unwrap();
    assert_eq!(index.find("a").unwrap().len(), 1);
    assert!(index.freshness().unwrap().scanned);
}

#[test]
fn recovery_in_progress_does_not_replace_the_database() {
    let root = project("recovering", &[("a.ts", b"function a() {}\n" as &[u8])]);
    Index::open(&root).unwrap().scan().unwrap();
    let db_path = root.join(".tracemark/index.db");
    fs::write(&db_path, b"this is not sqlite").unwrap();
    let lock_path = root.join(".tracemark/index.db.recovering");
    let mut lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&lock_path)
        .unwrap();
    use std::io::Write;
    lock.write_all(b"held-by-test").unwrap();
    // Older than the previous 30 second takeover. The process still holds it.
    lock.set_modified(std::time::SystemTime::now() - Duration::from_secs(120))
        .unwrap();
    lock.try_lock().unwrap();

    let message = match Index::open(&root) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a held recovery lock must stop the open"),
    };
    assert!(message.contains("already in progress"), "{message}");
    assert_eq!(fs::read(&db_path).unwrap(), b"this is not sqlite");
    // Windows locks are mandatory, so a second handle cannot read the lock
    // file while this one holds it. Read through the owning handle instead.
    use std::io::{Read, Seek, SeekFrom};
    lock.seek(SeekFrom::Start(0)).unwrap();
    let mut held = Vec::new();
    lock.read_to_end(&mut held).unwrap();
    assert_eq!(held, b"held-by-test");
    assert_eq!(
        fs::symlink_metadata(&lock_path).unwrap().len(),
        u64::try_from(held.len()).unwrap()
    );
    assert_eq!(fs::read(root.join("a.ts")).unwrap(), b"function a() {}\n");

    drop(lock);
    let mut index = Index::open(&root).unwrap();
    assert!(!index.freshness().unwrap().scanned);
    index.scan().unwrap();
    assert_eq!(index.find("a").unwrap().len(), 1);
}

#[test]
fn an_abandoned_recovery_lock_does_not_block_recovery() {
    let root = project(
        "recover-abandoned",
        &[("a.ts", b"function a() {}\n" as &[u8])],
    );
    Index::open(&root).unwrap().scan().unwrap();
    let db_path = root.join(".tracemark/index.db");
    fs::write(&db_path, b"this is not sqlite").unwrap();
    let lock_path = root.join(".tracemark/index.db.recovering");
    // A crash leaves the file behind. Nothing holds the operating-system lock,
    // so recovery continues without waiting for the file to age.
    fs::write(&lock_path, b"abandoned").unwrap();

    let mut index = Index::open(&root).unwrap();
    assert!(!index.freshness().unwrap().scanned);
    index.scan().unwrap();
    assert_eq!(index.find("a").unwrap().len(), 1);
    assert!(!lock_path.exists());
}

#[test]
fn two_processes_recovering_a_corrupt_file_leave_a_usable_database() {
    // Qualification: these are two threads in this test process, not two
    // operating-system processes. The lock is still the operating system's
    // lock on each open file. A later check can repeat this with two processes.
    let root = project(
        "recover-race",
        &[("a.ts", b"function kept() {}\n" as &[u8])],
    );
    Index::open(&root).unwrap().scan().unwrap();
    let source = fs::read(root.join("a.ts")).unwrap();
    // Repeated so a timing hole has more than one chance to show up.
    for _ in 0..8 {
        fs::write(root.join(".tracemark/index.db"), b"this is not sqlite").unwrap();

        let first = thread::spawn({
            let root = root.clone();
            move || Index::open(&root).map(|_| ())
        });
        let second = thread::spawn({
            let root = root.clone();
            move || Index::open(&root).map(|_| ())
        });
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        // Both opens can fail. Windows can refuse the delete while the other
        // process still has the file open. Linux can report a disk I/O error
        // for the same race. The damaged file must stay recoverable: the
        // message must not say it was replaced and then left unusable, and
        // the open below must rebuild it.
        for result in [&first, &second] {
            if let Err(error) = result {
                let message = error.to_string();
                assert!(
                    !message.contains("was replaced but"),
                    "recovery removed the database and could not reopen it: {message}"
                );
            }
        }

        let mut index = Index::open(&root).unwrap();
        index.scan().unwrap();
        assert_eq!(index.find("kept").unwrap().len(), 1);
        assert_eq!(fs::read(root.join("a.ts")).unwrap(), source);
        assert!(!root.join(".tracemark/index.db.recovering").exists());
    }
}

#[cfg(unix)]
#[test]
fn index_symlinks_are_not_followed_or_deleted() {
    let root = project("symlink-index", &[("a.ts", b"function a() {}\n" as &[u8])]);
    let outside = project("symlink-outside", &[]);
    let secret = outside.join("secret.ts");
    fs::write(&secret, b"function secret() {}\n").unwrap();

    fs::create_dir_all(root.join(".tracemark")).unwrap();
    std::os::unix::fs::symlink(&secret, root.join(".tracemark/index.db")).unwrap();
    let message = match Index::open(&root) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a symlinked index must not be opened"),
    };
    assert!(message.contains("symbolic link"), "{message}");
    assert_eq!(fs::read(&secret).unwrap(), b"function secret() {}\n");
    assert!(root
        .join(".tracemark/index.db")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());

    let linked_root = project("symlink-dir", &[("a.ts", b"function a() {}\n" as &[u8])]);
    std::os::unix::fs::symlink(&outside, linked_root.join(".tracemark")).unwrap();
    let message = match Index::open(&linked_root) {
        Err(error) => error.to_string(),
        Ok(_) => panic!("a symlinked index directory must not be opened"),
    };
    assert!(message.contains("symbolic link"), "{message}");
    assert!(!outside.join("index.db").exists());
    assert_eq!(fs::read(&secret).unwrap(), b"function secret() {}\n");
}

#[test]
fn index_gitignore_is_a_regular_file() {
    let root = project(
        "gitignore-created",
        &[("a.ts", b"function a() {}\n" as &[u8])],
    );
    Index::open(&root).unwrap();
    let ignore = root.join(".tracemark/.gitignore");
    let meta = fs::symlink_metadata(&ignore).unwrap();
    assert!(meta.is_file());
    assert!(!meta.file_type().is_symlink());
    assert_eq!(fs::read(&ignore).unwrap(), b"*\n!policy.toml\n");
}

#[test]
fn an_old_star_gitignore_is_narrowed_and_a_custom_one_is_kept() {
    let narrowed = project(
        "gitignore-narrowed",
        &[("a.ts", b"function a() {}\n" as &[u8])],
    );
    let ignore = narrowed.join(".tracemark/.gitignore");
    fs::create_dir_all(ignore.parent().unwrap()).unwrap();
    fs::write(&ignore, b"*\n").unwrap();
    Index::open(&narrowed).unwrap();
    assert_eq!(fs::read(&ignore).unwrap(), b"*\n!policy.toml\n");

    let custom = project(
        "gitignore-custom",
        &[("a.ts", b"function a() {}\n" as &[u8])],
    );
    let custom_ignore = custom.join(".tracemark/.gitignore");
    fs::create_dir_all(custom_ignore.parent().unwrap()).unwrap();
    fs::write(&custom_ignore, b"keep-me\n").unwrap();
    Index::open(&custom).unwrap();
    assert_eq!(fs::read(&custom_ignore).unwrap(), b"keep-me\n");
}

#[cfg(unix)]
#[test]
fn dangling_index_gitignore_is_not_created_outside_the_project() {
    let root = project(
        "gitignore-dangling",
        &[("a.ts", b"function a() {}\n" as &[u8])],
    );
    let outside = project("gitignore-dangling-out", &[]);
    let target = outside.join("escaped.txt");
    fs::create_dir_all(root.join(".tracemark")).unwrap();
    std::os::unix::fs::symlink(&target, root.join(".tracemark/.gitignore")).unwrap();

    let message = open_refusal(&root);
    assert!(message.contains("symbolic link"), "{message}");
    assert!(!target.exists());
    assert!(root
        .join(".tracemark/.gitignore")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());

    fs::write(&target, b"secret").unwrap();
    let message = open_refusal(&root);
    assert!(message.contains("symbolic link"), "{message}");
    assert_eq!(fs::read(&target).unwrap(), b"secret");
}

#[cfg(unix)]
#[test]
fn index_sidecar_symlinks_are_not_followed() {
    let root = project("sidecar-link", &[("a.ts", b"function a() {}\n" as &[u8])]);
    let outside = project("sidecar-outside", &[]);
    let secret = outside.join("secret.txt");
    fs::write(&secret, b"keep").unwrap();
    Index::open(&root).unwrap().scan().unwrap();
    let db = fs::read(root.join(".tracemark/index.db")).unwrap();

    for name in ["index.db-journal", "index.db-wal", "index.db-shm"] {
        let link = root.join(".tracemark").join(name);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let message = open_refusal(&root);
        assert!(message.contains("symbolic link"), "{name}: {message}");
        assert_eq!(fs::read(&secret).unwrap(), b"keep");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read(root.join(".tracemark/index.db")).unwrap(), db);
        fs::remove_file(&link).unwrap();
    }

    fs::write(root.join(".tracemark/index.db"), b"this is not sqlite").unwrap();
    let link = root.join(".tracemark/index.db.recovering");
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    let message = open_refusal(&root);
    assert!(message.contains("symbolic link"), "{message}");
    assert_eq!(fs::read(&secret).unwrap(), b"keep");
    assert_eq!(
        fs::read(root.join(".tracemark/index.db")).unwrap(),
        b"this is not sqlite"
    );
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
}

#[cfg(unix)]
#[test]
fn an_unreadable_database_is_not_deleted() {
    let root = project("unreadable-db", &[("a.ts", b"function a() {}\n" as &[u8])]);
    Index::open(&root).unwrap().scan().unwrap();
    let db = root.join(".tracemark/index.db");
    let bytes = fs::read(&db).unwrap();
    let mut blocked = fs::metadata(&db).unwrap().permissions();
    blocked.set_mode(0o000);
    fs::set_permissions(&db, blocked).unwrap();
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Ok(meta) = fs::metadata(&self.0) {
                let mut perms = meta.permissions();
                perms.set_mode(0o600);
                let _ = fs::set_permissions(&self.0, perms);
            }
        }
    }
    let _restore = Restore(db.clone());

    assert!(
        fs::File::open(&db).is_err(),
        "chmod 000 did not block this user, so this test cannot show the defect"
    );
    let message = open_refusal(&root);
    let mut perms = fs::metadata(&db).unwrap().permissions();
    perms.set_mode(0o600);
    fs::set_permissions(&db, perms).unwrap();
    assert_eq!(fs::read(&db).unwrap(), bytes, "{message}");
}

#[cfg(unix)]
#[test]
fn an_unreadable_directory_stays_incomplete_after_a_scan() {
    let root = project("unreadable-dir", &[("a.ts", b"function a() {}\n" as &[u8])]);
    let hidden = root.join("hidden");
    fs::create_dir(&hidden).unwrap();
    fs::write(hidden.join("b.ts"), "function b() {}\n").unwrap();
    let mut blocked = fs::metadata(&hidden).unwrap().permissions();
    blocked.set_mode(0o000);
    fs::set_permissions(&hidden, blocked).unwrap();
    struct Restore(PathBuf);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Ok(meta) = fs::metadata(&self.0) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = fs::set_permissions(&self.0, perms);
            }
        }
    }
    let _restore = Restore(hidden.clone());

    let mut index = Index::open(&root).unwrap();
    let summary = index.scan().unwrap();
    assert!(
        summary.skipped.iter().any(|path| path.contains("hidden")),
        "{:?}",
        summary.skipped
    );
    let fresh = index.freshness().unwrap();
    assert!(fresh.scanned);
    assert!(!fresh.stale);
    assert!(
        fresh.unreadable.iter().any(|path| path.contains("hidden")),
        "{:?}",
        fresh.unreadable
    );
    assert!(index.find("b").unwrap().is_empty());
    assert_eq!(index.find("a").unwrap().len(), 1);
}

#[test]
fn a_query_does_not_see_a_write_that_happens_after_the_freshness_check() {
    let root = project("race-query", &[("a.ts", b"function alpha() {}\n" as &[u8])]);
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    assert!(!index.freshness().unwrap().stale);
    fs::write(root.join("a.ts"), "function beta() {}\n").unwrap();
    // The check already passed. The query still describes the last scan.
    assert_eq!(index.find("alpha").unwrap().len(), 1);
    assert!(index.find("beta").unwrap().is_empty());
    assert!(index.freshness().unwrap().stale);
}

#[test]
fn ignore_file_edits_make_the_next_freshness_check_stale() {
    let root = project(
        "ignore-fresh",
        &[
            ("a.ts", b"function a() {}\n" as &[u8]),
            (".gitignore", b"\n" as &[u8]),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();
    assert!(!index.freshness().unwrap().stale);
    fs::write(root.join(".gitignore"), "a.ts\n").unwrap();
    let fresh = index.freshness().unwrap();
    assert!(fresh.stale);
    assert_eq!(fresh.removed, ["a.ts"]);
}

#[test]
fn rust_self_matches_only_a_method_owner() {
    let root = project(
        "rust-self",
        &[
            (
                "module.rs",
                b"mod Cart {\n    fn go() { Self::size(); }\n}\n" as &[u8],
            ),
            (
                "type_a.rs",
                b"struct Cart;\nimpl Cart {\n    fn size(&self) -> u32 { Self::size() }\n}\n",
            ),
            (
                "type_b.rs",
                b"struct Cart;\nimpl Cart {\n    fn size(&self) -> u32 { Self::size() }\n}\n",
            ),
            (
                "trait_impl.rs",
                b"trait Price { fn price(&self) -> u32; }\n\
                  struct Item;\n\
                  impl Price for Item {\n    fn price(&self) -> u32 { Self::extra() }\n}\n\
                  impl Item {\n    fn extra(&self) -> u32 { 1 }\n}\n",
            ),
            (
                "generic.rs",
                b"struct Bag<T>(T);\n\
                  impl<T> Bag<T> {\n    fn size(&self) -> u32 { Self::extra() }\n    fn extra(&self) -> u32 { 1 }\n}\n\
                  fn use_bag() { let _ = Bag::<u8>::extra(); }\n",
            ),
            (
                "alias.rs",
                b"struct Cart;\nimpl Cart { fn make() {} }\ntype Bag = Cart;\n\
                  mod shop { pub struct Cart; impl Cart { pub fn new() {} } }\n\
                  use shop::Cart as Basket;\n\
                  fn aliased() { Basket::new(); shop::Cart::new(); Bag::make(); }\n",
            ),
            (
                "nested.rs",
                b"struct Cart;\nimpl Cart {\n    fn size(&self) -> u32 {\n        fn helper() { Self::size(); }\n        helper()\n    }\n}\n",
            ),
            (
                "broken.rs",
                b"struct Cart;\nimpl Cart { fn new() {} }\nfn new() {}\n\
                  fn ok() { Cart::new(); Vec::new(); }\nfn broken( {\n",
            ),
        ],
    );
    let mut index = Index::open(&root).unwrap();
    index.scan().unwrap();

    let go = index
        .graph(Some("go"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(go.len(), 1, "{go:?}");
    assert_eq!(go[0].status, "Unresolved");
    assert!(
        go[0].note.contains("not inside a method"),
        "{:?}",
        go[0].note
    );
    assert!(go[0].to_id.is_none());

    for file in ["type_a.rs", "type_b.rs"] {
        let edge = index
            .graph(None, Direction::Dependencies, 1)
            .unwrap()
            .edges
            .into_iter()
            .find(|edge| edge.path == file && edge.qualifier.as_deref() == Some("Self"))
            .unwrap_or_else(|| panic!("no Self call in {file}"));
        assert_eq!(edge.status, "Inferred", "{file} {edge:?}");
        assert_eq!(edge.to, "Cart.size");
        assert!(edge.note.contains("same file"), "{file} {edge:?}");
    }

    let price = index
        .graph(Some("price"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(price[0].to, "Item.extra", "{price:?}");
    assert_eq!(price[0].status, "Inferred");

    let size = index
        .graph(Some("Bag.size"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(size[0].to, "Bag.extra");
    assert_eq!(size[0].status, "Inferred");
    let turbofish = index
        .graph(Some("use_bag"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(turbofish[0].to, "Bag.extra");
    assert_eq!(turbofish[0].qualifier.as_deref(), Some("Bag::<u8>"));

    let aliased = index
        .graph(Some("aliased"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    let with_qualifier = |qualifier: &str| {
        aliased
            .iter()
            .find(|edge| edge.qualifier.as_deref() == Some(qualifier))
            .unwrap_or_else(|| panic!("no call `{qualifier}`: {aliased:?}"))
    };
    let basket = with_qualifier("Basket");
    assert_eq!(basket.status, "Unresolved");
    assert!(basket.to_id.is_none());
    let bag = with_qualifier("Bag");
    assert_eq!(bag.status, "Unresolved");
    assert!(
        bag.note.contains("does not name the owner"),
        "{:?}",
        bag.note
    );
    let shop = with_qualifier("shop::Cart");
    assert_eq!(shop.status, "Inferred");
    assert_eq!(shop.to, "shop.Cart.new");

    let helper = index
        .graph(Some("helper"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(helper[0].status, "Unresolved");
    assert!(helper[0].note.contains("not inside a method"));

    let broken = index
        .graph(Some("ok"), Direction::Dependencies, 1)
        .unwrap()
        .edges;
    assert_eq!(broken[0].to, "Cart.new");
    assert_eq!(broken[0].status, "Inferred");
    assert_eq!(broken[1].status, "Unresolved");
    assert_eq!(broken[1].qualifier.as_deref(), Some("Vec"));
    let broken_file = index
        .report()
        .unwrap()
        .files
        .into_iter()
        .find(|file| file.path == "broken.rs")
        .unwrap();
    assert_eq!(broken_file.parse_status, "ParsedWithErrors");
}
