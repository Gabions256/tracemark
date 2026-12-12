# ADR 0011: Change guard uses the policy at the baseline commit

Status: accepted (Milestone B1, package 0.5.0)

## Context

Developers need to say which files an AI coding assignment may change, and to see changes outside that scope. The existing review rules are a fixed list. They do not read a project policy.

A policy that lives only in the working tree can be edited by the same assignment it is meant to constrain. If that edit is the rule set, the assignment can widen `allowed`, drop `protected`, or add an exception and then pass its own check. A parser that skips unknown syntax can also turn a broken file into an empty allow-list, which is weaker than refusing the file.

The change list already comes from git (`changes.rs`, ADR 0004). A second diff implementation would disagree with `tracemark changes` and `tracemark review`.

## Decision

1. The policy file is `.tracemark/policy.toml`. It is parsed in `tracemark-index` (`policy.rs`). The CLI, the review screen and the MCP tool `tracemark_guard` print the same result. They do not parse the file themselves.
2. This build reads version 1 only. The file is a TOML subset: assignments, double-quoted strings, integers, arrays of strings, and an `architecture` array of inline tables (ADR 0012), plus `#` comments. Other tables, single quotes, unknown keys, duplicate keys and unsupported globs are errors. There is no new TOML crate. A file this parser does not understand is not treated as an empty allow-list or as a passed architecture check.
3. Keys are `version`, `mode` (`warn` or `enforce`, default `warn`), `baseline` (a git ref, default `HEAD`), `allowed`, `protected`, `exclude` and `exceptions`. The same pattern text cannot sit in more than one of `allowed`, `protected` and `exclude`. Different patterns may overlap. A protected match wins over an exclusion and over an allowed path. Only `exceptions` can override protection, and an exception that matches the policy path is rejected.
4. The rules are the policy blob at the baseline commit (`git cat-file`). The working-tree bytes are compared with that blob and reported. They are not applied.
5. `tracemark guard` with no `--base` discovers the baseline. It reads the policy at `HEAD`. If that file names `baseline`, the named commit must be `HEAD` or an ancestor, the policy at that commit must exist, and that policy must confirm the same commit. Otherwise the command errors. It does not fall back to the policy at `HEAD`. Discovery is labelled `discovered`. It is not independent owner approval. A policy file in Git does not prove a person approved it, and a commit id does not prove who created it.
6. `--base <commit>` uses the policy at that commit and does not follow a different `baseline` name written in the file. The result is `pinned` when the argument is the full commit id, and `supplied` when it is another name (`HEAD`, `HEAD^1`, a branch, or an abbreviation). `tracemark review` always passes its compare commit this way, so a review of `HEAD` does not follow a policy that points at an older ref. This repository's review workflow builds the pull-request binary and sets `install: false`, then the action runs `tracemark review --base 'HEAD^1'`. That name is `supplied`, so enforcement still applies for that invocation. A supplied name is not an immutable pin.
7. Added, modified, deleted, renamed, copied, staged and untracked paths are classified. A rename is classified on both paths. Two renames that share a destination and differ in source are both kept. A path that is not a relative path inside the project is `unsafe-path` and is not treated as allowed. On Windows, `\` is a separator. Elsewhere a backslash is part of the file name. A path that is not valid UTF-8, or that contains a control character, is not matched to an allowed pattern. The check does not read the filesystem to interpret a pattern. The policy path is always `policy-changed`.
8. `warn` prints findings and exits 0. `enforce` exits 3 when a violation exists and the baseline was pinned or supplied. A discovered baseline still lists those findings, including `baseline-unpinned`, and does not exit 3. A missing trusted policy is a warning: nothing was authorised, and that is not a pass. An in-scope path is `StaticAnalysis` evidence about the pattern match. It is not a claim that the edit is correct. `assume-unchanged` and `skip-worktree` paths are `check-incomplete`. They are not a pass. The check is not a filesystem sandbox.
9. `.tracemark/.gitignore` is `*` plus `!policy.toml`, so the policy can be committed and the index files stay ignored. A file that is still exactly `*` is rewritten on the next open. Any other contents are left alone. Untracked files at the exact generated paths `.tracemark/index.db`, its journal, wal, shm and `index.db.recovering`, and `.tracemark/.gitignore`, are omitted unless a protected pattern matches them. A tracked change to those paths is reported. A nested file that only shares one of those names is not omitted. Gitignored untracked files other than the policy file are not listed.
10. Git also runs `merge-base --is-ancestor`, with the same argument list and environment as ADR 0004.

## Why

- Parsing in the index keeps one decision for the CLI, review, the desktop screen and MCP.
- Trusting only the committed blob means an uncommitted edit cannot authorise itself.
- Refusing a baseline that does not confirm itself stops a committed policy from pointing at an ancestor that has no policy, and then silently using the newer rules.
- A hand-rolled subset rejects syntax this build does not mean to accept. Deserialising with a full TOML crate would need a new dependency and could drop unsupported fields.
- Reusing `changes.rs` keeps one git invocation style, including `CREATE_NO_WINDOW` on Windows.

## Consequences

- A committed policy is the rule set for the commit it was read from. It is not proof that a person approved it. An agent can commit a protected edit, a weaker policy, or a new `baseline`, and a discovered check against the new tip will not see those commits. Pass `--base` with the commit the owner authorised. Enforcement runs only for that explicit comparison.
- `tracemark review` always supplies its compare commit, so it does not follow the policy's `baseline` field. `tracemark guard` without `--base` does, and labels that `discovered`.
- Patterns are case-sensitive. Gitignored untracked files other than the policy file are not listed. `assume-unchanged` and `skip-worktree` hide paths from a normal diff; those paths are an incomplete check, not a pass.
- The check opens the index, so a damaged index can be recovered as on any other command. The decision does not read symbol tables.
- Other repositories that use the action with `install: true` still download the published 0.5.0 binary. This repository's own review workflow does not: it builds the candidate and passes `install: false`. The action now runs `tracemark evidence` when that command exists, and `tracemark review --markdown` otherwise. Release 0.5.0 has no `evidence` command. See ADR 0014.

## When to revisit

- Architecture rules now live in this file. See ADR 0012. A second policy file would be a new decision.
- If a real policy needs more than 500 patterns, or globs other than `*` and `**`, raise the limit in the same change as the tests.
- If review should follow the recorded baseline instead of the compare commit, that is a separate decision. Today the two commands differ on purpose.
