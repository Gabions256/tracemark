# Changelog

## Unreleased

### Added

- `tracemark evidence` prints one engineering evidence report. It calls the existing review, so change analysis, change guard, architecture guard, test recommendations and the recommendation are not decided a second time. Report schema 1 is separate from index schema 5 and from package 0.5.0. JSON and Markdown are two renderings of that struct. `outcome.code` is `request_changes`, `review_carefully`, `approve_after_checks` or `no_rule_flagged`. `approval` is false. There is no quality score. Tests executed stays 0. The source digest is FNV-1a (`fnv1a-64`) of the commit, the staged blobs, the tracked files that were read, included untracked files, both policy copies, and the analysis configuration. It does not authenticate a person and it is not an atomic snapshot. HEAD is not treated as the working tree. `--save` writes `.tracemark/engineering-report.md` and `.json` and does not upload them. `tracemark review` JSON is unchanged. The desktop review screen and the read-only MCP tool `tracemark_evidence` use this report. The GitHub Action uses it when the binary has the command, and `tracemark review --markdown` otherwise. See ADR 0014 and `docs/engineering/evidence-report.md`.
- `tracemark tests --base <commit>` recommends existing JavaScript and TypeScript tests for a change. It does not run them. Tests executed is 0, test results are not available, and runtime coverage was not measured. A direct relative import is `linked` with `StaticAnalysis` evidence. An indirect chain, at most 3 hops, is `inferred`. A matching convention key is `heuristic` with `Inferred` evidence, never a compiler result. A similar name with a different key is rejected. `require()`, package names, aliases and `import()` without a string are not resolved and are not a pass. The index and the working tree stay separate. The same result is on `review` (text, JSON and Markdown), the desktop review screen and the read-only MCP tool `tracemark_tests`. Test rows do not change the review recommendation or its exit code. The index schema stays 5. See ADR 0013. The hand-labelled corpus is in `docs/benchmarks/test-intelligence.md`. It is synthetic and is not real-world accuracy.
- `tracemark guard` compares the working tree with `.tracemark/policy.toml` at a baseline commit. The policy names allowed paths, protected paths, exclusions and explicit exceptions. Version 1 is the only version this build reads. `warn` is the default and exits 0. `enforce` exits 3 when a violation exists and the baseline was pinned or supplied. A discovered baseline lists the findings and does not exit 3. That exit is not a claim that an in-scope change is correct. A policy file in Git is not owner approval.
- A protected path is not overridden by an allowed path or an exclusion. Only an exception in the trusted policy can. The policy file cannot be excepted. A rename is judged on both paths. Added, modified, deleted, staged and untracked files are included. Patterns are case-sensitive and use `/`.
- The rules come from the policy committed at the baseline. With no `--base`, that commit is discovered from the committed policy (`baseline`, or `HEAD` when the field is absent). Discovery is not independent owner approval, and enforce is not applied. Pass `--base` with the full commit id to pin it. A name such as `HEAD` is the caller's comparison, not a pin. A working-tree edit cannot widen the scope, drop a protected path, or add an exception. A malformed or unsupported policy is an error. It is not treated as an empty allow-list.
- Untracked generated cache files are omitted only at their exact paths. A tracked change to those paths is reported. A protected pattern is not dropped because a name looks like a cache file. A backslash is a directory separator on Windows only. A non-UTF-8 git path and a control character are not treated as allowed. Two renames that share a destination keep both sources. assume-unchanged and skip-worktree paths are an incomplete check, not a pass.
- `tracemark review`, its Markdown and JSON, the desktop review screen and the read-only MCP tool `tracemark_guard` use the same decision. `review` exits 3 when the trusted policy sets `enforce` and a violation exists, in addition to `--fail-on`.
- `.tracemark/.gitignore` is `*` plus `!policy.toml`, so the policy can be committed and the index database stays ignored. A file that is still exactly `*` is updated on the next open. Any other contents are left alone.
- Architecture guard reads an `architecture` array in the same trusted policy. Each rule has a stable id, a description, a severity, a source pattern and a restricted target pattern, with optional exceptions. Relative JavaScript and TypeScript imports are checked with the index's existing path resolver. An unresolved import is not a pass. Rust and Python files that match a rule are not checked. A newly introduced violation can block when enforcement is applied. An existing violation is listed and does not by itself block. A working-tree edit cannot drop a rule or add an exception. `review`, Markdown, JSON, the desktop review screen and `tracemark_guard` use that one result. Passing a rule is not proof the software is correct or secure.

### Fixed

- The engineering report Markdown lists each finding's evidence class and its supporting call sites, and the impact section lists caller locations with their own evidence class. A cut list says the JSON has the rest.
- The source digest includes the commit a baseline name resolved to. The same name at a later commit is a different identity, even when the policy bytes are unchanged.
- The staged digest includes assume-unchanged and skip-worktree tags. Marking a tracked file with either flag changes the identity, because change guard then reports that path as incomplete.
- The worktree digest includes the mode Git uses for each tracked file. An unstaged executable-bit change that Git reports is a different identity, because change guard treats that path as modified. A mode Git does not track is not a separate identity. An index-only mode change stays in the staged digest. A literal backslash in a Git path is not rewritten when that mode is matched.
- A file the scanner indexes is part of the source digest even when `.git/info/exclude` or the global git excludes file hides it from `git ls-files --exclude-standard`.
- The engineering report Markdown lists informational findings, with the same 30-row cut as the other attention lists. The JSON already had them.
- Opening another folder in the desktop app clears the review on screen, including the save action, before the new project is shown.
- Test recommendations distinguish a file that can be run from a deleted or unreadable test. `tests_recommended` counts present files. `tests_gaps` counts the others. A deleted test stays in the result and is not described as a test to execute. A specifier that names a deleted path, or the old path of a rename, is `historical-import` with resolution `historical`. It is not described as a current import. A name match is qualified only by an import in the same copy: an index-only import does not qualify a working-tree-only call, or the reverse. The original 25-scenario attention score stays 18 true positives, 0 false positives and 5 false negatives. The runnable subset, present files only, is 17, 0 and 6. The expected labels were not changed.
- A working-tree path is confirmed absent only when `symlink_metadata` reports that it is missing. Permission denied and any other I/O error are incomplete evidence, so they cannot confirm that an architecture violation was removed. A Git path that is not valid UTF-8 is still skipped, and that skip now keeps the architecture check incomplete instead of a completed pass. Change guard still treats a non-UTF-8 diff path as not allowed.
- Architecture guard reads the Git index and the working tree as separate evidence. A staged violation stays visible when the working tree is clean, and a working-tree violation stays visible when the index is clean. The message names the copy when they differ. A removal is confirmed only when both copies were read, or confirmed absent, and the edge is gone from both. A copy that could not be read is `uncertain`, not a confirmed removal and not a pass. `require()` is reported as not checked. A backslash, a leading `/`, or a `:` in a specifier is an unsupported path, not a resolved miss. A symbolic link is not followed, including when an ancestor directory is the link, and that skip is not a confirmed removal.
- Rust path calls are linked only when the path is the indexed owner of that symbol. `Vec::new()` no longer links to an unrelated project function named `new`. `use` aliases, type aliases and longer paths such as `crate::mod::f` stay unresolved, and the note says why. `Self::f()` is linked only from a method, so a module function's `Self` is not a call to a type of the same name. A removed function is no longer flagged as still called because of a library path, or because of `Self` in a module.
- A damaged index file (not a database, or corrupt) is replaced and rebuilt. A locked database is still an error, after a one second wait, and busy or locked is decided from SQLite's error code. A second process does not delete a database another process is already replacing: the recovery lock is the operating system's lock on `index.db.recovering`, not the age of that file. If the delete fails because the other process still has the file open, both opens can fail and the damaged file stays; the next open replaces it. A file that is already gone when replacement reaches it is not an error. A crash leaves the file behind and the next open takes the lock. A disk or permission error replaces the file only when a full 16-byte read shows it is not a SQLite database. A missing file, a short read, a permission error or any other failed read is not deleted. Rebuilding the schema takes an exclusive transaction and reads the schema version again, so two openers do not both create the tables. Symbolic links at `.tracemark`, `.tracemark/.gitignore`, `index.db`, and the journal, wal, shm and recovery-lock names are refused and are not deleted.
- `symbols`, `graph`, `explain` and `report` stop when no scan has finished, and when supported files have changed since the last finished scan. `--allow-stale` reads that finished scan and warns. It does not apply when there has been no scan. With `--json`, a refusal prints no JSON document. A path that could not be read is a warning, not a silent omission: the MCP tools add an `Incomplete:` text block, and the desktop list says so.
- The desktop symbol view rescans before it draws a symbol, as the symbol search already did.
- On Windows, `git` is started with `CREATE_NO_WINDOW` so the desktop app does not open a console for each git call. The command and its arguments are unchanged.
- The review Action updates a pull-request comment only when that comment was written by the account the token may act as, and the body starts with `<!-- tracemark-review -->`. Another participant's comment with the same marker is left in place. When several owned comments match, the latest is updated. When none match, a new comment is created. When the owner cannot be established, no comment is updated or created. A login returned by `gh api user` is that account. `github-actions[bot]` is used only when the lookup is empty and the token is the workflow's automatic token, compared with `github.token` and not printed. A custom token with no usable login does not post or change a comment. Selecting the comment needs Python 3 on the runner. The ownership tests run the same selector and need Python 3 too.

### Changed

- `tracemark-domain`, `tracemark-parser` and `tracemark-index` now set `description` and `repository`. The package version is still 0.5.0. Nothing has been published to crates.io.
- Printed limitations, the guide, the HTML report, the desktop footnote and the MCP instructions say that JSX such as `<Card />` is not a call. Rust path calls are still linked only when the path is the indexed owner. Relative `export ... from` statements are recorded as imports. Architecture guard is what checks them against a policy. Without architecture rules, imports are still not an architecture pass.

### Security

- `serde_json` 1.0.154 is replaced by 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650, RUSTSEC-2026-0659). The root lock and `desktop/Cargo.lock` both change. It is reached from `tracemark-index`, `tracemark-cli` and `tree-sitter`, and in the desktop app also from Tauri.
- Yanked `serde`, `serde_core` and `serde_derive` 1.0.229 are replaced by 1.0.230 in both lockfiles. 1.0.230 declares a minimum of Rust 1.71, which is below this crate's 1.90 floor.
- Desktop only: `cookie` 0.18.2 is replaced by 0.18.3 (RUSTSEC-2026-0594). The path is `wry` and `tauri-runtime` into `tauri` 2.12.5, plus `tauri-plugin-dialog` and `tauri-plugin-fs`. Tauri itself was not upgraded.
- Desktop only: `url` 2.5.8 is replaced by 2.5.9 (RUSTSEC-2026-0592). The path is Tauri, `tauri-utils`, `tao`, `wry`, `urlpattern` and `schemars`. `form_urlencoded` moved from 1.2.2 to 1.2.3 because `url` 2.5.9 requires that update; nothing else was bumped for it.
- Desktop only: yanked `pin-project-lite` 0.2.17 is replaced by 0.2.19. It is reached through `tokio`, `futures-util` and the GTK bindings Tauri uses on Linux. No RustSec advisory was published for this crate; cargo-deny rejects it because the version is yanked. 0.2.19 is the current non-yanked 0.2 release and declares a minimum of Rust 1.37.

The package version is still 0.5.0. The index schema is 5; an older index is dropped and rebuilt on the next scan. No advisory was ignored to make the audit pass.

## 0.5.0

### New: desktop app

- Tracemark for Windows, macOS (Apple Silicon) and Linux. The installers are attached to the release as `tracemark-desktop-v0.5.0-*`, each with a SHA-256 file and signed build provenance.
- **Explore:** open a project folder, search symbols, and see each symbol's signature, calls and callers with evidence labels. Click a name to follow the chain.
- **Review a change:** the same rule-based review as `tracemark review`, with the recommendation, findings and call sites.
- The app runs the same engine locally. Its only permission beyond its own commands is the folder picker, and a strict content-security policy applies.
- The installers are not code-signed yet. The README explains the Windows and macOS warnings.

### Docs

- New [quick guide](docs/guide.md) for first-time users.

## 0.4.0

### New: connector for AI coding agents (MCP)

- `tracemark mcp --project <path>` serves the project to AI coding agents over the Model Context Protocol (JSON-RPC on stdin and stdout). It works with Claude Code, Claude Desktop, Cursor and other MCP clients.
- Six tools: `tracemark_symbols`, `tracemark_graph`, `tracemark_explain`, `tracemark_changes`, `tracemark_review`, `tracemark_scan`. Query tools rescan changed files first, so answers include the agent's latest edits.
- Results carry evidence classes. The server's instructions tell agents to treat `Inferred` links as leads to verify.
- The server answers only for the project it was started with, makes no network calls, and cuts results over 500 items with `truncated: true`.
- Supported protocol versions: 2025-06-18, 2025-03-26, 2024-11-05.
- The GitHub Action now downloads 0.4.0 by default.

## 0.3.0

### New: review a change before approving it

- `tracemark review --base <commit>` applies six fixed rules to the change and recommends one of: request changes, review carefully, approve after checks, or no rule flagged a risk. The rules are `removed-still-called`, `syntax-errors-added`, `signature-callers-untouched`, `wide-impact`, `no-test-calls` and `not-analysed`.
- Each finding names its rule, severity, file, line and evidence class, and lists the call sites behind it.
- `--markdown` prints a pull-request comment in which project names cannot add links, mentions or HTML. `--json` prints everything. `--fail-on` exits with code 3 for CI.
- New GitHub Action `Gabions256/tracemark@v0.3.0` posts the review on every pull request and updates the same comment on each push.
- `changes` JSON now includes `syntax_errors` and `syntax_errors_before` per file.

Still structure only. Nothing is run, built or tested, and no AI is involved.

## 0.2.0

CodeAtlas is now **Tracemark**. It traces every connection and marks each result with its evidence. The name changed because other code-intelligence projects already publish as "CodeAtlas", and because the `atlas` command clashed with an unrelated Homebrew tool. Behaviour is unchanged.

### Breaking: what to change

- The command is `tracemark` instead of `atlas`.
- The index lives in `<project>/.tracemark/` instead of `.codeatlas/`. The first `tracemark scan` builds a new index. The old `.codeatlas/` folder can be deleted.
- The project ignore file is `.tracemarkignore` instead of `.codeatlasignore` (same syntax). Rename the file if you have one.
- Crates are `tracemark-domain`, `tracemark-parser`, `tracemark-index` and `tracemark-cli`.
- Release archives are named `tracemark-v<version>-<target>`.
- The repository is `github.com/Gabions256/tracemark`. GitHub redirects the old address.
- Homebrew: `brew install gabions256/tap/tracemark`. An existing `codeatlas` install is migrated by `brew upgrade`.

## 0.1.1

### Fixed

- Two symbols whose 64-bit ids collide no longer abort the scan. The second one is left out of the index and the scan prints a warning naming it.
- `cargo binstall` metadata names the archive suffix exactly (`.tar.gz`, `.zip`).

### Release process

- The Intel macOS binary is now run in the release smoke test, under Rosetta. Before, it was built but never executed.

### Measured

On Windows, a generated TypeScript project of 1,500 files (15,000 functions, 45,000 call sites): full index build 1.9 s, rescan with nothing changed 0.4 s, rescan after one edit 0.45 s, `graph dependents --depth 3` 77 ms, index 10 MB. The very first read of freshly written files took 21 s; that is operating-system and antivirus cost, not the engine.

## 0.1.0

First public release. A local, offline command-line tool: no AI, no network access, no telemetry.

### Commands

- `atlas scan`: index a project into `<project>/.codeatlas/index.db`. Rescans reparse only changed files. Honours `.gitignore` and `.codeatlasignore` inside the project.
- `atlas symbols list`: functions, methods, classes, structs, interfaces, traits, modules, enums and type aliases, with signatures and parameters.
- `atlas graph dependencies` / `dependents`: call relationships, followed `--depth` hops.
- `atlas explain function`: structure of one function from indexed evidence. Not a description of behaviour.
- `atlas report --format html|json`: a self-contained report with no scripts and no external resources.
- `atlas changes --base <commit>`: symbols added, removed or changed since a git commit, and the callers that may be affected.
- `--json` on every command, `--project <path>` to query from elsewhere.

### Languages

TypeScript, TSX, JavaScript, JSX, Rust and Python. Syntax only (Tree-sitter): nothing is type-checked or run.

### Evidence

Every symbol, import and call is reported with its source position and an evidence class: `Syntax` (written in the source), `StaticAnalysis` (an import matched to a file by path) or `Inferred` (a call matched to a symbol by name). Nothing is reported as observed at runtime.

### Privacy

- Source code never leaves the machine.
- String default values in signatures are stored and shown as `"<redacted>"`.
- The index folder ignores itself in git.

### Known limits

- Calls are linked by name. `x.f()` is linked only when `x` is `this` or `self`.
- Rust calls inside macros are not seen. Rust and Python imports are not resolved. Python `K()` is not linked to class `K`.
- Symbol ids change when a symbol or its file is renamed.
- A folder or file that cannot be read is skipped, and the scan says the index is incomplete.
- `atlas changes` needs `git`, compares the working tree with one commit, and shows a renamed symbol as removed plus added.
- Binaries are not code-signed. Each archive has a SHA-256 file and signed build provenance (`gh attestation verify`).
