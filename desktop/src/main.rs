//! Tracemark desktop: a window over `tracemark_index`. Like the CLI and the
//! MCP server it does no analysis of its own; each command calls the index.

// No console window behind the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use tauri::State;
use tracemark_index::{
    render_engineering_markdown, Direction, Edge, EngineeringReport, Index, Review, ScanSummary,
    SymbolRow,
};

/// The open project, if any. One project per window.
struct Project(Mutex<Option<Index>>);

/// Lists and edge sets longer than this are cut; the UI says so.
const MAX_ITEMS: usize = 500;

type Reply<T> = Result<T, String>;

fn with_index<T>(
    state: &State<'_, Project>,
    work: impl FnOnce(&mut Index) -> tracemark_index::Result<T>,
) -> Reply<T> {
    let mut guard = state.0.lock().map_err(|e| e.to_string())?;
    let index = guard.as_mut().ok_or("Open a project folder first.")?;
    work(index).map_err(|e| e.to_string())
}

/// Opens (or creates) the index for `path` and scans it.
#[tauri::command]
async fn open_project(path: String, state: State<'_, Project>) -> Reply<ScanSummary> {
    let mut index = Index::open(&PathBuf::from(path)).map_err(|e| e.to_string())?;
    let summary = index.scan().map_err(|e| e.to_string())?;
    *state.0.lock().map_err(|e| e.to_string())? = Some(index);
    Ok(summary)
}

#[derive(Serialize)]
struct Symbols {
    symbols: Vec<SymbolRow>,
    truncated: bool,
    /// Paths the scan could not read. Empty when the result is complete.
    skipped: Vec<String>,
}

/// Symbols whose name contains `query`, after rescanning changed files.
#[tauri::command]
async fn symbols(query: String, state: State<'_, Project>) -> Reply<Symbols> {
    with_index(&state, |index| {
        let summary = index.scan()?;
        let query = query.trim();
        let mut symbols = index.symbols((!query.is_empty()).then_some(query), None)?;
        let truncated = symbols.len() > MAX_ITEMS;
        symbols.truncate(MAX_ITEMS);
        Ok(Symbols {
            symbols,
            truncated,
            skipped: summary.skipped,
        })
    })
}

#[derive(Serialize)]
struct Detail {
    symbol: SymbolRow,
    calls: Vec<Edge>,
    called_by: Vec<Edge>,
    /// Paths the rescan could not read. The symbol itself was found.
    skipped: Vec<String>,
}

/// One symbol and its direct calls in both directions.
#[tauri::command]
async fn symbol_detail(id: String, state: State<'_, Project>) -> Reply<Detail> {
    with_index(&state, |index| {
        // Same as symbol search: do not describe a symbol from an index that
        // no longer matches the files.
        let summary = index.scan()?;
        let symbol = index
            .find(&id)?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| {
                tracemark_index::Error("That symbol is no longer in the index.".into())
            })?;
        let mut calls = index.graph(Some(&id), Direction::Dependencies, 1)?.edges;
        let mut called_by = index.graph(Some(&id), Direction::Dependents, 1)?.edges;
        calls.truncate(MAX_ITEMS);
        called_by.truncate(MAX_ITEMS);
        Ok(Detail {
            symbol,
            calls,
            called_by,
            skipped: summary.skipped,
        })
    })
}

/// Rule-based review of the working tree against `base`.
#[tauri::command]
async fn review(base: String, state: State<'_, Project>) -> Reply<Review> {
    let base = clean_base(&base);
    with_index(&state, |index| index.review(base, 2))
}

#[derive(Serialize)]
struct EvidenceView {
    report: EngineeringReport,
    markdown: String,
    json: String,
}

/// The engineering report for the same baseline the review screen uses.
#[tauri::command]
async fn evidence(base: String, state: State<'_, Project>) -> Reply<EvidenceView> {
    let base = clean_base(&base);
    with_index(&state, |index| {
        let report = index.engineering_report(base, 2)?;
        let markdown = render_engineering_markdown(&report);
        let json = report.to_json()?;
        Ok(EvidenceView {
            report,
            markdown,
            json,
        })
    })
}

/// Save the report the window is showing. Writes only under `.tracemark/`.
#[tauri::command]
async fn save_evidence(markdown: String, json: String, state: State<'_, Project>) -> Reply<String> {
    let path = with_index(&state, |index| {
        index.save_engineering_files(&markdown, &json)
    })?;
    Ok(format!(
        "Saved the report in {}.",
        path.parent()
            .map(|dir| dir.display().to_string())
            .unwrap_or_else(|| ".tracemark".into())
    ))
}

fn clean_base(base: &str) -> &str {
    let base = base.trim();
    if base.is_empty() {
        "HEAD"
    } else {
        base
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Project(Mutex::new(None)))
        .invoke_handler(tauri::generate_handler![
            open_project,
            symbols,
            symbol_detail,
            review,
            evidence,
            save_evidence
        ])
        .run(tauri::generate_context!())
        .expect("Tracemark could not start its window");
}
