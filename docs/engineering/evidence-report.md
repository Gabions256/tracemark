# Engineering evidence report

Schema version 1. Package 0.5.0. Index schema 5. The report schema is none of those other two numbers.

`tracemark evidence` prints this report. JSON is the struct. Markdown is a rendering of that same struct. The field names below are the JSON names. An agent should read the fields, not guess from a sentence.

The example is one real run of the checkout fixture: [engineering-evidence.json](../benchmarks/engineering-evidence.json) and [engineering-evidence.md](../benchmarks/engineering-evidence.md). The notes for that run are [engineering-evidence-notes.md](../benchmarks/engineering-evidence-notes.md).

`tracemark review --json` is still the review object. It has no `schema_version`. Do not treat it as this report.

## Closed values

These strings are exact. A different spelling is not a synonym.

| Field | Values |
| --- | --- |
| `outcome.code` | `request_changes`, `review_carefully`, `approve_after_checks`, `no_rule_flagged` |
| `outcome.approval` | `false`. This build does not set `true`. |
| `baseline.trust` | `pinned` when `--base` is the full commit id. `supplied` for any other name, including `HEAD` and `HEAD^1`. This command does not emit `discovered`. `tracemark guard` without `--base` still can. |
| `baseline.head_describes_worktree` | `false` |
| `source.*.status` | `complete`, `incomplete`, or `unavailable` |
| `source.*.algorithm` | `fnv1a-64` |
| `source.changed_during_generation` | `true` only when the combined digest taken before `review` differs from the one taken after. |
| `source.authenticates_owner` | `false` |
| `source.atomic_snapshot` | `false` |
| `policy.applied` | `baseline`. The working-tree policy is recorded and is not the policy that was applied. |
| `verification.change_guard` | `configured` or `unconfigured` |
| `verification.architecture_guard` | `configured` or `unconfigured` |
| `verification.tests_executed` | `0` |
| `verification.test_results` | `not available` |
| `verification.runtime_coverage` | `not measured` |
| `privacy.file_contents_included` | `false` |
| `privacy.environment_included` | `false` |
| `privacy.secret_scan` | `not performed` |
| `index.schema` | `5` on this package |

`outcome.no_violation_in_checked_scope` is `true` only when a trusted policy was applied, change guard reported no violation, and architecture guard was configured, complete, and `compliant`. It is not approval and it is not `outcome.code`.

There is no `quality_score` field and no risk percentage.

## What each group means

`schema_version` is this contract. `tracemark_version` is the package that built the report.

`baseline` is the comparison that was requested, the commit it resolved to, where that name came from, and the trust class above. `head` is the current commit. `head_tree` is that commit's tree id. Neither describes staged bytes, uncommitted edits, or untracked files.

`source` identifies bytes that were read. Each fingerprint has `algorithm`, `digest` (absent when nothing could be hashed), `status` and `note`. The parts are:

- `committed` — HEAD commit id and `HEAD^{tree}`.
- `staged` — `git ls-files -s`, plus the assume-unchanged and skip-worktree tags from `git ls-files -v`. A conflict stage is `incomplete`. A flag with no byte change is still a different identity, because change guard treats that path as incomplete.
- `worktree` — each tracked file that was opened, plus the mode Git uses for that worktree file (`100644`, `100755`, or another Git mode). `git diff-files` supplies a mode that differs from the index. The lookup path is the Git path: a literal backslash is not turned into a directory separator. A symlink is not followed. A mode Git does not track, because `core.filemode` is false, is not a separate identity. An index-only mode change, such as `git update-index --chmod`, changes the staged digest and does not by itself change the worktree digest.
- `untracked` — untracked files included in the analysis. The scanner does not read `.git/info/exclude` or the global git excludes file, and a file it still indexes is part of this digest. The index database and its journal, wal, shm, recovery lock, and `.tracemark/.gitignore` are omitted. `node_modules`, `target`, `dist`, `build`, `__pycache__`, `.venv` and `venv` are omitted.
- `policy_baseline` and `policy_worktree` — the policy bytes. A confirmed missing file is a complete observation of that absence. A policy that cannot be read is `unavailable`.
- `configuration` — report schema, the requested baseline string, the commit that name resolved to, and the caller depth. The requested name alone is not the comparison.
- `combined` — FNV-1a of those digests in that fixed order.
- `combined_before` — the combined digest from the read taken before analysis.

Equal digests are not proof the tree was still during the whole read. A digest does not authenticate an owner.

`tree` lists staged paths against the baseline, worktree paths against the index, untracked paths that were included, and cache paths that were omitted. `dirty` means uncommitted state: the index differs from HEAD, the worktree differs from the index, or an included untracked file exists. A later commit than the baseline is not dirty by itself. Those paths stay in `staged_against_baseline`. A policy file that is confirmed absent is a complete observation. A policy that cannot be read is `unavailable`, and the combined status says so.

`policy` names the file, which copy was applied, both digests, whether they differ, the policy version, the mode, and whether a trusted policy existed.

`index` is freshness after the rescan this report always performs. `was_stale` means the index did not match the tree at the start, including a database that had never finished a scan. `current` is true only when the rescan finished, nothing was unreadable, the source identity was `complete`, and the two reads matched. That is still not a snapshot.

`configuration` repeats the requested base, the depth, both schema numbers, and the test counters. `tests_executed` here is also 0.

`outcome` is the existing review recommendation, with a stable `code`, the label a person sees, the reason, and `means`. Read `code`. Do not infer a result from `label`.

`attention` copies findings into `blocking` (blocker), `review_required` (high and medium) and `informational` (info). `incomplete` and `unconfigured` are checks that did not finish or were not set up. An empty finding list is not a pass. An unconfigured guard is not a successful guard. Rows are sorted by `id`, `path`, then `line`.

`review` is the existing review document: changed files and symbols, impact edges, guard findings, architecture rows, test recommendations, and the limitations those engines already print. Evidence classes on those rows stay `Syntax`, `StaticAnalysis` and `Inferred`. Relationship text such as `historical-import` is not a current import. `removed` on an architecture row is a confirmed removal. `uncertain` is not. Test `availability` of `present` is not an executed test. `deleted` and `unavailable` are gaps.

`verification` is the short form of what was and was not checked. `tests_recommended` counts present test files. `tests_gaps` counts the others.

`privacy` says the report does not include file bodies or environment variables, and that no secret scan was performed. `may_contain` lists the kinds of project text that can still appear: file paths, symbol names, import specifiers, test titles, diagnostic messages, and policy descriptions.

`limitations` is a sorted list. Every important limit is also a field above, not only a sentence.

`next_actions` is advice for a person. It is not a new finding.

## Markdown

The first line is `### Tracemark review: ` plus the recommendation label, so the GitHub Action can keep reading that line. The sections are: review summary, source and baseline identity, changed files and symbols, change scope verification, architecture verification, dependency and impact analysis, recommended tests, verification gaps, limitations, and recommended next actions. Change scope verification lists blocking, review-required and informational findings. Each of those rows includes the finding's evidence class and its supporting call sites. The impact section lists caller locations and each caller's evidence class. An informational finding is still not a pass. A caller list that stops says the JSON has the rest.

Long lists are cut in Markdown. The JSON has the rest, and the Markdown says so. Project text is one line. `<` and `>` are written as `&lt;` and `&gt;`. A backtick or a pipe in project text cannot open a code span or a table cell.

## Command

```
tracemark evidence --base HEAD --depth 2
tracemark evidence --base <full-commit-id> --format json
tracemark evidence --save
```

`--save` writes the two files under `.tracemark/` and prints nothing to the network. `--fail-on blocker|high|medium` exits 3 on the same rule as `tracemark review`. Enforcement that already blocks also exits 3.

The read-only MCP tool is `tracemark_evidence`. `tracemark_review` is unchanged.

The desktop review screen shows this report and can save it on the same computer. Saving is a button. The app does not upload the file.
