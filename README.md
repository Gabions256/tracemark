# Tracemark

Open-source code intelligence for understanding, exploring and verifying software built by humans and AI agents.

Status: 0.5.0. A local engine that indexes a project, links calls and imports, and reviews changes. It comes as a desktop app, a command-line tool (`tracemark`), a GitHub pull-request bot and a connector for AI coding agents. No AI inside, no network, no upload.

New here? Read the **[quick guide](docs/guide.md)**.

## Install

**Desktop app:** download the installer for your system from the [latest release](https://github.com/Gabions256/tracemark/releases/latest):

| System | File |
| --- | --- |
| Windows | `tracemark-desktop-v<version>-windows-x86_64.exe` |
| macOS (Apple Silicon) | `tracemark-desktop-v<version>-macos-arm64.dmg` |
| Linux | `tracemark-desktop-v<version>-linux-x86_64.AppImage`, or `.deb` |

The installers are not code-signed yet:
- **Windows:** SmartScreen shows "Windows protected your PC". Choose **More info**, then **Run anyway**.
- **macOS:** the app may be reported as "damaged". Run `xattr -cr /Applications/Tracemark.app` once.
- **Linux:** the Linux build needs WebKitGTK 4.1, which Ubuntu 22.04 and later include.

**Command-line tool:** prebuilt binaries for Linux (x86_64), Windows (x86_64) and macOS (Apple Silicon and Intel) are attached to each [GitHub release](https://github.com/Gabions256/tracemark/releases). Download the archive, unpack it and put `tracemark` on your `PATH`.

    # macOS and Linux, with Homebrew
    brew install gabions256/tap/tracemark

    # Any platform with Rust: downloads the release binary
    cargo binstall --git https://github.com/Gabions256/tracemark tracemark-cli

    # Any platform with Rust: builds from source (needs a C compiler)
    cargo install --git https://github.com/Gabions256/tracemark tracemark-cli

Each archive has a `.sha256` file next to it. Check it before running the binary, for example `sha256sum -c tracemark-v0.1.0-x86_64-unknown-linux-musl.tar.gz.sha256`.

Each archive also has signed build provenance. With the GitHub CLI, `gh attestation verify <archive> -R Gabions256/tracemark` confirms it was built by this repository's release workflow.

The Linux binary is statically linked (musl), so it runs on any x86_64 distribution.

The binaries are not code-signed. Windows SmartScreen and macOS Gatekeeper may warn the first time you run `tracemark`. On macOS, `xattr -d com.apple.quarantine ./tracemark` removes the warning for a binary you downloaded and trust.


## Use

    tracemark scan ./my-project
    cd my-project
    tracemark symbols list
    tracemark graph dependencies
    tracemark graph dependents handleCheckout --depth 2
    tracemark explain function handleCheckout
    tracemark report --format html > report.html
    tracemark changes --base HEAD --depth 2
    tracemark guard
    tracemark tests --base HEAD
    tracemark review --base main
    tracemark evidence --base main     # one report: review, identity, gaps
    tracemark mcp --project .          # for AI coding agents, see below

From a checkout, replace `tracemark` with `cargo run -p tracemark-cli --`. Add `--json` to any command for machine-readable output, and `--project <path>` to query a project from elsewhere.

`scan` honours `.gitignore` files and a `.tracemarkignore` file (same syntax) anywhere inside the project. Ignore files above the project root, global git excludes and `.git/info/exclude` are not read, so the same tree indexes the same way on every machine. `.git`, `.tracemark`, `node_modules`, `target`, `dist`, `build`, `__pycache__`, `.venv` and `venv` are always skipped, even if an ignore file re-includes them. A malformed ignore rule is reported as a warning and not applied.

`scan` writes its index to `<project>/.tracemark/index.db`. That folder ignores the index files in git, and does not ignore `.tracemark/policy.toml`, so a change-guard policy can be committed. A checkout whose ignore file is still the old `*` is updated to `*` plus `!policy.toml` the next time the index is opened. Any other contents of that ignore file are left alone. A rescan reparses only files whose content changed. Nothing else in the project is touched. A database file SQLite rejects as corrupt, or as not a database, is replaced on the next open and rebuilt by the next scan. A locked database is still an error: the opener waits one second, then stops, and does not delete the file. If another process holds the recovery lock, the second open stops as well and does not replace the database. On Windows the other process can still have the database file open, so the process that holds the lock can also fail to delete it. Both opens then stop and leave the damaged file in place; the next open replaces it. A file that disappears between the check and the delete is treated as already removed. That lock is the operating system's lock on `.tracemark/index.db.recovering`, not the age of the file. A crash leaves the file behind, unlocked, and the next open continues. Delete that file only when you know no process is recovering, then run the command again. A disk or permission error replaces the file only when a full read shows it is not a SQLite database. A missing file, a short read, a permission error or any other unread header is not deleted. `.tracemark`, `.gitignore` inside it, `index.db`, and the journal, wal, shm and recovery-lock names are not followed when they are symbolic links, and a link is not deleted. This is not a guarantee that every race is closed: a link swapped in after the check can still be followed by SQLite, and removing a finished lock is not atomic with the check that the name is still ours.

`symbols`, `graph`, `explain` and `report` read that index. They refuse to answer when no scan has finished, including after the database was replaced or rebuilt, and `--allow-stale` does not override that. If a supported file was added, edited or deleted since a finished scan, they stop and ask you to scan again. `--allow-stale` then prints the saved answers and a warning, even when that scan indexed no files. With `--json`, a refusal prints the error on stderr and no JSON document. A path the walk could not read is a warning (`the index may be incomplete`) and is omitted from the result; it does not by itself make the index stale. `changes`, `review`, `evidence` and `mcp` rescan before they answer. `guard` and `tests` open the index, because every command does, but those two decisions do not read the symbol tables. `tests` reads git and the files. The MCP tools add a second text block starting with `Incomplete:` when some paths could not be read. `tracemark_tests` does not scan and does not run tests. `tracemark_evidence` is the engineering report. It does not replace `tracemark_review`.

A folder or file that cannot be read (for example, no permission) is skipped with a warning, and the summary says the index is incomplete (`skipped` in JSON). An unreadable project root is an error.

String default values in signatures are replaced with `"<redacted>"`, before anything is stored, so an API key written as `def f(key="sk-...")` does not reach the index or the reports. Literal types (`m: "on" | "off"`) and other defaults (`tip=0`, `None`) are shown as written. A secret in a numeric default is not hidden. Call names and import paths are stored as written.

## What changed, and what it may affect

`tracemark changes` compares the working tree with a git commit (`--base`, default `HEAD`). It needs `git` installed and the project inside a git repository. It rescans the index first.

For each changed file it reports the symbols that were added, removed, had their signature changed, or only their body changed. These come from comparing the source text of the two versions: evidence `Syntax`. New untracked files count as changed; git-ignored files do not.

For a changed symbol, `may affect` lists the callers linked to it, followed `--depth` hops: evidence `Inferred`, because the links are name matches. For a removed symbol, it lists the call sites that still use its name. Files no adapter handles are listed as "changed, not analysed".

It does not say whether a change works, is correct, or is tested. Other limits:

- Callers written as `x.f()` (other than `this`/`self`) are not found, as for `graph`.
- A symbol renamed inside a file shows as one removed and one added.
- A changed method also shows its class as body changed.
- Only the working tree against one commit. Two commits cannot be compared with each other yet.

git is run read-only (`rev-parse`, `diff`, `ls-files`, `cat-file`, and `merge-base` for change guard), never through a shell. A `--base` starting with `-` is rejected. The fsmonitor setting is switched off for these calls, so repository settings cannot start another program, and git's own index file is not rewritten.

## Review a change before you approve it

`tracemark review --base <commit>` runs `changes`, then applies fixed rules and gives a recommendation. It is built for code from AI agents, and for any change too large to read line by line.

| Rule | Severity | Flags |
| --- | --- | --- |
| `removed-still-called` | blocker | A removed function, method or class is still called, and the call now links to nothing. |
| `syntax-errors-added` | high | A changed file has more parser errors than before. |
| `signature-callers-untouched` | high | A signature changed and some callers are in files the change did not touch. |
| `wide-impact` | medium | A changed function has 10 or more callers within `--depth`. |
| `no-test-calls` | info | A new or changed function outside test code is not called by name from any test. |
| `not-analysed` | info | A changed file Tracemark cannot read. |
| `protected-path` | high | A changed path matches a protected pattern in the policy at `--base`. An allowed path or an exclusion does not override it. |
| `outside-scope` | medium | A changed path is not allowed, protected or excluded by that policy. |
| `policy-changed` | high | `.tracemark/policy.toml` was added, modified or deleted. The working-tree copy is not the policy that was applied. |
| `unsafe-path` | high | A changed path is absolute or escapes the project. It is not treated as allowed. |
| `protected-exception` | info | A protected path matches an exception in the trusted policy. That is visible, and it is not proof the change is correct. |

The recommendation follows from the most severe finding:

| Most severe finding | Recommendation |
| --- | --- |
| blocker | Request changes |
| high | Review carefully before approving |
| medium | Approve after checking the listed items |
| info, or none | No rule flagged a risk |

Every finding lists the call sites behind it, each with its evidence class.

It is structure only. Tracemark does not run, build or test the code, and no AI is involved. "No rule flagged a risk" is not a statement that the change is correct, and the output says so every time. The same review also prints test recommendations from `tracemark tests`. Those rows do not change the recommendation above and do not change the exit code. Tests executed stays 0.

- `--markdown` prints a pull-request comment, `--json` the full data.
- `--fail-on blocker|high|medium` exits with code 3 when such a finding exists, for CI. `review` also exits 3 when the trusted policy sets `enforce` and change guard found a violation, or architecture guard found a newly introduced violation. An existing architecture violation is listed and does not by itself exit 3.

## Change guard

`tracemark guard` compares the working tree with a policy file, `.tracemark/policy.toml`. The policy that counts is the copy committed at the baseline, not the copy in the working tree. An edit that widens `allowed`, drops `protected`, or adds an `exceptions` entry does not authorise itself.

With no `--base`, the baseline is discovered from the committed policy's `baseline` field (or `HEAD` when the field is absent). That discovery is not independent owner approval. A policy file in Git does not prove a person approved it, and a commit id does not prove who created it. An agent can commit a protected edit, a weaker policy, or a new baseline, and a discovered check against the new tip does not see those commits. `--base <commit>` uses that commit and does not follow a different name written in the file. Pass the full commit id to pin it. A name such as `HEAD` or `HEAD^1` is the caller's comparison: enforcement can apply, and the name is not itself a pin. A baseline that is not an ancestor of `HEAD`, or whose own policy does not confirm that name, is an error. The check refuses it instead of using a newer policy.

```toml
version = 1
mode = "warn"
baseline = "HEAD"
allowed = ["src/checkout/**"]
protected = ["src/auth/**", "db/**"]
exclude = ["dist/**"]
exceptions = ["src/auth/README.md"]
```

This build reads version 1 only. `mode` is `warn` (the default) or `enforce`. Warn prints findings and exits 0. Enforce exits 3 when there is a violation and the baseline was pinned or supplied. A discovered baseline still lists the findings and does not exit 3. That exit means the policy was not satisfied. It does not mean an in-scope change is correct.

Patterns use `/`. `*` matches inside one path segment. `**` matches any number of segments, including none, so `src/**` also matches a file whose path is exactly `src`. A trailing `/` matches that directory and everything under it. The same pattern text cannot appear in more than one of `allowed`, `protected` and `exclude`. A protected path is still reported when a broader allow or exclusion also matches it. Only `exceptions` can override protection, and an exception that matches `.tracemark/policy.toml` is rejected. Patterns are case-sensitive.

A rename is judged on the old path and the new path. Two renames that share a destination and differ in source are both kept. Added, modified, deleted, renamed, copied, staged and untracked files are all listed. Patterns use `/`. On Windows, `\` is a separator. Elsewhere a backslash is part of the file name and is not turned into a directory. A path that is not valid UTF-8, or that contains a control character, is not treated as allowed. Gitignored untracked files other than the policy file are not listed. Untracked copies of the exact generated files `.tracemark/index.db` (and its journal, wal, shm and recovery lock) and `.tracemark/.gitignore` are omitted, unless a protected pattern matches them. A tracked change to those paths is reported. A nested file that only shares one of those names is not omitted. Git can hide a tracked file from the normal diff with assume-unchanged or skip-worktree. Those paths are reported as an incomplete check, not as a pass. This is not a filesystem sandbox or a complete activity monitor.

A missing policy is a warning: nothing was authorised, and the command does not pretend the check passed. A malformed or unsupported policy at the baseline is an error, before any finding. A malformed policy that exists only in the working tree, with no baseline policy, is also an error. It is not treated as "no policy". A malformed edit of a valid baseline policy is a `policy-changed` finding. The working-tree copy is not applied.

`--json` prints the files, the findings, the matched pattern, `baseline_trust` (`pinned`, `supplied` or `discovered`), `enforcement_applied`, the architecture report, and the evidence class `StaticAnalysis`. The text output says the same limits.

## Architecture guard

Architecture guard uses the same policy file and the same baseline. It checks import boundaries. It does not use an AI model, and it does not decide that the software is correct or secure.

Add an `architecture` array. Each rule is an inline table. Other TOML tables are still rejected. A policy with no `architecture` key, or with `architecture = []`, is not a successful architecture check: no import was checked.

```toml
architecture = [
  { id = "ui-db", description = "Presentation must not import the database", severity = "high", from = "src/ui/**", to = "src/db/**" },
  { id = "domain-infra", description = "Domain must not import infrastructure", severity = "medium", from = "src/domain/**", to = "src/infra/**", except_from = "src/domain/legacy/**" }
]
```

`id` is a stable name, 1 to 64 letters, digits, `.`, `_` or `-`. `description` is plain text, up to 200 characters. `severity` is `high`, `medium` or `info`. `from` is the importer path. `to` is the resolved target path. Both use the same patterns as change guard. `except_from` and `except_to` are optional. An exception applies only when every exception pattern that is set matches. An exception has to be in the trusted baseline. A working-tree edit cannot add one, and it cannot delete a rule.

What is checked:

- Relative JavaScript and TypeScript imports, including `import type`, `import "./file"`, `export { name } from`, `export type { name } from` and `import("./file")` when the argument is a string.
- The target is chosen by the same path candidates the index already uses: the written path, common extensions, `index.*`, and a `.js` specifier that points at a `.ts` file. That is static analysis of the path. It is not the TypeScript compiler.
- A resolved target that matches `to`, from a file that matches `from`, is a violation. The finding names the rule, the file, the line and column, the specifier, the resolved path and the evidence class.

What is not a pass:

- A specifier that does not resolve, including package names, aliases and `tsconfig` paths. It is `unresolved`. It is not treated as a relationship that satisfied the rule.
- `require("...")` and `import x = require("...")`. They are `not-checked`. They are not resolved, and they are not a silent pass. `require(expr)` without one string literal is `incomplete`.
- A specifier that contains a backslash, starts with `/`, or contains `:`. That path form is unsupported. The row is `incomplete`, not `unresolved`.
- `import(expr)` when the argument is not a string. The check is `incomplete`.
- Rust and Python files. When a rule's `from` pattern matches one, the file is `not-checked`. It is not compliant.
- A file outside every rule's `from` pattern. It is not listed.
- A symlink, including when an ancestor directory is the link. The check does not follow it and does not read the target.
- A file over 1 MiB, a file that is not UTF-8, or a file the parser cannot read. The check is `incomplete`. An index conflict stage is not read as a clean deletion.
- A path the walk could not stat. Confirmed absence is only "not found". Permission denied, and any other I/O error, are unread evidence. They do not confirm that a baseline violation was removed.
- A Git path that is not valid UTF-8. It is skipped, the report says so, and `complete` is false. That skip is not a pass. Change guard still treats a non-UTF-8 path in the diff as not allowed.

The report status is one of `unconfigured`, `violated`, `unresolved`, `not-checked`, `incomplete` or `compliant`. `compliant` means the files that were checked had no current violation and no unresolved import. It is not proof that every import in the project was checked, and it is not proof the software is correct or secure.

The index and the working tree are read separately. When a row comes from only one of them, the message names that copy. JSON also has `source`: `both`, `index` or `working-tree`. A staged violation is still reported when the working tree is clean. A working-tree violation is still reported when the index is clean.

Each row also has a comparison: `introduced`, `existing`, `removed`, `uncertain`, `unchanged` or `new`. The key is the importer path (the path before a rename), the specifier and the import kind. The same specifier on a new line is the same edge. A resolved path that newly matches a rule is `introduced` even when the specifier text did not change. A pre-existing violation is listed and is not attributed to an unrelated edit. Only an introduced violation can make `enforce` exit 3, and only when the baseline was pinned or supplied. `removed` means both copies were read, or confirmed absent, and the baseline edge is gone from both. Confirmed absence is a missing path, not a permission error or another I/O failure. It is not proof the code is now correct. `uncertain` means a copy could not be read, so the removal is not confirmed. That row is `incomplete`, and it is not a pass. `uncertain` does not block.

`tracemark review`, its Markdown and JSON, the desktop review screen and `tracemark_guard` show this same report. An introduced violation is also a review finding, at the rule's severity. An existing violation is a review finding at info, so the recommendation does not treat it as a new defect. The architecture report still keeps the rule's severity.

## Test recommendations

`tracemark tests --base <commit>` answers which existing JavaScript and TypeScript tests to consider for a change, and why. The default base is `HEAD`. It does not run those tests, install dependencies, evaluate a test config, or read a test result. Tests executed is 0. Test results are not available. Runtime coverage was not measured. A recommendation is not coverage and not proof the change is correct.

The same result is included in `tracemark review` (text, `--json` and `--markdown`), the desktop review screen, and the read-only MCP tool `tracemark_tests`. There is one engine. Test rows do not change the review recommendation or its exit code.

A test file is recognised by name: `*.test.js`, `*.test.jsx`, `*.test.ts`, `*.test.tsx`, `*.spec.js`, `*.spec.jsx`, `*.spec.ts`, `*.spec.tsx`, and a path under `__tests__`, `tests`, `test` or `spec`. That is a filename convention. Jest, Vitest and Node's test runner are not detected, and no package script is run. A case title is kept only when `it` or `test` is called with a plain string. `describe` is a suite title. The recommendation names the file. `test_name` is null. A title is not proof that case reaches the change. `it.only` and a template with `${` have no title. A title is not invented when only the file is known.

Recommendation strength is not the domain evidence class:

| Strength | Meaning | Domain evidence |
| --- | --- | --- |
| `linked` | The test file imports the changed module by a one-hop relative path, or the test file itself is in the change. A one-hop match of a deleted path, or of the old path of a rename, stays `linked` and is `historical-import`. | `StaticAnalysis` for the import. The changed test file is in the git diff. |
| `inferred` | A relative import chain reaches the change, within 3 hops from the test file. A name-matched call is added only when that same copy, the index or the working tree, already has an import that reaches the file. An import in the other copy does not qualify it. | `StaticAnalysis` for the chain. `Inferred` for the name. |
| `heuristic` | The convention key matches. The key drops one of `__tests__`, `tests`, `test` or `spec`, a trailing `.test` or `.spec`, and a leading `src/`. | `Inferred`. Not a compiler result. |

A similar name with a different key is rejected. It is not a recommendation. A bare name match without a resolved import is rejected. `require()`, a package name, an alias, a backslash, a leading `/`, a `:` in a specifier, and `import()` without a string are not resolved. They make the check incomplete. They are not a link and not a pass.

Ordering is present files, then verification gaps, then `linked`, `inferred`, `heuristic`, then the test path. One test is one row. Extra reasons stay on that row. The index and the working tree are not collapsed: a relationship that exists in only one copy is kept, and `source` is `both`, `index` or `working-tree`. A name match is qualified only by an import in that same copy.

Each reason has `resolution`: `current` when the import target is in that copy, `historical` when the specifier names a deleted path or the old path of a rename, and `not-applicable` otherwise. `historical-import` is not a current import. The chain ends at the path the specifier names.

Each recommendation has `availability`: `present` when the index or the working tree still has the file's text, `deleted` when the change removed the file and no current copy has text, and `unavailable` when the current copies are gaps. `tests_recommended` counts present files. `tests_gaps` counts the others. A deleted or unavailable row stays visible and cannot be run. When no present test was recommended, the outcome is `unknown`. That does not mean no tests are necessary.

`complete` is false when a file was skipped, a chain was longer than 3 hops, a symlink was not followed, or an import could not be resolved. A symlink, including an ancestor directory, is not followed. Gitignored tests are not listed. The result is computed when you ask. It is not stored, and the index schema stays 5.

The hand-labelled corpus and its precision, recall and F1 are in [docs/benchmarks/test-intelligence.md](docs/benchmarks/test-intelligence.md). That corpus is synthetic. It is not a measure of real-world accuracy. The same page records one read-only inspection of a public project. That inspection is not part of the score, and that project's tests were not executed. `examples/test-intelligence` is a small TypeScript tree used to show the command. Its tests are not executed.

## Engineering evidence report

`tracemark evidence --base <commit>` is one report for a change. It calls the same review, so the findings, the guards and the test rows are the ones those commands already produce. It does not parse the source a second time and it does not invent a second set of rules. Report schema 1 is separate from index schema 5 and from package 0.5.0.

The report answers what changed, whether that change was inside the trusted policy, which symbols may be affected, whether an architecture rule was violated, which existing tests to consider, what was actually checked, and what is still unknown. `outcome.code` is `request_changes`, `review_carefully`, `approve_after_checks` or `no_rule_flagged`. `outcome.approval` is false. There is no quality score. A missing finding is not proof the change is correct. An unconfigured guard is not a successful guard. Tests executed stays 0. Runtime coverage was not measured.

HEAD is the current commit. It does not describe staged content, uncommitted edits or untracked files. The source identity is FNV-1a of the commit and tree, the staged blobs, the tracked files that were read, untracked files included in the analysis, both policy copies, and the analysis configuration. The algorithm name in the report is `fnv1a-64`. A digest names bytes that were read. It does not authenticate a person, and the two reads are not an atomic snapshot. If the tree changes while the report is built, `changed_during_generation` is true.

`--format json` prints the struct. `--format markdown` is the default and is the same evidence. `--json` also selects JSON. `--save` writes `.tracemark/engineering-report.md` and `.tracemark/engineering-report.json` on this computer and does not upload them. A symbolic link at that directory or at either file is refused. `--fail-on` and an enforcing policy exit 3 on the same rule as `tracemark review`.

`tracemark review` text, JSON and Markdown stay the review. They do not grow a `schema_version`. The desktop review screen shows this report and can save it. The read-only MCP tool is `tracemark_evidence`.

The report does not include file bodies or environment variables. Paths, symbol names, import specifiers, test titles, diagnostic messages and policy text can still be sensitive. Secrets are not scanned. The field list, the closed status strings, and a real JSON example are in [docs/engineering/evidence-report.md](docs/engineering/evidence-report.md). One checkout run is in [docs/benchmarks/engineering-evidence.md](docs/benchmarks/engineering-evidence.md).

### On every pull request

Add `.github/workflows/tracemark.yml` to any repository:

    on: pull_request
    permissions:
      contents: read
      pull-requests: write
    jobs:
      review:
        runs-on: ubuntu-latest
        steps:
          - uses: actions/checkout@v4
            with:
              fetch-depth: 2
          - uses: Gabions256/tracemark@v0.5.0
            with:
              fail-on: blocker

The action downloads the release binary and checks its SHA-256. Release 0.5.0 has no `evidence` command, so that binary still runs `tracemark review --markdown`. A binary that has `tracemark evidence` prints the engineering report instead. Both comments start with `### Tracemark review:`. This repository's own review workflow builds the pull-request binary and sets `install: false`, so it uses the report from that build. The action posts one comment and updates that comment on each push, and writes the review to the job summary. It updates a comment only when that comment was written by the account the token authenticates as. When the token is the workflow's automatic token and GitHub returns no login, that account is `github-actions[bot]`. A custom token keeps the login GitHub returns for it. When that lookup fails or the login is not a GitHub login, the action leaves every comment unchanged. Choosing the comment needs Python 3 (`python3` or `python`) on the runner. If Python is missing, the action leaves comments unchanged. The ownership tests in `crates/tracemark-cli/tests/comment_owner.rs` run this same selector, so `cargo test` needs Python 3 as well. Pull requests from forks get a read-only token, so they get the job summary but no comment. Linux, macOS and Windows runners work.

## Use from AI coding agents (MCP)

`tracemark mcp --project <path>` runs Tracemark as an [MCP](https://modelcontextprotocol.io) server on stdin and stdout. AI coding agents can then ask it for facts about the project instead of guessing, and check their own edits before calling them done.

Claude Code:

    claude mcp add tracemark -- tracemark mcp --project /path/to/project

Claude Desktop, Cursor and other clients that read an `mcpServers` config:

    {
      "mcpServers": {
        "tracemark": { "command": "tracemark", "args": ["mcp", "--project", "/path/to/project"] }
      }
    }

| Tool | Answers |
| --- | --- |
| `tracemark_symbols` | Where symbols are, with signatures. |
| `tracemark_graph` | What a symbol calls, or what calls it, with file:line:column. |
| `tracemark_explain` | The structure of one function and the limits of that evidence. |
| `tracemark_changes` | What changed since a commit, and what it may affect. |
| `tracemark_evidence` | One engineering report: the review, source identity, attention, verification gaps and limitations. `approval` is false. The digest does not authenticate a person. |
| `tracemark_review` | Rule-based findings, the change-guard result, the architecture-guard result, test recommendations, and a recommendation for the change. This is not the engineering report. |
| `tracemark_tests` | Existing JavaScript and TypeScript tests to consider for a change, with the evidence for each. Does not run them. `tests_executed` is 0. |
| `tracemark_guard` | Allowed, protected, excluded, exception and architecture decisions from the trusted policy. |
| `tracemark_scan` | Re-index and report counts and warnings. |

- **Fresh answers:** every query tool rescans changed files first, except `tracemark_tests`, which reads git and the files and does not scan. Answers include the agent's own latest edits. `tracemark_tests` and `tracemark_evidence` do not run tests. `tracemark_evidence` reads the tree twice and says when those reads differ.
- **Evidence labels:** results carry the same evidence classes as the CLI. The server's instructions tell the agent to treat `Inferred` links as leads to verify.
- **Scope and privacy:** the server answers only for the project given at start, and it cannot be pointed at other folders. It makes no network calls, and nothing it sees leaves the machine (the agent itself may send its results to its own AI provider).
- **Large results:** results over 500 items are cut, and say so (`truncated`).

## What each language adapter can establish

All adapters are syntax-only (Tree-sitter). None type-checks or runs code.

| Language | Extensions | Symbols, signatures, parameters, call sites | Export detection | Import resolution |
| --- | --- | --- | --- | --- |
| TypeScript | ts, tsx, mts, cts | yes | `export`, `export { a }`, `export default a` | relative specifiers to project files |
| JavaScript | js, jsx, mjs, cjs | yes | same; unknown in files with no `import` or `export` | relative specifiers to project files |
| Rust | rs | yes | a `pub` modifier is present (not reachability) | none |
| Python | py | yes | none | none |

## What the output does and does not claim

- A symbol means a declaration exists at that source range. It does not mean the code runs or works.
- Every call site and import is reported with its file, line and column. That position is the evidence.
- A call is `Inferred` when exactly one project function or method has that name (same file first, then the whole project). It is a name match. It was not type-checked or observed.
- A call is `Unresolved` when no name or several names match. The note says which. Library calls, built-ins and dynamic calls land here.
- `f()` is matched to functions and `new X()` to classes.
- Rust `Type::f()` is linked only when `Type` is the indexed owner of that symbol (the type or module in its qualified name, such as `Cart` for `Cart.new` or `inner::Bag` for `inner.Bag.make`). `Vec::new()` does not link to a project function named `new`. `use` aliases and type aliases are not followed. A longer path such as `crate::inner::f` stays unresolved when the indexed owner is only `inner`. `Self::f()` is linked only from a method, to a symbol with that method's owner. `Self` in a module function, a free function, or a function nested inside a method stays unresolved: a module is not treated as an impl. The note on the call says which of these applied. The link is still `Inferred`: the path text matched, it was not name-resolved by rustc.
- `this.f()` and `self.f()` are matched to methods. Any other `x.f()` is never linked, because the type of `x` is unknown: `console.log()` must not link to a project method called `log`. The note gives the number of methods with that name.
- Every symbol, import and call carries an evidence class in JSON (`evidence`) and in the HTML report:
  - `Syntax`: written in the source at that position. All symbols, unresolved imports, unresolved calls.
  - `StaticAnalysis`: an import matched to a project file by path convention. `tsconfig` paths and `package.json` exports are not read.
  - `Inferred`: a call matched to a symbol by name.
  - `RuntimeObserved`, `TestResult` and `AiSuggestion` exist as classes but nothing produces them yet.
- "Exported" in a script file means an `export` names the symbol. A file with no `import` or `export` may be CommonJS, so its symbols are reported as unknown, not as "not exported".
- For Rust the flag only means a `pub` modifier is present, including `pub(crate)`. It does not mean the item is reachable from outside the crate.
- `graph` returns at most 5000 edges. When more exist, the output says so (`"truncated": true` in JSON).
- `explain` describes structure: where a function is, its signature, what it calls, what calls it. It does not say what the code does.
- Symbol ids are a hash of file path, qualified name and kind. They survive edits and moves within a file. They change on rename or file move.

## Not done yet

- Rust calls written inside macros (`println!("{}", f())`, `assert!(g())`) are not seen at all: macro arguments are not parsed as code.
- JSX such as `<Card />` is not read as a call. A React component used only in JSX shows no callers, which does not mean it is unused.
- Without architecture rules, `review` does not check imports. With rules, only relative JavaScript and TypeScript imports whose importer matches a rule are checked. A target that is gone from both the index and the working tree becomes unresolved. It is not described as a satisfied rule. `require()` is not resolved.
- Rust `Self::f()` inside a function nested in a method is not linked, even though the method's `Self` is in scope for the compiler.
- A freshness check and the query after it are separate. A file saved in that gap is not in the answer. The same is true of an edit that lands while a scan is reading other files, and of an ignore-file edit after the check has passed.
- Index files under `.tracemark` are refused when they are symbolic links. A link swapped in after that check, and a recovery lock removed by name after its identity check, are races this build does not close. Two processes can both fail to replace one damaged file while the other still has it open; the next open recovers it. Advisory locks can also fail to exclude other machines on some network filesystems. This is not absolute filesystem isolation.
- Python `K()` is not linked to class `K`: it stays `Unresolved`. A generic call written `f::<T>()` and computed callees are not recorded. `Type::<T>::f()` is recorded.
- No Rust or Python import resolution. `require()` is recorded and architecture guard reports it as not checked. It is not resolved to a file. CommonJS `exports`, `tsconfig` paths and package exports are not resolved. A relative `export { name } from` is recorded and resolved with the same path rule as `import`. An import alias (`import { helper as h }`) does not rename call targets, so `h()` stays unresolved.
- A resolved import does not choose between two functions of the same name. The import can point at one file while the call stays `Unresolved` because the name is ambiguous.
- No type references, inheritance, or data flow.
- No documentation comments.
- Symbol ids change when a file is moved or a symbol is renamed. They survive edits inside the file.
- Winget manifests are in the repository but not submitted. No crates.io package yet ([packaging](packaging/README.md)). Binaries are not code-signed, and there is no Linux ARM or Windows ARM build.
- No AI explanations. Nothing records runtime behaviour, test results or coverage. `tracemark tests` recommends existing JavaScript and TypeScript tests and does not run them. A recommendation is not coverage. Package names, aliases, `require()` and `import()` without a string are not resolved. Traversal stops after 3 resolved relative imports. Jest, Vitest and Node's runner are not detected. `no-test-calls` is still only a name check. The synthetic benchmark is not real-world accuracy. `tracemark evidence` reports tests executed as 0. It does not run tests, generate tests, or measure coverage.
- The engineering report's digest is FNV-1a of bytes this process read. It is not a signature, not an owner check, and not an atomic snapshot. A change made and undone between the two reads is not detected. HEAD is not the working tree. The report can contain paths, names, import specifiers, test titles, diagnostics and policy text. It does not scan those strings for secrets, and it does not copy file bodies or environment variables.
- Change guard does not decide whether an in-scope edit is correct. Architecture guard does not decide whether the software is correct or secure. A discovered baseline is not owner approval. Pass `--base` with the commit the owner authorised to judge commits that may have moved the branch, the policy, or the recorded baseline. A commit id still does not prove who created it. Patterns are case-sensitive, so on a case-insensitive filesystem two names that differ only by case can be different patterns. Gitignored untracked files, other than the policy file, are not listed. assume-unchanged and skip-worktree paths are an incomplete check. Neither check is a filesystem sandbox. Package imports, aliases and Rust or Python imports are not architectural passes.

Where the work stands, and what comes next, is in [docs/engineering/roadmap.md](docs/engineering/roadmap.md).

## Crates

- `tracemark-domain`: shared types. No internal dependencies.
- `tracemark-parser`: Tree-sitter integration and language adapters.
- `tracemark-index`: the shared engine. Discovery, incremental SQLite index, link resolution, queries, reports.
- `tracemark-cli`: the `tracemark` binary. Argument parsing and printing only.

Design decisions are in [docs/adr](docs/adr).

## Develop

    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked

A C compiler is required: the Tree-sitter grammars and SQLite are built from source. On Windows with a long checkout path, set `CARGO_TARGET_DIR` to a short path.

Minimum supported Rust version (MSRV): 1.90, set by `rust-version` in `Cargo.toml`. CI checks it alongside stable on Linux, Windows and macOS, builds the docs, and runs `cargo deny check` (advisories, licences, bans, sources; config in `deny.toml`).

## Release

1. Bump `version` under `[workspace.package]` in `Cargo.toml` and the three internal versions under `[workspace.dependencies]`, and add a `CHANGELOG.md` entry. Merge.
2. Push a matching tag: `git tag v0.2.0 && git push origin v0.2.0`. A version with a suffix (`0.2.0-rc.1`) becomes a pre-release.
3. The release workflow tests, builds and smoke-tests `tracemark` for Linux x86_64 (static), Windows x86_64, macOS arm64 and macOS x86_64. Only when all four pass does it create a **draft** release with the archives and SHA-256 files.
4. Review the draft on GitHub and publish it by hand.

Pull requests that change `release.yml`, `Cargo.toml` or `Cargo.lock` run the same build as a dry run, without publishing.

Licence: Apache-2.0.
