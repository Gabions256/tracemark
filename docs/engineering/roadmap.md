# Engineering roadmap

Tracemark helps a developer check software, including software an AI agent just edited, without asking that agent whether it succeeded. The check has to be local, repeatable, and labelled with how it was established.

This roadmap is the sequence for that. It is not permission to build every phase in one change. One reviewable milestone at a time. Package version on this branch: **0.5.0**. Index schema: **5**.

## How to read the statuses

- **Verified** — in the tree, and a test covers the behaviour.
- **In progress** — this branch.
- **Deferred** — real, but not this milestone. The reason is in the row.
- **Blocked** — needs the owner (a release, a winget submission, a paid API, a merge).

## Where the phases landed

The original phases are kept so later work can be found. The order below is the one this repository can support. Advanced phases stay deferred while the foundation still has known false-link and staleness bugs. Those two are what this branch fixes.

| Phase | Intent | Status on this branch |
| --- | --- | --- |
| 0 Reconnaissance | Know what 0.5.0 actually is | Done for this session. Inventory: [capability-inventory.md](capability-inventory.md). |
| 1 Code intelligence | Correct links, fresh index, corpus | **In progress.** Path-qualified Rust calls, stale-index refusal, corrupt-index rebuild, corpus tests. |
| 2 AI change intelligence | Symbol-level diff against an explicit baseline | **Partial, already shipped in 0.2.0–0.3.0.** Working tree versus one commit. Two-commit compare is deferred. |
| 3 Change guard and architecture guard | Policies the developer writes down | **Partial.** Change guard and architecture guard are on this branch. Test intelligence is still deferred. |
| 4 Test intelligence | Which tests, then authorised execution | **Deferred.** `no-test-calls` is only a name heuristic. Execution must wait for an explicit permission model. |
| 5 Evidence reports | One document a person can re-read | **Deferred** until change guard and test recommendations exist to put in it. Today's `report` and `review --json` stay. |
| 6 MCP | Stable tools, bounded results, guidance | **Partial, shipped in 0.4.0.** This branch adds one sentence to the server instructions. Client compatibility with Claude Code and Codex was not re-tested. The spec directory also has schema dates this server does not advertise (2025-11-25, 2026-07-28). |
| 7 Security diagnostics | `doctor`, supply chain, signed releases | **Deferred.** Checksums and build provenance already exist for release archives. `doctor` does not. |
| 8 Live UI-to-source | Click an element, see the component | **Deferred.** No DevTools client in the tree. Do not claim it. |
| 9 Runtime intelligence | Import traces, do not invent them | **Deferred.** No trace importer. The static graph must not be labelled as a trace. |
| 10 Architecture knowledge | ADRs and contracts as explicit references | **Deferred.** Do not invent architectural intent from filenames. |
| 11 Desktop | One coherent app | **Shipped in 0.5.0** for explore and review. This branch only makes the symbol view rescan. No new screens. |
| 12 Benchmarks | Numbers from a named corpus | **Deferred** as a suite. A small local timing may be written into the progress record when it was actually run. |
| 13 Adoption | Install, demo, voluntary feedback | **Partial.** README, guide, installers, winget manifests (not submitted). No telemetry. |

## Milestone A — this branch

Name: foundation evidence.

In scope:

- Stop linking `Vec::new()` to an unrelated `new`.
- Say when a query would use a stale index, and refuse unless `--allow-stale`.
- Rebuild a corrupt index file. Do not delete a locked one.
- Lock the behaviour in tests, including a corpus for aliases, re-exports, dynamic import, cycles, monorepo duplicates, renames and deletes.
- Write this roadmap and the capability inventory.

Out of scope, on purpose:

- Change-guard configuration.
- Running tests.
- New languages.
- Stable symbol ids across file moves. The id includes the path so two `main` functions stay distinct. Following a git rename inside `scan` is a later change. ADR 0010 records that.
- Merging pull request #21. This branch does not contain its Windows console flag, its Action comment fix, or its reports.

## Milestone B — next, after A is reviewed

Independent change verification.

- A policy file for allowed paths, protected paths and exclusions. Invalid policy is an error, not a silent allow.
- Findings that cite the rule, the path, and the evidence class. Default is warn.
- Architecture rules that are import edges the engine can already see (a presentation file importing a database file). No rule that needs a type-checker.
- The policy file itself compared with a named baseline, so an edit to the policy is visible.
- A first test recommendation that is more than `no-test-calls`, still labelled heuristic or linked, never "this test passed".
- A versioned JSON report that includes the baseline commit, the engine version, freshness, and the findings. Markdown export of that same data.

Still out of scope for B: executing tests, browser inspection, eBPF, multi-repo.

## Milestone C — agent trust

- MCP tool list reviewed against the spec dates the server does not speak yet. Add a date only after a test speaks it.
- `tracemark doctor` printing checks it actually ran.
- The Action comment bug (it can overwrite a person's comment that starts with the marker). Prefer landing the fix already written on pull request #21 rather than rewriting it.
- A small benchmark script with checked-in inputs and a place to paste the machine, the command and the result. No number without that paste.

## Milestones D–F

Unchanged from the product mandate, and not scheduled in code until B and C are reviewed:

- D: authorised test execution and a function workbench that refuses functions with hidden dependencies.
- E: a local, opted-in UI inspection session for one React/TypeScript dev build, plus import of an existing trace file.
- F: explicit links from a markdown heading or an OpenAPI path to a file, then optional extra roots the user names.

## Dependency map

```
domain types
    → parser (syntax, qualifier on path calls)
        → index (scan, links, freshness, changes, review, report)
            → cli (including MCP)
            → desktop (separate workspace, calls the index)
            → GitHub Action (downloads a release binary, not this crate)
```

Nothing in `cli` or `desktop` decides a link. A new evidence class has to be produced in the index, or it will be a lie in the UI.

Change guard (milestone B) depends on the import table that already exists for TypeScript and JavaScript. It does not depend on a new parser language. Rust and Python imports are not resolved, so a rule about those imports must say "not checked" rather than "no violation".

## Competitive notes

Inspected 9 December 2026 (Africa/Kampala) via the GitHub API. Descriptions and licences are what that API returned, plus the first lines of a licence file when the API said `NOASSERTION`. No source from these projects was copied. Star counts are GitHub's, not a quality judgement.

| Project | Licence seen | Last push (Africa/Kampala) | What it suggests for Tracemark |
| --- | --- | --- | --- |
| [redhat-et/ripwire](https://github.com/redhat-et/ripwire) | Apache-2.0 | 9 Dec 2026, 23:31 EAT | Agents want a blast radius and a test list before they read files. Tracemark's gap is the test list and the policy check, not another search command. |
| [Graphify-Labs/graphify](https://github.com/Graphify-Labs/graphify) | Apache-2.0 | 9 Dec 2026, 04:27 EAT | Docs, SQL and PDFs in one graph. Tracemark should link a document only when it names a file, and should label that as a reference, not as a call. Later (milestone F). |
| [sunerpy/codegraph-rust](https://github.com/sunerpy/codegraph-rust) | MIT | 9 Dec 2026, 21:56 EAT | The closest design: Tree-sitter, SQLite, MCP, no model inside. Tracemark's difference is the evidence class on every row and the review rules. Do not widen languages to compete. |
| [dertin/code-system-graph](https://github.com/dertin/code-system-graph) | Apache-2.0 text in `LICENSE` (API SPDX was NOASSERTION) | 4 Oct 2026, 14:37 EAT | Cross-repository impact. Tracemark stays one root until the user names a second. |
| [kyanosq/groundgraph](https://github.com/kyanosq/groundgraph) | Apache-2.0 | 30 Sep 2026, 12:04 EAT | Same "evidence for agents" pitch. No extra scope taken from it. |
| [Vindettobkb/codegraphy-lite](https://github.com/Vindettobkb/codegraphy-lite) | MIT (API name is `CodeGraphy-lite`) | 23 Nov 2026, 18:08 EAT | Visual architecture. Tracemark's desktop already shows calls. A new graph canvas is not the next milestone. |
| [einad5/codegraph](https://github.com/einad5/codegraph) | Apache-2.0 | 20 Mar 2026, 11:42 EAT | Claims architecture boundaries and diff impact. That is milestone B, implemented only for checks this engine can already prove. |
| [briancai/code-analyzer-cli](https://github.com/briancai/code-analyzer-cli) | GPL-3.0 text in `LICENSE` (API SPDX was NOASSERTION) | 24 Jun 2026, 15:19 EAT | GPL. Do not copy code into this Apache-2.0 tree. |
| [nextest-rs/nextest](https://github.com/nextest-rs/nextest) | Apache-2.0 | 9 Dec 2026, 20:53 EAT | A test runner to shell out to later, under an explicit allow. Not a library to vendor now. |
| [microsoft/playwright](https://github.com/microsoft/playwright) | Apache-2.0 | 9 Dec 2026, 23:30 EAT | Trace files are a future import format (milestone E). Do not embed the runner. |
| [istanbuljs/nyc](https://github.com/istanbuljs/nyc) | ISC | 17 May 2026, 19:05 EAT | Coverage JSON is evidence of class TestResult only after a real file is parsed. Not started. |
| [semgrep/semgrep](https://github.com/semgrep/semgrep) | LGPL-2.1 | 9 Dec 2026, 23:27 EAT | LGPL. Pattern rules are a different product. Tracemark's rules stay structural and in-process. |
| [gitleaks/gitleaks](https://github.com/gitleaks/gitleaks) | MIT | 9 Dec 2026, 07:11 EAT | Secret scanning of a whole history is not this tool. Tracemark already redacts string defaults before storing them. |
| [modelcontextprotocol/inspector](https://github.com/modelcontextprotocol/inspector) | Apache-2.0 for new code; older contributions may remain MIT (see its `LICENSE`). Package version 2.18.0 | 8 Dec 2026, 08:56 EAT | Useful later to test the MCP server. Not wired into CI here. |
| [modelcontextprotocol/modelcontextprotocol](https://github.com/modelcontextprotocol/modelcontextprotocol) | Apache-2.0 transition, same note as the inspector. Schemas present: 2024-11-05, 2025-03-26, 2025-06-18, 2025-11-25, 2026-07-28, draft | 9 Dec 2026, 00:25 EAT | This server speaks the first three dates only. |
| [anthropics/claude-code](https://github.com/anthropics/claude-code) | No SPDX licence. `LICENSE.md` points at Anthropic's commercial terms | 9 Dec 2026, 23:46 EAT | A client to document how to configure. Do not copy its code. Compatibility was not re-tested. |
| [open-telemetry/opentelemetry-ebpf-instrumentation](https://github.com/open-telemetry/opentelemetry-ebpf-instrumentation) | Apache-2.0 | 9 Dec 2026, 23:55 EAT | eBPF is out of scope until a trace file can be imported without collecting one. |
| microsoft/vally and `https://microsoft.github.io/vally/` | Not confirmed | — | `gh api repos/microsoft/vally` returned 404. The site was not fetched in this session. Not a source for behaviour. |

## Progress record

### Milestone A — foundation evidence

| | |
| --- | --- |
| Starting commit | `34f68b51af0754ef8ea02e89f0a6409381d0d81d` on `main`. Tag `v0.5.0` is `493ac85`. |
| Branch | `cursor/foundation-evidence-21c2` |
| Status | Implemented on this branch. Not released. Not merged. |
| Package version | Still 0.5.0. Index schema 5 after the remediation below. |

**What changed**

- Rust path calls keep the path and link only when it equals the symbol's indexed owner. `Vec::new()` does not link to a project `fn new`. Review no longer treats that library call as a caller of a removed `fn new`.
- Query commands refuse a stale index. An index with no completed scan is refused as well, including a scanned-looking empty database that was only created or rebuilt. `--allow-stale` reads a completed scan and warns.
- A corrupt or non-database index file is replaced. A locked file is not. A symlink is not. A second recovery does not delete the file the first one is replacing.
- The desktop symbol view rescans before it reads one symbol.
- Corpus tests cover nested imports, aliases, re-exports, dynamic `import()`, cycles, monorepo duplicate names, rename, delete, unsupported files and malformed syntax.

**Changed modules**

`tracemark-domain` (`CallSite.qualifier`), `tracemark-parser`, `tracemark-index` (resolve, freshness, open, review notes, HTML limitations), `tracemark-cli` (including MCP instructions), `desktop` (one rescan, one footnote), README, guide, changelog, ADR 0010, this directory.

**Tests in this session (Linux, rustc 1.99.1)**

Baseline, before the edit: `cargo test --workspace --locked` — 58 passed, 0 failed. fmt and clippy were not run on that unmodified tree.

After the edit:

- `cargo fmt --all --check` — exit 0
- `cargo clippy --workspace --all-targets --locked -- -D warnings` — exit 0
- `cargo test --workspace --locked` — 76 passed, 0 failed (domain 1, cli 5, domain doc-tests counted in the crate unit tests, index unit 7, changes 13, corpus 8, index integration 23, parser 18)

`cargo deny` was not run: the `cargo-deny` binary is not installed here. No dependency was added. The desktop crate was not compiled. An offline `cargo check` in `desktop/` stopped because the `tauri` crate is not in the local registry. WebKitGTK development packages were not installed either (`dpkg` showed the GTK runtime library only). The desktop edit is one `scan()` call before a symbol is read, plus a footnote string.

**Timing (release binary, this machine, not a real repository)**

`target/release/tracemark` version string `tracemark 0.5.0`, built with the same toolchain. Each file is one exported function that calls the next file's function. That is much less code than the 0.1.1 Windows note (1,500 files, 15,000 functions, 45,000 calls, 1.9 s). Do not treat these numbers as that result, or as a result on Windows or macOS.

Wall clock is around the process. Peak RSS is `VmHWM` sampled while it ran.

| Files | Full scan | Unchanged rescan | `symbols list` (hashes files, then reads) | `graph dependencies f1` | Rescan after one edit | Index file |
| --- | --- | --- | --- | --- | --- | --- |
| 100 | 0.015 s, 7.8 MB | 0.003 s, 6.6 MB | 0.003 s, 6.6 MB | 0.002 s, 6.4 MB | 0.004 s, 7.9 MB | 86 KB |
| 500 | 0.023 s, 8.3 MB | 0.007 s, 7.1 MB | 0.005 s, 6.7 MB | 0.003 s, 6.5 MB | 0.008 s, 8.4 MB | 246 KB |
| 1500 | 0.057 s, 9.5 MB | 0.014 s, 7.9 MB | 0.009 s, 7.3 MB | 0.006 s, 6.8 MB | 0.016 s, 9.3 MB | 606 KB |

On this input, checking freshness inside `symbols list` costs less than an unchanged rescan. It does not reparse.

**Security**

No new dependency. No network crate added (the workspace lockfile has no `reqwest`, `hyper`, `openssl`, `native-tls`, `curl` or `tokio`). The new database column stores a path such as `Vec` or `Cart::<u8>`, which is source text the parser already trusted as a name. Query errors name project-relative paths, not the machine path of the index. Corrupt-file replacement deletes only `index.db` and a `-journal`, `-wal` or `-shm` sibling inside `.tracemark`, and only after the checks in ADR 0010. The recovery lock is `std::fs::File::try_lock`, not a new crate.

**Not done in this milestone**

Change guard, architecture rules, test execution, evidence-report format beyond today's `report` and `review --json`, `doctor`, MCP client tests, symbol ids that survive a file move, and the rest of pull request #21 (Windows console flag, Action comment ownership, crates.io metadata, validation reports).

**Release**

Not ready to tag. The behaviour change is real, but the owner publishes releases by tagging, and this branch is not merged. Windows and macOS were not run here.

### Milestone A remediation (same branch, after review)

Starting point for this pass: `8fa5ef03263f360b86f588ce2d8786cecc0bc8f8`. The package version stays 0.5.0. Schema moves from 4 to 5.

**Confirmed defects and what changed**

- An index that had never been scanned, and a project with no supported files, both looked fresh. `scan_state` is written in the scan transaction. Query commands refuse until that row exists. A finished scan of an empty project can still be read. `--allow-stale` does not apply before the first scan, and it does apply to a finished scan that indexed zero files and has since gained files.
- `Self::size()` inside `mod Cart` linked to a method `Cart.size`, because the module name was treated as an owner. `Self` now links only when the caller symbol is a method. A nested function inside a method stays unresolved. Type aliases and `use` aliases stay unresolved. `impl Trait for Type` is indexed under `Type`.
- Corrupt-file replacement could delete a database another process was recovering, and it followed a symlink at `.tracemark` or `index.db`. Recovery takes `index.db.recovering` first. A lock waits one second and is returned as an error. A disk error replaces the file only when the file does not start with the SQLite header. Symlinks are refused and not deleted. Source files are not deletion targets.
- `serde_json` 1.0.154, yanked serde 1.0.229, desktop `cookie` 0.18.2, `url` 2.5.8 and yanked `pin-project-lite` 0.2.17 failed cargo-deny. The lockfiles now use `serde_json` 1.0.157, `serde` / `serde_core` / `serde_derive` 1.0.230, `cookie` 0.18.3, `url` 2.5.9 (and its `form_urlencoded` 1.2.3) and `pin-project-lite` 0.2.19. No advisory was suppressed. Tauri was not upgraded. Paths are in the changelog.

**Races that stay open**

A freshness check and the query after it are two steps. A write in between is not seen. A scan reads each file once, so a write to a file not yet read, or already read, waits for the next scan. An ignore-file edit is seen on the next check. Recovery no longer treats a 30-second-old lock as a dead process: the operating system releases the lock when the process exits, and a held lock is not taken. A symlink swapped in after the check and before SQLite opens the file is not closed. Deleting a finished recovery lock checks the file identity and then deletes by name, and those two steps are not atomic. On Windows both recovery opens can fail while the other process still has `index.db` open. The damaged file is left in place and the next open replaces it. A file that is already gone at the delete is not an error. Advisory locks on some network filesystems do not exclude other machines. This is not absolute filesystem isolation.

### Final foundation acceptance

The three remaining review findings on the schema 5 candidate were defects, and they are fixed on this branch without a new crate:

- A recovery lock older than 30 seconds could be deleted while a live process still held it. That process then deleted the replacement lock on the way out, because removal used the path and not the file. Ownership is now `File::try_lock`. The lock file is removed only when it is still the same file.
- A header read that could not open or finish the file returned "not SQLite", and recovery could delete it. Only a complete 16-byte read that is not the SQLite magic allows that. Permission errors, missing files, short reads and other I/O errors do not. Busy and locked use SQLite's error code.
- `.tracemark/.gitignore` used `exists`, which follows a dangling symlink, and then wrote the target. The file is created with `create_new` or refused. `index.db-journal` is checked and, when recovery replaces a database, removed, alongside `-wal` and `-shm`.

No new dependency. Milestone A was merged as `25564774f663d4efb5734c968e4be0e4d9c07eab`. The accepted candidate is `28032cfae16709ed728a728093c730c1069517e4`. Milestone B has not been started.

**Accepted review qualifications**

These are documented limits of the merged foundation. They are not defects to reopen.

- The test `two_processes_recovering_a_corrupt_file_leave_a_usable_database` starts two threads in one process. It does not start two operating-system processes. Each thread still takes the operating system's lock on its own open file.
- A full 16-byte header is required before fallback recovery replaces a file after an error that is not SQLite's own corruption code. `NotADatabase` and `DatabaseCorrupt` are a separate path. Those files usually still have the SQLite header, so the header check would not replace them.

**Checked on this machine**

Windows, 10 December 2026 (Africa/Kampala). rustc 1.99.1 and rustc 1.90.0, both host `x86_64-pc-windows-gnu`. The MSVC linker is not installed, so the GNU toolchain is what this machine can run.

- `cargo fmt --all --check` passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` passed on 1.99.1.
- `cargo test --workspace --locked` passed on 1.99.1 (89 tests) and on 1.90.0 (89 tests). Tests behind `cfg(unix)` did not run. The recovery race test was repeated: five times on 1.99.1 and three times on 1.90.0, and it passed inside both full runs.
- `cargo deny check advisories bans licenses sources` with cargo-deny 0.20.2 passed for the root lock and for `desktop/Cargo.toml`. The lockfiles were not changed. No advisory id was added to an ignore list.
- Linux and macOS tests, rustdoc, and the desktop installers are the GitHub Actions jobs for this commit. The interactive desktop window, Claude Code and Codex were not exercised on this machine.

**Not a Milestone B report**

JSON for `symbols`, `graph`, `explain` and `report` is unchanged in shape. Stale and unscanned results are exit code 1, stderr text, and empty stdout. Incomplete results are exit code 0, the same JSON, and a stderr warning (or a second MCP text block, or `skipped` on the desktop commands).

### Pull request #21 — reconciled after Milestone A

Pull request #22 is merged. Pull request #21 stays open on `fix-0.6.0-validation` at `09b1234` and is not closed by this change. Its remaining work is brought onto a branch from `25564774f663d4efb5734c968e4be0e4d9c07eab`.

Kept from #21:

- Windows `CREATE_NO_WINDOW` (`0x08000000`) on the git command in `changes.rs`. It stops a console window in the desktop app. It does not change analysis.
- The review Action updates only a comment written by the account the token may act as. A login from `gh api user` is that account. `github-actions[bot]` is used only when the lookup is empty and the supplied token equals the workflow's automatic token. A custom token with an empty or invalid login does not update or create a comment. Another participant's comment that starts with the same marker is left in place. The selector is Python 3, which the runner and the ownership tests both need.
- `description` and `repository` on `tracemark-domain`, `tracemark-parser` and `tracemark-index`.
- The four reports under `docs/reports/`, with a note that they describe 0.5.0.
- The JSX limit, which is still true: `<Card />` is not a call. Import boundaries are architecture guard, and only for relative JavaScript and TypeScript imports when the trusted policy has rules.

Not kept from #21:

- The older recovery that deleted `index.db` on `NotADatabase` or `DatabaseCorrupt` only. Schema 5 is the recovery that shipped in Milestone A.
- Any current-documentation sentence that says Rust `Type::f()` is matched on `f` alone. That was the 0.5.0 finding. ADR 0010 is the current behaviour. The historical reports still say what 0.5.0 did.

### Milestone B — implementation sequence

Milestone A is accepted and pull request #23 is merged. One pull request per block. No test execution, no new languages, no desktop redesign, no paid API.

**B1 — Change guard**

Merged in pull request #24. The policy file is `.tracemark/policy.toml`, parsed in `tracemark-index`. See ADR 0011.

1. Invalid or unsupported policy is an error before any finding. When the baseline has no policy, the output says nothing was authorised. That is a warning, not a pass.
2. The policy names allowed paths, protected paths, exclusions and explicit exceptions. A rename is evaluated on both paths. A protected path is not bypassed by an exclusion or by an allowed-path rule. Only an explicit exception in the trusted policy may override protection, and the policy file itself cannot be excepted. The same pattern text cannot be both allowed and protected.
3. With no `--base`, the baseline is discovered from the committed policy (`baseline`, or `HEAD`). That discovery is not independent owner approval. A working-tree edit is a finding and is not applied. `--base` uses the policy at the commit you name and does not follow a different recorded name. The full commit id is `pinned`. Any other name is `supplied`.
4. `mode = "warn"` is the default and exits 0. `mode = "enforce"` exits 3 when a violation exists and the baseline was pinned or supplied. A discovered baseline lists the findings and does not exit 3. That is not a claim that an in-scope change is correct. A policy file in Git does not prove a person approved it.
5. `review`, the desktop review screen and `tracemark_guard` use the same decision.

**B2 — Architecture guard**

Merged in pull request #25. The rules are an `architecture` array in the same `.tracemark/policy.toml`. See ADR 0012. The index schema stays 5.

1. Relative JavaScript and TypeScript imports are resolved with the candidates the index already uses. There is no second graph and no TypeScript compiler.
2. Each row names the rule, the file, the line and column, the specifier, the resolved path when there is one, the evidence class, which copy was read (`both`, `index` or `working-tree`) and the comparison with the baseline (`introduced`, `existing`, `removed`, `uncertain`).
3. An unresolved specifier is not a pass. `require()` is not checked. A backslash, a leading `/`, or a `:` in a specifier is incomplete, not a resolved miss. Rust and Python files that match a rule are `not-checked`. A policy with no architecture rules checks nothing, and the output says so. A symlink, including an ancestor directory, is not followed. A removal is confirmed only when the index and the working tree were both read or confirmed absent. Permission denied and other I/O errors are not absence. A non-UTF-8 path keeps `complete` false.
4. A working-tree edit cannot drop a rule or add an exception. Only a newly introduced violation can block, and only when enforcement is applied. An existing violation stays visible.
5. Tests cover permitted and restricted imports, overlapping rules, unresolved and dynamic imports, renames, deletions, baseline trust, malformed policy, unsupported languages, a staged violation with a clean working tree, a working-tree violation with a clean index, an unreadable file that must not count as a confirmed removal, `require()`, a backslash specifier, an ancestor directory symlink, a metadata error that is not confirmed absence, and a non-UTF-8 path that must not leave the check complete.

**B3 — Test intelligence**

Merged in pull request #26. `tracemark tests` recommends existing JavaScript and TypeScript tests. It does not run them. See ADR 0013. The index schema stays 5. The accepted candidate is `099e1c9ba73b59929aed9603f0c97d52b2ba7ecc`. The merge commit on `main` is `c9e52ee3279903990090a37489bbfed2d91c1230`.

1. One engine in `tracemark-index`. The CLI, review text, JSON, Markdown, `tracemark_tests` and the desktop review screen read that result. Test rows do not change the review recommendation or its exit code.
2. `linked` is a one-hop relative import, including a historical path match, or the test file itself is in the change. `inferred` is a chain of at most 3 imports, or a name-matched call attached only when that same copy already has an import that reaches the file. `heuristic` is an equal convention key and stays domain evidence `Inferred`. `unknown` is the outcome when no present test was recommended. That is not "no tests are necessary". A deleted or unreadable test stays visible and is not counted as runnable. A specifier that names a missing file is `historical-import`, not a current import.
3. `require()`, package names, aliases, unsupported path forms and `import()` without a string are not resolved. They are not a pass. The index and the working tree are not collapsed. An import in one copy does not qualify a name match in the other. A symlink is not followed. Gitignored tests are not listed.
4. A hand-labelled corpus of 25 scenarios is scored in `benchmark_measures_precision_recall_and_f1`. The attention score is 18 true positives, 0 false positives and 5 false negatives (precision 1, recall 18/23, F1 36/41). The runnable score, present files only, is 17, 0 and 6 (precision 1, recall 17/23, F1 34/40). The labels were not changed. The five original misses are an alias, a chain longer than 3 hops, `require()`, `import()` without a string, and a test file that could not be read. `deleted-test` is the extra runnable miss. The corpus is synthetic. It is not real-world accuracy. The numbers are in `docs/benchmarks/test-intelligence.md`.

**B4 — Versioned engineering evidence report**

On this branch, starting from `c9e52ee3279903990090a37489bbfed2d91c1230`. `tracemark evidence` prints one report. See ADR 0014. The package stays 0.5.0. The index schema stays 5. Report schema is 1.

1. One struct in `tracemark-index`. JSON and Markdown are renderings of that struct. `tracemark review` JSON does not change.
2. The report carries schema version, package version, baseline identity and trust, source fingerprints, index freshness, the existing review (files, symbols, impact, guards, tests), attention, verification gaps, privacy notes and limitations.
3. A git commit is not the working tree. The digest is FNV-1a of the commit and tree, staged blobs, tracked file bytes, included untracked files, both policy copies, and the analysis configuration. `HEAD` does not describe uncommitted bytes. The digest does not authenticate a person. Two reads are not an atomic snapshot.
4. Tests executed is 0 in the body. A recommended test is not an executed test. An unconfigured guard is not a pass. There is no quality score.
5. The desktop review screen, `tracemark_evidence`, and the GitHub Action (when the binary has the command) use this report. `--save` writes under `.tracemark/` only.
6. Regression tests cover schema, ordering, baseline and policy identity, staged and worktree edits, untracked files, a dirty digest, index freshness, unconfigured guards, incomplete evidence, historical and conflicting findings, confirmed and uncertain removals, test gaps, truncation, JSON and Markdown, unsupported files, symlinks, privacy, and the old review JSON.
