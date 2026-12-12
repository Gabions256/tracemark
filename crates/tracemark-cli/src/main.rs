//! Terminal interface. Parsing and presentation only: all analysis is in
//! `tracemark-index`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};

mod mcp;
use tracemark_index::{
    render_engineering_markdown, save_engineering_report, Direction, Edge, GuardReport, Index,
    Review, Severity, TestReport,
};

#[derive(Parser)]
#[command(
    name = "tracemark",
    version,
    about = "Local, evidence-first code intelligence"
)]
struct Cli {
    /// Project root. `symbols`, `graph`, `explain` and `report` read the last
    /// scan and refuse to answer when files have changed since.
    #[arg(long, global = true, default_value = ".")]
    project: PathBuf,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// Answer from the last completed scan even when files have changed.
    /// Warns that those answers may be outdated. Does nothing when no scan
    /// has completed, because there is no snapshot to read.
    #[arg(long, global = true)]
    allow_stale: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Index a project into PATH/.tracemark. Reparses only changed files.
    Scan {
        /// Project root. Defaults to --project.
        path: Option<PathBuf>,
    },
    /// Query indexed symbols.
    Symbols {
        #[command(subcommand)]
        command: SymbolsCommand,
    },
    /// Query call relationships. All links are inferred from names.
    Graph {
        #[command(subcommand)]
        command: GraphCommand,
    },
    /// Describe a symbol from indexed evidence. No AI involved.
    Explain {
        #[command(subcommand)]
        command: ExplainCommand,
    },
    /// Symbols changed since a git commit, and callers that may be affected.
    /// Rescans the project first. Runs git read-only.
    Changes {
        /// Commit to compare the working tree with.
        #[arg(long, default_value = "HEAD")]
        base: String,
        /// Caller hops to follow from each changed symbol.
        #[arg(long, default_value_t = 1)]
        depth: u32,
    },
    /// Compare the working tree with the trusted change-guard policy,
    /// including architecture rules in that same file. An in-scope path is
    /// not proof the change is correct. Nothing is run, built or tested.
    /// Warns unless the trusted policy sets `enforce`.
    Guard {
        /// Commit whose policy is trusted. When omitted, the baseline is
        /// discovered from the repository. That is not independent owner
        /// approval, and enforce is not applied. Pass the full commit id to
        /// pin the comparison.
        #[arg(long)]
        base: Option<String>,
    },
    /// Recommend existing JavaScript and TypeScript tests for a change.
    /// Does not run tests, install dependencies, or read test results.
    /// Tests executed: 0. A recommendation is not coverage.
    Tests {
        /// Commit to compare the working tree with.
        #[arg(long, default_value = "HEAD")]
        base: String,
    },
    /// Review the change since a git commit: findings from fixed rules, the
    /// trusted change-guard and architecture policy, and a recommendation.
    /// Structure only: nothing is run, built or tested.
    Review {
        /// Commit to compare the working tree with.
        #[arg(long, default_value = "HEAD")]
        base: String,
        /// Caller hops to follow from each changed symbol.
        #[arg(long, default_value_t = 2)]
        depth: u32,
        /// Print Markdown for a pull-request comment.
        #[arg(long)]
        markdown: bool,
        /// Exit with code 3 when a finding at or above this severity exists.
        #[arg(long, value_enum, default_value = "never")]
        fail_on: FailOn,
    },
    /// One engineering evidence report: the existing review plus source identity.
    /// Does not run tests. `--save` writes Markdown and JSON under `.tracemark/`.
    Evidence {
        /// Commit to compare the working tree with.
        #[arg(long, default_value = "HEAD")]
        base: String,
        /// Caller hops to follow from each changed symbol.
        #[arg(long, default_value_t = 2)]
        depth: u32,
        /// `markdown` or `json`. `--json` also selects JSON.
        #[arg(long, value_enum, default_value = "markdown")]
        format: EvidenceFormat,
        /// Write `.tracemark/engineering-report.md` and `.json`. Nothing is published.
        #[arg(long)]
        save: bool,
        /// Exit with code 3 when enforcement blocks, or a finding is at or above this severity.
        #[arg(long, value_enum, default_value = "never")]
        fail_on: FailOn,
    },
    /// Serve AI coding agents over MCP (JSON-RPC on stdin and stdout) for
    /// the project given by --project.
    Mcp,
    /// Print a project report to stdout.
    Report {
        #[arg(long, value_enum, default_value = "html")]
        format: Format,
    },
}

#[derive(Subcommand)]
enum SymbolsCommand {
    /// List symbols, optionally filtered by a name fragment.
    List {
        query: Option<String>,
        /// Function, Method, Class, Struct, Interface, Trait, Module, Enum or TypeAlias.
        #[arg(long)]
        kind: Option<String>,
    },
}

#[derive(Subcommand)]
enum GraphCommand {
    /// What a symbol calls. Without a symbol: every call site.
    Dependencies {
        /// Name, qualified name or id.
        symbol: Option<String>,
        /// Hops to follow.
        #[arg(long, default_value_t = 1)]
        depth: u32,
    },
    /// What calls a symbol. Without a symbol: every call site.
    Dependents {
        /// Name, qualified name or id.
        symbol: Option<String>,
        /// Hops to follow.
        #[arg(long, default_value_t = 1)]
        depth: u32,
    },
}

#[derive(Subcommand)]
enum ExplainCommand {
    /// Explain a function or method by name, qualified name or id.
    Function { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum FailOn {
    Never,
    Blocker,
    High,
    Medium,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Html,
    Json,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum EvidenceFormat {
    Markdown,
    Json,
}

fn print_json<T: serde::Serialize>(value: &T) -> tracemark_index::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn print_guard(report: &GuardReport) {
    let short = report.base_commit.get(..7).unwrap_or(&report.base_commit);
    println!(
        "Change guard compared the working tree with {} ({short}).",
        report.base
    );
    println!(
        "Baseline trust: {}. Enforcement applied: {}.",
        report.baseline_trust,
        if report.enforcement_applied {
            "yes"
        } else {
            "no"
        }
    );
    println!("{}.", report.summary());
    if report.files.is_empty() {
        println!("No changed files.");
    }
    for file in &report.files {
        match &file.old_path {
            Some(old) => println!(
                "\n{} {old} -> {}  [{}]",
                file.status, file.path, file.classification
            ),
            None => println!("\n{} {}  [{}]", file.status, file.path, file.classification),
        }
        if file.staged {
            println!("  staged");
        }
        if !file.note.is_empty() {
            println!("  {}", file.note);
        }
    }
    for finding in &report.findings {
        println!(
            "\n{:<8} {}  {}  [{}]",
            finding.severity.label().to_uppercase(),
            finding.rule,
            finding.path,
            finding.evidence.label()
        );
        println!("  {}", finding.message);
    }
    println!("\nArchitecture guard: {}.", report.architecture.summary());
    let rows: Vec<_> = report
        .architecture
        .relationships
        .iter()
        .filter(|row| row.status != "compliant")
        .collect();
    for row in rows.iter().take(40) {
        let place = if row.line > 0 {
            format!("{}:{}:{}", row.path, row.line, row.column)
        } else {
            row.path.clone()
        };
        println!(
            "  {} {}  {place}  {}  [{}]",
            row.status,
            row.rule_id,
            row.specifier,
            row.evidence.label()
        );
        println!("    {}", row.message);
    }
    if rows.len() > 40 {
        println!("  Further architecture rows were cut short. JSON has the rest.");
    }
    println!("\nLimitations:");
    for limitation in &report.limitations {
        println!("- {limitation}");
    }
    for limitation in &report.architecture.limitations {
        println!("- {limitation}");
    }
}

fn print_review(review: &Review) {
    let changes = &review.changes;
    let short = changes.base_commit.get(..7).unwrap_or(&changes.base_commit);
    println!("Recommendation: {}", review.recommendation.label());
    println!("{}", review.reason);
    println!(
        "Compared with {} ({short}). {} file(s) changed. Index rescanned first.",
        changes.base,
        changes.files.len()
    );
    println!("Change guard: {}.", review.guard.summary());
    println!(
        "Architecture guard: {}.",
        review.guard.architecture.summary()
    );
    println!("Tests: {}.", review.tests.summary());
    println!("{}", review.tests.outcome_note);
    for item in review.tests.recommendations.iter().take(20) {
        let why = item
            .reasons
            .first()
            .map(|reason| reason.message.as_str())
            .unwrap_or("No reason was recorded.");
        let mark = if item.availability == "present" {
            item.class.label().to_string()
        } else {
            format!("{} ({})", item.class.label(), item.availability)
        };
        println!("  {mark} {}  {why}", item.path);
    }
    if review.tests.recommendations.len() > 20 {
        println!("  Further test recommendations were cut short. JSON has the rest.");
    }
    for item in review.tests.rejections.iter().take(5) {
        println!("  not recommended: {}  {}", item.path, item.message);
    }
    for f in &review.findings {
        let place = if f.line > 0 {
            format!("{}:{}", f.path, f.line)
        } else {
            f.path.clone()
        };
        let symbol = f.symbol.as_deref().unwrap_or("");
        println!(
            "
{:<8} {}  {place}  {symbol}  [{}]",
            f.severity.label().to_uppercase(),
            f.rule,
            f.evidence.label()
        );
        println!("  {}", f.message);
        for e in &f.sites {
            println!(
                "    {} -> {}  {}:{}:{}  [{}]",
                e.from,
                e.to,
                e.path,
                e.line,
                e.column,
                e.evidence.label()
            );
        }
    }
    println!(
        "
Limitations:"
    );
    for limitation in &review.limitations {
        println!("- {limitation}");
    }
}

fn print_tests(report: &TestReport) {
    let short = report.base_commit.get(..7).unwrap_or(&report.base_commit);
    println!(
        "Tests compared the working tree with {} ({short}).",
        report.base
    );
    println!("{}.", report.summary());
    println!("{}", report.outcome_note);
    if report.recommendations.is_empty() {
        println!("No test was recommended.");
    }
    for item in report.recommendations.iter().take(40) {
        println!(
            "\n{} {}  {}  {}",
            item.class.label(),
            item.path,
            item.test_name.as_deref().unwrap_or("(file)"),
            item.availability
        );
        for reason in &item.reasons {
            println!(
                "  {}  {}  {}  {}  [{}]  {}",
                reason.class.label(),
                reason.relationship,
                reason.resolution,
                reason.changed_path,
                reason.evidence.label(),
                reason.source
            );
            if !reason.chain.is_empty() {
                println!("  chain: {}", reason.chain.join(" -> "));
            }
            if !reason.changed_symbols.is_empty() {
                println!("  symbols: {}", reason.changed_symbols.join(", "));
            }
            println!("  {}", reason.message);
            println!("  {}", reason.uncertainty);
        }
    }
    if report.recommendations.len() > 40 {
        println!("\nFurther test recommendations were cut short. JSON has the rest.");
    }
    if !report.rejections.is_empty() {
        println!("\nNot recommended:");
        for item in report.rejections.iter().take(20) {
            println!("  {}  {}  {}", item.class, item.path, item.message);
        }
    }
    println!(
        "\nTests executed: {}. Test results: {}. Runtime coverage: {}.",
        report.tests_executed, report.test_results, report.runtime_coverage
    );
    println!("\nLimitations:");
    for limitation in &report.limitations {
        println!("- {limitation}");
    }
}

fn print_edges(edges: &[Edge]) {
    for e in edges {
        println!(
            "{} -> {}  [{}]  {}:{}:{}  ({})",
            e.from, e.to, e.status, e.path, e.line, e.column, e.note
        );
    }
}

fn run(cli: Cli) -> tracemark_index::Result<()> {
    let root = match &cli.command {
        Command::Scan { path: Some(path) } => path.clone(),
        _ => cli.project.clone(),
    };
    let scans = matches!(
        cli.command,
        Command::Scan { .. }
            | Command::Changes { .. }
            | Command::Review { .. }
            | Command::Evidence { .. }
            | Command::Guard { .. }
            | Command::Tests { .. }
            | Command::Mcp
    );
    if !scans && !Index::exists(&root) {
        return Err(tracemark_index::Error(format!(
            "no index in {}: run `tracemark scan` first",
            root.display()
        )));
    }
    let mut index = Index::open(&root)?;
    let reads_saved_index = matches!(
        cli.command,
        Command::Symbols { .. }
            | Command::Graph { .. }
            | Command::Explain { .. }
            | Command::Report { .. }
    );
    if reads_saved_index {
        ensure_fresh(&index, cli.allow_stale)?;
    }

    match cli.command {
        Command::Scan { .. } => {
            let summary = index.scan()?;
            for warning in &summary.warnings {
                eprintln!("warning: skipped {warning}");
            }
            for path in &summary.skipped {
                eprintln!("warning: could not read {path}");
            }
            if cli.json {
                return print_json(&summary);
            }
            println!(
                "{} file(s) indexed: {} reparsed, {} unchanged, {} removed, {} unsupported",
                summary.files,
                summary.reparsed,
                summary.unchanged,
                summary.removed,
                summary.unsupported
            );
            println!(
                "{} symbol(s); {} call site(s), {} linked by name; {} import(s), {} resolved",
                summary.symbols,
                summary.calls,
                summary.calls_inferred,
                summary.imports,
                summary.imports_resolved
            );
            if !summary.skipped.is_empty() {
                println!(
                    "Incomplete: {} path(s) could not be read and are not in the index.",
                    summary.skipped.len()
                );
            }
        }
        Command::Symbols {
            command: SymbolsCommand::List { query, kind },
        } => {
            let symbols = index.symbols(query.as_deref(), kind.as_deref())?;
            if cli.json {
                return print_json(&symbols);
            }
            for s in &symbols {
                println!(
                    "{:<10} {}  {}:{}  {}",
                    s.kind,
                    s.qualified_name,
                    s.path,
                    s.start_line,
                    s.signature.as_deref().unwrap_or("")
                );
            }
        }
        Command::Graph { command } => {
            let (symbol, depth, direction) = match command {
                GraphCommand::Dependencies { symbol, depth } => {
                    (symbol, depth, Direction::Dependencies)
                }
                GraphCommand::Dependents { symbol, depth } => {
                    (symbol, depth, Direction::Dependents)
                }
            };
            let graph = index.graph(symbol.as_deref(), direction, depth)?;
            if cli.json {
                return print_json(&graph);
            }
            print_edges(&graph.edges);
            if graph.truncated {
                println!(
                    "(cut at {} edges: more exist. Lower --depth or query a narrower symbol.)",
                    graph.edges.len()
                );
            }
        }
        Command::Explain {
            command: ExplainCommand::Function { name },
        } => {
            let explanations = index.explain_function(&name)?;
            if explanations.is_empty() {
                return Err(tracemark_index::Error(format!(
                    "no function or method named `{name}` in the index"
                )));
            }
            if cli.json {
                return print_json(&explanations);
            }
            for e in &explanations {
                println!("{}\n", e.summary);
                if let Some(signature) = &e.symbol.signature {
                    println!("Signature: {signature}");
                }
                println!(
                    "Source:    {}:{}-{}",
                    e.symbol.path, e.symbol.start_line, e.symbol.end_line
                );
                println!("\nCalls:");
                print_edges(&e.calls);
                println!("\nCalled from:");
                print_edges(&e.called_by);
                println!("\nLimitations:");
                for limitation in &e.limitations {
                    println!("- {limitation}");
                }
                println!();
            }
        }
        Command::Changes { base, depth } => {
            let report = index.changes(&base, depth)?;
            if cli.json {
                return print_json(&report);
            }
            let short = report.base_commit.get(..7).unwrap_or(&report.base_commit);
            println!(
                "Compared with {} ({short}). Index rescanned first.",
                report.base
            );
            if report.files.is_empty() {
                println!("No changed files.");
            }
            for file in &report.files {
                match &file.old_path {
                    Some(old) => println!("\n{} {old} -> {}", file.status, file.path),
                    None => println!("\n{} {}", file.status, file.path),
                }
                if let Some(note) = &file.note {
                    println!("  changed, not analysed ({note})");
                }
                for s in &file.symbols {
                    println!(
                        "  {:<18} {} {}  line {}  [{}]",
                        s.change.label(),
                        s.kind.to_lowercase(),
                        s.qualified_name,
                        s.line,
                        s.evidence.label()
                    );
                    for e in &s.may_affect {
                        println!(
                            "    may affect: {}  {}:{}:{}  [{}]",
                            e.from,
                            e.path,
                            e.line,
                            e.column,
                            e.evidence.label()
                        );
                    }
                    if s.truncated {
                        println!("    (cut at {} call sites: more exist)", s.may_affect.len());
                    }
                }
            }
            println!("\nLimitations:");
            for limitation in &report.limitations {
                println!("- {limitation}");
            }
        }
        Command::Review {
            base,
            depth,
            markdown,
            fail_on,
        } => {
            let review = index.review(&base, depth)?;
            if cli.json {
                print_json(&review)?;
            } else if markdown {
                print!("{}", tracemark_index::render_markdown(&review));
            } else {
                print_review(&review);
            }
            let threshold = match fail_on {
                FailOn::Never => None,
                FailOn::Blocker => Some(Severity::Blocker),
                FailOn::High => Some(Severity::High),
                FailOn::Medium => Some(Severity::Medium),
            };
            if review.guard.blocked
                || threshold.is_some_and(|t| review.findings.iter().any(|f| f.severity >= t))
            {
                // exit() skips destructors, so flush what was printed first.
                std::io::Write::flush(&mut std::io::stdout())?;
                std::process::exit(3);
            }
        }
        Command::Evidence {
            base,
            depth,
            format,
            save,
            fail_on,
        } => {
            let report = index.engineering_report(&base, depth)?;
            let markdown = render_engineering_markdown(&report);
            let json = report.to_json()?;
            if save {
                let path = save_engineering_report(&root, &markdown, &json)?;
                eprintln!(
                    "Saved the report under {}.",
                    path.parent().unwrap_or(&root).display()
                );
            }
            if cli.json || format == EvidenceFormat::Json {
                println!("{json}");
            } else {
                print!("{markdown}");
            }
            let threshold = match fail_on {
                FailOn::Never => None,
                FailOn::Blocker => Some(Severity::Blocker),
                FailOn::High => Some(Severity::High),
                FailOn::Medium => Some(Severity::Medium),
            };
            if report.fails(threshold) {
                std::io::Write::flush(&mut std::io::stdout())?;
                std::process::exit(3);
            }
        }
        Command::Tests { base } => {
            let report = index.tests(&base)?;
            if cli.json {
                print_json(&report)?;
            } else {
                print_tests(&report);
            }
        }
        Command::Guard { base } => {
            let report = index.guard(base.as_deref())?;
            if cli.json {
                print_json(&report)?;
            } else {
                print_guard(&report);
            }
            if report.blocked {
                std::io::Write::flush(&mut std::io::stdout())?;
                std::process::exit(3);
            }
        }
        Command::Mcp => mcp::serve(&mut index)?,
        Command::Report { format } => {
            let report = index.report()?;
            match format {
                Format::Json => return print_json(&report),
                Format::Html => print!("{}", tracemark_index::render_html(&report)),
            }
        }
    }
    Ok(())
}

fn ensure_fresh(index: &Index, allow_stale: bool) -> tracemark_index::Result<()> {
    let freshness = index.freshness()?;
    if !freshness.unreadable.is_empty() {
        eprintln!(
            "warning: the index may be incomplete: {} path(s) could not be read.",
            freshness.unreadable.len()
        );
    }
    // Checked before `stale`. A project with no supported files is not stale,
    // and an unscanned database of that project would otherwise look finished.
    if !freshness.scanned {
        return Err(tracemark_index::Error(
            "the index has no completed scan. Run `tracemark scan`. --allow-stale does not apply, because there is no snapshot to read.".into(),
        ));
    }
    if !freshness.stale {
        return Ok(());
    }
    let detail = stale_detail(&freshness);
    if allow_stale {
        eprintln!(
            "warning: the index is stale ({detail}). These results describe the last scan, not the current files."
        );
        return Ok(());
    }
    Err(tracemark_index::Error(format!(
        "the index is stale ({detail}). These results would describe the last scan, not the current files. Run `tracemark scan`, or pass --allow-stale to read the last scan anyway."
    )))
}

fn stale_detail(freshness: &tracemark_index::IndexFreshness) -> String {
    let mut parts = Vec::new();
    for (label, paths) in [
        ("added", freshness.added.as_slice()),
        ("changed", freshness.changed.as_slice()),
        ("removed", freshness.removed.as_slice()),
    ] {
        if paths.is_empty() {
            continue;
        }
        let shown: Vec<&str> = paths.iter().take(5).map(String::as_str).collect();
        let mut text = format!("{label}: {}", shown.join(", "));
        if paths.len() > 5 {
            text.push_str(&format!(" and {} more", paths.len() - 5));
        }
        parts.push(text);
    }
    parts.join("; ")
}

fn main() -> ExitCode {
    // clap exits with code 2 on usage errors.
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_definition_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
