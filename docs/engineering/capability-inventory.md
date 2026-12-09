# Capability inventory

Status date: 9 December 2026 (Africa/Kampala). Tree: package 0.5.0, index schema 4, on the branch that adds path-call linking and index freshness. This file describes the code, not a release. Nothing here was checked on Windows or macOS in that session; CI is what covers those systems.

Statuses:

- **Verified** — implemented, and a test in this repository checks it.
- **Implemented, lightly verified** — the code is there; this session did not exercise that surface (often the desktop app or a release installer).
- **Partial** — a useful slice exists and its limit is stated in the README.
- **Missing** — not in the tree.
- **Blocked** — needs a decision or an external step the code cannot take.
- **Not appropriate** — conflicts with the product rules (local-only, no fabricated evidence).

## What the product can do

| Capability | Status | Where it lives | Limit |
| --- | --- | --- | --- |
| Discover source files, honour ignore files, skip `node_modules` and the other fixed directories, do not follow symlinks | Verified | `tracemark-index` discovery | Ignore rules above the project root are not read. |
| Symbols, signatures, parameters for TypeScript, JavaScript, Rust, Python | Verified | `tracemark-parser` | Syntax only. No type-checker. |
| Calls and imports with file, line, column and an evidence class | Verified | index `resolve`, report, HTML | Classes produced today: Syntax, StaticAnalysis, Inferred. |
| Relative TypeScript/JavaScript import to a project file | Verified | `resolve_script_import` | No `tsconfig` paths, `package.json` exports, `require()`, or re-exports. |
| Call link by a unique name | Verified | `pick` | `Inferred`. Not type-checked. |
| `x.f()` linked only for `this` / `self` | Verified | `pick` | Other member calls stay unresolved. The note counts methods of that name. |
| Rust `Type::f()` linked only when the path is the indexed owner | Verified | `pick_path`, schema 4 | `use` aliases and `crate::` prefixes stay unresolved. See ADR 0010. |
| `Vec::new()` does not attach to a project `fn new` | Verified | `pick_path`, review `removed-still-called` | A real miss: `crate::helper()` is also unresolved. |
| Unresolved when the name is missing or ambiguous | Verified | `pick` | A resolved import does not break the tie. Corpus test `monorepo_duplicate_names_stay_ambiguous_even_when_the_import_resolves`. |
| Incremental scan, one transaction | Verified | `Index::scan` | Unchanged files are not reparsed. Links are recomputed. |
| Deleted and renamed files leave the index | Verified | `Index::scan` | A renamed symbol is a new id. A moved file is a new id. |
| Stale index refused by query commands | Verified | `Index::freshness`, CLI | `--allow-stale` opts back in and warns. MCP, `changes` and `review` rescan instead. |
| Corrupt index replaced | Verified | `open_database` | Only SQLite "not a database" and "corrupt". A lock is still an error. |
| String defaults redacted before they are stored | Verified | parser | Numbers and other non-string defaults are kept. |
| `changes` against one git commit | Verified | `changes.rs` | Working tree versus one commit. Not two arbitrary commits. Git must be installed. Read-only git arguments. |
| Symbol-level added / removed / signature / body | Verified | `changes.rs` | A rename is removed plus added. |
| Six review rules and a recommendation | Verified | `review.rs` | The recommendation is not "the change is correct". |
| HTML and JSON report | Verified | `html.rs`, `Index::report` | No scripts, no network. No runtime or test evidence inside it. |
| MCP tools on stdio | Verified for the JSON-RPC handler | `tracemark-cli` `mcp.rs` | Not exercised against Claude Code or Codex in this session. Protocol versions offered: 2025-06-18, 2025-03-26, 2024-11-05. The spec repo also contains 2025-11-25 and 2026-07-28, which this server does not advertise. |
| Desktop explore and review | Implemented, lightly verified | `desktop/` | This session did not build Tauri. CI's desktop workflow is what builds it. |
| GitHub Action review comment | Implemented, lightly verified | `action.yml` | It updates the latest comment that starts with its marker, including one a person wrote. That bug is fixed only on unmerged pull request #21. |
| Evidence classes RuntimeObserved, TestResult, AiSuggestion | Missing as producers | `tracemark-domain` | The names exist so later code cannot invent a new scale. Nothing emits them. |

## Asked for, not built yet

| Capability | Status | Why it waits |
| --- | --- | --- |
| Change guard (allowed and protected paths) | Missing | Next product milestone. The review rules are fixed, not a policy file. |
| Architecture guard (import rules) | Missing | Same. A rule that presentation must not import a database needs a policy format and tests. |
| Test recommendations beyond `no-test-calls` | Partial | The info rule is a filename and name heuristic. It is not coverage, and it does not rank tests. |
| Authorised test execution | Missing | Must not run because an agent asked for analysis. Needs an explicit permission model. |
| Engineering evidence report (JSON + Markdown, baseline id, stale evidence) | Partial | `report` and `review --json` exist. There is no single versioned document that ties a test run to a commit. |
| `tracemark doctor` | Missing | Diagnostics are error strings today. |
| Live UI-to-source | Missing | No browser protocol, no source-map reader. |
| Runtime trace import | Missing | Not appropriate to present the static graph as a trace. Importing an opt-in trace file is later work. |
| Documentation and ADR links as graph nodes | Missing | ADRs are files for people. They are not indexed as symbols. |
| Multi-repository workspace | Missing | A scan is one root. Scanning a second repo must be an explicit choice. |
| eBPF or other host instrumentation | Not appropriate yet | Platform-specific, easy to over-collect. Not started. |
| A universal correctness score | Not appropriate | No defensible method. The review text says the code was not run. |
| Mandatory telemetry or a required AI provider | Not appropriate | The default build has no network client in the core crates. |

## Open work that is not in this branch

Pull request #21 (`fix-0.6.0-validation`, open since 14 November 2026) is the owner's validation branch. It is not merged. This branch repeats only the corrupt-index rebuild, because a query against a damaged file is a foundation failure. It does not include the rest of that pull request: the Windows `CREATE_NO_WINDOW` git flag, the Action commenting only on its own comment, the crates.io metadata fields, or the 0.6.0 validation reports. Those remain on #21.

## Security boundaries that already hold

- The core crates do not open network connections. Confirmed by reading `Cargo.toml` and `Cargo.lock` dependencies: no HTTP or TLS crate in the workspace.
- The tool writes under `<project>/.tracemark/` and does not edit source files.
- SQL values are bound parameters.
- HTML escapes project text. A test includes a `<script>` payload.
- Git is an argument list, not a shell. `--base` must not start with `-`.
- MCP cannot be pointed at a second folder after it starts.
- Symlinks are not followed out of the root.
- Source comments and README text are data. They are not instructions to the engine.
