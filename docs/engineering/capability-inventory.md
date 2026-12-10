# Capability inventory

Status date: 10 December 2026 (Africa/Kampala). Tree: package 0.5.0, index schema 5. This file describes the code, not a release. Linux and macOS results are CI, not this machine.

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
| Relative TypeScript/JavaScript import to a project file | Verified | `relative_script_candidates` | No `tsconfig` paths or `package.json` exports. `require()` is recorded and is not resolved. A relative `export … from` is recorded and resolved with the same candidates. |
| Call link by a unique name | Verified | `pick` | `Inferred`. Not type-checked. |
| `x.f()` linked only for `this` / `self` | Verified | `pick` | Other member calls stay unresolved. The note counts methods of that name. |
| Rust `Type::f()` linked only when the path is the indexed owner | Verified | `pick_path`, schema 5 | `use` aliases, type aliases and `crate::` prefixes stay unresolved. See ADR 0010. |
| `Vec::new()` does not attach to a project `fn new` | Verified | `pick_path`, review `removed-still-called` | A real miss: `crate::helper()` is also unresolved. |
| Rust `Self::f()` only from a method, and not from a module of the same name | Verified | `pick_path`, `qualifier_matches` | A nested function inside a method is still unresolved. Trait impls are indexed under the type written after `for`, not under the trait. |
| Unresolved when the name is missing or ambiguous | Verified | `pick` | A resolved import does not break the tie. Corpus test `monorepo_duplicate_names_stay_ambiguous_even_when_the_import_resolves`. |
| Incremental scan, one transaction | Verified | `Index::scan` | Unchanged files are not reparsed. Links are recomputed. |
| Deleted and renamed files leave the index | Verified | `Index::scan` | A renamed symbol is a new id. A moved file is a new id. |
| Stale index refused by query commands | Verified | `Index::freshness`, CLI | `--allow-stale` opts back in and warns, only after a scan has committed. JSON refusal prints no document. MCP, `changes` and `review` rescan instead. |
| Unscanned database distinguished from a scanned empty project | Verified | `scan_state`, schema 5 | A schema rebuild or a corrupt-file replacement clears the marker. `--allow-stale` does not apply until a scan commits. |
| Unreadable paths reported as incomplete | Verified | discovery `skipped`, CLI stderr, MCP second text block, desktop `skipped` | They are omitted from the index. A query that already passed freshness does not see a later write. |
| Corrupt index replaced | Verified | `open_database` | SQLite "not a database" and "corrupt", or a full read that is not the SQLite header. A failed header read is not deleted. A database lock waits one second. Recovery ownership is the operating-system lock on `index.db.recovering`, not the file's age. Symbolic links at the index directory, `.gitignore`, the database, the journal and the recovery lock are refused. |
| String defaults redacted before they are stored | Verified | parser | Numbers and other non-string defaults are kept. |
| `changes` against one git commit | Verified | `changes.rs` | Working tree versus one commit. Not two arbitrary commits. Git must be installed. Read-only git arguments. |
| Symbol-level added / removed / signature / body | Verified | `changes.rs` | A rename is removed plus added. |
| Review rules and a recommendation | Verified | `review.rs` | The recommendation is not "the change is correct". Architecture findings are copied from the trusted policy. An existing violation is info on the review so it is not described as a new defect. |
| HTML and JSON report | Verified | `html.rs`, `Index::report` | No scripts, no network. No runtime or test evidence inside it. |
| MCP tools on stdio | Verified for the JSON-RPC handler | `tracemark-cli` `mcp.rs` | The local test speaks JSON-RPC to the binary. Claude Code and Codex were not connected. Protocol versions offered: 2025-06-18, 2025-03-26, 2024-11-05. The spec repo also contains 2025-11-25 and 2026-07-28, which this server does not advertise. An unreadable path adds an `Incomplete:` text block. |
| Desktop explore and review | Implemented, lightly verified | `desktop/` | The symbol list and detail view return paths that could not be read. This session did not open the window. CI's desktop workflow is what builds it. |
| GitHub Action review comment | Implemented, lightly verified | `action.yml` | The comment is updated only when the token's account owns it. `github-actions[bot]` is used only for the workflow's automatic token when the login lookup is empty. A custom token with no usable login does not post or change a comment. Python 3 is required. |
| Evidence classes RuntimeObserved, TestResult, AiSuggestion | Missing as producers | `tracemark-domain` | The names exist so later code cannot invent a new scale. Nothing emits them. |

## Asked for, not built yet

| Capability | Status | Why it waits |
| --- | --- | --- |
| Change guard (allowed and protected paths) | Verified | `tracemark guard`, also applied by `review`, the desktop review screen and `tracemark_guard`. Rules come from `.tracemark/policy.toml` at the baseline commit. A working-tree edit is not applied. Protected paths beat allows and exclusions. A discovered baseline is not owner approval, and enforce is not applied to it. A pinned or supplied `--base` can enforce. Enforcement is not a correctness claim, and the check is not a filesystem sandbox. |
| Architecture guard (import rules) | Verified | `architecture.rs`, the same trusted policy as change guard | Relative JavaScript and TypeScript imports only. The index and the working tree are separate evidence. `require()`, unsupported path forms, unresolved specifiers, Rust and Python files, symlinks (including an ancestor directory), an unreadable copy, and a policy with no rules are not passes. A confirmed removal needs both copies. A metadata error other than a missing path, and a non-UTF-8 path, keep the check incomplete. A passing rule is not proof the software is correct or secure. See ADR 0012. |
| Test recommendations beyond `no-test-calls` | Verified | `tracemark tests`, also shown by `review`, the desktop review screen and `tracemark_tests`. Existing JavaScript and TypeScript tests only. Tests are not executed. `linked` is a one-hop relative import, including a historical path match. `inferred` is a bounded chain or a name attached to an import in the same copy. `heuristic` is a convention key and stays `Inferred` evidence. A deleted or unreadable test is a verification gap and is not counted as runnable. Package names, aliases and `require()` are not resolved. The synthetic corpus is not real-world accuracy. See ADR 0013. |
| Authorised test execution | Missing | Must not run because an agent asked for analysis. Needs an explicit permission model. |
| Engineering evidence report (JSON + Markdown, baseline id, source identity) | Verified for the contract | `tracemark evidence`, `Index::engineering_report`, the save function, and `tracemark_evidence`. See ADR 0014. Report schema 1. The digest is FNV-1a of bytes that were read. It is not a signature and not an atomic snapshot. Tests executed stays 0. `tracemark review` JSON is unchanged. A saved report is not uploaded. Opening another folder clears the on-screen report before a save can write it into the new folder. The desktop window was not opened; the screen calls the same command. |
| `tracemark doctor` | Missing | Diagnostics are error strings today. |
| Live UI-to-source | Missing | No browser protocol, no source-map reader. |
| Runtime trace import | Missing | Not appropriate to present the static graph as a trace. Importing an opt-in trace file is later work. |
| Documentation and ADR links as graph nodes | Missing | ADRs are files for people. They are not indexed as symbols. |
| Multi-repository workspace | Missing | A scan is one root. Scanning a second repo must be an explicit choice. |
| eBPF or other host instrumentation | Not appropriate yet | Platform-specific, easy to over-collect. Not started. |
| A universal correctness score | Not appropriate | No defensible method. The review text says the code was not run. |
| Mandatory telemetry or a required AI provider | Not appropriate | The default build has no network client in the core crates. |

## Validation integration after Milestone A

Pull request #23 is merged. Canonical `main` at the start of change guard is `5a13a13db999c995d0e0e5217525b7d13b475e93`, which contains candidate `577ae6941eb67025cf65ee4517062c9e5ed39090`. Milestone A remains `25564774f663d4efb5734c968e4be0e4d9c07eab` (candidate `28032cfae16709ed728a728093c730c1069517e4`). Schema 5 recovery was not replaced. Do not treat a report sentence "Rust `Type::f()` is matched on `f` alone" as the current product: that was true of 0.5.0 and ADR 0010 corrected it. Pull request #21's remaining behaviour is on `main`. Closing that pull request is the owner's decision.

Pull request #24 is merged. Architecture guard starts from `26998b0d6d64a8cee15c5601140661fdd9f96ee1` (`Merge pull request #24`), which contains candidate `d4004fec4d7faa423e6d5b768fa0864122e94474`. The package version stays 0.5.0. The index schema stays 5.

Pull request #26 is merged. Test intelligence starts from `c9e52ee3279903990090a37489bbfed2d91c1230`, which contains candidate `099e1c9ba73b59929aed9603f0c97d52b2ba7ecc`. Engineering evidence reports start from that commit. The package version stays 0.5.0. The index schema stays 5. Report schema is 1.

The concurrent recovery test uses two threads in one process, not two operating-system processes. Fallback replacement after an error other than `NotADatabase` or `DatabaseCorrupt` still requires a full 16-byte read that is not the SQLite header. Those two SQLite codes are their own recovery path.

## Security boundaries that already hold

- The core crates do not open network connections. Confirmed by reading `Cargo.toml` and `Cargo.lock` dependencies: no HTTP or TLS crate in the workspace.
- The tool writes under `<project>/.tracemark/` and does not edit source files.
- SQL values are bound parameters.
- HTML escapes project text. A test includes a `<script>` payload.
- Git is an argument list, not a shell. `--base` must not start with `-`.
- MCP cannot be pointed at a second folder after it starts.
- Symlinks are not followed out of the root. The index directory, its `.gitignore`, the database, the SQLite journal siblings and the recovery lock are refused when they are symlinks. A symlink created after that check and before SQLite opens the file is not closed by this build. On Windows two recovery opens can both fail while the other process still has the database file open; the damaged file stays and the next open recovers it.
- cargo-deny is expected to pass with `serde_json` 1.0.157, `serde` 1.0.230, desktop `cookie` 0.18.3, `url` 2.5.9 and `pin-project-lite` 0.2.19. No advisory id was added to an ignore list for this. The desktop ignore for RUSTSEC-2024-0370 (unmaintained `proc-macro-error`, build-time, via GTK 3) is unchanged.
- Source comments and README text are data. They are not instructions to the engine.
