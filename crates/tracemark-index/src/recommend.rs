//! Recommend existing JavaScript and TypeScript tests for a change.
//!
//! The result says which tests the evidence connects to the change, and why.
//! It does not run those tests. `tests_executed` is always 0. A recommendation
//! is not coverage, a pass, or proof the change is correct.
//!
//! Recommendation strength (`linked`, `inferred`, `heuristic`) is not the
//! domain evidence class. A filename match stays `Inferred` evidence and
//! `heuristic` strength. A relative import resolved by path convention is
//! `StaticAnalysis`. A call matched only by name is `Inferred` and is not
//! promoted to a verified call.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;
use tracemark_domain::{
    Evidence, FileAnalysis, ImportKind, ParseStatus, SourceRange, Symbol, SymbolKind,
};
use tracemark_parser::adapter_for;

use crate::architecture::{read_baseline_text, read_index_blob_text, read_worktree_text, ReadText};
use crate::changes::{list_index_entries, list_tree, resolve_commit};
use crate::guard;
use crate::relative_script_candidates;
use crate::{Index, Result};

/// How the recommendation was selected. This is not a probability and it is
/// not a domain evidence class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TestStrength {
    /// A supported relationship was read directly: the test file imports the
    /// changed module, or the test file itself is in the change.
    Linked,
    /// A supported indirect relationship, or a name match that was not
    /// promoted above the import that contains it.
    Inferred,
    /// A documented filename convention. Not an import and not a compiler result.
    Heuristic,
}

impl TestStrength {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linked => "linked",
            Self::Inferred => "inferred",
            Self::Heuristic => "heuristic",
        }
    }
}

/// A `it("...")` or `test("...")` title read from a string literal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestCase {
    pub name: String,
    pub line: u32,
    pub column: u32,
    /// `both`, `index`, `working-tree`, or `baseline`.
    pub source: String,
}

/// One test file the filename conventions recognised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredTest {
    pub path: String,
    pub cases: Vec<TestCase>,
    pub suites: Vec<TestCase>,
}

/// Why one test was selected. A test can have more than one reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestReason {
    pub class: TestStrength,
    pub evidence: Evidence,
    pub relationship: String,
    /// `current` for an import whose target is in this copy.
    /// `historical` for a specifier that names a deleted path or the old path of a rename.
    /// `not-applicable` for a filename, a changed test file, or a name match.
    pub resolution: String,
    pub message: String,
    pub uncertainty: String,
    pub changed_path: String,
    pub changed_symbols: Vec<String>,
    pub symbol_note: String,
    /// Test file, then each resolved file, ending at the changed file.
    pub chain: Vec<String>,
    /// File that holds this reason. An import uses the importer.
    pub path: String,
    pub line: u32,
    pub column: u32,
    /// `both` when the index and the working tree show the same reason.
    /// `index` is the staged blob. `working-tree` is the file on disk.
    pub source: String,
    pub staged: bool,
}

/// One existing test file to consider. `test_name` is null: a case title is
/// not proof that case reaches the change, so the recommendation names the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestRecommendation {
    pub path: String,
    /// `present` when the index or the working tree still has text.
    /// `deleted` when the change removed the file and no current copy has text.
    /// `unavailable` when the current copies are gaps and the file was not deleted.
    /// A deleted or unavailable row is visible and is not a test that can be run.
    pub availability: String,
    pub test_name: Option<String>,
    pub class: TestStrength,
    pub reasons: Vec<TestReason>,
    pub cases: Vec<TestCase>,
}

/// A similar name or a bare name match that was not recommended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestRejection {
    pub path: String,
    /// `heuristic` or `inferred`. This row is not a recommendation.
    pub class: String,
    pub evidence: Evidence,
    pub changed_path: String,
    pub message: String,
}

/// An import this check could see and could not resolve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnsupportedRelationship {
    pub path: String,
    pub line: u32,
    pub specifier: String,
    pub kind: String,
    pub source: String,
    pub message: String,
}

/// The recommendation report. `tests_executed` is always 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestReport {
    pub base: String,
    pub base_commit: String,
    pub tests_discovered: usize,
    pub cases_discovered: usize,
    /// Rows whose `availability` is `present`. A verification gap is not included.
    pub tests_recommended: usize,
    /// Rows whose `availability` is `deleted` or `unavailable`.
    pub tests_gaps: usize,
    pub tests_executed: u32,
    pub test_results: &'static str,
    pub runtime_coverage: &'static str,
    pub outcome: String,
    pub outcome_note: String,
    pub complete: bool,
    pub truncated: bool,
    /// Resolved relative imports followed from a test file. The test is hop 0.
    pub depth: u32,
    pub files_considered: usize,
    pub recommendations_omitted: usize,
    pub recommendations: Vec<TestRecommendation>,
    pub rejections: Vec<TestRejection>,
    pub discovered: Vec<DiscoveredTest>,
    pub unsupported: Vec<UnsupportedRelationship>,
    pub limitations: Vec<String>,
}

impl TestReport {
    pub fn summary(&self) -> String {
        format!(
            "{} test file(s) discovered, {} recommended, {} verification gap(s), {} executed, results {}, runtime coverage {}. Outcome: {}",
            self.tests_discovered,
            self.tests_recommended,
            self.tests_gaps,
            self.tests_executed,
            self.test_results,
            self.runtime_coverage,
            self.outcome
        )
    }
}

/// shortcut: raise these if a real review needs a longer chain or more files.
const MAX_DEPTH: u32 = 3;
const MAX_LISTED: usize = 400;
const MAX_PARSED: usize = 400;
const MAX_RECOMMENDATIONS: usize = 100;
const MAX_REJECTIONS: usize = 40;
const MAX_UNSUPPORTED: usize = 40;
const MAX_DISCOVERED: usize = 200;

const TESTS_EXECUTED: u32 = 0;
const TEST_RESULTS: &str = "not available";
const RUNTIME_COVERAGE: &str = "not measured";

const DIRECT_UNCERTAINTY: &str = "This is a file-path convention, not the TypeScript compiler. It is not proof the test runs the change, passes, or asserts the right thing.";
const INDIRECT_UNCERTAINTY: &str = "An indirect path-convention chain is not proof the test runs the change. Traversal stops at the documented depth.";
const HEURISTIC_UNCERTAINTY: &str =
    "A matching file name is not an import and not proof this test runs the changed file.";
const CHANGED_TEST_UNCERTAINTY: &str =
    "A changed test file is not proof the test passes or covers any other file.";
const NAME_UNCERTAINTY: &str =
    "A shared name is not a verified call. The receiver was not checked, and the test was not run.";
const HISTORICAL_UNCERTAINTY: &str = "The specifier names a path that is not a file in this copy. This is not a current import and it is not proof the test runs the change.";

impl Index {
    /// Recommend existing JavaScript and TypeScript tests for the change
    /// since `base`. Does not scan, run tests, or install dependencies.
    pub fn tests(&self, base: &str) -> Result<TestReport> {
        evaluate(&self.root, base)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Copy {
    pub text: Option<String>,
    pub gap: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub(crate) struct InputFile {
    pub path: String,
    pub baseline: Copy,
    pub index: Copy,
    pub work: Copy,
}

#[derive(Clone, Debug)]
pub(crate) struct InputChange {
    pub status: &'static str,
    pub path: String,
    pub old_path: Option<String>,
    pub staged: bool,
    pub utf8: bool,
    pub old_utf8: bool,
    pub concealed: Option<&'static str>,
}

pub(crate) struct EvaluateInput {
    pub base: String,
    pub commit: String,
    pub files: Vec<InputFile>,
    pub changes: Vec<InputChange>,
    pub notes: Vec<String>,
    pub force_incomplete: bool,
}

#[derive(Clone)]
struct Draft {
    test_path: String,
    class: TestStrength,
    evidence: Evidence,
    relationship: &'static str,
    resolution: &'static str,
    message: String,
    uncertainty: String,
    changed_path: String,
    changed_symbols: Vec<String>,
    symbol_note: String,
    chain: Vec<String>,
    path: String,
    line: u32,
    column: u32,
    source: String,
    staged: bool,
}

#[derive(Clone)]
struct TargetInfo {
    symbols: Vec<String>,
    note: String,
}

fn evaluate(root: &std::path::Path, base: &str) -> Result<TestReport> {
    let commit = resolve_commit(root, base)?;
    let (edits, mut notes) = guard::edits(root, &commit)?;
    let tree = list_tree(root, &commit)?;
    let (index, conflicts) = list_index_entries(root)?;
    let mut force_incomplete = false;
    let mut saw_non_utf8 = false;
    let mut tree_link = BTreeSet::new();
    let mut tree_has = BTreeSet::new();
    for entry in &tree {
        if !entry.path.utf8 {
            saw_non_utf8 = true;
            continue;
        }
        if is_script(&entry.path.text) {
            tree_has.insert(entry.path.text.clone());
            if entry.symlink {
                tree_link.insert(entry.path.text.clone());
            }
        }
    }
    let mut index_link = BTreeSet::new();
    let mut index_has = BTreeSet::new();
    for entry in &index {
        if !entry.path.utf8 {
            saw_non_utf8 = true;
            continue;
        }
        if is_script(&entry.path.text) {
            index_has.insert(entry.path.text.clone());
            if entry.symlink {
                index_link.insert(entry.path.text.clone());
            }
        }
    }
    let mut conflicted = BTreeSet::new();
    for path in &conflicts {
        if !path.utf8 {
            saw_non_utf8 = true;
            continue;
        }
        conflicted.insert(path.text.clone());
    }
    if !conflicted.is_empty() {
        force_incomplete = true;
        notes.push(
            "The index has a conflict stage. Those paths were not read as clean files. This check is not complete and it is not a pass.".into(),
        );
    }
    let mut changed_paths = BTreeSet::new();
    let mut changes = Vec::new();
    for edit in &edits {
        if !edit.utf8 || !edit.old_utf8 {
            saw_non_utf8 = true;
            force_incomplete = true;
            continue;
        }
        if let Some(reason) = edit.concealed {
            force_incomplete = true;
            if notes.len() < 12 {
                notes.push(format!(
                    "{} is {reason} in git, so this check did not read it as a normal change. This is not a pass.",
                    edit.path
                ));
            }
        }
        if is_script(&edit.path) {
            changed_paths.insert(edit.path.clone());
        }
        if edit.old_path.as_deref().is_some_and(is_script) {
            changed_paths.insert(edit.old_path.clone().unwrap());
        }
        changes.push(InputChange {
            status: edit.status,
            path: edit.path.clone(),
            old_path: edit.old_path.clone(),
            staged: edit.staged,
            utf8: edit.utf8,
            old_utf8: edit.old_utf8,
            concealed: edit.concealed,
        });
    }
    if saw_non_utf8 {
        force_incomplete = true;
        notes.push(
            "A path that is not valid UTF-8 was skipped and was not used as a test or a changed file. This check is not complete and it is not a pass.".into(),
        );
    }
    let mut priority = BTreeSet::new();
    let mut rest = BTreeSet::new();
    let mut index_paths = index_has.clone();
    let mut all = tree_has.clone();
    all.append(&mut index_paths);
    for path in &changed_paths {
        all.insert(path.clone());
    }
    for path in &all {
        if is_test_file(path) || changed_paths.contains(path) {
            priority.insert(path.clone());
        } else {
            rest.insert(path.clone());
        }
    }
    let mut chosen: Vec<String> = priority.into_iter().chain(rest).collect();
    if chosen.len() > MAX_LISTED {
        force_incomplete = true;
        notes.push(format!(
            "File reading stopped after {MAX_LISTED} JavaScript and TypeScript files. Further files were not used. This check is not complete."
        ));
        chosen.truncate(MAX_LISTED);
    }
    let mut files = Vec::new();
    for path in &chosen {
        let baseline = if tree_link.contains(path) {
            Copy {
                text: None,
                gap: Some("the file is a symlink and was not followed"),
            }
        } else {
            from_read(read_baseline_text(root, &commit, path)?)
        };
        let index_copy = if conflicted.contains(path) {
            Copy {
                text: None,
                gap: Some("the index has a conflict stage and was not read"),
            }
        } else if index_link.contains(path) {
            Copy {
                text: None,
                gap: Some("the file is a symlink and was not followed"),
            }
        } else if !index_has.contains(path) {
            Copy {
                text: None,
                gap: None,
            }
        } else {
            from_read(read_index_blob_text(root, path)?)
        };
        let work = from_read(read_worktree_text(root, path)?);
        files.push(InputFile {
            path: path.clone(),
            baseline,
            index: index_copy,
            work,
        });
    }
    Ok(evaluate_sources(&EvaluateInput {
        base: base.to_string(),
        commit,
        files,
        changes,
        notes,
        force_incomplete,
    }))
}

fn from_read(read: ReadText) -> Copy {
    match read {
        ReadText::Missing => Copy {
            text: None,
            gap: None,
        },
        ReadText::Gap(note) => Copy {
            text: None,
            gap: Some(note),
        },
        ReadText::Text(text) => Copy {
            text: Some(text),
            gap: None,
        },
    }
}

pub(crate) fn evaluate_sources(input: &EvaluateInput) -> TestReport {
    let files: BTreeMap<&str, &InputFile> =
        input.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut complete = !input.force_incomplete;
    let mut truncated = false;
    let mut depth_limited = false;
    let mut cycle = false;
    let mut parse_errors = BTreeSet::new();
    let mut unsupported = Vec::new();
    let mut unsupported_keys = BTreeSet::new();
    let mut parsed = 0usize;
    let mut cache: BTreeMap<(u8, String), Option<FileAnalysis>> = BTreeMap::new();

    let mut retired = BTreeSet::new();
    let mut targets = Vec::new();
    for change in &input.changes {
        if change.concealed.is_some() || !change.utf8 || !change.old_utf8 {
            complete = false;
            continue;
        }
        if !is_script(&change.path) && change.old_path.as_deref().is_none_or(|p| !is_script(p)) {
            continue;
        }
        if change.status == "deleted" {
            retired.insert(change.path.as_str());
        }
        if change.status == "renamed" {
            if let Some(old) = change.old_path.as_deref() {
                retired.insert(old);
            }
        }
        targets.push(change);
    }

    let mut names = BTreeSet::new();
    for path in files.keys().copied() {
        names.insert(path);
    }
    for change in &input.changes {
        if change.utf8 {
            names.insert(change.path.as_str());
        }
        if change.old_utf8 {
            if let Some(old) = change.old_path.as_deref() {
                names.insert(old);
            }
        }
    }
    let mut discovered_paths = Vec::new();
    for path in &names {
        if discover(path, &files, &input.changes) {
            discovered_paths.push(*path);
        }
    }
    discovered_paths.sort_unstable();

    for path in &discovered_paths {
        if let Some(file) = files.get(path) {
            for (copy, label) in [(&file.index, "index"), (&file.work, "working tree")] {
                if let Some(note) = copy.gap {
                    complete = false;
                    push_note_unsupported(
                        &mut unsupported,
                        &mut unsupported_keys,
                        path,
                        label,
                        note,
                    );
                }
            }
        }
    }

    let mut side_drafts: Vec<(u8, Draft)> = Vec::new();
    for (side, side_name) in [(0u8, "index"), (1u8, "working-tree")] {
        for test_path in &discovered_paths {
            let Some(file) = files.get(test_path) else {
                continue;
            };
            if side_copy(file, side).text.is_none() {
                continue;
            }
            let mut queue = VecDeque::new();
            let mut seen = BTreeSet::new();
            seen.insert((*test_path).to_string());
            queue.push_back((
                (*test_path).to_string(),
                0u32,
                vec![(*test_path).to_string()],
            ));
            while let Some((path, depth, chain)) = queue.pop_front() {
                if depth == MAX_DEPTH {
                    if has_import(
                        &path,
                        side,
                        &files,
                        &mut cache,
                        &mut parsed,
                        &mut parse_errors,
                    ) {
                        depth_limited = true;
                        complete = false;
                    }
                    continue;
                }
                let Some(analysis) = parse_path(
                    &path,
                    side,
                    &files,
                    &mut cache,
                    &mut parsed,
                    &mut parse_errors,
                ) else {
                    if parsed >= MAX_PARSED {
                        truncated = true;
                        complete = false;
                    }
                    continue;
                };
                if analysis.parse_status != ParseStatus::Parsed {
                    parse_errors.insert(path.clone());
                    complete = false;
                }
                for import in &analysis.imports {
                    let line = import.range.start_line;
                    let column = import.range.start_column;
                    if !supported_import(import.kind, &import.source) {
                        complete = false;
                        push_unsupported(
                            &mut unsupported,
                            &mut unsupported_keys,
                            &path,
                            line,
                            &import.source,
                            import.kind,
                            side_name,
                            unsupported_message(import.kind, &import.source),
                        );
                        continue;
                    }
                    let Some(candidates) = relative_script_candidates(&path, &import.source) else {
                        complete = false;
                        push_unsupported(
                            &mut unsupported,
                            &mut unsupported_keys,
                            &path,
                            line,
                            &import.source,
                            import.kind,
                            side_name,
                            "The relative path leaves the project or is not usable. It was not resolved.",
                        );
                        continue;
                    };
                    match locate(&candidates, side, &files, &retired) {
                        Hit::File(target) => {
                            let hop = depth + 1;
                            let mut next = chain.clone();
                            next.push(target.clone());
                            if let Some(change) = find_change(&target, &targets) {
                                side_drafts.push((
                                    side,
                                    import_draft(
                                        test_path,
                                        &path,
                                        line,
                                        column,
                                        hop,
                                        &next,
                                        change,
                                        &target,
                                        import.kind,
                                        &import.source,
                                        side_name,
                                        false,
                                    ),
                                ));
                            }
                            if chain.iter().any(|item| item == &target) {
                                cycle = true;
                                continue;
                            }
                            if seen.insert(target.clone()) {
                                queue.push_back((target, hop, next));
                            }
                        }
                        Hit::Historical(target) => {
                            let hop = depth + 1;
                            let mut next = chain.clone();
                            next.push(target.clone());
                            if let Some(change) = find_change(&target, &targets) {
                                side_drafts.push((
                                    side,
                                    import_draft(
                                        test_path,
                                        &path,
                                        line,
                                        column,
                                        hop,
                                        &next,
                                        change,
                                        &target,
                                        import.kind,
                                        &import.source,
                                        side_name,
                                        true,
                                    ),
                                ));
                            } else {
                                complete = false;
                                push_unsupported(
                                    &mut unsupported,
                                    &mut unsupported_keys,
                                    &path,
                                    line,
                                    &import.source,
                                    import.kind,
                                    side_name,
                                    "The relative path names a file this copy does not have. It was not resolved to a changed file.",
                                );
                            }
                        }
                        Hit::Gap(_target, note) => {
                            complete = false;
                            push_unsupported(
                                &mut unsupported,
                                &mut unsupported_keys,
                                &path,
                                line,
                                &import.source,
                                import.kind,
                                side_name,
                                note,
                            );
                        }
                        Hit::Missing => {
                            complete = false;
                            push_unsupported(
                                &mut unsupported,
                                &mut unsupported_keys,
                                &path,
                                line,
                                &import.source,
                                import.kind,
                                side_name,
                                "The relative import did not match a file this check could read. It is not a recommendation and it is not a pass.",
                            );
                        }
                    }
                }
            }
        }
    }

    let mut connected_side: BTreeSet<(u8, String, String)> = BTreeSet::new();
    let mut connected_any: BTreeSet<(String, String)> = BTreeSet::new();
    for (side, draft) in &side_drafts {
        if matches!(
            draft.relationship,
            "direct-import" | "indirect-import" | "historical-import"
        ) {
            connected_side.insert((*side, draft.test_path.clone(), draft.changed_path.clone()));
            connected_any.insert((draft.test_path.clone(), draft.changed_path.clone()));
        }
    }
    let mut drafts = merge_sides(side_drafts);

    let mut symbol_cache: BTreeMap<String, TargetInfo> = BTreeMap::new();
    for change in &targets {
        if symbol_cache.contains_key(&change.path) {
            continue;
        }
        let info = symbol_info(change, &files, &mut cache, &mut parsed, &mut parse_errors);
        symbol_cache.insert(change.path.clone(), info);
    }
    for draft in &mut drafts {
        if let Some(info) = symbol_cache.get(&draft.changed_path) {
            draft.changed_symbols = info.symbols.clone();
            draft.symbol_note = info.note.clone();
        }
    }

    for change in &targets {
        let rec_path = if is_test_file(&change.path) {
            Some(change.path.as_str())
        } else if change.old_path.as_deref().is_some_and(is_test_file) {
            change.old_path.as_deref()
        } else {
            None
        };
        let Some(rec_path) = rec_path else {
            continue;
        };
        let file = files.get(rec_path);
        let sources = file
            .map(|f| changed_sources(f))
            .unwrap_or_else(|| vec!["both"]);
        let info = symbol_cache
            .get(&change.path)
            .cloned()
            .unwrap_or(TargetInfo {
                symbols: Vec::new(),
                note: "The changed symbol was not identified.".into(),
            });
        for source in sources {
            let mut message = format!(
                "This test file is {} in the change. Consider it because the file changed, not because a test was executed.",
                change.status
            );
            if change.status == "deleted" {
                message = "This test file was deleted. It cannot be run. This is not proof the change is covered.".into();
            }
            if let Some(old) = &change.old_path {
                message.push_str(&format!(" The earlier path was `{old}`."));
            }
            if source != "both" {
                message.push_str(" The index and the working tree of this file were not the same, so they are listed separately.");
            }
            drafts.push(Draft {
                test_path: rec_path.to_string(),
                class: TestStrength::Linked,
                evidence: Evidence::StaticAnalysis,
                relationship: "changed-test",
                resolution: "not-applicable",
                message,
                uncertainty: CHANGED_TEST_UNCERTAINTY.into(),
                changed_path: change.path.clone(),
                changed_symbols: info.symbols.clone(),
                symbol_note: info.note.clone(),
                chain: vec![rec_path.to_string()],
                path: rec_path.to_string(),
                line: 0,
                column: 0,
                source: source.into(),
                staged: change.staged,
            });
        }
    }

    for test_path in &discovered_paths {
        for change in &targets {
            if change.path == *test_path || change.old_path.as_deref() == Some(*test_path) {
                continue;
            }
            let Some(file) = files.get(test_path) else {
                continue;
            };
            if file.index.text.is_none() && file.work.text.is_none() {
                continue;
            }
            let left = convention_key(test_path);
            let right = convention_key(&change.path);
            if left.is_empty() || right.is_empty() || left != right {
                continue;
            }
            let source = if file.index.text.is_some() && file.work.text.is_some() {
                "both"
            } else if file.index.text.is_some() {
                "index"
            } else {
                "working-tree"
            };
            let info = symbol_cache.get(&change.path);
            drafts.push(Draft {
                test_path: (*test_path).to_string(),
                class: TestStrength::Heuristic,
                evidence: Evidence::Inferred,
                relationship: "filename",
                resolution: "not-applicable",
                message: format!(
                    "The file name matches `{}` by the convention key `{left}`. This is a filename heuristic, not an import and not a compiler-verified relationship.",
                    change.path
                ),
                uncertainty: HEURISTIC_UNCERTAINTY.into(),
                changed_path: change.path.clone(),
                changed_symbols: info.map(|i| i.symbols.clone()).unwrap_or_default(),
                symbol_note: info
                    .map(|i| i.note.clone())
                    .unwrap_or_else(|| "The changed symbol was not identified.".into()),
                chain: vec![(*test_path).to_string(), change.path.clone()],
                path: (*test_path).to_string(),
                line: 0,
                column: 0,
                source: source.into(),
                staged: change.staged,
            });
        }
    }

    let mut name_rows = Vec::new();
    let mut rejections = Vec::new();
    let mut rejection_keys = BTreeSet::new();
    for test_path in &discovered_paths {
        for (side, side_name) in [(0u8, "index"), (1u8, "working-tree")] {
            let Some(analysis) = parse_path(
                test_path,
                side,
                &files,
                &mut cache,
                &mut parsed,
                &mut parse_errors,
            ) else {
                continue;
            };
            let local: BTreeSet<&str> = analysis
                .symbols
                .iter()
                .filter(|s| is_fn(s))
                .map(|s| s.name.as_str())
                .collect();
            for call in &analysis.calls {
                if call.form != tracemark_domain::CallForm::Bare || is_helper(&call.callee) {
                    continue;
                }
                if local.contains(call.callee.as_str()) {
                    continue;
                }
                for change in &targets {
                    let declared = declared_on(
                        change,
                        side,
                        &files,
                        &mut cache,
                        &mut parsed,
                        &mut parse_errors,
                    );
                    let hits: Vec<&(String, String)> = declared
                        .iter()
                        .filter(|(_, simple)| simple == &call.callee)
                        .collect();
                    if hits.is_empty() {
                        continue;
                    }
                    if connected_side.contains(&(
                        side,
                        (*test_path).to_string(),
                        change.path.clone(),
                    )) {
                        let names: Vec<&str> = hits
                            .iter()
                            .map(|(qualified, _)| qualified.as_str())
                            .collect();
                        let mut message = format!(
                            "This test file calls `{}`, and `{}` declares {}. This is a name match, not a verified call.",
                            call.callee,
                            change.path,
                            names.join(", ")
                        );
                        if hits.len() > 1 {
                            message.push_str(" The name is not unique in that file.");
                        }
                        let info = symbol_cache.get(&change.path);
                        name_rows.push((
                            side,
                            Draft {
                                test_path: (*test_path).to_string(),
                                class: TestStrength::Inferred,
                                evidence: Evidence::Inferred,
                                relationship: "name-call",
                                resolution: "not-applicable",
                                message,
                                uncertainty: NAME_UNCERTAINTY.into(),
                                changed_path: change.path.clone(),
                                changed_symbols: info
                                    .map(|i| i.symbols.clone())
                                    .unwrap_or_default(),
                                symbol_note: info.map(|i| i.note.clone()).unwrap_or_else(|| {
                                    "The changed symbol was not identified.".into()
                                }),
                                chain: vec![(*test_path).to_string(), change.path.clone()],
                                path: (*test_path).to_string(),
                                line: call.range.start_line,
                                column: call.range.start_column,
                                source: side_name.into(),
                                staged: change.staged,
                            },
                        ));
                    } else if rejection_keys.insert((
                        (*test_path).to_string(),
                        change.path.clone(),
                        format!("name:{}", call.callee),
                    )) {
                        let other_copy = connected_any
                            .contains(&((*test_path).to_string(), change.path.clone()));
                        let message = if other_copy {
                            format!(
                                "A call named `{}` appears in this copy, and `{}` declares that name. An import reaches that file in the other copy, not in this one. This copy's name match is not a recommendation.",
                                call.callee, change.path
                            )
                        } else {
                            format!(
                                "A call named `{}` appears in this test file, and `{}` declares that name. No resolved import connects them. A shared name is not a verified call. This is not a recommendation.",
                                call.callee, change.path
                            )
                        };
                        rejections.push(TestRejection {
                            path: (*test_path).to_string(),
                            class: "inferred".into(),
                            evidence: Evidence::Inferred,
                            changed_path: change.path.clone(),
                            message,
                        });
                    }
                }
            }
        }
        for change in &targets {
            if change.path == *test_path {
                continue;
            }
            if connected_any.contains(&((*test_path).to_string(), change.path.clone())) {
                continue;
            }
            if drafts.iter().any(|d| {
                d.test_path == *test_path
                    && d.changed_path == change.path
                    && d.relationship == "filename"
            }) {
                continue;
            }
            let left = convention_key(test_path);
            let right = convention_key(&change.path);
            if left == right || !stems_similar(test_path, &change.path) {
                continue;
            }
            if rejection_keys.insert(((*test_path).to_string(), change.path.clone(), "stem".into()))
            {
                rejections.push(TestRejection {
                    path: (*test_path).to_string(),
                    class: "heuristic".into(),
                    evidence: Evidence::Inferred,
                    changed_path: change.path.clone(),
                    message: format!(
                        "The name is similar to `{}`, but the convention key `{left}` is not `{right}`. No resolved import connects them. This is not a recommendation.",
                        change.path
                    ),
                });
            }
        }
    }
    drafts.extend(merge_sides(name_rows));

    if depth_limited {
        complete = false;
    }
    if parsed >= MAX_PARSED {
        truncated = true;
        complete = false;
    }

    let mut by_test: BTreeMap<String, Vec<Draft>> = BTreeMap::new();
    for draft in drafts {
        by_test
            .entry(draft.test_path.clone())
            .or_default()
            .push(draft);
    }
    let mut recommendations = Vec::new();
    for (path, mut reasons) in by_test {
        reasons.sort_by(|a, b| {
            (
                a.class,
                a.relationship,
                a.changed_path.as_str(),
                a.line,
                a.source.as_str(),
            )
                .cmp(&(
                    b.class,
                    b.relationship,
                    b.changed_path.as_str(),
                    b.line,
                    b.source.as_str(),
                ))
        });
        reasons.dedup_by(|a, b| {
            a.relationship == b.relationship
                && a.changed_path == b.changed_path
                && a.chain == b.chain
                && a.line == b.line
                && a.column == b.column
                && a.source == b.source
                && a.message == b.message
        });
        let class = reasons
            .iter()
            .map(|r| r.class)
            .min()
            .unwrap_or(TestStrength::Heuristic);
        let (cases, _) = split_cases(&path, &files, &mut cache, &mut parsed, &mut parse_errors);
        let availability = availability_of(&path, &files, &targets);
        recommendations.push(TestRecommendation {
            path,
            availability: availability.into(),
            test_name: None,
            class,
            reasons: reasons
                .into_iter()
                .map(|d| TestReason {
                    class: d.class,
                    evidence: d.evidence,
                    relationship: d.relationship.into(),
                    resolution: d.resolution.into(),
                    message: d.message,
                    uncertainty: d.uncertainty,
                    changed_path: d.changed_path,
                    changed_symbols: d.changed_symbols,
                    symbol_note: d.symbol_note,
                    chain: d.chain,
                    path: d.path,
                    line: d.line,
                    column: d.column,
                    source: d.source,
                    staged: d.staged,
                })
                .collect(),
            cases,
        });
    }
    recommendations.sort_by(|a, b| {
        (availability_rank(&a.availability), a.class, a.path.as_str()).cmp(&(
            availability_rank(&b.availability),
            b.class,
            b.path.as_str(),
        ))
    });
    let recommendations_omitted = recommendations.len().saturating_sub(MAX_RECOMMENDATIONS);
    if recommendations_omitted > 0 {
        recommendations.truncate(MAX_RECOMMENDATIONS);
        truncated = true;
        complete = false;
    }

    rejections.sort_by(|a, b| {
        (a.path.as_str(), a.changed_path.as_str(), a.message.as_str()).cmp(&(
            b.path.as_str(),
            b.changed_path.as_str(),
            b.message.as_str(),
        ))
    });
    if rejections.len() > MAX_REJECTIONS {
        rejections.truncate(MAX_REJECTIONS);
        truncated = true;
        complete = false;
    }
    unsupported.sort_by(|a, b| {
        (
            a.path.as_str(),
            a.line,
            a.specifier.as_str(),
            a.source.as_str(),
        )
            .cmp(&(
                b.path.as_str(),
                b.line,
                b.specifier.as_str(),
                b.source.as_str(),
            ))
    });
    if unsupported.len() > MAX_UNSUPPORTED {
        unsupported.truncate(MAX_UNSUPPORTED);
        truncated = true;
        complete = false;
    }

    let mut discovered = Vec::new();
    for path in &discovered_paths {
        let (cases, suites) = split_cases(path, &files, &mut cache, &mut parsed, &mut parse_errors);
        discovered.push(DiscoveredTest {
            path: (*path).to_string(),
            cases,
            suites,
        });
    }
    let cases_discovered: usize = discovered.iter().map(|item| item.cases.len()).sum();
    let tests_discovered = discovered.len();
    let discovered_omitted = discovered.len().saturating_sub(MAX_DISCOVERED);
    if discovered_omitted > 0 {
        discovered.truncate(MAX_DISCOVERED);
        truncated = true;
        complete = false;
    }

    let mut limitations = static_limitations();
    limitations.extend(input.notes.iter().cloned());
    if depth_limited {
        limitations.push(format!(
            "Import traversal stops at {MAX_DEPTH} resolved relative imports from the test file. A longer chain was not linked. This result is not complete."
        ));
    }
    if cycle {
        limitations.push(
            "A cycle was seen in the import walk and was not followed again. The files already visited stay in the result.".into(),
        );
    }
    if truncated {
        limitations.push(
            "The result was cut short. Omitted files, recommendations, rejections or unsupported rows are not a pass.".into(),
        );
    }
    for path in parse_errors.iter().take(10) {
        limitations.push(format!(
            "{path}: the parser reported an error, so symbols and imports from that file may be incomplete."
        ));
    }
    if !complete {
        limitations.push(
            "This check is not complete. Missing recommendations are not proof that no test is relevant.".into(),
        );
    }

    let tests_recommended = recommendations
        .iter()
        .filter(|row| row.availability == "present")
        .count();
    let tests_gaps = recommendations.len() - tests_recommended;
    let outcome_note = if recommendations.is_empty() && tests_discovered == 0 {
        "No test file was discovered by the documented JavaScript and TypeScript filename conventions. No recommendation was established. That does not mean no tests are necessary."
    } else if tests_recommended == 0 && tests_gaps == 0 {
        "No recommendation was established by the available evidence. That does not mean no tests are necessary."
    } else if tests_recommended == 0 {
        "No test that can be run was established. A deleted or unreadable test listed here is a verification gap. It cannot be executed. That does not mean no tests are necessary."
    } else if tests_gaps > 0 {
        "These are existing tests the evidence connects to the change. They were not executed. A row marked deleted or unavailable is a verification gap and cannot be run. A recommendation is not coverage, a pass, or proof the change is correct."
    } else {
        "These are existing tests the evidence connects to the change. They were not executed. A recommendation is not coverage, a pass, or proof the change is correct."
    };
    let outcome = if tests_recommended == 0 {
        "unknown"
    } else {
        "recommendations"
    };

    TestReport {
        base: input.base.clone(),
        base_commit: input.commit.clone(),
        tests_discovered,
        cases_discovered,
        tests_recommended,
        tests_gaps,
        tests_executed: TESTS_EXECUTED,
        test_results: TEST_RESULTS,
        runtime_coverage: RUNTIME_COVERAGE,
        outcome: outcome.into(),
        outcome_note: outcome_note.into(),
        complete,
        truncated,
        depth: MAX_DEPTH,
        files_considered: input.files.len(),
        recommendations_omitted,
        recommendations,
        rejections,
        discovered,
        unsupported,
        limitations,
    }
}

fn static_limitations() -> Vec<String> {
    [
        "This check recommends existing tests. It does not run them. Tests executed: 0. Test results are not available. Runtime coverage was not measured. A recommendation is not proof a test passes, reaches the change, or asserts the right thing.",
        "Only JavaScript and TypeScript files are considered. `*.test.*`, `*.spec.*`, and the directories `__tests__`, `tests`, `test` and `spec` are filename conventions. Jest, Vitest and Node's test runner were not configured or detected. No package script was run and no config file was evaluated.",
        "A case title is recorded only when `it` or `test` is called with a plain string literal, and a suite title only for `describe`. The title is the literal text, not a value a runner produced. The recommendation names the file. A title is not proof that case reaches the change. `it.only` and a template with interpolation have no title.",
        "Relative imports use the same path candidates as the index. This is not the TypeScript compiler, tsconfig paths or package exports. `require()`, a non-relative specifier, a backslash, a leading `/`, and a `:` in a specifier are not resolved. `import()` without a string is not resolved. None of these is a recommendation or a pass.",
        "Traversal follows at most 3 resolved relative imports from a test file. A cycle is not followed again. A longer chain is not a recommendation.",
        "The index and the working tree are read separately. A relationship that exists in only one copy is kept. `both` means the same relationship was found in both. Different copies are not collapsed. An import in one copy does not qualify a name match that exists only in the other copy.",
        "The convention key removes one of `__tests__`, `tests`, `test` or `spec`, removes a trailing `.test` or `.spec`, and removes a leading `src/`. Equal keys are a heuristic. A similar name with a different key is rejected. A heuristic is not a compiler-verified relationship.",
        "A call matched by name is inferred. It is added only when that same copy, the index or the working tree, also has an import that reaches the changed file. A historical import can qualify a name match in that same copy. An import in the other copy does not. Otherwise the name is rejected. A shared name is not a verified call.",
        "A specifier that names a deleted path, or the old path of a rename, is relationship `historical-import` and resolution `historical`. It is not a current import. A file that is in the copy is `direct-import` or `indirect-import` with resolution `current`.",
        "A deleted test file stays in the result with availability `deleted` and is not counted as a test that can be run. An unreadable current copy with no text is `unavailable`. Neither can be executed. `tests_recommended` counts present files only. `tests_gaps` counts the others.",
        "A symbolic link is not followed, including an ancestor directory. A file over 1 MiB is not parsed. A non-UTF-8 path or file is skipped. Permission denied and other I/O errors are not absence.",
        "Gitignored files are not listed. assume-unchanged and skip-worktree paths are incomplete, not a pass. Recommendations are computed when asked and are not stored in the index. The index schema stays 5.",
        "No numerical confidence is reported. `linked`, `inferred` and `heuristic` describe why the test was selected. They are not probabilities and they are not the domain evidence class. Domain evidence is on each reason.",
        "Ordering is deterministic: present files, then verification gaps, then linked, inferred, heuristic, then the test path.",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

fn discover(path: &str, files: &BTreeMap<&str, &InputFile>, changes: &[InputChange]) -> bool {
    if !is_test_file(path) {
        return false;
    }
    if let Some(file) = files.get(path) {
        if file.index.text.is_some()
            || file.work.text.is_some()
            || file.index.gap.is_some()
            || file.work.gap.is_some()
        {
            return true;
        }
    }
    changes.iter().any(|c| {
        c.utf8 && c.concealed.is_none() && (c.path == path || c.old_path.as_deref() == Some(path))
    })
}

fn side_copy(file: &InputFile, side: u8) -> &Copy {
    if side == 0 {
        &file.index
    } else {
        &file.work
    }
}

enum Hit {
    File(String),
    Gap(String, &'static str),
    Historical(String),
    Missing,
}

fn locate(
    candidates: &[String],
    side: u8,
    files: &BTreeMap<&str, &InputFile>,
    retired: &BTreeSet<&str>,
) -> Hit {
    for candidate in candidates {
        if let Some(file) = files.get(candidate.as_str()) {
            let copy = side_copy(file, side);
            if copy.text.is_some() {
                return Hit::File(candidate.clone());
            }
            if let Some(note) = copy.gap {
                return Hit::Gap(candidate.clone(), note);
            }
        }
    }
    for candidate in candidates {
        if retired.contains(candidate.as_str()) {
            return Hit::Historical(candidate.clone());
        }
    }
    Hit::Missing
}

fn supported_import(kind: ImportKind, source: &str) -> bool {
    if matches!(
        kind,
        ImportKind::Require | ImportKind::RequireUnknown | ImportKind::DynamicUnknown
    ) {
        return false;
    }
    if source.contains('\\') || source.starts_with('/') || source.contains(':') {
        return false;
    }
    source.starts_with('.')
}

fn unsupported_message(kind: ImportKind, source: &str) -> &'static str {
    match kind {
        ImportKind::Require | ImportKind::RequireUnknown => {
            "require() was not resolved. It is not a recommendation and it is not a pass."
        }
        ImportKind::DynamicUnknown => {
            "import() without a string was not resolved. It is not a recommendation and it is not a pass."
        }
        _ if source.contains('\\') || source.starts_with('/') || source.contains(':') => {
            "This specifier uses an unsupported path form. It was not resolved and it is not a pass."
        }
        _ => "The specifier is not a relative path. Package names and aliases are not resolved. This is not a recommendation and it is not a pass.",
    }
}

#[allow(clippy::too_many_arguments)]
fn push_unsupported(
    rows: &mut Vec<UnsupportedRelationship>,
    keys: &mut BTreeSet<(String, u32, String, String, String)>,
    path: &str,
    line: u32,
    specifier: &str,
    kind: ImportKind,
    source: &str,
    message: &str,
) {
    let key = (
        path.to_string(),
        line,
        specifier.to_string(),
        kind.as_str().to_string(),
        source.to_string(),
    );
    if !keys.insert(key) {
        return;
    }
    rows.push(UnsupportedRelationship {
        path: path.to_string(),
        line,
        specifier: specifier.to_string(),
        kind: kind.as_str().into(),
        source: source.into(),
        message: message.into(),
    });
}

fn push_note_unsupported(
    rows: &mut Vec<UnsupportedRelationship>,
    keys: &mut BTreeSet<(String, u32, String, String, String)>,
    path: &str,
    source: &str,
    note: &str,
) {
    let key = (
        path.to_string(),
        0,
        String::new(),
        "gap".into(),
        source.to_string(),
    );
    if !keys.insert(key) {
        return;
    }
    rows.push(UnsupportedRelationship {
        path: path.to_string(),
        line: 0,
        specifier: String::new(),
        kind: "gap".into(),
        source: source.into(),
        message: format!("{note} The file was not used as a resolved import."),
    });
}

#[allow(clippy::too_many_arguments)]
fn import_draft(
    test_path: &str,
    importer: &str,
    line: u32,
    column: u32,
    hop: u32,
    chain: &[String],
    change: &InputChange,
    matched: &str,
    kind: ImportKind,
    specifier: &str,
    source: &str,
    historical: bool,
) -> Draft {
    let (class, relationship, resolution, uncertainty) = if historical {
        (
            if hop == 1 {
                TestStrength::Linked
            } else {
                TestStrength::Inferred
            },
            "historical-import",
            "historical",
            HISTORICAL_UNCERTAINTY,
        )
    } else if hop == 1 {
        (
            TestStrength::Linked,
            "direct-import",
            "current",
            DIRECT_UNCERTAINTY,
        )
    } else {
        (
            TestStrength::Inferred,
            "indirect-import",
            "current",
            INDIRECT_UNCERTAINTY,
        )
    };
    let mut message = if historical {
        let mut text = format!(
            "The import `{specifier}` ({}, {source}) names `{matched}`. That file is not in this copy. This is a historical path match, not a current import.",
            kind.as_str()
        );
        if hop > 1 {
            text.push_str(&format!(" The walk was {hop} hops from the test file."));
        }
        if change.status == "deleted" {
            text.push_str(" The change records the path as deleted.");
        }
        if change.status == "renamed" && change.old_path.as_deref() == Some(matched) {
            text.push_str(&format!(
                " That path was renamed to `{}`. The specifier does not name the new path.",
                change.path
            ));
        }
        text
    } else if hop == 1 {
        format!(
            "The test file imports `{}` ({}, {}). The path candidates for `{specifier}` include this file.",
            change.path,
            kind.as_str(),
            source
        )
    } else {
        format!(
            "A resolved import chain of {hop} hops reaches `{}` ({}, {}).",
            change.path,
            kind.as_str(),
            source
        )
    };
    if kind == ImportKind::Dynamic {
        message.push_str(" The specifier is a string in import(). Nothing ran it.");
    }
    if kind == ImportKind::Type {
        message.push_str(" A type import is not proof the test runs the value.");
    }
    Draft {
        test_path: test_path.to_string(),
        class,
        evidence: Evidence::StaticAnalysis,
        relationship,
        resolution,
        message,
        uncertainty: uncertainty.into(),
        changed_path: change.path.clone(),
        changed_symbols: Vec::new(),
        symbol_note: String::new(),
        chain: chain.to_vec(),
        path: importer.to_string(),
        line,
        column,
        source: source.into(),
        staged: change.staged,
    }
}

fn availability_rank(value: &str) -> u8 {
    match value {
        "present" => 0,
        "deleted" => 1,
        "unavailable" => 2,
        _ => 3,
    }
}

fn availability_of(
    path: &str,
    files: &BTreeMap<&str, &InputFile>,
    changes: &[&InputChange],
) -> &'static str {
    if files
        .get(path)
        .is_some_and(|file| file.index.text.is_some() || file.work.text.is_some())
    {
        return "present";
    }
    let deleted = changes.iter().any(|change| {
        change.status == "deleted"
            && (change.path == path || change.old_path.as_deref() == Some(path))
    });
    if deleted {
        return "deleted";
    }
    if files
        .get(path)
        .is_some_and(|file| file.index.gap.is_some() || file.work.gap.is_some())
    {
        "unavailable"
    } else {
        "deleted"
    }
}

fn merge_sides(mut rows: Vec<(u8, Draft)>) -> Vec<Draft> {
    rows.sort_by(|a, b| draft_key(&a.1).cmp(&draft_key(&b.1)).then(a.0.cmp(&b.0)));
    let mut out = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let mut j = i + 1;
        while j < rows.len() && draft_key(&rows[j].1) == draft_key(&rows[i].1) {
            j += 1;
        }
        let group = &rows[i..j];
        let sides: BTreeSet<u8> = group.iter().map(|row| row.0).collect();
        let mut draft = group[0].1.clone();
        if sides.contains(&0) && sides.contains(&1) {
            draft.source = "both".into();
            draft.message = draft
                .message
                .replace(", index)", ", both)")
                .replace(", working-tree)", ", both)");
        }
        out.push(draft);
        i = j;
    }
    out
}

fn draft_key(d: &Draft) -> (String, &'static str, String, String, u32, u32) {
    (
        d.test_path.clone(),
        d.relationship,
        d.changed_path.clone(),
        d.chain.join("\n"),
        d.line,
        d.column,
    )
}

fn changed_sources(file: &InputFile) -> Vec<&'static str> {
    let index_diff = file.index.text != file.baseline.text || file.index.gap != file.baseline.gap;
    let work_diff = file.work.text != file.baseline.text || file.work.gap != file.baseline.gap;
    match (index_diff, work_diff) {
        (true, true) if file.index == file.work => vec!["both"],
        (true, true) => vec!["index", "working-tree"],
        (true, false) => vec!["index"],
        (false, true) => vec!["working-tree"],
        (false, false) => vec!["both"],
    }
}

fn find_change<'a>(path: &str, changes: &[&'a InputChange]) -> Option<&'a InputChange> {
    changes
        .iter()
        .copied()
        .find(|c| c.path == path || (c.status == "renamed" && c.old_path.as_deref() == Some(path)))
}

fn has_import(
    path: &str,
    side: u8,
    files: &BTreeMap<&str, &InputFile>,
    cache: &mut BTreeMap<(u8, String), Option<FileAnalysis>>,
    parsed: &mut usize,
    errors: &mut BTreeSet<String>,
) -> bool {
    parse_path(path, side, files, cache, parsed, errors)
        .is_some_and(|analysis| !analysis.imports.is_empty())
}

fn parse_path(
    path: &str,
    side: u8,
    files: &BTreeMap<&str, &InputFile>,
    cache: &mut BTreeMap<(u8, String), Option<FileAnalysis>>,
    parsed: &mut usize,
    errors: &mut BTreeSet<String>,
) -> Option<FileAnalysis> {
    if let Some(hit) = cache.get(&(side, path.to_string())) {
        return hit.clone();
    }
    let text = files.get(path).and_then(|file| {
        if side == 2 {
            file.baseline.text.as_deref()
        } else {
            side_copy(file, side).text.as_deref()
        }
    });
    let Some(text) = text else {
        cache.insert((side, path.to_string()), None);
        return None;
    };
    if *parsed >= MAX_PARSED {
        return None;
    }
    *parsed += 1;
    let analysis = parse_text(path, text);
    if analysis.is_none() {
        errors.insert(path.to_string());
    }
    cache.insert((side, path.to_string()), analysis.clone());
    analysis
}

fn parse_text(path: &str, text: &str) -> Option<FileAnalysis> {
    let ext = path.rsplit('.').next().unwrap_or("");
    let adapter = adapter_for(ext)?;
    adapter.analyze(path, text).ok()
}

fn symbol_info(
    change: &InputChange,
    files: &BTreeMap<&str, &InputFile>,
    cache: &mut BTreeMap<(u8, String), Option<FileAnalysis>>,
    parsed: &mut usize,
    errors: &mut BTreeSet<String>,
) -> TargetInfo {
    let path = change.path.as_str();
    let base = parse_path(path, 2, files, cache, parsed, errors);
    let index = parse_path(path, 0, files, cache, parsed, errors);
    let work = parse_path(path, 1, files, cache, parsed, errors);
    let base_text = files.get(path).and_then(|f| f.baseline.text.clone());
    let index_text = files.get(path).and_then(|f| f.index.text.clone());
    let work_text = files.get(path).and_then(|f| f.work.text.clone());
    match (index, work) {
        (Some(index_ast), Some(work_ast)) => {
            let left = delta(base.as_ref(), base_text.as_deref(), &index_ast, index_text.as_deref());
            let right = delta(base.as_ref(), base_text.as_deref(), &work_ast, work_text.as_deref());
            if left == right {
                let note = if left.is_empty() {
                    "No parsed function or method text differs from the baseline, so the changed symbol was not identified.".into()
                } else {
                    "The index and the working tree show the same parsed function and method text changes.".into()
                };
                TargetInfo { symbols: left, note }
            } else {
                let mut symbols = left;
                for name in right {
                    if !symbols.contains(&name) {
                        symbols.push(name);
                    }
                }
                symbols.sort();
                TargetInfo {
                    symbols,
                    note: "The index and the working tree do not show the same symbol text changes. Both are listed. They were not collapsed.".into(),
                }
            }
        }
        (Some(index_ast), None) => TargetInfo {
            symbols: delta(base.as_ref(), base_text.as_deref(), &index_ast, index_text.as_deref()),
            note: "Compared with the baseline using the index copy. The working tree was not read as text.".into(),
        },
        (None, Some(work_ast)) => TargetInfo {
            symbols: delta(base.as_ref(), base_text.as_deref(), &work_ast, work_text.as_deref()),
            note: "Compared with the baseline using the working-tree copy. The index was not read as text.".into(),
        },
        (None, None) => {
            if let Some(base_ast) = base {
                let symbols = base_ast
                    .symbols
                    .iter()
                    .filter(|s| is_fn(s))
                    .map(|s| format!("{} (removed)", s.qualified_name))
                    .collect();
                TargetInfo {
                    symbols,
                    note: "The file is not in the index or the working tree. Symbols listed here were parsed from the baseline.".into(),
                }
            } else {
                TargetInfo {
                    symbols: Vec::new(),
                    note: "The changed symbol was not identified. The file text was not available.".into(),
                }
            }
        }
    }
}

fn delta(
    before: Option<&FileAnalysis>,
    before_text: Option<&str>,
    after: &FileAnalysis,
    after_text: Option<&str>,
) -> Vec<String> {
    let before_map = symbol_slices(before, before_text);
    let after_map = symbol_slices(Some(after), after_text);
    let mut out = Vec::new();
    for (name, slice) in &after_map {
        match before_map.get(name) {
            None => out.push(format!("{name} (added)")),
            Some(old) if old != slice => out.push(format!("{name} (text differs)")),
            _ => {}
        }
    }
    for name in before_map.keys() {
        if !after_map.contains_key(name) {
            out.push(format!("{name} (removed)"));
        }
    }
    out.sort();
    out
}

fn symbol_slices(analysis: Option<&FileAnalysis>, text: Option<&str>) -> BTreeMap<String, String> {
    let Some(analysis) = analysis else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for symbol in analysis.symbols.iter().filter(|s| is_fn(s)) {
        let body = text
            .and_then(|text| slice_range(text, &symbol.range))
            .unwrap_or_else(|| symbol.signature.clone().unwrap_or_default());
        out.insert(symbol.qualified_name.clone(), body);
    }
    out
}

fn slice_range(text: &str, range: &SourceRange) -> Option<String> {
    let bytes = text.as_bytes();
    let mut line = 1u32;
    let mut col = 1u32;
    let mut start = None;
    let mut end = None;
    let mut i = 0;
    while i <= bytes.len() {
        if start.is_none() && line == range.start_line && col == range.start_column {
            start = Some(i);
        }
        if line == range.end_line && col == range.end_column {
            end = Some(i);
            break;
        }
        if i == bytes.len() {
            break;
        }
        if bytes[i] == b'\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
        i += 1;
    }
    let (s, e) = (start?, end?);
    if s > e || e > bytes.len() {
        return None;
    }
    std::str::from_utf8(&bytes[s..e]).ok().map(str::to_string)
}

fn is_fn(symbol: &Symbol) -> bool {
    matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
}

fn declared_on(
    change: &InputChange,
    side: u8,
    files: &BTreeMap<&str, &InputFile>,
    cache: &mut BTreeMap<(u8, String), Option<FileAnalysis>>,
    parsed: &mut usize,
    errors: &mut BTreeSet<String>,
) -> Vec<(String, String)> {
    let path = change.path.as_str();
    let current = parse_path(path, side, files, cache, parsed, errors);
    let analysis = current.or_else(|| {
        if change.status == "deleted" || change.old_path.is_some() {
            parse_path(path, 2, files, cache, parsed, errors)
        } else {
            None
        }
    });
    let Some(analysis) = analysis else {
        return Vec::new();
    };
    analysis
        .symbols
        .iter()
        .filter(|s| is_fn(s))
        .map(|s| (s.qualified_name.clone(), s.name.clone()))
        .collect()
}

fn split_cases(
    path: &str,
    files: &BTreeMap<&str, &InputFile>,
    cache: &mut BTreeMap<(u8, String), Option<FileAnalysis>>,
    parsed: &mut usize,
    errors: &mut BTreeSet<String>,
) -> (Vec<TestCase>, Vec<TestCase>) {
    let index = parse_path(path, 0, files, cache, parsed, errors);
    let work = parse_path(path, 1, files, cache, parsed, errors);
    let baseline = parse_path(path, 2, files, cache, parsed, errors);
    let mut cases = Vec::new();
    let mut suites = Vec::new();
    let same =
        titles_of(index.as_ref()) == titles_of(work.as_ref()) && index.is_some() && work.is_some();
    if same {
        push_titles(&mut cases, &mut suites, index.as_ref(), "both");
    } else {
        push_titles(&mut cases, &mut suites, index.as_ref(), "index");
        push_titles(&mut cases, &mut suites, work.as_ref(), "working-tree");
        if index.is_none() && work.is_none() {
            push_titles(&mut cases, &mut suites, baseline.as_ref(), "baseline");
        }
    }
    cases.sort_by(|a, b| {
        (a.line, a.name.as_str(), a.source.as_str()).cmp(&(
            b.line,
            b.name.as_str(),
            b.source.as_str(),
        ))
    });
    suites.sort_by(|a, b| {
        (a.line, a.name.as_str(), a.source.as_str()).cmp(&(
            b.line,
            b.name.as_str(),
            b.source.as_str(),
        ))
    });
    (cases, suites)
}

fn titles_of(analysis: Option<&FileAnalysis>) -> Vec<(String, String, u32)> {
    let Some(analysis) = analysis else {
        return Vec::new();
    };
    analysis
        .calls
        .iter()
        .filter_map(|c| {
            let title = c.title.clone()?;
            Some((c.callee.clone(), title, c.range.start_line))
        })
        .collect()
}

fn push_titles(
    cases: &mut Vec<TestCase>,
    suites: &mut Vec<TestCase>,
    analysis: Option<&FileAnalysis>,
    source: &str,
) {
    let Some(analysis) = analysis else {
        return;
    };
    for call in &analysis.calls {
        let Some(title) = call.title.clone() else {
            continue;
        };
        let row = TestCase {
            name: title,
            line: call.range.start_line,
            column: call.range.start_column,
            source: source.into(),
        };
        if matches!(call.callee.as_str(), "it" | "test") {
            cases.push(row);
        } else if call.callee == "describe" {
            suites.push(row);
        }
    }
}

fn is_helper(name: &str) -> bool {
    matches!(
        name,
        "it" | "test"
            | "describe"
            | "expect"
            | "beforeEach"
            | "afterEach"
            | "beforeAll"
            | "afterAll"
            | "jest"
            | "vi"
            | "require"
            | "assert"
    )
}

fn is_script(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts"
    )
}

fn is_test_file(path: &str) -> bool {
    if !is_script(path) {
        return false;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = strip_one_extension(name);
    stem.ends_with(".test")
        || stem.ends_with(".spec")
        || path
            .split('/')
            .any(|part| matches!(part, "__tests__" | "tests" | "test" | "spec"))
}

fn convention_key(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if let Some(index) = parts
        .iter()
        .position(|part| matches!(*part, "__tests__" | "tests" | "test" | "spec"))
    {
        parts.remove(index);
    }
    let mut owned: Vec<String> = parts.into_iter().map(str::to_string).collect();
    if let Some(name) = owned.last_mut() {
        let stem = strip_one_extension(name).to_string();
        let stem = stem
            .strip_suffix(".test")
            .or_else(|| stem.strip_suffix(".spec"))
            .unwrap_or(&stem)
            .to_string();
        *name = stem;
    }
    if owned.first().is_some_and(|part| part == "src") {
        owned.remove(0);
    }
    owned.join("/")
}

fn strip_one_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => stem,
        _ => name,
    }
}

fn file_stem(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = strip_one_extension(name);
    stem.strip_suffix(".test")
        .or_else(|| stem.strip_suffix(".spec"))
        .unwrap_or(stem)
        .to_string()
}

fn stems_similar(a: &str, b: &str) -> bool {
    let a = file_stem(a);
    let b = file_stem(b);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.len() >= 6 && long.starts_with(&short)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_copy(text: &str) -> Copy {
        Copy {
            text: Some(text.into()),
            gap: None,
        }
    }

    fn missing_copy() -> Copy {
        Copy {
            text: None,
            gap: None,
        }
    }

    fn gap_copy(note: &'static str) -> Copy {
        Copy {
            text: None,
            gap: Some(note),
        }
    }

    fn all(path: &str, text: &str) -> InputFile {
        InputFile {
            path: path.into(),
            baseline: text_copy(text),
            index: text_copy(text),
            work: text_copy(text),
        }
    }

    fn with_copies(path: &str, baseline: Copy, index: Copy, work: Copy) -> InputFile {
        InputFile {
            path: path.into(),
            baseline,
            index,
            work,
        }
    }

    fn modified(path: &str) -> InputChange {
        change("modified", path, None, false)
    }

    fn staged_modified(path: &str) -> InputChange {
        change("modified", path, None, true)
    }

    fn added(path: &str) -> InputChange {
        change("added", path, None, false)
    }

    fn deleted(path: &str) -> InputChange {
        change("deleted", path, None, false)
    }

    fn renamed(old: &str, path: &str) -> InputChange {
        change("renamed", path, Some(old), false)
    }

    fn change(status: &'static str, path: &str, old: Option<&str>, staged: bool) -> InputChange {
        InputChange {
            status,
            path: path.into(),
            old_path: old.map(str::to_string),
            staged,
            utf8: true,
            old_utf8: true,
            concealed: None,
        }
    }

    fn run(files: Vec<InputFile>, changes: Vec<InputChange>) -> TestReport {
        evaluate_sources(&EvaluateInput {
            base: "HEAD".into(),
            commit: "baseline".into(),
            files,
            changes,
            notes: Vec::new(),
            force_incomplete: false,
        })
    }

    fn one<'a>(report: &'a TestReport, path: &str) -> &'a TestRecommendation {
        let rows: Vec<_> = report
            .recommendations
            .iter()
            .filter(|row| row.path == path)
            .collect();
        assert_eq!(rows.len(), 1, "{path} in {report:?}");
        rows[0]
    }

    fn paths_of(report: &TestReport) -> Vec<&str> {
        report
            .recommendations
            .iter()
            .map(|row| row.path.as_str())
            .collect()
    }

    const CHECKOUT: &str = "export function placeOrder() { return 1; }\n";
    const CHECKOUT_TEST: &str =
        "import { placeOrder } from \"./checkout\";\nit(\"pays\", () => { placeOrder(); });\n";

    #[test]
    fn a_direct_import_is_linked_static_analysis() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/checkout.test.ts", CHECKOUT_TEST),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        assert_eq!(row.class, TestStrength::Linked);
        assert_eq!(row.test_name, None);
        assert!(row.reasons.iter().any(|r| {
            r.relationship == "direct-import"
                && r.evidence == Evidence::StaticAnalysis
                && r.class == TestStrength::Linked
        }));
        assert!(row
            .reasons
            .iter()
            .any(|r| { r.relationship == "filename" && r.evidence == Evidence::Inferred }));
        assert_eq!(report.tests_executed, 0);
        assert_eq!(report.test_results, "not available");
        assert_eq!(report.runtime_coverage, "not measured");
        assert!(report.cases_discovered >= 1);
        assert!(row.path.contains('/') && !row.path.contains('\\'));
    }

    #[test]
    fn an_indirect_import_stays_inferred() {
        let report = run(
            vec![
                all("src/discount.ts", "export function discountFor() { return 1; }\n"),
                all(
                    "src/checkout.ts",
                    "import { discountFor } from \"./discount\";\nexport function placeOrder() { return discountFor(); }\n",
                ),
                all(
                    "src/checkout.test.ts",
                    "import { placeOrder } from \"./checkout\";\nit(\"pays\", () => placeOrder());\n",
                ),
            ],
            vec![modified("src/discount.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        assert_eq!(row.class, TestStrength::Inferred);
        assert!(row.reasons.iter().any(|r| {
            r.relationship == "indirect-import"
                && r.evidence == Evidence::StaticAnalysis
                && r.chain.len() == 3
        }));
        assert!(!row.reasons.iter().any(|r| r.relationship == "filename"));
    }

    #[test]
    fn two_changed_modules_recommend_both_tests() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/discount.ts",
                    "export function discountFor() { return 1; }\n",
                ),
                all(
                    "src/checkout.test.ts",
                    "import { placeOrder } from \"./checkout\";\n",
                ),
                all(
                    "src/discount.test.ts",
                    "import { discountFor } from \"./discount\";\n",
                ),
            ],
            vec![modified("src/checkout.ts"), modified("src/discount.ts")],
        );
        assert_eq!(
            paths_of(&report),
            vec!["src/checkout.test.ts", "src/discount.test.ts"]
        );
    }

    #[test]
    fn a_relevant_test_with_an_unrelated_name_is_still_linked() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert_eq!(row.class, TestStrength::Linked);
        assert!(row.reasons.iter().all(|r| r.relationship != "filename"));
    }

    #[test]
    fn a_similar_filename_is_rejected() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/checkoutHelper.test.ts", "it(\"no\", () => {});\n"),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert!(
            report.recommendations.is_empty(),
            "{:?}",
            report.recommendations
        );
        assert_eq!(report.outcome, "unknown");
        assert!(report.outcome_note.contains("does not mean"));
        assert!(report
            .rejections
            .iter()
            .any(|r| { r.path == "src/checkoutHelper.test.ts" && r.class == "heuristic" }));
    }

    #[test]
    fn a_shared_utility_recommends_every_importer() {
        let report = run(
            vec![
                all("src/util.ts", "export function util() { return 1; }\n"),
                all("src/a.test.ts", "import { util } from \"./util\";\n"),
                all("src/b.test.ts", "import { util } from \"./util\";\n"),
            ],
            vec![modified("src/util.ts")],
        );
        assert_eq!(paths_of(&report), vec!["src/a.test.ts", "src/b.test.ts"]);
    }

    #[test]
    fn a_deleted_module_is_linked_by_its_old_path() {
        let report = run(
            vec![
                with_copies(
                    "src/checkout.ts",
                    text_copy(CHECKOUT),
                    missing_copy(),
                    missing_copy(),
                ),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\n",
                ),
            ],
            vec![deleted("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert_eq!(row.class, TestStrength::Linked);
        assert!(row.reasons.iter().any(|r| {
            r.message.contains("not in this copy")
                && r.relationship == "historical-import"
                && r.resolution == "historical"
                && !r.message.contains("path candidates")
                && !r.message.contains("resolved import chain")
        }));
        assert_eq!(row.availability, "present");
    }

    #[test]
    fn a_renamed_module_keeps_the_import_of_the_old_path() {
        let report = run(
            vec![
                with_copies(
                    "src/checkout.ts",
                    text_copy(CHECKOUT),
                    missing_copy(),
                    missing_copy(),
                ),
                with_copies(
                    "src/billing.ts",
                    missing_copy(),
                    text_copy(CHECKOUT),
                    text_copy(CHECKOUT),
                ),
                all(
                    "src/pay.test.ts",
                    "import { placeOrder } from \"./checkout\";\n",
                ),
            ],
            vec![renamed("src/checkout.ts", "src/billing.ts")],
        );
        let row = one(&report, "src/pay.test.ts");
        assert!(row.reasons.iter().any(|r| {
            r.message.contains("renamed")
                && r.relationship == "historical-import"
                && r.resolution == "historical"
                && !r.message.contains("resolved import chain")
                && !r.message.contains("path candidates")
        }));
        assert_eq!(row.reasons[0].changed_path, "src/billing.ts");
    }

    #[test]
    fn a_dynamic_string_import_is_linked_and_not_executed() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/billing.test.ts",
                    "export async function load() { return import(\"./checkout\"); }\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row.reasons.iter().any(|r| r.message.contains("import()")));
        assert_eq!(report.tests_executed, 0);
    }

    #[test]
    fn an_alias_import_is_not_a_recommendation() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"@/checkout\";\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert!(report.recommendations.is_empty());
        assert!(!report.complete);
        assert!(report
            .unsupported
            .iter()
            .any(|row| row.specifier == "@/checkout"));
    }

    #[test]
    fn a_cycle_terminates_and_still_reaches_the_changed_file() {
        let report = run(
            vec![
                all(
                    "src/a.ts",
                    "import { b } from \"./b\";\nexport function a() { return b(); }\n",
                ),
                all(
                    "src/b.ts",
                    "import { a } from \"./a\";\nexport function b() { return 1; }\n",
                ),
                all(
                    "src/a.test.ts",
                    "import { a } from \"./a\";\nit(\"runs\", () => { a(); });\n",
                ),
            ],
            vec![modified("src/b.ts")],
        );
        let row = one(&report, "src/a.test.ts");
        assert_eq!(row.class, TestStrength::Inferred);
        assert_eq!(paths_of(&report), vec!["src/a.test.ts"]);
        assert!(report.limitations.iter().any(|l| l.contains("cycle")));
    }

    #[test]
    fn a_changed_test_file_is_recommended_because_it_changed() {
        let report = run(
            vec![all("src/checkout.test.ts", "it(\"pays\", () => {});\n")],
            vec![modified("src/checkout.test.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        assert_eq!(row.class, TestStrength::Linked);
        assert!(row.reasons.iter().any(|r| r.relationship == "changed-test"));
        assert!(row
            .reasons
            .iter()
            .any(|r| r.message.contains("not because a test was executed")));
    }

    #[test]
    fn no_test_files_are_unknown_and_not_a_claim_that_none_are_needed() {
        let report = run(
            vec![all("src/checkout.ts", CHECKOUT)],
            vec![modified("src/checkout.ts")],
        );
        assert_eq!(report.outcome, "unknown");
        assert_eq!(report.tests_discovered, 0);
        assert!(report
            .outcome_note
            .contains("does not mean no tests are necessary"));
        assert!(!report.outcome_note.starts_with("No tests are necessary"));
    }

    #[test]
    fn traversal_stops_at_three_hops() {
        let report = run(
            vec![
                all("src/top.test.ts", "import { a } from \"./a\";\n"),
                all("src/a.ts", "import { b } from \"./b\";\nexport function a() { return b(); }\n"),
                all("src/b.ts", "import { c } from \"./c\";\nexport function b() { return c(); }\n"),
                all("src/c.ts", "import { changed } from \"./changed\";\nexport function c() { return changed(); }\n"),
                all("src/changed.ts", "export function changed() { return 1; }\n"),
            ],
            vec![modified("src/changed.ts")],
        );
        assert!(report.recommendations.is_empty(), "{:?}", paths_of(&report));
        assert!(!report.complete);
        assert!(report.limitations.iter().any(|l| l.contains("3")));
    }

    #[test]
    fn require_is_not_resolved_into_a_recommendation() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/billing.test.ts",
                    "const checkout = require(\"./checkout\");\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert!(report.recommendations.is_empty());
        assert!(!report.complete);
        assert!(report.unsupported.iter().any(|row| row.kind == "require"));
    }

    #[test]
    fn a_real_import_outranks_a_misleading_name() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/checkout.test.ts", CHECKOUT_TEST),
                all("src/checkoutHelper.test.ts", "it(\"no\", () => {});\n"),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert_eq!(paths_of(&report), vec!["src/checkout.test.ts"]);
        assert!(report
            .rejections
            .iter()
            .any(|r| r.path == "src/checkoutHelper.test.ts"));
    }

    #[test]
    fn an_index_import_does_not_qualify_a_worktree_name_call() {
        let report = run(
            vec![
                all(
                    "src/checkout.ts",
                    "export function placeOrder() { return 1; }\n",
                ),
                with_copies(
                    "src/billing.test.ts",
                    text_copy("it(\"no\", () => {});\n"),
                    text_copy("import { placeOrder } from \"./checkout\";\n"),
                    text_copy("placeOrder();\n"),
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row
            .reasons
            .iter()
            .any(|r| r.relationship == "direct-import" && r.source == "index"));
        assert!(
            row.reasons.iter().all(|r| r.relationship != "name-call"),
            "{:?}",
            row.reasons
        );
        assert!(report
            .rejections
            .iter()
            .any(|r| { r.path == "src/billing.test.ts" && r.message.contains("other copy") }));
    }

    #[test]
    fn a_worktree_import_does_not_qualify_an_index_name_call() {
        let report = run(
            vec![
                all(
                    "src/checkout.ts",
                    "export function placeOrder() { return 1; }\n",
                ),
                with_copies(
                    "src/billing.test.ts",
                    text_copy("it(\"no\", () => {});\n"),
                    text_copy("placeOrder();\n"),
                    text_copy("import { placeOrder } from \"./checkout\";\n"),
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row
            .reasons
            .iter()
            .any(|r| { r.relationship == "direct-import" && r.source == "working-tree" }));
        assert!(row.reasons.iter().all(|r| r.relationship != "name-call"));
        assert!(report
            .rejections
            .iter()
            .any(|r| { r.path == "src/billing.test.ts" && r.message.contains("other copy") }));
    }

    #[test]
    fn a_name_call_stays_on_the_copy_that_has_the_import() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                with_copies(
                    "src/billing.test.ts",
                    text_copy("it(\"no\", () => {});\n"),
                    text_copy("import { placeOrder } from \"./checkout\";\nplaceOrder();\n"),
                    text_copy("it(\"no\", () => {});\n"),
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row.reasons.iter().any(|r| {
            r.relationship == "name-call" && r.source == "index" && r.resolution == "not-applicable"
        }));
        assert!(row
            .reasons
            .iter()
            .all(|r| r.relationship != "name-call" || r.source == "index"));
    }

    #[test]
    fn a_historical_import_on_the_same_copy_can_qualify_a_name_call() {
        let report = run(
            vec![
                with_copies(
                    "src/checkout.ts",
                    text_copy(CHECKOUT),
                    missing_copy(),
                    missing_copy(),
                ),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\nplaceOrder();\n",
                ),
            ],
            vec![deleted("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert_eq!(row.availability, "present");
        assert!(row
            .reasons
            .iter()
            .any(|r| { r.relationship == "historical-import" && r.resolution == "historical" }));
        assert!(row.reasons.iter().any(|r| r.relationship == "name-call"));
    }

    #[test]
    fn one_test_keeps_multiple_reasons_without_a_duplicate_row() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/checkout.test.ts", CHECKOUT_TEST),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        let kinds: BTreeSet<_> = row
            .reasons
            .iter()
            .map(|r| r.relationship.as_str())
            .collect();
        assert!(kinds.contains("direct-import"));
        assert!(kinds.contains("filename"));
        assert!(kinds.contains("name-call"));
        assert_eq!(report.tests_recommended, 1);
    }

    #[test]
    fn an_added_file_is_recommended_from_the_current_import() {
        let report = run(
            vec![
                with_copies(
                    "src/checkout.ts",
                    missing_copy(),
                    text_copy(CHECKOUT),
                    text_copy(CHECKOUT),
                ),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\n",
                ),
            ],
            vec![added("src/checkout.ts")],
        );
        assert_eq!(
            one(&report, "src/billing.test.ts").class,
            TestStrength::Linked
        );
    }

    #[test]
    fn a_bare_name_match_without_an_import_is_rejected() {
        let report = run(
            vec![
                all(
                    "src/other.ts",
                    "export function placeOrder() { return 1; }\n",
                ),
                all("src/billing.test.ts", "placeOrder();\n"),
            ],
            vec![modified("src/other.ts")],
        );
        assert!(report.recommendations.is_empty());
        assert!(report
            .rejections
            .iter()
            .any(|r| { r.class == "inferred" && r.message.contains("not a recommendation") }));
        assert!(report
            .recommendations
            .iter()
            .all(|row| row.class != TestStrength::Linked));
    }

    #[test]
    fn the_same_basename_in_another_directory_is_not_enough() {
        let report = run(
            vec![
                all(
                    "src/billing/format.ts",
                    "export function formatMoney() { return 1; }\n",
                ),
                all("tests/format.test.ts", "it(\"money\", () => {});\n"),
            ],
            vec![modified("src/billing/format.ts")],
        );
        assert!(
            report.recommendations.is_empty(),
            "{:?}",
            report.recommendations
        );
        assert!(report
            .rejections
            .iter()
            .any(|r| r.path == "tests/format.test.ts"));
    }

    #[test]
    fn a_staged_import_is_kept_when_the_working_tree_lacks_it() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                with_copies(
                    "src/billing.test.ts",
                    text_copy("it(\"no\", () => {});\n"),
                    text_copy("import { placeOrder } from \"./checkout\";\n"),
                    text_copy("it(\"no\", () => {});\n"),
                ),
            ],
            vec![staged_modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row
            .reasons
            .iter()
            .any(|r| { r.relationship == "direct-import" && r.source == "index" && r.staged }));
    }

    #[test]
    fn a_working_tree_import_is_kept_when_the_index_lacks_it() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                with_copies(
                    "src/billing.test.ts",
                    text_copy("it(\"no\", () => {});\n"),
                    text_copy("it(\"no\", () => {});\n"),
                    text_copy("import { placeOrder } from \"./checkout\";\n"),
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row.reasons.iter().any(|r| {
            r.relationship == "direct-import" && r.source == "working-tree" && !r.staged
        }));
    }

    #[test]
    fn a_deleted_test_file_is_reported_and_cannot_be_run() {
        let report = run(
            vec![with_copies(
                "src/checkout.test.ts",
                text_copy("it(\"pays\", () => {});\n"),
                missing_copy(),
                missing_copy(),
            )],
            vec![deleted("src/checkout.test.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        assert!(row
            .reasons
            .iter()
            .any(|r| r.message.contains("cannot be run")));
        assert_eq!(report.tests_executed, 0);
        assert_eq!(row.availability, "deleted");
        assert_eq!(report.tests_recommended, 0);
        assert_eq!(report.tests_gaps, 1);
        assert_eq!(report.outcome, "unknown");
        assert!(!report
            .outcome_note
            .contains("existing tests the evidence connects"));
    }

    #[test]
    fn an_unreadable_changed_test_is_a_gap() {
        let report = run(
            vec![with_copies(
                "src/checkout.test.ts",
                text_copy("it(\"pays\", () => {});\n"),
                gap_copy("the file is a symlink and was not followed"),
                gap_copy("the file is a symlink and was not followed"),
            )],
            vec![modified("src/checkout.test.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        assert_eq!(row.availability, "unavailable");
        assert_eq!(report.tests_recommended, 0);
        assert_eq!(report.tests_gaps, 1);
    }

    #[test]
    fn a_filename_convention_is_heuristic_inferred_evidence() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/checkout.test.ts", "it(\"empty\", () => {});\n"),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/checkout.test.ts");
        assert_eq!(row.class, TestStrength::Heuristic);
        assert!(row.reasons.iter().all(|r| r.evidence == Evidence::Inferred));
        assert!(row
            .reasons
            .iter()
            .all(|r| r.evidence != Evidence::StaticAnalysis));
    }

    #[test]
    fn repeated_imports_do_not_create_a_second_recommendation() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\nimport { placeOrder as again } from \"./checkout\";\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert_eq!(report.tests_recommended, 1);
        let row = one(&report, "src/billing.test.ts");
        assert!(
            row.reasons
                .iter()
                .filter(|r| r.relationship == "direct-import")
                .count()
                >= 2
        );
    }

    #[test]
    fn one_test_can_name_two_changed_modules() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/discount.ts", "export function discountFor() { return 1; }\n"),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\nimport { discountFor } from \"./discount\";\n",
                ),
            ],
            vec![modified("src/checkout.ts"), modified("src/discount.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        let changed: BTreeSet<_> = row
            .reasons
            .iter()
            .map(|r| r.changed_path.as_str())
            .collect();
        assert!(changed.contains("src/checkout.ts"));
        assert!(changed.contains("src/discount.ts"));
        assert_eq!(report.tests_recommended, 1);
    }

    #[test]
    fn import_of_a_non_string_is_incomplete_and_not_a_link() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all(
                    "src/billing.test.ts",
                    "export async function load(name) { return import(name); }\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert!(report.recommendations.is_empty());
        assert!(!report.complete);
        assert!(report
            .unsupported
            .iter()
            .any(|row| row.kind == "dynamic-unknown"));
    }

    #[test]
    fn an_unreadable_test_file_is_not_treated_as_absent_coverage() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                with_copies(
                    "src/billing.test.ts",
                    text_copy("import { placeOrder } from \"./checkout\";\n"),
                    gap_copy("the file is a symlink and was not followed"),
                    gap_copy("the file is a symlink and was not followed"),
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert!(report.recommendations.is_empty());
        assert!(!report.complete);
        assert_eq!(report.tests_discovered, 1);
        assert!(report.outcome_note.contains("does not mean"));
    }

    #[test]
    fn tests_with_no_relationship_do_not_mean_none_are_needed() {
        let report = run(
            vec![
                all("src/checkout.ts", CHECKOUT),
                all("src/other.test.ts", "it(\"unrelated\", () => {});\n"),
            ],
            vec![modified("src/checkout.ts")],
        );
        assert!(report.recommendations.is_empty());
        assert_eq!(report.tests_discovered, 1);
        assert!(report
            .outcome_note
            .contains("does not mean no tests are necessary"));
    }

    #[test]
    fn a_body_change_names_the_parsed_function() {
        let report = run(
            vec![
                with_copies(
                    "src/checkout.ts",
                    text_copy("export function placeOrder() { return 1; }\n"),
                    text_copy("export function placeOrder() { return 2; }\n"),
                    text_copy("export function placeOrder() { return 2; }\n"),
                ),
                all(
                    "src/billing.test.ts",
                    "import { placeOrder } from \"./checkout\";\n",
                ),
            ],
            vec![modified("src/checkout.ts")],
        );
        let row = one(&report, "src/billing.test.ts");
        assert!(row
            .reasons
            .iter()
            .any(|r| { r.changed_symbols.iter().any(|s| s.contains("placeOrder")) }));
    }

    #[test]
    fn ranking_is_linked_then_inferred_then_heuristic() {
        let report = run(
            vec![
                all("src/z.ts", "export function zed() { return 1; }\n"),
                all("src/z.test.ts", "import { zed } from \"./z\";\n"),
                all("src/a.ts", "export function aye() { return 1; }\n"),
                all(
                    "src/mid.ts",
                    "import { aye } from \"./a\";\nexport function mid() { return aye(); }\n",
                ),
                all("src/a.test.ts", "import { mid } from \"./mid\";\n"),
                all("src/m.ts", "export function em() { return 1; }\n"),
                all("src/m.test.ts", "it(\"name only\", () => {});\n"),
            ],
            vec![
                modified("src/z.ts"),
                modified("src/a.ts"),
                modified("src/m.ts"),
            ],
        );
        assert_eq!(
            paths_of(&report),
            vec!["src/z.test.ts", "src/a.test.ts", "src/m.test.ts"]
        );
        assert_eq!(report.recommendations[0].class, TestStrength::Linked);
        assert_eq!(report.recommendations[1].class, TestStrength::Inferred);
        assert_eq!(report.recommendations[2].class, TestStrength::Heuristic);
    }

    #[test]
    fn the_same_inputs_produce_the_same_json() {
        let files = vec![
            all("src/checkout.ts", CHECKOUT),
            all("src/checkout.test.ts", CHECKOUT_TEST),
        ];
        let changes = vec![modified("src/checkout.ts")];
        let left = serde_json::to_string(&run(files.clone(), changes.clone())).unwrap();
        let right = serde_json::to_string(&run(files, changes)).unwrap();
        assert_eq!(left, right);
        assert!(left.contains("\"tests_executed\":0"));
    }

    #[test]
    fn convention_keys_match_the_documented_rule() {
        assert_eq!(convention_key("src/checkout.test.ts"), "checkout");
        assert_eq!(convention_key("src/checkout.ts"), "checkout");
        assert_eq!(convention_key("src/__tests__/checkout.test.ts"), "checkout");
        assert_eq!(
            convention_key("tests/billing/format.test.ts"),
            "billing/format"
        );
        assert_eq!(convention_key("src/billing/format.ts"), "billing/format");
        assert_ne!(
            convention_key("tests/format.test.ts"),
            convention_key("src/billing/format.ts")
        );
    }

    struct Labeled {
        name: &'static str,
        relevant: &'static [&'static str],
        report: TestReport,
    }

    fn labeled() -> Vec<Labeled> {
        vec![
            Labeled { name: "direct", relevant: &["src/checkout.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/checkout.test.ts", CHECKOUT_TEST)], vec![modified("src/checkout.ts")]) },
            Labeled { name: "indirect", relevant: &["src/checkout.test.ts"], report: run(vec![all("src/discount.ts", "export function discountFor() { return 1; }\n"), all("src/checkout.ts", "import { discountFor } from \"./discount\";\nexport function placeOrder() { return discountFor(); }\n"), all("src/checkout.test.ts", "import { placeOrder } from \"./checkout\";\nit(\"pays\", () => placeOrder());\n")], vec![modified("src/discount.ts")]) },
            Labeled { name: "two-modules", relevant: &["src/checkout.test.ts", "src/discount.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/discount.ts", "export function discountFor() { return 1; }\n"), all("src/checkout.test.ts", "import { placeOrder } from \"./checkout\";\n"), all("src/discount.test.ts", "import { discountFor } from \"./discount\";\n")], vec![modified("src/checkout.ts"), modified("src/discount.ts")]) },
            Labeled { name: "unrelated-name", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/billing.test.ts", "import { placeOrder } from \"./checkout\";\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "similar-name", relevant: &[], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/checkoutHelper.test.ts", "it(\"no\", () => {});\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "shared-util", relevant: &["src/a.test.ts", "src/b.test.ts"], report: run(vec![all("src/util.ts", "export function util() { return 1; }\n"), all("src/a.test.ts", "import { util } from \"./util\";\n"), all("src/b.test.ts", "import { util } from \"./util\";\n")], vec![modified("src/util.ts")]) },
            Labeled { name: "deleted", relevant: &["src/billing.test.ts"], report: run(vec![with_copies("src/checkout.ts", text_copy(CHECKOUT), missing_copy(), missing_copy()), all("src/billing.test.ts", "import { placeOrder } from \"./checkout\";\n")], vec![deleted("src/checkout.ts")]) },
            Labeled { name: "renamed", relevant: &["src/pay.test.ts"], report: run(vec![with_copies("src/checkout.ts", text_copy(CHECKOUT), missing_copy(), missing_copy()), with_copies("src/billing.ts", missing_copy(), text_copy(CHECKOUT), text_copy(CHECKOUT)), all("src/pay.test.ts", "import { placeOrder } from \"./checkout\";\n")], vec![renamed("src/checkout.ts", "src/billing.ts")]) },
            Labeled { name: "dynamic", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/billing.test.ts", "export async function load() { return import(\"./checkout\"); }\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "alias", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/billing.test.ts", "import { placeOrder } from \"@/checkout\";\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "cycle", relevant: &["src/a.test.ts"], report: run(vec![all("src/a.ts", "import { b } from \"./b\";\nexport function a() { return b(); }\n"), all("src/b.ts", "import { a } from \"./a\";\nexport function b() { return 1; }\n"), all("src/a.test.ts", "import { a } from \"./a\";\nit(\"runs\", () => { a(); });\n")], vec![modified("src/b.ts")]) },
            Labeled { name: "changed-test", relevant: &["src/checkout.test.ts"], report: run(vec![all("src/checkout.test.ts", "it(\"pays\", () => {});\n")], vec![modified("src/checkout.test.ts")]) },
            Labeled { name: "no-tests", relevant: &[], report: run(vec![all("src/checkout.ts", CHECKOUT)], vec![modified("src/checkout.ts")]) },
            Labeled { name: "depth", relevant: &["src/top.test.ts"], report: run(vec![all("src/top.test.ts", "import { a } from \"./a\";\n"), all("src/a.ts", "import { b } from \"./b\";\nexport function a() { return b(); }\n"), all("src/b.ts", "import { c } from \"./c\";\nexport function b() { return c(); }\n"), all("src/c.ts", "import { changed } from \"./changed\";\nexport function c() { return changed(); }\n"), all("src/changed.ts", "export function changed() { return 1; }\n")], vec![modified("src/changed.ts")]) },
            Labeled { name: "require", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/billing.test.ts", "const checkout = require(\"./checkout\");\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "misleading", relevant: &["src/checkout.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/checkout.test.ts", CHECKOUT_TEST), all("src/checkoutHelper.test.ts", "it(\"no\", () => {});\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "added", relevant: &["src/billing.test.ts"], report: run(vec![with_copies("src/checkout.ts", missing_copy(), text_copy(CHECKOUT), text_copy(CHECKOUT)), all("src/billing.test.ts", "import { placeOrder } from \"./checkout\";\n")], vec![added("src/checkout.ts")]) },
            Labeled { name: "name-collision", relevant: &[], report: run(vec![all("src/other.ts", "export function placeOrder() { return 1; }\n"), all("src/billing.test.ts", "placeOrder();\n")], vec![modified("src/other.ts")]) },
            Labeled { name: "basename-trap", relevant: &[], report: run(vec![all("src/billing/format.ts", "export function formatMoney() { return 1; }\n"), all("tests/format.test.ts", "it(\"money\", () => {});\n")], vec![modified("src/billing/format.ts")]) },
            Labeled { name: "staged", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), with_copies("src/billing.test.ts", text_copy("it(\"no\", () => {});\n"), text_copy("import { placeOrder } from \"./checkout\";\n"), text_copy("it(\"no\", () => {});\n"))], vec![staged_modified("src/checkout.ts")]) },
            Labeled { name: "worktree", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), with_copies("src/billing.test.ts", text_copy("it(\"no\", () => {});\n"), text_copy("it(\"no\", () => {});\n"), text_copy("import { placeOrder } from \"./checkout\";\n"))], vec![modified("src/checkout.ts")]) },
            Labeled { name: "heuristic", relevant: &["src/checkout.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/checkout.test.ts", "it(\"empty\", () => {});\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "deleted-test", relevant: &["src/checkout.test.ts"], report: run(vec![with_copies("src/checkout.test.ts", text_copy("it(\"pays\", () => {});\n"), missing_copy(), missing_copy())], vec![deleted("src/checkout.test.ts")]) },
            Labeled { name: "dynamic-unknown", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), all("src/billing.test.ts", "export async function load(name) { return import(name); }\n")], vec![modified("src/checkout.ts")]) },
            Labeled { name: "unreadable", relevant: &["src/billing.test.ts"], report: run(vec![all("src/checkout.ts", CHECKOUT), with_copies("src/billing.test.ts", text_copy("import { placeOrder } from \"./checkout\";\n"), gap_copy("the file is a symlink and was not followed"), gap_copy("the file is a symlink and was not followed"))], vec![modified("src/checkout.ts")]) },
        ]
    }

    #[test]
    fn benchmark_measures_precision_recall_and_f1() {
        let rows = labeled();
        let mut tp = 0usize;
        let mut fp = 0usize;
        let mut fns = 0usize;
        let mut by_class = BTreeMap::new();
        for row in &rows {
            assert_eq!(row.report.tests_executed, 0, "{}", row.name);
            let recommended: BTreeSet<&str> = row
                .report
                .recommendations
                .iter()
                .map(|r| r.path.as_str())
                .collect();
            let relevant: BTreeSet<&str> = row.relevant.iter().copied().collect();
            for path in recommended.intersection(&relevant) {
                tp += 1;
                let class = row
                    .report
                    .recommendations
                    .iter()
                    .find(|r| r.path == *path)
                    .unwrap()
                    .class
                    .label();
                *by_class.entry(class).or_insert(0usize) += 1;
            }
            fp += recommended.difference(&relevant).count();
            fns += relevant.difference(&recommended).count();
        }
        let precision = tp as f64 / (tp + fp) as f64;
        let recall = tp as f64 / (tp + fns) as f64;
        let f1 = if precision + recall == 0.0 {
            0.0
        } else {
            2.0 * precision * recall / (precision + recall)
        };
        assert_eq!(
            (tp, fp, fns),
            (18, 0, 5),
            "tp {tp} fp {fp} fn {fns} precision {precision:.4} recall {recall:.4} f1 {f1:.4} classes {by_class:?}"
        );
        assert!(precision > 0.99);
        assert!(
            recall < 0.95,
            "recall {recall:.4} should stay below 1 on this corpus"
        );
        assert!((f1 - (36.0 / 41.0)).abs() < 0.0001, "{f1:.4}");
        assert_eq!(by_class.get("linked").copied().unwrap_or(0), 15);
        assert_eq!(by_class.get("inferred").copied().unwrap_or(0), 2);
        assert_eq!(by_class.get("heuristic").copied().unwrap_or(0), 1);

        let deleted_test = rows.iter().find(|row| row.name == "deleted-test").unwrap();
        assert_eq!(deleted_test.report.tests_recommended, 0);
        assert_eq!(deleted_test.report.tests_gaps, 1);
        assert!(deleted_test
            .report
            .recommendations
            .iter()
            .any(|row| row.path == "src/checkout.test.ts" && row.availability == "deleted"));
        let mut runnable_tp = 0usize;
        let mut runnable_fp = 0usize;
        let mut runnable_fn = 0usize;
        let mut runnable_class = BTreeMap::new();
        for row in &rows {
            let recommended: BTreeSet<&str> = row
                .report
                .recommendations
                .iter()
                .filter(|item| item.availability == "present")
                .map(|item| item.path.as_str())
                .collect();
            let relevant: BTreeSet<&str> = row.relevant.iter().copied().collect();
            for path in recommended.intersection(&relevant) {
                runnable_tp += 1;
                let class = row
                    .report
                    .recommendations
                    .iter()
                    .find(|item| item.path == *path)
                    .unwrap()
                    .class
                    .label();
                *runnable_class.entry(class).or_insert(0usize) += 1;
            }
            runnable_fp += recommended.difference(&relevant).count();
            runnable_fn += relevant.difference(&recommended).count();
        }
        assert_eq!((runnable_tp, runnable_fp, runnable_fn), (17, 0, 6));
        assert_eq!(runnable_class.get("linked").copied().unwrap_or(0), 14);
        assert_eq!(runnable_class.get("inferred").copied().unwrap_or(0), 2);
        assert_eq!(runnable_class.get("heuristic").copied().unwrap_or(0), 1);
    }
}
