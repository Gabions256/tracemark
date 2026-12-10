//! The shared engine: discovery, incremental SQLite index, relationship
//! resolution and queries. CLI, MCP and desktop all go through `Index`.
//!
//! Every row that states a relationship carries its source location (file,
//! line, column), a status and a note saying why. Nothing here is observed
//! at runtime: the strongest call status is `Inferred`.

mod architecture;
mod changes;
mod evidence;
mod guard;
mod html;
mod policy;
mod recommend;
mod review;

use std::collections::{HashMap, HashSet};
use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::Serialize;
use tracemark_domain::{fnv1a_hex, Capabilities, Evidence, FileAnalysis};
use tracemark_parser::LanguageAdapter;

pub use architecture::{ArchitectureRelationship, ArchitectureReport, ArchitectureRule};
pub use changes::{Change, ChangeReport, FileChange, SymbolChange};
pub use evidence::{
    render_engineering_markdown, save_engineering_report, AttentionItem, EngineeringReport,
    REPORT_SCHEMA_VERSION,
};
pub use guard::{GuardFile, GuardFinding, GuardMode, GuardReport};
pub use html::render as render_html;
pub use policy::POLICY_PATH;
pub use recommend::{
    DiscoveredTest, TestCase, TestRecommendation, TestRejection, TestReport, TestStrength,
    UnsupportedRelationship,
};
pub use review::{render_markdown, Finding, Recommendation, Review, Severity, RULES};

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error(format!("index database: {e}"))
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Directories never entered, whatever the ignore files say.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".tracemark",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".venv",
    "venv",
];

const INDEX_DIR: &str = ".tracemark";
/// Project-specific ignore file, same syntax as `.gitignore`.
pub const IGNORE_FILE: &str = ".tracemarkignore";
// 2: export detection and call forms changed, so every file must be reparsed.
// 3: string defaults are redacted; rebuilding drops secrets stored by 2.
// 4: calls store the Rust path qualifier (`Vec` in `Vec::new`). Rebuilding
//    drops links that matched a qualified call on the last name alone.
// 5: `scan_state` records that a scan committed. An empty database is then
//    distinguishable from a scanned project that had no supported files.
/// SQLite cache schema. This is not the engineering-report schema and not the package version.
pub const INDEX_SCHEMA_VERSION: i64 = 5;
const SCHEMA_VERSION: i64 = INDEX_SCHEMA_VERSION;
/// How long a second process waits for a lock before the error is returned.
/// Longer than a momentary lock, shorter than hanging a query on a stuck writer.
const BUSY_TIMEOUT: Duration = Duration::from_secs(1);
/// SQLite's magic header, including the trailing NUL. A shorter read is not a header.
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
/// Names beside `index.db` that SQLite or recovery may open. Checked, not all deleted.
const INDEX_FILE_SUFFIXES: &[&str] = &["", "-journal", "-wal", "-shm", ".recovering"];
/// Deleted when a database is replaced. The recovery lock is not in this list:
/// the process that holds it must not remove that name as if it were a journal.
const REPLACE_SUFFIXES: &[&str] = &["", "-journal", "-wal", "-shm"];
/// Returned when another process holds the recovery lock. The database is unchanged.
const RECOVERY_IN_PROGRESS: &str = "\
index recovery is already in progress; the database was not replaced. \
If no process is recovering, delete .tracemark/index.db.recovering and retry";

const SCHEMA: &str = "
DROP TABLE IF EXISTS diagnostics;
DROP TABLE IF EXISTS calls;
DROP TABLE IF EXISTS imports;
DROP TABLE IF EXISTS symbols;
DROP TABLE IF EXISTS files;
DROP TABLE IF EXISTS scan_state;
CREATE TABLE files (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    language TEXT NOT NULL,
    hash TEXT NOT NULL,
    parse_status TEXT NOT NULL
);
CREATE TABLE symbols (
    id TEXT PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    qualified_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    signature TEXT,
    parameters TEXT NOT NULL,
    exported INTEGER,
    start_line INTEGER NOT NULL,
    start_column INTEGER NOT NULL,
    end_line INTEGER NOT NULL,
    end_column INTEGER NOT NULL
);
CREATE INDEX symbols_name ON symbols(name);
CREATE INDEX symbols_file ON symbols(file_id);
CREATE TABLE imports (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    line INTEGER NOT NULL,
    target_file_id INTEGER REFERENCES files(id) ON DELETE SET NULL
);
CREATE INDEX imports_file ON imports(file_id);
CREATE TABLE calls (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    caller_id TEXT,
    callee TEXT NOT NULL,
    qualifier TEXT,
    form TEXT NOT NULL,
    line INTEGER NOT NULL,
    col INTEGER NOT NULL,
    target_id TEXT,
    status TEXT NOT NULL DEFAULT 'Unresolved',
    note TEXT NOT NULL DEFAULT ''
);
CREATE INDEX calls_caller ON calls(caller_id);
CREATE INDEX calls_target ON calls(target_id);
CREATE TABLE diagnostics (
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    message TEXT NOT NULL,
    line INTEGER NOT NULL,
    col INTEGER NOT NULL
);
CREATE INDEX diagnostics_file ON diagnostics(file_id);
CREATE TABLE scan_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    completed INTEGER NOT NULL
);
";

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct ScanSummary {
    pub files: u64,
    pub reparsed: u64,
    pub unchanged: u64,
    pub removed: u64,
    /// Files with no language adapter.
    pub unsupported: u64,
    pub symbols: u64,
    pub calls: u64,
    pub calls_inferred: u64,
    pub imports: u64,
    pub imports_resolved: u64,
    /// Supported files that could not be read or parsed, and ignore-file
    /// rules that could not be parsed, with the reason.
    pub warnings: Vec<String>,
    /// Directories or files the scan could not read, with the reason. When
    /// this is not empty the index is incomplete: those paths are missing.
    pub skipped: Vec<String>,
}

/// Whether the index still matches the supported files on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IndexFreshness {
    /// True when a supported file was added, edited or removed since the last
    /// scan. Queries that ignore this describe the last scan.
    pub stale: bool,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    /// Paths the walk could not read. The index may be incomplete even when
    /// `stale` is false: a scan skips those paths and says so.
    pub unreadable: Vec<String>,
    /// Supported files stored by the last scan. Zero with `scanned` means the
    /// last scan found no supported files. Zero without `scanned` means the
    /// database was created, replaced or rebuilt and has not been scanned.
    pub indexed_files: u64,
    /// True after a scan transaction has committed on this database.
    pub scanned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SymbolRow {
    pub id: String,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub signature: Option<String>,
    pub parameters: Vec<String>,
    pub exported: Option<bool>,
    pub path: String,
    pub language: String,
    pub start_line: u32,
    pub end_line: u32,
    /// Always `Syntax`: the declaration exists at this position.
    pub evidence: Evidence,
}

/// One call site. `path:line:column` is the evidence for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edge {
    pub from_id: Option<String>,
    pub from: String,
    /// `None` when the call is unresolved; `to` is then the name as written.
    pub to_id: Option<String>,
    pub to: String,
    /// `Inferred` or `Unresolved`. Never observed at runtime.
    pub status: String,
    /// `Inferred` when linked to a symbol. `Syntax` when unresolved: the
    /// only claim left is that the call is written here.
    pub evidence: Evidence,
    pub note: String,
    /// Rust path as written (`Vec` in `Vec::new()`). Absent for other calls.
    /// Present so a reader can see which path was required for the link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qualifier: Option<String>,
    pub path: String,
    pub line: u32,
    pub column: u32,
    /// Hops from the queried symbol, starting at 1.
    pub depth: u32,
}

/// Result of a graph query.
#[derive(Debug, Serialize)]
pub struct Graph {
    pub edges: Vec<Edge>,
    /// More edges matched than the limit; the rest were left out.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Dependencies,
    Dependents,
}

#[derive(Debug, Serialize)]
pub struct Explanation {
    pub symbol: SymbolRow,
    pub summary: String,
    pub calls: Vec<Edge>,
    pub called_by: Vec<Edge>,
    pub limitations: Vec<&'static str>,
}

#[derive(Debug, Serialize)]
pub struct LanguageInfo {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
    pub capabilities: Capabilities,
}

#[derive(Debug, Serialize)]
pub struct ImportRow {
    pub source: String,
    pub line: u32,
    /// Project file the specifier resolves to, when the adapter can tell.
    pub resolved_path: Option<String>,
    /// `StaticAnalysis` when resolved: matched by file-path convention,
    /// without reading tsconfig paths or package exports. Else `Syntax`.
    pub evidence: Evidence,
}

#[derive(Debug, Serialize)]
pub struct DiagnosticRow {
    pub message: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Serialize)]
pub struct FileReport {
    pub path: String,
    pub language: String,
    pub parse_status: String,
    pub symbols: Vec<SymbolRow>,
    pub imports: Vec<ImportRow>,
    pub diagnostics: Vec<DiagnosticRow>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub engine_version: &'static str,
    pub root: String,
    pub generated_at_unix: u64,
    pub languages: Vec<LanguageInfo>,
    pub files: Vec<FileReport>,
    pub calls: Vec<Edge>,
}

const LIMITATIONS: &[&str] = &[
    "Structure only: no AI provider is configured, so this does not say what the code does.",
    "Calls are linked by name. `Inferred` means exactly one candidate matched, not that it runs.",
    "`Unresolved` calls may target libraries, built-ins, or code reached dynamically.",
    "`x.f()` is linked only when the receiver is `this` or `self`. Other member calls stay `Unresolved`.",
    "Rust `Type::f()` is linked only when `Type` is the indexed owner of that symbol. Library paths (`Vec::new`), `use` aliases and longer paths (`crate::mod::f` when the owner is only `mod`) stay unresolved.",
    "JSX such as `<Card />` is not read as a call, so a React component used only in JSX shows no callers.",
    "Rust `Self::f()` is linked only when the caller is a method and `f` has that method's owner. `Self` in a free function, a module function or a function nested inside a method stays unresolved.",
    "Rust calls written inside macros (`println!`, `assert!`, ...) are not seen at all.",
    "Python `K()` is not linked to class `K`: constructor calls stay `Unresolved`.",
    "String default values in signatures are shown as \"<redacted>\". Other defaults are shown as written.",
    "Callers that use dynamic dispatch, reflection or string lookups are not found.",
];

const SYMBOL_SELECT: &str = "SELECT s.id, s.name, s.qualified_name, s.kind, s.signature, \
     s.parameters, s.exported, f.path, s.start_line, s.end_line, f.language \
     FROM symbols s JOIN files f ON f.id = s.file_id";

const EDGE_SELECT: &str = "SELECT c.caller_id, COALESCE(cs.qualified_name, '<file scope>'), \
     c.target_id, COALESCE(ts.qualified_name, c.callee), c.status, c.note, f.path, c.line, c.col, \
     c.qualifier \
     FROM calls c JOIN files f ON f.id = c.file_id \
     LEFT JOIN symbols cs ON cs.id = c.caller_id \
     LEFT JOIN symbols ts ON ts.id = c.target_id";

/// Bound on edges returned by one graph query.
const MAX_EDGES: usize = 5000;

pub struct Index {
    conn: Connection,
    root: PathBuf,
}

impl Index {
    /// True if `root` has a regular index file. A symbolic link does not count:
    /// `is_file` would follow it and report a database that open will refuse.
    pub fn exists(root: &Path) -> bool {
        std::fs::symlink_metadata(root.join(INDEX_DIR).join("index.db"))
            .is_ok_and(|meta| meta.is_file())
    }

    /// Opens the index under `root/.tracemark`, creating it if needed.
    pub fn open(root: &Path) -> Result<Self> {
        if !root.is_dir() {
            return Err(Error(format!("{} is not a directory", root.display())));
        }
        let dir = root.join(INDEX_DIR);
        // A symlink here would make the index write outside the project.
        require_directory_or_absent(&dir)?;
        std::fs::create_dir_all(&dir)?;
        // Keeps the index out of the scanned project's version control.
        // `exists` follows links, so a dangling `.gitignore` would be created
        // at the link target. Create the file only when that name is absent.
        ensure_index_gitignore(&dir)?;
        let db_path = dir.join("index.db");
        refuse_index_sidecars(&db_path)?;
        let (mut conn, version) = open_database(&db_path)?;
        // shortcut: the index is a rebuildable cache, so a schema change
        // drops it instead of migrating. Add real migrations once the
        // index holds anything a rescan cannot recreate.
        ensure_schema(&mut conn, version)?;
        Ok(Self {
            conn,
            root: root.to_path_buf(),
        })
    }

    /// Brings the index in line with the files on disk. Only files whose
    /// content hash changed are reparsed. One transaction: an interrupted
    /// scan leaves the previous index intact.
    pub fn scan(&mut self) -> Result<ScanSummary> {
        let discovered = discover(&self.root)?;
        let mut summary = ScanSummary {
            unsupported: discovered.unsupported,
            warnings: discovered.warnings,
            skipped: discovered.skipped,
            ..ScanSummary::default()
        };

        let tx = self.conn.transaction()?;
        let mut known: HashMap<String, (i64, String)> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT path, id, hash FROM files")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
            for row in rows {
                let (path, entry) = row?;
                known.insert(path, entry);
            }
        }

        for (relative, absolute, adapter) in discovered.found {
            let previous = known.remove(&relative);
            let analysis = std::fs::read(&absolute)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    let hash = content_hash(&bytes);
                    if previous.as_ref().is_some_and(|(_, old)| *old == hash) {
                        return Ok(None);
                    }
                    let source = String::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
                    let analysis = adapter
                        .analyze(&relative, &source)
                        .map_err(|e| e.to_string())?;
                    Ok(Some((analysis, hash)))
                });
            match analysis {
                Ok(None) => {
                    summary.unchanged += 1;
                    continue;
                }
                Ok(Some((analysis, hash))) => {
                    delete_file(&tx, previous)?;
                    summary.warnings.extend(insert_file(&tx, &analysis, &hash)?);
                    summary.reparsed += 1;
                }
                Err(reason) => {
                    // Drop any stale entry rather than keep describing a
                    // file we can no longer read.
                    delete_file(&tx, previous)?;
                    summary.warnings.push(format!("{relative}: {reason}"));
                }
            }
        }
        for (_, entry) in known {
            delete_file(&tx, Some(entry))?;
            summary.removed += 1;
        }

        resolve(&tx)?;

        // COUNT(*) is never negative.
        let count = |sql: &str| tx.query_row(sql, [], |r| Ok(r.get::<_, i64>(0)? as u64));
        summary.files = count("SELECT COUNT(*) FROM files")?;
        summary.symbols = count("SELECT COUNT(*) FROM symbols")?;
        summary.calls = count("SELECT COUNT(*) FROM calls")?;
        summary.calls_inferred = count("SELECT COUNT(*) FROM calls WHERE target_id IS NOT NULL")?;
        summary.imports = count("SELECT COUNT(*) FROM imports")?;
        summary.imports_resolved =
            count("SELECT COUNT(*) FROM imports WHERE target_file_id IS NOT NULL")?;
        // Same transaction as the file rows, so a crash cannot leave an empty
        // database marked as a finished scan, or a finished scan unmarked.
        tx.execute(
            "INSERT INTO scan_state (id, completed) VALUES (1, 1) \
             ON CONFLICT(id) DO UPDATE SET completed = 1",
            [],
        )?;
        tx.commit()?;
        Ok(summary)
    }

    /// Compares indexed file hashes with the bytes on disk. Does not reparse.
    /// A stale result means a query would describe the last scan, not the
    /// current files. Content hashes are used, not modification times.
    pub fn freshness(&self) -> Result<IndexFreshness> {
        let discovered = discover(&self.root)?;
        let mut known: HashMap<String, String> = HashMap::new();
        {
            let mut stmt = self.conn.prepare("SELECT path, hash FROM files")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            for row in rows {
                let (path, hash): (String, String) = row?;
                known.insert(path, hash);
            }
        }
        let indexed_files = known.len() as u64;
        let mut added = Vec::new();
        let mut changed = Vec::new();
        for (relative, absolute, _) in &discovered.found {
            match known.remove(relative) {
                None => added.push(relative.clone()),
                Some(old) => match std::fs::read(absolute) {
                    Ok(bytes) if content_hash(&bytes) == old => {}
                    _ => changed.push(relative.clone()),
                },
            }
        }
        let mut removed: Vec<String> = known.into_keys().collect();
        added.sort();
        changed.sort();
        removed.sort();
        let scanned = self
            .conn
            .query_row("SELECT completed FROM scan_state WHERE id = 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
            .is_some_and(|completed| completed != 0);
        Ok(IndexFreshness {
            stale: !added.is_empty() || !changed.is_empty() || !removed.is_empty(),
            added,
            changed,
            removed,
            unreadable: discovered.skipped,
            indexed_files,
            scanned,
        })
    }

    /// Symbols whose name contains `query`, optionally of one kind.
    pub fn symbols(&self, query: Option<&str>, kind: Option<&str>) -> Result<Vec<SymbolRow>> {
        let sql = format!(
            "{SYMBOL_SELECT} WHERE (?1 IS NULL OR instr(lower(s.name), lower(?1)) > 0) \
             AND (?2 IS NULL OR s.kind = ?2 COLLATE NOCASE) ORDER BY f.path, s.start_line"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![query, kind], symbol_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Symbols matching an id, qualified name or plain name exactly.
    pub fn find(&self, name: &str) -> Result<Vec<SymbolRow>> {
        let sql = format!(
            "{SYMBOL_SELECT} WHERE s.id = ?1 OR s.qualified_name = ?1 OR s.name = ?1 \
             ORDER BY f.path, s.start_line"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([name], symbol_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn edges(&self, filter: &str, id: Option<&str>, depth: u32) -> Result<Vec<Edge>> {
        let sql = format!("{EDGE_SELECT} WHERE {filter} ORDER BY f.path, c.line, c.col");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([id], |r| {
            let to_id: Option<String> = r.get(2)?;
            Ok(Edge {
                from_id: r.get(0)?,
                from: r.get(1)?,
                evidence: if to_id.is_some() {
                    Evidence::Inferred
                } else {
                    Evidence::Syntax
                },
                to_id,
                to: r.get(3)?,
                status: r.get(4)?,
                note: r.get(5)?,
                qualifier: r.get(9)?,
                path: r.get(6)?,
                line: r.get(7)?,
                column: r.get(8)?,
                depth,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Call edges. With no symbol: every call site in the project. With a
    /// symbol: what it calls (or what calls it), followed up to `depth` hops.
    pub fn graph(&self, symbol: Option<&str>, direction: Direction, depth: u32) -> Result<Graph> {
        let Some(name) = symbol else {
            return Ok(Graph {
                edges: self.edges("?1 IS NULL", None, 1)?,
                truncated: false,
            });
        };
        let roots = self.find(name)?;
        if roots.is_empty() {
            return Err(Error(format!("no symbol named `{name}` in the index")));
        }
        self.walk(roots.into_iter().map(|s| s.id).collect(), direction, depth)
    }

    /// Follows call edges from symbol ids, up to `depth` hops.
    fn walk(&self, mut frontier: Vec<String>, direction: Direction, depth: u32) -> Result<Graph> {
        let filter = match direction {
            Direction::Dependencies => "c.caller_id = ?1",
            Direction::Dependents => "c.target_id = ?1",
        };
        let mut visited: HashSet<String> = frontier.iter().cloned().collect();
        let mut out = Vec::new();
        for level in 1..=depth.max(1) {
            let mut next = Vec::new();
            for id in &frontier {
                for edge in self.edges(filter, Some(id), level)? {
                    if out.len() == MAX_EDGES {
                        return Ok(Graph {
                            edges: out,
                            truncated: true,
                        });
                    }
                    let onward = match direction {
                        Direction::Dependencies => edge.to_id.clone(),
                        Direction::Dependents => edge.from_id.clone(),
                    };
                    if let Some(onward) = onward {
                        if visited.insert(onward.clone()) {
                            next.push(onward);
                        }
                    }
                    out.push(edge);
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        Ok(Graph {
            edges: out,
            truncated: false,
        })
    }

    /// Deterministic, evidence-only description of each function or method
    /// called `name`. Empty if there is none.
    pub fn explain_function(&self, name: &str) -> Result<Vec<Explanation>> {
        let mut out = Vec::new();
        for symbol in self.find(name)? {
            if symbol.kind != "Function" && symbol.kind != "Method" {
                continue;
            }
            let calls = self.edges("c.caller_id = ?1", Some(&symbol.id), 1)?;
            let called_by = self.edges("c.target_id = ?1", Some(&symbol.id), 1)?;
            let summary = summarize(&symbol, &calls, &called_by);
            out.push(Explanation {
                symbol,
                summary,
                calls,
                called_by,
                limitations: LIMITATIONS.to_vec(),
            });
        }
        Ok(out)
    }

    pub fn report(&self) -> Result<Report> {
        let mut files = Vec::new();
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, language, parse_status FROM files ORDER BY path")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                FileReport {
                    path: r.get(1)?,
                    language: r.get(2)?,
                    parse_status: r.get(3)?,
                    symbols: Vec::new(),
                    imports: Vec::new(),
                    diagnostics: Vec::new(),
                },
            ))
        })?;
        let mut symbols = self.conn.prepare(&format!(
            "{SYMBOL_SELECT} WHERE s.file_id = ?1 ORDER BY s.start_line, s.start_column"
        ))?;
        let mut imports = self.conn.prepare(
            "SELECT i.source, i.line, t.path FROM imports i \
             LEFT JOIN files t ON t.id = i.target_file_id WHERE i.file_id = ?1 ORDER BY i.line",
        )?;
        let mut diagnostics = self.conn.prepare(
            "SELECT message, line, col FROM diagnostics WHERE file_id = ?1 ORDER BY line, col",
        )?;
        for row in rows {
            let (id, mut file) = row?;
            file.symbols = symbols
                .query_map([id], symbol_row)?
                .collect::<rusqlite::Result<_>>()?;
            file.imports = imports
                .query_map([id], |r| {
                    let resolved_path: Option<String> = r.get(2)?;
                    Ok(ImportRow {
                        source: r.get(0)?,
                        line: r.get(1)?,
                        evidence: if resolved_path.is_some() {
                            Evidence::StaticAnalysis
                        } else {
                            Evidence::Syntax
                        },
                        resolved_path,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            file.diagnostics = diagnostics
                .query_map([id], |r| {
                    Ok(DiagnosticRow {
                        message: r.get(0)?,
                        line: r.get(1)?,
                        column: r.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            files.push(file);
        }
        Ok(Report {
            engine_version: env!("CARGO_PKG_VERSION"),
            root: self.root.to_string_lossy().into_owned(),
            generated_at_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            languages: tracemark_parser::adapters()
                .iter()
                .map(|a| LanguageInfo {
                    id: a.language_id(),
                    extensions: a.file_extensions(),
                    capabilities: a.capabilities(),
                })
                .collect(),
            files,
            calls: self.edges("?1 IS NULL", None, 1)?,
        })
    }
}

fn symbol_row(r: &Row) -> rusqlite::Result<SymbolRow> {
    let parameters: String = r.get(5)?;
    Ok(SymbolRow {
        id: r.get(0)?,
        name: r.get(1)?,
        qualified_name: r.get(2)?,
        kind: r.get(3)?,
        signature: r.get(4)?,
        // Written by insert_file as a JSON array; anything else is corruption.
        parameters: serde_json::from_str(&parameters).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
        })?,
        exported: r.get(6)?,
        path: r.get(7)?,
        start_line: r.get(8)?,
        end_line: r.get(9)?,
        language: r.get(10)?,
        evidence: Evidence::Syntax,
    })
}

/// Wording for `exported`. Rust's flag only says a modifier is present.
pub(crate) fn visibility(language: &str, exported: Option<bool>) -> Option<&'static str> {
    Some(match (language, exported?) {
        ("rust", true) => "has a `pub` modifier",
        ("rust", false) => "no `pub` modifier",
        (_, true) => "exported",
        (_, false) => "not exported",
    })
}

fn summarize(symbol: &SymbolRow, calls: &[Edge], called_by: &[Edge]) -> String {
    let visibility = visibility(&symbol.language, symbol.exported)
        .map(|v| format!(", {v}"))
        .unwrap_or_default();
    let mut text = format!(
        "`{}` ({}{visibility}) is declared in {} at lines {}-{}.",
        symbol.qualified_name,
        symbol.kind.to_lowercase(),
        symbol.path,
        symbol.start_line,
        symbol.end_line
    );
    match symbol.parameters.as_slice() {
        [] => text.push_str(" It takes no parameters."),
        params => text.push_str(&format!(
            " It takes {} parameter(s): {}.",
            params.len(),
            params.join(", ")
        )),
    }
    let inferred = calls.iter().filter(|e| e.to_id.is_some()).count();
    text.push_str(&format!(
        " Its body contains {} call site(s): {inferred} linked to a project symbol by name, {} unresolved.",
        calls.len(),
        calls.len() - inferred
    ));
    text.push_str(&format!(
        " {} call site(s) elsewhere in the project are linked to it by name.",
        called_by.len()
    ));
    text
}

type Found = (String, PathBuf, &'static dyn LanguageAdapter);

struct Discovered {
    /// Supported source files, sorted by relative path.
    found: Vec<Found>,
    /// Files no adapter handles. Ignored files are not counted.
    unsupported: u64,
    /// Relative paths counted in `unsupported`, with `/` separators.
    unsupported_paths: Vec<String>,
    /// Ignore-file rules that could not be parsed and were skipped.
    warnings: Vec<String>,
    /// Paths the walk could not read, with the reason.
    skipped: Vec<String>,
}

/// Walks `root`, honouring `.gitignore` and `.tracemarkignore` files inside
/// it. Ignore files above the root, the global git excludes and
/// `.git/info/exclude` are not read, so the same tree gives the same index on
/// every machine. `SKIP_DIRS` are skipped even if an ignore file
/// re-includes them.
fn discover(root: &Path) -> Result<Discovered> {
    let mut out = Discovered {
        found: Vec::new(),
        unsupported: 0,
        unsupported_paths: Vec::new(),
        warnings: Vec::new(),
        skipped: Vec::new(),
    };
    // An unreadable root is a real failure, not a partial result.
    std::fs::read_dir(root).map_err(|e| Error(format!("cannot read {}: {e}", root.display())))?;
    let walker = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .git_ignore(true)
        .require_git(false)
        .add_custom_ignore_filename(IGNORE_FILE)
        // Symlinks are reported as links, never followed, so they cannot
        // escape the root.
        .follow_links(false)
        .filter_entry(|e| {
            !(e.depth() > 0
                && e.file_type().is_some_and(|t| t.is_dir())
                && SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
        })
        .build();
    for entry in walker {
        // A malformed ignore rule is skipped by the walker, which keeps
        // going. Say so instead of silently indexing more than was asked.
        let entry = match entry {
            Ok(entry) => entry,
            // One unreadable directory or file must not abort the whole
            // scan. Skip it and say so, so the result reads as incomplete.
            Err(e) if e.is_io() => {
                out.skipped.push(skipped_path(root, &e));
                continue;
            }
            Err(e) => {
                out.warnings.push(ignore_warning(root, &e));
                continue;
            }
        };
        // Errors from ignore files read on entering a directory arrive
        // attached to that directory's entry.
        if let Some(e) = entry.error() {
            out.warnings.push(ignore_warning(root, e));
        }
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.into_path();
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Some(adapter) = tracemark_parser::adapter_for(extension) else {
            out.unsupported += 1;
            out.unsupported_paths.push(relative);
            continue;
        };
        out.found.push((relative, path, adapter));
    }
    // Walk order is platform-dependent; sort for reproducible results.
    out.found.sort_by(|a, b| a.0.cmp(&b.0));
    out.unsupported_paths.sort();
    Ok(out)
}

/// Relative path and reason for a walk I/O error.
fn skipped_path(root: &Path, e: &ignore::Error) -> String {
    fn path_of(e: &ignore::Error) -> Option<&Path> {
        match e {
            ignore::Error::WithPath { path, .. } => Some(path),
            ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
                path_of(err)
            }
            _ => None,
        }
    }
    let reason = e
        .io_error()
        .map_or_else(|| e.to_string(), ToString::to_string);
    match path_of(e) {
        Some(path) => {
            let relative = path.strip_prefix(root).unwrap_or(path);
            format!(
                "{}: {reason}",
                relative.to_string_lossy().replace('\\', "/")
            )
        }
        None => reason,
    }
}

/// Ignore-file error message with the absolute root path made relative.
fn ignore_warning(root: &Path, e: &ignore::Error) -> String {
    let message = e.to_string();
    let message = match root.to_str() {
        Some(prefix) if !prefix.is_empty() => message.replace(prefix, "."),
        _ => message,
    };
    format!("{message} (rule not applied)")
}

fn delete_file(tx: &Transaction, entry: Option<(i64, String)>) -> Result<()> {
    if let Some((id, _)) = entry {
        tx.execute("DELETE FROM files WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Writes one parsed file. Returns warnings for symbols that could not be
/// stored.
fn insert_file(tx: &Transaction, a: &FileAnalysis, hash: &str) -> Result<Vec<String>> {
    tx.execute(
        "INSERT INTO files (path, language, hash, parse_status) VALUES (?1, ?2, ?3, ?4)",
        params![a.path, a.language, hash, format!("{:?}", a.parse_status)],
    )?;
    let file_id = tx.last_insert_rowid();
    let mut warnings = Vec::new();

    // Ids are 64-bit hashes. A collision with a symbol already stored is
    // astronomically rare, but must cost one symbol, not the whole scan.
    let mut stmt = tx.prepare_cached(
        "INSERT OR IGNORE INTO symbols VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for s in &a.symbols {
        let stored = stmt.execute(params![
            s.id,
            file_id,
            s.name,
            s.qualified_name,
            format!("{:?}", s.kind),
            s.signature,
            serde_json::to_string(&s.parameters)?,
            s.exported,
            s.range.start_line,
            s.range.start_column,
            s.range.end_line,
            s.range.end_column,
        ])?;
        if stored == 0 {
            warnings.push(format!(
                "{}: symbol `{}` not indexed: its id collides with another symbol",
                a.path, s.qualified_name
            ));
        }
    }
    let mut stmt =
        tx.prepare_cached("INSERT INTO imports (file_id, source, line) VALUES (?1, ?2, ?3)")?;
    for i in &a.imports {
        stmt.execute(params![file_id, i.source, i.range.start_line])?;
    }
    let mut stmt = tx.prepare_cached(
        "INSERT INTO calls (file_id, caller_id, callee, qualifier, form, line, col) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for c in &a.calls {
        stmt.execute(params![
            file_id,
            c.caller_id,
            c.callee,
            c.qualifier,
            format!("{:?}", c.form),
            c.range.start_line,
            c.range.start_column,
        ])?;
    }
    let mut stmt = tx.prepare_cached("INSERT INTO diagnostics VALUES (?1, ?2, ?3, ?4)")?;
    for d in &a.diagnostics {
        stmt.execute(params![
            file_id,
            d.message,
            d.range.start_line,
            d.range.start_column
        ])?;
    }
    Ok(warnings)
}

/// TypeScript and JavaScript import and call each other freely.
fn family(language: &str) -> &str {
    match language {
        "typescript" | "javascript" => "script",
        other => other,
    }
}

struct Candidate {
    id: String,
    kind: String,
    qualified_name: String,
    file_id: i64,
    family: String,
}

/// Recomputes every import and call link. Links cross files, so one changed
/// file can change links in files that were not reparsed.
fn resolve(tx: &Transaction) -> Result<()> {
    tx.execute("UPDATE imports SET target_file_id = NULL", [])?;

    let mut files: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT path, id FROM files")?;
        for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (path, id) = row?;
            files.insert(path, id);
        }
    }
    {
        let mut stmt = tx.prepare(
            "SELECT i.id, f.path, f.language, i.source FROM imports i \
             JOIN files f ON f.id = i.file_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut update = tx.prepare("UPDATE imports SET target_file_id = ?1 WHERE id = ?2")?;
        for row in rows {
            let (id, importer, language, source) = row?;
            // Only script adapters declare import resolution.
            if family(&language) != "script" {
                continue;
            }
            if let Some(target) = resolve_script_import(&importer, &source, &files) {
                update.execute(params![target, id])?;
            }
        }
    }

    let mut candidates: HashMap<String, Vec<Candidate>> = HashMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT s.name, s.id, s.kind, s.qualified_name, s.file_id, f.language FROM symbols s \
             JOIN files f ON f.id = s.file_id WHERE s.kind IN ('Function', 'Method', 'Class')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Candidate {
                    id: r.get(1)?,
                    kind: r.get(2)?,
                    qualified_name: r.get(3)?,
                    file_id: r.get(4)?,
                    family: family(&r.get::<_, String>(5)?).to_string(),
                },
            ))
        })?;
        for row in rows {
            let (name, candidate) = row?;
            candidates.entry(name).or_default().push(candidate);
        }
    }

    let mut stmt = tx.prepare(
        "SELECT c.id, c.file_id, f.language, c.callee, c.form, c.qualifier, \
         caller.qualified_name, caller.kind FROM calls c \
         JOIN files f ON f.id = c.file_id \
         LEFT JOIN symbols caller ON caller.id = c.caller_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut update =
        tx.prepare("UPDATE calls SET target_id = ?1, status = ?2, note = ?3 WHERE id = ?4")?;
    for row in rows {
        let (id, file_id, language, callee, form, qualifier, caller_qn, caller_kind) = row?;
        let empty = Vec::new();
        let named = candidates.get(&callee).unwrap_or(&empty);
        let (target, note) = pick(
            named,
            Caller {
                file_id,
                family: family(&language),
                form: &form,
                qualifier: qualifier.as_deref(),
                qualified_name: caller_qn.as_deref(),
                kind: caller_kind.as_deref(),
            },
            &callee,
        );
        let status = if target.is_some() {
            "Inferred"
        } else {
            "Unresolved"
        };
        update.execute(params![target, status, note, id])?;
    }
    Ok(())
}

/// The call being linked, borrowed from the row just read.
struct Caller<'a> {
    file_id: i64,
    family: &'a str,
    form: &'a str,
    qualifier: Option<&'a str>,
    qualified_name: Option<&'a str>,
    kind: Option<&'a str>,
}

/// Links a call to a symbol only when the name leaves exactly one choice.
fn pick<'a>(named: &'a [Candidate], call: Caller<'_>, callee: &str) -> (Option<&'a str>, String) {
    const NO_SYMBOL: &str = "no project symbol with this name (library, built-in or dynamic)";
    let named: Vec<&Candidate> = named.iter().filter(|c| c.family == call.family).collect();
    if call.form == "Member" {
        // `x.f()`: without the type of `x`, a name match is too weak to
        // report. `console.log()` would link to any project `log` method.
        let methods = named.iter().filter(|c| c.kind == "Method").count();
        let note = if methods == 0 {
            NO_SYMBOL.to_string()
        } else {
            format!("receiver is not this/self, so not linked: {methods} method(s) have this name")
        };
        return (None, note);
    }
    if call.form == "Path" {
        // `Vec::new()` must not link to a project function named `new`.
        return pick_path(&named, &call, callee);
    }
    let fits: Vec<&Candidate> = named
        .into_iter()
        .filter(|c| match call.form {
            "Bare" => c.kind == "Function",
            "SelfMember" => c.kind == "Method",
            "New" => c.kind == "Class",
            _ => false,
        })
        .collect();
    let local: Vec<&Candidate> = fits
        .iter()
        .copied()
        .filter(|c| c.file_id == call.file_id)
        .collect();
    match (local.as_slice(), fits.as_slice()) {
        ([one], _) => (
            Some(one.id.as_str()),
            "only symbol with this name in the same file".to_string(),
        ),
        ([_, ..], _) => (
            None,
            format!("ambiguous: {} candidates in the same file", local.len()),
        ),
        ([], [one]) => (
            Some(one.id.as_str()),
            "only symbol with this name in the project".to_string(),
        ),
        ([], []) => (None, NO_SYMBOL.to_string()),
        ([], _) => (
            None,
            format!("ambiguous: {} candidates in the project", fits.len()),
        ),
    }
}

/// Links `path::name` only when `path` is that symbol's indexed owner.
fn pick_path<'a>(
    named: &[&'a Candidate],
    call: &Caller<'_>,
    callee: &str,
) -> (Option<&'a str>, String) {
    let qualifier = call.qualifier.unwrap_or("");
    if qualifier.is_empty() {
        return (
            None,
            "path call has no qualifier, so it is not linked".to_string(),
        );
    }
    // `Self` inside `mod Cart { fn go() { Self::size(); } }` is not the type
    // `Cart`. Only a method has an impl or trait as its owner.
    if qualifier == "Self" && call.kind != Some("Method") {
        return (
            None,
            "`Self` is not inside a method, so it is not linked".to_string(),
        );
    }
    let fits: Vec<&Candidate> = named
        .iter()
        .copied()
        .filter(|c| {
            matches!(c.kind.as_str(), "Function" | "Method")
                && qualifier_matches(qualifier, &c.qualified_name, call.qualified_name, call.kind)
        })
        .collect();
    let local: Vec<&Candidate> = fits
        .iter()
        .copied()
        .filter(|c| c.file_id == call.file_id)
        .collect();
    match (local.as_slice(), fits.as_slice()) {
        ([one], _) => (
            Some(one.id.as_str()),
            format!("path `{qualifier}` matches the owner of the only candidate in the same file"),
        ),
        ([_, ..], _) => (
            None,
            format!(
                "ambiguous: {} candidates in the same file whose owner matches this path",
                local.len()
            ),
        ),
        ([], [one]) => (
            Some(one.id.as_str()),
            format!("path `{qualifier}` matches the owner of the only candidate in the project"),
        ),
        ([], []) if qualifier == "Self" => (
            None,
            format!("`Self` in this method does not match a project symbol called `{callee}`"),
        ),
        ([], []) => (
            None,
            format!(
                "path `{qualifier}` does not name the owner of a project symbol called `{callee}`"
            ),
        ),
        ([], _) => (
            None,
            format!(
                "ambiguous: {} candidates in the project whose owner matches this path",
                fits.len()
            ),
        ),
    }
}

/// True when `qualifier` is exactly the owner encoded in `symbol_qn`.
///
/// `Cart.new` has owner `Cart`. `inner.Cart.new` has owner `inner::Cart`.
/// `Self` uses the caller's owner, and only when that caller is a method.
/// A function inside a module is not a method, so its `Self` does not match
/// a type of the module's name. A longer path such as `crate::inner` does
/// not match an owner of `inner`: module prefixes are not resolved.
pub(crate) fn qualifier_matches(
    qualifier: &str,
    symbol_qn: &str,
    caller_qn: Option<&str>,
    caller_kind: Option<&str>,
) -> bool {
    let owner = owner_segments(symbol_qn);
    if owner.is_empty() {
        return false;
    }
    let want = if qualifier == "Self" {
        if caller_kind != Some("Method") {
            return false;
        }
        let Some(caller) = caller_qn else {
            return false;
        };
        if caller == "<file scope>" {
            return false;
        }
        owner_segments(caller)
    } else {
        path_segments(qualifier)
    };
    !want.is_empty() && want == owner
}

/// Parent of a qualified name, with `.` and `::` both treated as separators.
fn owner_segments(qualified_name: &str) -> Vec<String> {
    let Some((owner, _)) = qualified_name.rsplit_once('.') else {
        return Vec::new();
    };
    path_segments(&owner.replace('.', "::"))
}

/// Segments of a Rust path, with generic arguments removed.
fn path_segments(path: &str) -> Vec<String> {
    let stripped = strip_generics(path);
    stripped
        .split("::")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn strip_generics(path: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in path.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn content_hash(bytes: &[u8]) -> String {
    format!("{}:{}", fnv1a_hex(bytes), bytes.len())
}

/// Why opening the database did not return a connection.
enum OpenFailure {
    /// SQLite says the file is corrupt or not a database.
    Unusable,
    /// `DatabaseBusy` or `DatabaseLocked`. The file is left in place.
    Busy(Error),
    Other(Error),
}

/// Creates the schema when `version` is not current. An exclusive transaction
/// re-reads `user_version` so two processes opening a new or replaced file do
/// not both run `CREATE TABLE`.
fn ensure_schema(conn: &mut Connection, version: i64) -> Result<()> {
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Exclusive)?;
    let current: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current != SCHEMA_VERSION {
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    }
    tx.commit()?;
    Ok(())
}

/// Opens the index database. `secure_delete` overwrites freed pages so a
/// value removed from the index (such as a secret stored by an older
/// version) does not stay readable in the file.
///
/// A file SQLite rejects as corrupt or as not a database is replaced. A
/// locked file is left in place and returned as an error: replacing it
/// could drop a scan another process is writing. Replacement takes an
/// exclusive lock file so two processes cannot delete each other's new
/// database.
fn open_database(path: &Path) -> Result<(Connection, i64)> {
    match open_existing(path) {
        Ok(opened) => Ok(opened),
        Err(OpenFailure::Unusable) => recover_unusable(path),
        Err(OpenFailure::Busy(error)) => Err(error),
        // Two processes opening a garbage file can see "disk I/O" or
        // "readonly" instead of "not a database". Replacement is allowed
        // only when a full 16-byte read shows the file is not SQLite.
        // A missing file, a short read, a permission error or any other
        // I/O error is not that proof, so the file is left alone.
        Err(OpenFailure::Other(error)) if header_allows_replacement(inspect_header(path)) => {
            match recover_unusable(path) {
                Ok(opened) => Ok(opened),
                Err(recovery) if recovery_is_in_progress(&recovery) => Err(recovery),
                Err(_) => Err(error),
            }
        }
        Err(OpenFailure::Other(error)) => Err(error),
    }
}

/// What a header read established. Only `NotSqlite` may be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderCheck {
    /// Sixteen bytes matched `SQLite format 3\0`.
    Sqlite,
    /// Sixteen bytes were read and they are not the SQLite magic.
    NotSqlite,
    Missing,
    /// The file ended before 16 bytes. That is not a SQLite header, and it is
    /// also not a successful identification of some other complete file.
    Incomplete,
    PermissionDenied,
    /// The read failed, or the path is not a regular file. Not proof of anything.
    Io,
}

fn header_allows_replacement(check: HeaderCheck) -> bool {
    matches!(check, HeaderCheck::NotSqlite)
}

/// Reads the header without following a symbolic link. An error from this
/// function is `Io` or `PermissionDenied`, never `NotSqlite`.
fn inspect_header(path: &Path) -> HeaderCheck {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return HeaderCheck::Missing,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return HeaderCheck::PermissionDenied;
        }
        Err(_) => return HeaderCheck::Io,
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => return HeaderCheck::Io,
        Ok(_) => {}
    }
    let mut file = match open_nofollow(path, true, false, false) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return HeaderCheck::Missing,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return HeaderCheck::PermissionDenied;
        }
        Err(_) => return HeaderCheck::Io,
    };
    // The name may have been replaced with a link between the check and the open.
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        || file
            .metadata()
            .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return HeaderCheck::Io;
    }
    let mut header = [0u8; 16];
    match file.read_exact(&mut header) {
        Ok(()) if &header == SQLITE_HEADER => HeaderCheck::Sqlite,
        Ok(()) => HeaderCheck::NotSqlite,
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => HeaderCheck::Incomplete,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            HeaderCheck::PermissionDenied
        }
        Err(_) => HeaderCheck::Io,
    }
}

fn recovery_is_in_progress(error: &Error) -> bool {
    error.0.contains("already in progress")
}

fn open_existing(path: &Path) -> std::result::Result<(Connection, i64), OpenFailure> {
    // Re-check immediately before SQLite opens the file. SQLite follows a
    // symlink itself; this only narrows that window.
    if let Err(error) = refuse_index_sidecars(path) {
        return Err(OpenFailure::Other(error));
    }
    let conn = match Connection::open(path) {
        Ok(conn) => conn,
        Err(error) => return Err(classify_open_error(error)),
    };
    if let Err(error) = conn.busy_timeout(BUSY_TIMEOUT) {
        return Err(classify_open_error(error));
    }
    if let Err(error) = conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;") {
        return Err(classify_open_error(error));
    }
    match conn.query_row("PRAGMA user_version", [], |row| row.get(0)) {
        Ok(version) => Ok((conn, version)),
        Err(error) => Err(classify_open_error(error)),
    }
}

fn classify_open_error(error: rusqlite::Error) -> OpenFailure {
    if is_unusable_database(&error) {
        OpenFailure::Unusable
    } else if is_busy_database(&error) {
        OpenFailure::Busy(error.into())
    } else {
        OpenFailure::Other(error.into())
    }
}

/// Replaces a corrupt database. The guard is held until this returns. A second
/// process that cannot take the lock does not delete the database. The guard
/// deletes the lock file only when that name still refers to its own file.
fn recover_unusable(path: &Path) -> Result<(Connection, i64)> {
    let guard = RecoverGuard::acquire(path)?;
    // The other process may have finished between our first failure and the lock.
    // A disk error on a file that is still not SQLite is the same as "not a
    // database": replace it. A disk error on a real SQLite file is returned.
    // A failed header read is not treated as "not SQLite".
    match open_existing(path) {
        Ok(opened) => return Ok(opened),
        Err(OpenFailure::Unusable) => {}
        Err(OpenFailure::Busy(error)) => return Err(error),
        Err(OpenFailure::Other(_error)) if header_allows_replacement(inspect_header(path)) => {}
        Err(OpenFailure::Other(error)) => return Err(error),
    }
    if !guard.still_owns()? {
        return Err(Error(
            "index recovery lock no longer belongs to this process; the database was not replaced"
                .into(),
        ));
    }
    replace_unusable_database(path)?;
    match open_existing(path) {
        Ok(opened) => Ok(opened),
        Err(OpenFailure::Unusable) => Err(Error(
            "index database was replaced but SQLite still cannot open it".into(),
        )),
        Err(OpenFailure::Busy(error) | OpenFailure::Other(error)) => Err(error),
    }
}

/// Holds the operating-system lock on `index.db.recovering` until dropped.
/// The age of the file is not ownership: a suspended process keeps the lock.
struct RecoverGuard {
    path: PathBuf,
    file: File,
}

impl RecoverGuard {
    fn acquire(db: &Path) -> Result<Self> {
        let path = sibling(db, ".recovering");
        let file = open_recovery_lock(&path)?;
        match file.try_lock() {
            Ok(()) => {
                let guard = Self { path, file };
                // The directory entry must still be the file we locked. If it
                // is not, Drop will not delete whatever is there now.
                if !guard.still_owns()? {
                    return Err(Error(
                        "index recovery lock does not name the file this process opened; \
                         the database was not replaced"
                            .into(),
                    ));
                }
                Ok(guard)
            }
            Err(TryLockError::WouldBlock) => Err(Error(RECOVERY_IN_PROGRESS.into())),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    fn still_owns(&self) -> Result<bool> {
        recovery_lock_is_ours(&self.file, &self.path)
    }
}

impl Drop for RecoverGuard {
    fn drop(&mut self) {
        release_recovery_lock(&self.file, &self.path);
    }
}

fn open_recovery_lock(path: &Path) -> Result<File> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match open_nofollow(path, true, true, true) {
                Ok(file) => Ok(file),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    open_existing_lock(path)
                }
                Err(error) if is_symlink_open_error(&error) => Err(index_symlink_error(path)),
                Err(error) => Err(error.into()),
            }
        }
        Err(error) => Err(error.into()),
        Ok(_) => {
            require_regular_file_or_absent(path)?;
            open_existing_lock(path)
        }
    }
}

fn open_existing_lock(path: &Path) -> Result<File> {
    let file = match open_nofollow(path, true, true, false) {
        Ok(file) => file,
        Err(error) if is_symlink_open_error(&error) => return Err(index_symlink_error(path)),
        Err(error) => return Err(error.into()),
    };
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        || file
            .metadata()
            .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Err(index_symlink_error(path));
    }
    Ok(file)
}

fn is_unusable_database(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(sqlite, _)
            if matches!(
                sqlite.code,
                rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
            )
    )
}

/// Busy and locked come from SQLite's error code. The message text is not
/// consulted: a different error can contain those words.
fn is_busy_database(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(sqlite, _)
            if matches!(
                sqlite.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

fn replace_unusable_database(path: &Path) -> Result<()> {
    let files: Vec<PathBuf> = REPLACE_SUFFIXES
        .iter()
        .map(|suffix| sibling(path, suffix))
        .collect();
    for file in &files {
        require_regular_file_or_absent(file)?;
    }
    for file in &files {
        // Check again immediately before the delete. A symlink that appeared
        // after the first check must not be removed.
        match std::fs::symlink_metadata(file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(meta) if meta.file_type().is_symlink() => return Err(index_symlink_error(file)),
            Ok(meta) if !meta.is_file() => {
                return Err(Error(format!(
                    "refusing to replace non-file {}",
                    file.display()
                )));
            }
            Ok(_) => match std::fs::remove_file(file) {
                // The other process, or an earlier pass, already removed it.
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
                Ok(()) => {}
            },
        }
    }
    Ok(())
}

/// `.tracemark` must be a real directory. A symlink would store the index
/// outside the project.
fn require_directory_or_absent(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
        Ok(meta) if meta.file_type().is_symlink() => Err(Error(format!(
            "index directory {} is a symbolic link, so it was not opened",
            path.display()
        ))),
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(Error(format!(
            "index directory {} is not a directory",
            path.display()
        ))),
    }
}

/// Index files must be regular files. A symlink is not removed and not followed.
fn require_regular_file_or_absent(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
        Ok(meta) if meta.file_type().is_symlink() => Err(index_symlink_error(path)),
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(Error(format!(
            "index file {} is not a regular file",
            path.display()
        ))),
    }
}

fn index_symlink_error(path: &Path) -> Error {
    Error(format!(
        "index file {} is a symbolic link, so it was not opened or replaced",
        path.display()
    ))
}

fn refuse_index_sidecars(db: &Path) -> Result<()> {
    for suffix in INDEX_FILE_SUFFIXES {
        require_regular_file_or_absent(&sibling(db, suffix))?;
    }
    Ok(())
}

/// Writes `.tracemark/.gitignore` when that name is absent. `create_new`
/// does not follow a symlink that appears at the name, and an existing link
/// is refused rather than written through.
///
/// The old contents `*` also hid `.tracemark/policy.toml`, so a change-guard
/// policy could not be committed. That exact file becomes `*` plus
/// `!policy.toml`. Any other contents are left alone.
fn ensure_index_gitignore(dir: &Path) -> Result<()> {
    let ignore = dir.join(".gitignore");
    match std::fs::symlink_metadata(&ignore) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
        Ok(_) => {
            require_regular_file_or_absent(&ignore)?;
            let mut file = open_nofollow(&ignore, true, false, false)?;
            let mut current = Vec::new();
            file.read_to_end(&mut current)?;
            if current == b"*\n" || current == b"*" {
                let mut file = open_nofollow(&ignore, false, true, false)?;
                file.set_len(0)?;
                file.write_all(INDEX_GITIGNORE.as_bytes())?;
            }
            return Ok(());
        }
    }
    let mut file = match open_nofollow(&ignore, false, true, true) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            require_regular_file_or_absent(&ignore)?;
            return Ok(());
        }
        Err(error) if is_symlink_open_error(&error) => return Err(index_symlink_error(&ignore)),
        Err(error) => return Err(error.into()),
    };
    file.write_all(INDEX_GITIGNORE.as_bytes())?;
    Ok(())
}

/// `*` keeps the index database and other tool files out of git. `!policy.toml`
/// is the exception, so a change-guard policy can be committed.
const INDEX_GITIGNORE: &str = "\
*
!policy.toml
";

fn is_symlink_open_error(error: &std::io::Error) -> bool {
    // `ErrorKind::FilesystemLoop` is still unstable. These values are `ELOOP`.
    // shortcut: replace with `ErrorKind::FilesystemLoop` when it is stable.
    match error.raw_os_error() {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        Some(40) => true,
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly",
        ))]
        Some(62) => true,
        _ => false,
    }
}

/// Opens `path` without following a symlink at the final component.
///
/// shortcut: std has no portable nofollow flag. The values are `O_NOFOLLOW`
/// (Linux `0x20000`, macOS and the BSDs `0x100`) and Windows
/// `FILE_FLAG_OPEN_REPARSE_POINT` (`0x00200000`). A Unix with a different
/// value can still open a link; the metadata check then refuses the write.
fn open_nofollow(path: &Path, read: bool, write: bool, create_new: bool) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(read).write(write);
    if create_new {
        options.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(unix_nofollow_flag());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    options.open(path)
}

#[cfg(unix)]
fn unix_nofollow_flag() -> i32 {
    if cfg!(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly",
    )) {
        0x100
    } else {
        0x20000
    }
}

/// True when `path` is still the regular file `file` has open.
/// False when the name is missing, is a link, or names a different file.
/// An identity the operating system cannot provide is false: the caller must
/// not delete a file it cannot prove it owns.
fn recovery_lock_is_ours(file: &File, path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => return Ok(false),
        Ok(_) => {}
    }
    let Some(ours) = file_id(file) else {
        return Ok(false);
    };
    let opened = match open_nofollow(path, true, false, false) {
        Ok(opened) => opened,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) if is_symlink_open_error(&error) => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if opened
        .metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Ok(false);
    }
    let Some(at_path) = file_id(&opened) else {
        return Ok(false);
    };
    Ok(ours == at_path)
}

fn release_recovery_lock(file: &File, path: &Path) {
    // The check and the delete are not one operation. A name swapped in that
    // gap can be removed. Holding the lock makes that window a race against
    // someone who can already delete files inside `.tracemark`.
    if recovery_lock_is_ours(file, path).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    let _ = file.unlock();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
fn file_id(file: &File) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    let ino = meta.ino();
    if ino == 0 {
        return None;
    }
    Some(FileId {
        dev: meta.dev(),
        ino,
    })
}

#[cfg(windows)]
fn file_id(file: &File) -> Option<FileId> {
    use std::os::windows::io::AsRawHandle;
    // `MetadataExt::file_index` is unstable (`windows_by_handle`). The same
    // fields are read from the open handle. A zero index is not an identity.
    let mut info = unsafe { std::mem::zeroed::<ByHandleFileInformation>() };
    // SAFETY: `file` is open for this call. `info` is a zeroed `repr(C)`
    // struct, and its fields are read only after the call reports success.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return None;
    }
    let ino = (u64::from(info.index_high) << 32) | u64::from(info.index_low);
    if ino == 0 {
        return None;
    }
    Some(FileId {
        dev: u64::from(info.volume_serial),
        ino,
    })
}

#[cfg(not(any(unix, windows)))]
fn file_id(_file: &File) -> Option<FileId> {
    None
}

#[cfg(windows)]
#[repr(C)]
struct ByHandleFileInformation {
    _file_attributes: u32,
    _creation_low: u32,
    _creation_high: u32,
    _access_low: u32,
    _access_high: u32,
    _write_low: u32,
    _write_high: u32,
    volume_serial: u32,
    _size_high: u32,
    _size_low: u32,
    _links: u32,
    index_high: u32,
    index_low: u32,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(
        file: *mut std::ffi::c_void,
        info: *mut ByHandleFileInformation,
    ) -> i32;
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Candidate project paths for a relative script specifier, in the order
/// Node and TypeScript try. `None` when the specifier is not relative or
/// would leave the project root. This does not read tsconfig paths,
/// package exports or a TypeScript program.
pub(crate) fn relative_script_candidates(importer: &str, source: &str) -> Option<Vec<String>> {
    if !source.starts_with('.') {
        return None;
    }
    let mut parts: Vec<&str> = importer.split('/').collect();
    parts.pop();
    for segment in source.split('/') {
        match segment {
            "" | "." => {}
            // Leaving the project root resolves to nothing.
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    let base = parts.join("/");
    const EXTENSIONS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"];
    let mut tries = vec![base.clone()];
    tries.extend(EXTENSIONS.iter().map(|e| format!("{base}.{e}")));
    tries.extend(EXTENSIONS.iter().map(|e| format!("{base}/index.{e}")));
    // TypeScript ESM style: `./x.js` written for `x.ts`.
    if let Some(stem) = base.strip_suffix(".js") {
        tries.push(format!("{stem}.ts"));
        tries.push(format!("{stem}.tsx"));
        tries.push(format!("{stem}.mts"));
        tries.push(format!("{stem}.cts"));
    }
    Some(tries)
}

/// Resolves `./x` or `../x` from `importer` to an indexed file.
fn resolve_script_import(
    importer: &str,
    source: &str,
    files: &HashMap<String, i64>,
) -> Option<i64> {
    relative_script_candidates(importer, source)?
        .iter()
        .find_map(|path| files.get(path).copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracemark_domain::{ParseStatus, SourceRange, Symbol, SymbolKind};

    fn file(path: &str, id: &str) -> FileAnalysis {
        let range = SourceRange {
            start_line: 1,
            start_column: 1,
            end_line: 1,
            end_column: 2,
        };
        FileAnalysis {
            path: path.into(),
            language: "typescript".into(),
            parse_status: ParseStatus::Parsed,
            symbols: vec![Symbol {
                id: id.into(),
                name: "f".into(),
                qualified_name: "f".into(),
                kind: SymbolKind::Function,
                signature: None,
                parameters: Vec::new(),
                signature_digest: None,
                exported: None,
                range,
            }],
            imports: Vec::new(),
            calls: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn colliding_symbol_id_costs_one_symbol_not_the_scan() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let tx = conn.transaction().unwrap();
        assert!(insert_file(&tx, &file("a.ts", "same"), "h1")
            .unwrap()
            .is_empty());
        let warnings = insert_file(&tx, &file("b.ts", "same"), "h2").unwrap();
        assert_eq!(
            warnings,
            ["b.ts: symbol `f` not indexed: its id collides with another symbol"]
        );
        let files: i64 = tx
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(files, 2);
    }

    #[test]
    fn path_owner_match_is_exact() {
        assert!(qualifier_matches("Cart", "Cart.new", None, None));
        assert!(qualifier_matches(
            "inner::Cart",
            "inner.Cart.new",
            None,
            None
        ));
        assert!(qualifier_matches("Cart::<u8>", "Cart.new", None, None));
        assert!(qualifier_matches(
            "Self",
            "Cart.size",
            Some("Cart.new"),
            Some("Method")
        ));
        assert!(!qualifier_matches("Vec", "new", None, None));
        assert!(!qualifier_matches("Vec", "Cart.new", None, None));
        assert!(!qualifier_matches(
            "crate::inner",
            "inner.check",
            None,
            None
        ));
        assert!(!qualifier_matches(
            "Self",
            "Cart.size",
            Some("Bag.new"),
            Some("Method")
        ));
        assert!(!qualifier_matches(
            "Self",
            "new",
            Some("Cart.new"),
            Some("Method")
        ));
        assert!(!qualifier_matches(
            "Self",
            "Cart.size",
            None,
            Some("Method")
        ));
        assert!(!qualifier_matches(
            "Self",
            "Cart.size",
            Some("<file scope>"),
            Some("Method")
        ));
        // A module function has an owner, but it is not an impl.
        assert!(!qualifier_matches(
            "Self",
            "Cart.size",
            Some("Cart.go"),
            Some("Function")
        ));
    }

    #[test]
    fn only_corrupt_or_foreign_files_are_replaced() {
        let unusable = |code| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code,
                    extended_code: 1,
                },
                None,
            )
        };
        assert!(is_unusable_database(&unusable(
            rusqlite::ErrorCode::NotADatabase
        )));
        assert!(is_unusable_database(&unusable(
            rusqlite::ErrorCode::DatabaseCorrupt
        )));
        assert!(!is_unusable_database(&unusable(
            rusqlite::ErrorCode::DatabaseBusy
        )));
        assert!(!is_unusable_database(&unusable(
            rusqlite::ErrorCode::DatabaseLocked
        )));
        assert!(is_busy_database(&unusable(
            rusqlite::ErrorCode::DatabaseBusy
        )));
        assert!(is_busy_database(&unusable(
            rusqlite::ErrorCode::DatabaseLocked
        )));
        assert!(!is_busy_database(&unusable(
            rusqlite::ErrorCode::NotADatabase
        )));
        assert!(matches!(
            classify_open_error(unusable(rusqlite::ErrorCode::DatabaseBusy)),
            OpenFailure::Busy(_)
        ));
        assert!(matches!(
            classify_open_error(unusable(rusqlite::ErrorCode::NotADatabase)),
            OpenFailure::Unusable
        ));
        assert!(matches!(
            classify_open_error(unusable(rusqlite::ErrorCode::SystemIoFailure)),
            OpenFailure::Other(_)
        ));
    }

    #[test]
    fn header_inspection_does_not_treat_a_failed_read_as_not_sqlite() {
        let dir = std::env::temp_dir().join(format!("tracemark-header-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(inspect_header(&dir.join("missing")), HeaderCheck::Missing);
        std::fs::write(dir.join("empty"), b"").unwrap();
        assert_eq!(inspect_header(&dir.join("empty")), HeaderCheck::Incomplete);
        // Fifteen bytes: the magic without its terminating NUL.
        std::fs::write(dir.join("short"), b"SQLite format 3").unwrap();
        assert_eq!(inspect_header(&dir.join("short")), HeaderCheck::Incomplete);
        std::fs::write(dir.join("magic"), b"SQLite format 3\0rest").unwrap();
        assert_eq!(inspect_header(&dir.join("magic")), HeaderCheck::Sqlite);
        std::fs::write(dir.join("other"), b"this is not sqlite!!").unwrap();
        assert_eq!(inspect_header(&dir.join("other")), HeaderCheck::NotSqlite);
        assert!(header_allows_replacement(HeaderCheck::NotSqlite));
        for check in [
            HeaderCheck::Sqlite,
            HeaderCheck::Missing,
            HeaderCheck::Incomplete,
            HeaderCheck::PermissionDenied,
            HeaderCheck::Io,
        ] {
            assert!(!header_allows_replacement(check));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let blocked = dir.join("blocked");
            std::fs::write(&blocked, b"SQLite format 3\0").unwrap();
            let mut perms = std::fs::metadata(&blocked).unwrap().permissions();
            perms.set_mode(0o000);
            std::fs::set_permissions(&blocked, perms).unwrap();
            if std::fs::File::open(&blocked).is_err() {
                assert_eq!(inspect_header(&blocked), HeaderCheck::PermissionDenied);
            }
            let mut perms = std::fs::metadata(&blocked).unwrap().permissions();
            perms.set_mode(0o600);
            std::fs::set_permissions(&blocked, perms).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn releasing_a_recovery_lock_leaves_a_replacement_in_place() {
        let dir =
            std::env::temp_dir().join(format!("tracemark-recover-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("index.db.recovering");
        let file = open_nofollow(&path, true, true, true).unwrap();
        file.try_lock().unwrap();
        assert!(recovery_lock_is_ours(&file, &path).unwrap());
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"replacement").unwrap();
        assert!(!recovery_lock_is_ours(&file, &path).unwrap());
        release_recovery_lock(&file, &path);
        assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn releasing_a_recovery_lock_removes_only_the_owned_file() {
        let dir =
            std::env::temp_dir().join(format!("tracemark-recover-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("index.db.recovering");
        let file = open_nofollow(&path, true, true, true).unwrap();
        file.try_lock().unwrap();
        release_recovery_lock(&file, &path);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
