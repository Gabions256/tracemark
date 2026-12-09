# Engineering roadmap

Tracemark helps a developer check software, including software an AI agent just edited, without asking that agent whether it succeeded. The check has to be local, repeatable, and labelled with how it was established.

This roadmap is the sequence for that. It is not permission to build every phase in one change. One reviewable milestone at a time. Package version on this branch: **0.5.0**. Index schema: **4**.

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
| 3 Change guard and architecture guard | Policies the developer writes down | **Deferred.** Needs a config format, validation, and tests that a violation cites the rule and the import. Default must be report, not block. |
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
| Package version | Still 0.5.0. Index schema 4. |

**What changed**

- Rust path calls keep the path and link only when it equals the symbol's indexed owner. `Vec::new()` does not link to a project `fn new`. Review no longer treats that library call as a caller of a removed `fn new`.
- Query commands refuse a stale index. An empty index says it is empty. `--allow-stale` is the explicit exception.
- A corrupt or non-database index file is replaced. A locked file is not.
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

No new dependency. No network crate added (the workspace lockfile has no `reqwest`, `hyper`, `openssl`, `native-tls`, `curl` or `tokio`). The new database column stores a path such as `Vec` or `Cart::<u8>`, which is source text the parser already trusted as a name. Query errors name project-relative paths, not the machine path of the index. Corrupt-file replacement deletes only `index.db` and a `-wal` / `-shm` sibling inside `.tracemark`.

**Not done in this milestone**

Change guard, architecture rules, test execution, evidence-report format beyond today's `report` and `review --json`, `doctor`, MCP client tests, symbol ids that survive a file move, and the rest of pull request #21 (Windows console flag, Action comment ownership, crates.io metadata, validation reports).

**Release**

Not ready to tag. The behaviour change is real, but the owner publishes releases by tagging, and this branch is not merged. Windows and macOS were not run here.
