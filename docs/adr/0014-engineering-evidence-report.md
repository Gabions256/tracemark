# ADR 0014: One engineering evidence report, rendered two ways

Status: proposed (Milestone B4, package 0.5.0)

## Context

Change analysis, change guard, architecture guard, test recommendations and the review recommendation already exist. Each command prints its own result. A person or an agent reviewing a change had to read several outputs and could treat a missing finding, an unconfigured guard, or a recommended test as proof.

`tracemark review --json` is that review. Changing its JSON shape would break the published contract. The index schema is 5. The package version is 0.5.0. Neither should move because a report gained a version.

A git commit id does not describe a dirty working tree. A hash of bytes that were read does not authenticate the person who produced them, and two reads are not an atomic snapshot.

## Decision

1. `Index::engineering_report` builds one struct. It calls `Index::review`, which already calls change analysis, change guard, architecture guard and test recommendations. It does not parse source a second time and it does not apply a second set of rules. The embedded `review` value is the same review `tracemark review` prints.
2. Report schema version is `1` (`REPORT_SCHEMA_VERSION`). It is not the index schema and not the package version. JSON is `serde` of that struct. Markdown is `render_engineering_markdown` of the same value. The field names are stable. Lists that the engines already sort stay in that order. Attention rows are sorted by id, path and line.
3. `tracemark review` text, JSON and Markdown stay the review. `tracemark evidence` prints the engineering report. `--format json` or the global `--json` selects JSON. `--format markdown` is the default. `--save` writes `.tracemark/engineering-report.md` and `.tracemark/engineering-report.json` and does not publish them. A symbolic link at `.tracemark` or at either file is refused and not followed.
4. Exit code 3 is unchanged: enforcement that already blocks, or `--fail-on` at or above a finding. `EngineeringReport::fails` uses that rule. Test rows still do not change the recommendation or the exit code.
5. The desktop review screen calls this report. Its save button writes the Markdown and JSON the engine already rendered, under `.tracemark/` only. The old `review` command remains. MCP adds the read-only tool `tracemark_evidence`. `tracemark_review` still returns the review.
6. This repository's review workflow builds the pull-request binary. The action runs `tracemark evidence` when the binary has that command, and `tracemark review --markdown` when it does not. Both start with `### Tracemark review:`. The published 0.5.0 binary has no `evidence` command. `HEAD^1` remains a supplied baseline, not a pin.
7. Source identity is FNV-1a 64-bit (`fnv1a-64`), the same function the index already uses. It covers the HEAD commit and tree id, `git ls-files -s` for the staged blobs, the assume-unchanged and skip-worktree tags from `git ls-files -v`, the bytes of tracked files that were read and the mode Git uses for each of those worktree files, untracked files included in the analysis, the baseline policy bytes, the working-tree policy bytes, and the analysis configuration (schema, requested baseline, the commit that name resolved to, depth). The scanner does not read `.git/info/exclude` or the global git excludes file. A file it still indexes is hashed even when `git ls-files --exclude-standard` hides that file. Cache files this tool writes are omitted. A confirmed missing policy is a complete observation, with a digest of that absence. A component that cannot be read is `incomplete` or `unavailable`, and the combined status says so. `tree.dirty` means the index differs from HEAD, the worktree differs from the index, or an included untracked file exists. It does not mean the selected baseline is an older commit. The report is read twice, before and after `review`. If those combined digests differ, `changed_during_generation` is true and the report is not one moment. A change that is made and undone between the reads is not detected. `authenticates_owner`, `atomic_snapshot` and `head_describes_worktree` are false.
8. `outcome.code` is `request_changes`, `review_carefully`, `approve_after_checks` or `no_rule_flagged`, from the existing recommendation. `outcome.approval` is false. There is no quality score. `no_violation_in_checked_scope` is true only when a trusted policy was applied, change guard reported no violation, and architecture guard was configured, complete and `compliant`. That is not approval.
9. Attention splits findings the review already has: blocker is `blocking`, high and medium are `review_required`, info is `informational`. Unconfigured guards and incomplete checks are their own lists. A missing finding is not a pass. An unconfigured guard is not a successful guard.
10. `tests_executed` stays 0. Test results stay `not available`. Runtime coverage stays `not measured`. A present test file is a recommendation. A deleted or unreadable test is a gap. Neither was executed.
11. The report does not copy file bodies or environment variables. It can still contain paths, symbol names, import specifiers, test titles, diagnostic messages and policy text. `privacy.secret_scan` is `not performed`. Markdown escapes project text so a backtick, a pipe, or `<` / `>` cannot open a code span, a table cell or an HTML tag.

## Why

- Composing the existing review keeps one set of rules. A second engine would disagree with `tracemark review` on the same tree.
- A separate command keeps old review JSON valid. Agents that already parse that document do not have to learn a new shape.
- FNV-1a is already in the workspace. SHA-256 would be a new dependency or a new implementation, and it would still not be a signature. Naming the algorithm in the report stops a reader from treating the digest as authentication.
- Two reads detect an edit that lands during the report without claiming a filesystem snapshot the operating system did not take.
- Leaving tests unexecuted matches ADR 0013. This report must not look like a test run.

## Consequences

- `tracemark evidence --base HEAD` is trust `supplied`. Passing the full commit id is `pinned`. This command does not discover a baseline. `tracemark guard` without `--base` still does, and that result stays `discovered`.
- The first report on a new index says the index was stale, then rescans. `index.current` is true only when that rescan finished, nothing was unreadable, the source identity was complete, and the two reads matched. It is still not proof the bytes were still the whole time.
- A conflict stage, a symlink, a non-UTF-8 path, or an unreadable file makes the matching fingerprint incomplete. The target bytes of a symlink are not read.
- Markdown cuts long symbol, architecture, impact, test and attention lists and says the JSON has the rest. The JSON is the full struct the engines returned, including their own truncation flags.
- `--save` and the desktop save button write only those two names. They do not upload the report.
- The checkout demonstration in `docs/benchmarks/engineering-evidence.md` and `.json` is one run of the regression fixture. Its commit id belongs to that temporary repository. Another run gets another commit id. The file bytes of the policy digests are stable for that fixture. The combined digest is not, because it includes the commit id.

## When to revisit

- Authorised test execution is a later milestone. It must not be added by filling `tests_executed` from a recommendation.
- A stronger identity (a signed commit, an external timestamp, or a real snapshot) is a new decision. This digest must not be redescribed as that.
- If review JSON should become this report, that is a breaking change and needs its own version bump. Today the two documents stay separate on purpose.
- Milestone C, a package release, and real-world validation are separate assignments. This ADR does not start them.
