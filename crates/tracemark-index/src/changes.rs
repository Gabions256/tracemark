//! What changed since a git commit, and what may be affected.
//!
//! Git is run as a read-only subprocess. Changed symbols are found by
//! comparing the source text of the two versions (`Syntax` evidence). The
//! callers that may be affected come from the index and are name matches
//! (`Inferred`). Nothing here says whether a change works or was tested.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use rusqlite::OptionalExtension;
use serde::Serialize;
use tracemark_domain::{Evidence, FileAnalysis, SourceRange, Symbol, SymbolKind};

use crate::{family, Direction, Edge, Error, Index, Result, MAX_EDGES, SKIP_DIRS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Change {
    Added,
    Removed,
    /// Declaration text up to the body, or the parameters, differ.
    SignatureChanged,
    /// Only the text after the signature differs.
    BodyChanged,
}

impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::SignatureChanged => "signature changed",
            Self::BodyChanged => "body changed",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SymbolChange {
    pub qualified_name: String,
    pub kind: String,
    pub change: Change,
    /// Line in the working tree; for a removed symbol, in the base commit.
    pub line: u32,
    /// Always `Syntax`: the two versions of the source text differ here.
    pub evidence: Evidence,
    /// Call sites that may be affected, with their own evidence class.
    /// Changed symbols: callers linked to it, followed `depth` hops.
    /// Removed symbols: call sites that still use its name.
    pub may_affect: Vec<Edge>,
    /// `may_affect` hit the edge limit.
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct FileChange {
    /// Relative to the project root, `/` separated.
    pub path: String,
    /// Set when git reports a rename.
    pub old_path: Option<String>,
    /// `added`, `modified`, `deleted`, `renamed` or `untracked`.
    pub status: &'static str,
    /// False when the file was not parsed; `note` says why.
    pub analysed: bool,
    pub note: Option<String>,
    /// Parser diagnostics in the working-tree version, and in the base.
    pub syntax_errors: u32,
    pub syntax_errors_before: u32,
    pub symbols: Vec<SymbolChange>,
}

#[derive(Debug, Serialize)]
pub struct ChangeReport {
    /// `--base` as given.
    pub base: String,
    /// The commit it resolved to.
    pub base_commit: String,
    pub files: Vec<FileChange>,
    pub limitations: Vec<&'static str>,
}

const LIMITATIONS: &[&str] = &[
    "Changes are found by comparing source text. Whether a change works or is tested is not known.",
    "`may_affect` lists name-matched calls (`Inferred`). `x.f()` callers other than this/self are not found.",
    "A symbol renamed inside a file shows as one removed and one added.",
    "A body change in a method also shows as a body change of its class.",
    "Rust calls inside macros are not seen. Rust and Python imports are not resolved.",
    "Rust `Self::f()` counts only when the caller is a method. A module function's `Self` is not a caller of a type with the module's name.",
    "assume-unchanged and skip-worktree paths are not listed here. A normal diff hides them, so this list is not a complete check of the worktree.",
];

impl Index {
    /// Rescans the project, then compares the working tree with `base`.
    pub fn changes(&mut self, base: &str, depth: u32) -> Result<ChangeReport> {
        let root = self.root.clone();
        let commit = resolve_commit(&root, base)?;

        let mut entries = diff_name_status(&root, &commit, false)?;
        for path in untracked_paths(&root)? {
            entries.push(("untracked", None, path));
        }
        entries.retain(|(_, _, path)| {
            !path.utf8 || !path.text.split('/').any(|part| SKIP_DIRS.contains(&part))
        });
        entries.sort_by(|a, b| a.2.text.cmp(&b.2.text));

        self.scan()?;
        let mut files = Vec::new();
        for (status, old_path, path) in entries {
            if !path.utf8 || old_path.as_ref().is_some_and(|old| !old.utf8) {
                files.push(FileChange {
                    path: path.text,
                    old_path: old_path.map(|old| old.text),
                    status,
                    analysed: false,
                    note: Some("This git path is not valid UTF-8, so it was not opened.".into()),
                    syntax_errors: 0,
                    syntax_errors_before: 0,
                    symbols: Vec::new(),
                });
                continue;
            }
            files.push(self.file_change(
                &root,
                &commit,
                status,
                old_path.map(|old| old.text),
                path.text,
                depth,
            )?);
        }
        Ok(ChangeReport {
            base: base.to_string(),
            base_commit: commit,
            files,
            limitations: LIMITATIONS.to_vec(),
        })
    }

    fn file_change(
        &self,
        root: &Path,
        commit: &str,
        status: &'static str,
        old_path: Option<String>,
        path: String,
        depth: u32,
    ) -> Result<FileChange> {
        let mut change = FileChange {
            path,
            old_path,
            status,
            analysed: false,
            note: None,
            syntax_errors: 0,
            syntax_errors_before: 0,
            symbols: Vec::new(),
        };
        let extension = change.path.rsplit_once('.').map_or("", |(_, e)| e);
        let Some(adapter) = tracemark_parser::adapter_for(extension) else {
            change.note = Some("no language adapter".into());
            return Ok(change);
        };
        let before_path = change
            .old_path
            .clone()
            .unwrap_or_else(|| change.path.clone());
        let before = match status {
            "added" | "untracked" => None,
            _ => Some(git(
                root,
                &["cat-file", "blob", &format!("{commit}:./{before_path}")],
            )?),
        };
        let after = match status {
            "deleted" => None,
            _ => Some(std::fs::read(root.join(&change.path))?),
        };
        let parse = |bytes: Option<Vec<u8>>, path: &str| -> std::result::Result<_, String> {
            let Some(bytes) = bytes else {
                return Ok(None);
            };
            let text = String::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
            // git stores LF; a CRLF checkout would otherwise change every body.
            let text = text.replace("\r\n", "\n");
            let analysis = adapter.analyze(path, &text).map_err(|e| e.to_string())?;
            Ok(Some((analysis, text)))
        };
        let (before, after) = match (parse(before, &before_path), parse(after, &change.path)) {
            (Ok(b), Ok(a)) => (b, a),
            (Err(reason), _) | (_, Err(reason)) => {
                change.note = Some(reason);
                return Ok(change);
            }
        };
        change.analysed = true;
        let errors = |side: &Option<(FileAnalysis, String)>| {
            side.as_ref().map_or(0, |(a, _)| a.diagnostics.len() as u32)
        };
        change.syntax_errors = errors(&after);
        change.syntax_errors_before = errors(&before);

        let old = keyed(before.as_ref());
        let new = keyed(after.as_ref());
        for (key, (symbol, text)) in &new {
            let kind = match old.get(key) {
                None => Change::Added,
                Some((was, _))
                    if was.signature != symbol.signature
                        || was.parameters != symbol.parameters
                        || was.signature_digest != symbol.signature_digest =>
                {
                    Change::SignatureChanged
                }
                Some((_, was_text)) if was_text != text => Change::BodyChanged,
                Some(_) => continue,
            };
            let (may_affect, truncated) = if kind == Change::Added {
                (Vec::new(), false)
            } else {
                let graph = self.walk(vec![symbol.id.clone()], Direction::Dependents, depth)?;
                (graph.edges, graph.truncated)
            };
            change
                .symbols
                .push(symbol_change(symbol, kind, may_affect, truncated));
        }
        let language = after
            .as_ref()
            .or(before.as_ref())
            .map(|(a, _)| a.language.clone())
            .unwrap_or_default();
        for (key, (symbol, _)) in &old {
            if new.contains_key(key) {
                continue;
            }
            let (may_affect, truncated) = self.callers_by_name(symbol, &language)?;
            change.symbols.push(symbol_change(
                symbol,
                Change::Removed,
                may_affect,
                truncated,
            ));
        }
        change
            .symbols
            .sort_by(|a, b| (a.line, &a.qualified_name).cmp(&(b.line, &b.qualified_name)));
        Ok(change)
    }

    /// Call sites whose callee name and form could have meant `symbol`.
    fn callers_by_name(&self, symbol: &Symbol, language: &str) -> Result<(Vec<Edge>, bool)> {
        let forms = match symbol.kind {
            SymbolKind::Function => "'Bare', 'Path'",
            SymbolKind::Method => "'SelfMember', 'Path'",
            SymbolKind::Class => "'New'",
            _ => return Ok((Vec::new(), false)),
        };
        let languages = match family(language) {
            "script" => "'typescript', 'javascript'",
            "rust" => "'rust'",
            _ => "'python'",
        };
        let filter =
            format!("c.callee = ?1 AND c.form IN ({forms}) AND f.language IN ({languages})");
        let edges = self.edges(&filter, Some(&symbol.name), 1)?;
        // A path call is a caller only when its path is this symbol's owner.
        // `Vec::new()` is not a remaining caller of a removed `fn new`.
        // `Self::size()` inside a module is not a caller of a method `size`.
        let mut kept = Vec::new();
        for edge in edges {
            let keep = match edge.qualifier.as_deref() {
                Some(qualifier) => {
                    let caller_kind = match edge.from_id.as_deref() {
                        Some(id) => self.caller_kind(id)?,
                        None => None,
                    };
                    let caller = (edge.from != "<file scope>").then_some(edge.from.as_str());
                    super::qualifier_matches(
                        qualifier,
                        &symbol.qualified_name,
                        caller,
                        caller_kind.as_deref(),
                    )
                }
                None => true,
            };
            if keep {
                kept.push(edge);
            }
        }
        let mut edges = kept;
        let truncated = edges.len() > MAX_EDGES;
        edges.truncate(MAX_EDGES);
        Ok((edges, truncated))
    }

    fn caller_kind(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT kind FROM symbols WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?)
    }
}

fn symbol_change(
    symbol: &Symbol,
    change: Change,
    may_affect: Vec<Edge>,
    truncated: bool,
) -> SymbolChange {
    SymbolChange {
        qualified_name: symbol.qualified_name.clone(),
        kind: format!("{:?}", symbol.kind),
        change,
        line: symbol.range.start_line,
        evidence: Evidence::Syntax,
        may_affect,
        truncated,
    }
}

type Keyed<'a> = HashMap<String, (&'a Symbol, &'a str)>;

/// Symbols keyed by qualified name, kind and occurrence, with their text.
fn keyed(analysis: Option<&(FileAnalysis, String)>) -> Keyed<'_> {
    let mut out = HashMap::new();
    let Some((analysis, text)) = analysis else {
        return out;
    };
    let mut seen: HashMap<String, u32> = HashMap::new();
    for symbol in &analysis.symbols {
        let base = format!("{}\0{:?}", symbol.qualified_name, symbol.kind);
        let n = seen.entry(base.clone()).or_insert(0);
        *n += 1;
        out.insert(format!("{base}\0{n}"), (symbol, slice(text, symbol.range)));
    }
    out
}

/// Source text of a range. Columns are 1-based byte offsets.
fn slice(text: &str, range: SourceRange) -> &str {
    let offset = |line: u32, column: u32| {
        let start: usize = text
            .split_inclusive('\n')
            .take(line.saturating_sub(1) as usize)
            .map(str::len)
            .sum();
        (start + column.saturating_sub(1) as usize).min(text.len())
    };
    let start = offset(range.start_line, range.start_column);
    let end = offset(range.end_line, range.end_column);
    text.get(start..end.max(start)).unwrap_or("")
}

/// A path taken from git. `text` is the original UTF-8 path, or a display
/// form that cannot match a policy pattern when the bytes are not UTF-8.
/// Backslashes are kept. On Unix they are part of the file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitPath {
    pub text: String,
    pub utf8: bool,
}

pub(crate) type DiffEntry = (&'static str, Option<GitPath>, GitPath);

pub(crate) struct ConcealedPath {
    pub path: GitPath,
    /// `assume-unchanged`, `skip-worktree`, or both.
    pub reason: &'static str,
}

/// `cached` compares the index with `commit`. Otherwise the working tree.
pub(crate) fn diff_name_status(root: &Path, commit: &str, cached: bool) -> Result<Vec<DiffEntry>> {
    let mut args = vec![
        "diff",
        "--name-status",
        "-z",
        "-M",
        "--no-ext-diff",
        "--no-textconv",
        "--relative",
    ];
    if cached {
        args.push("--cached");
    }
    args.push(commit);
    args.push("--");
    args.push(".");
    parse_name_status(&git(root, &args)?)
}

pub(crate) fn untracked_paths(root: &Path) -> Result<Vec<GitPath>> {
    let out = git(
        root,
        &[
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--",
            ".",
        ],
    )?;
    Ok(split_z(&out))
}

/// Index paths git will not show in a normal diff.
///
/// `ls-files -v` prints a tag, a space and the path. A lowercase tag means
/// assume-unchanged. `S` means skip-worktree, and `s` means both.
pub(crate) fn concealed_paths(root: &Path) -> Result<Vec<ConcealedPath>> {
    let out = git(root, &["ls-files", "-v", "-z", "--", "."])?;
    let mut paths = Vec::new();
    for record in out.split(|byte| *byte == 0).filter(|part| !part.is_empty()) {
        if record.len() < 3 || record[1] != b' ' {
            return Err(Error(
                "git ls-files -v returned a record this check does not understand, so the check was not treated as complete".into(),
            ));
        }
        let reason = match record[0] {
            b'S' => "skip-worktree",
            b's' => "assume-unchanged and skip-worktree",
            tag if tag.is_ascii_lowercase() => "assume-unchanged",
            _ => continue,
        };
        paths.push(ConcealedPath {
            path: decode_git_path(&record[2..]),
            reason,
        });
    }
    Ok(paths)
}

pub(crate) fn resolve_commit(root: &Path, base: &str) -> Result<String> {
    // An option-like ref would be read by git as a flag.
    if base.is_empty() || base.starts_with('-') {
        return Err(Error(format!("invalid --base `{base}`")));
    }
    let commit = git_text(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{base}^{{commit}}"),
        ],
    )
    .map_err(|_| {
        Error(format!(
            "`{base}` is not a commit in a git repository at {}",
            root.display()
        ))
    })?;
    Ok(commit.trim().to_string())
}

/// True when `ancestor` is an ancestor of `descendant`, including equality.
pub(crate) fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    let output = git_command(root)
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .output()
        .map_err(|e| Error(format!("cannot run git: {e}")))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error(format!(
            "git merge-base: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeEntry {
    pub path: GitPath,
    /// A git symlink (`120000`). The blob is the link text, not file contents.
    pub symlink: bool,
}

/// Every file git has at `commit`. Symlinks are marked and not followed.
pub(crate) fn list_tree(root: &Path, commit: &str) -> Result<Vec<TreeEntry>> {
    let out = git(root, &["ls-tree", "-z", "-r", commit])?;
    let mut entries = Vec::new();
    for part in out.split(|byte| *byte == 0).filter(|part| !part.is_empty()) {
        let Some(tab) = part.iter().position(|byte| *byte == b'\t') else {
            return Err(Error("unexpected git ls-tree output".into()));
        };
        let meta = std::str::from_utf8(&part[..tab]).unwrap_or("");
        let mode = meta.split(' ').next().unwrap_or("");
        if mode == "160000" {
            continue;
        }
        entries.push(TreeEntry {
            path: decode_git_path(&part[tab + 1..]),
            symlink: mode == "120000",
        });
    }
    Ok(entries)
}

/// One stage-0 index entry. A symlink is the link itself, not its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexEntry {
    pub path: GitPath,
    /// The index mode, such as `100644` or `100755`. Not the worktree mode.
    pub mode: String,
    pub symlink: bool,
}

/// Stage-0 paths in the index. Conflict stages are not entries. Their paths
/// are returned so a caller can refuse to treat that gap as a clean deletion.
pub(crate) fn list_index_entries(root: &Path) -> Result<(Vec<IndexEntry>, Vec<GitPath>)> {
    let out = git(root, &["ls-files", "-z", "-s", "--"])?;
    let mut entries = Vec::new();
    let mut conflicts = Vec::new();
    for part in out.split(|byte| *byte == 0).filter(|part| !part.is_empty()) {
        let Some(tab) = part.iter().position(|byte| *byte == b'\t') else {
            return Err(Error("unexpected git ls-files output".into()));
        };
        let meta = std::str::from_utf8(&part[..tab]).unwrap_or("");
        let mut fields = meta.split(' ');
        let mode = fields.next().unwrap_or("");
        let _object = fields.next();
        let stage = fields.next().unwrap_or("0");
        if stage != "0" {
            conflicts.push(decode_git_path(&part[tab + 1..]));
            continue;
        }
        entries.push(IndexEntry {
            path: decode_git_path(&part[tab + 1..]),
            mode: mode.to_string(),
            symlink: mode == "120000",
        });
    }
    Ok((entries, conflicts))
}

pub(crate) fn git_blob(root: &Path, commit: &str, path: &str) -> Result<Option<Vec<u8>>> {
    blob_at(root, &format!("{commit}:./{path}"))
}

/// The staged blob for `path` (`:./path`), not the working-tree bytes.
pub(crate) fn index_blob(root: &Path, path: &str) -> Result<Option<Vec<u8>>> {
    blob_at(root, &format!(":./{path}"))
}

fn blob_at(root: &Path, spec: &str) -> Result<Option<Vec<u8>>> {
    let output = git_command(root)
        .args(["cat-file", "blob", spec])
        .output()
        .map_err(|e| Error(format!("cannot run git: {e}")))?;
    if output.status.success() {
        return Ok(Some(output.stdout));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("does not exist") || stderr.contains("exists on disk, but not in") {
        return Ok(None);
    }
    Err(Error(format!("git cat-file: {}", stderr.trim())))
}

fn parse_name_status(out: &[u8]) -> Result<Vec<DiffEntry>> {
    let malformed = || Error("unexpected git diff output".into());
    let mut parts = split_z(out).into_iter();
    let mut entries = Vec::new();
    while let Some(code) = parts.next() {
        if !code.utf8 {
            return Err(malformed());
        }
        let path = parts.next().ok_or_else(malformed)?;
        entries.push(match code.text.chars().next() {
            Some('A') => ("added", None, path),
            Some('D') => ("deleted", None, path),
            Some('R') => ("renamed", Some(path), parts.next().ok_or_else(malformed)?),
            Some('C') => ("copied", Some(path), parts.next().ok_or_else(malformed)?),
            // M, T (type change) and anything else: compare both sides.
            _ => ("modified", None, path),
        });
    }
    Ok(entries)
}

fn split_z(bytes: &[u8]) -> Vec<GitPath> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(decode_git_path)
        .collect()
}

fn decode_git_path(bytes: &[u8]) -> GitPath {
    // Keep the bytes git stored. Replacing `\` would turn a Unix file name
    // into a different directory. Lossy UTF-8 would let those bytes match a
    // pattern such as `**`.
    match std::str::from_utf8(bytes) {
        Ok(text) => GitPath {
            text: text.to_string(),
            utf8: true,
        },
        Err(_) => {
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            GitPath {
                text: format!("<non-utf8:{hex}>"),
                utf8: false,
            }
        }
    }
}

fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&git(root, args)?).into_owned())
}

fn git_command(root: &Path) -> Command {
    let mut command = Command::new("git");
    // A windowed app (the desktop) would otherwise open a console for every
    // git call. CREATE_NO_WINDOW is 0x08000000. The output is piped either way.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
        .arg("-C")
        .arg(root)
        // fsmonitor is a repository setting that can start another program.
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=false"])
        // Do not rewrite .git/index while reading, and never prompt.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    command
}

/// Runs a read-only git command in `root`. Never through a shell.
pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git_command(root)
        .args(args)
        .output()
        .map_err(|e| Error(format!("cannot run git: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error(format!("git {}: {}", args[0], stderr.trim())));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_uses_one_based_byte_columns() {
        let text = "ab\ncdef\ng";
        let range = SourceRange {
            start_line: 2,
            start_column: 2,
            end_line: 3,
            end_column: 2,
        };
        assert_eq!(slice(text, range), "def\ng");
    }

    #[test]
    fn split_z_drops_the_trailing_terminator() {
        let parts = split_z(b"M\0a b.ts\0");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].text, "M");
        assert!(parts[0].utf8);
        assert_eq!(parts[1].text, "a b.ts");
    }

    #[test]
    fn split_z_keeps_a_literal_backslash_and_rejects_non_utf8() {
        let parts = split_z(b"foo\\bar.ts\0");
        assert_eq!(parts[0].text, "foo\\bar.ts");
        assert!(parts[0].utf8);
        let parts = split_z(b"\xff.ts\0");
        assert!(!parts[0].utf8);
        assert!(parts[0].text.starts_with("<non-utf8:ff"));
        assert!(!parts[0].text.contains('\u{FFFD}'));
    }
}
