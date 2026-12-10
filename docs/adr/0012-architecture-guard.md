# ADR 0012: Architecture guard reuses the trusted policy and the script import resolver

Status: accepted (Milestone B2, package 0.5.0)

## Context

Change guard (ADR 0011) says which paths an assignment may edit. It does not say which modules those files may import. A presentation file can stay inside `allowed` and still import a database module.

The index already resolves relative JavaScript and TypeScript specifiers by file-path convention (`relative_script_candidates`). It does not run the TypeScript compiler, and it does not read `tsconfig` paths or package exports. Rust and Python imports are stored as syntax and are not resolved.

A second dependency graph, or a new compiler, would disagree with the index and would add a dependency. An architecture rule that lived only in the working tree could be deleted by the same assignment it is meant to constrain.

## Decision

1. Architecture rules are an `architecture` array in `.tracemark/policy.toml`. Each item is an inline table: `id`, `description`, `severity` (`high`, `medium` or `info`), `from`, `to`, and optional `except_from` and `except_to`. Unknown fields, duplicate ids and malformed tables are errors. A policy with no `architecture` key still parses. That is not a successful architecture check.
2. The rules are the policy at the baseline commit, the same blob change guard uses. A working-tree edit cannot remove a rule or add an exception. `pinned`, `supplied` and `discovered` mean the same thing as in ADR 0011. A discovered baseline is not independent owner approval. `mode = "enforce"` exits 3 only when enforcement is applied and there is a path violation or a newly introduced architecture violation. An existing architecture violation is listed and does not by itself exit 3.
3. Evaluation parses the baseline blob, the index blob (`git cat-file` of `:./path`) and the working-tree file with the existing script adapter. The index and the working tree are separate evidence. A row's `source` is `both` when those two copies have the same edge, `index` for the staged blob, or `working-tree` for the file on disk. When the copies differ, the message names which one was read. It resolves relative specifiers with `relative_script_candidates` against the files present on that side. The candidates are the written path, the usual extensions, `index.*`, and a `.js` specifier that points at a TypeScript file. There is no second resolver and no new crate.
4. A violation is a resolved path that matches `to`, from a file that matches `from`, unless the trusted exception patterns that are set both match. The evidence class is `StaticAnalysis` for that path match. The import kind (`value`, `type`, `side-effect`, `reexport`, `dynamic`) is syntax. A type-only import and a re-export are still dependencies. `require("...")` and `import x = require("...")` are kind `require`. They are not resolved and they are not a pass. `require(expr)` without one string literal is `require-unknown` and the check is incomplete.
5. An unresolved specifier is not a verified relationship and is not a pass. Package names and aliases stay unresolved. A specifier that contains a backslash, starts with `/`, or contains `:` is an unsupported path. It is `incomplete`, not a resolved miss. `import(expr)` without a string literal is incomplete. A Rust or Python file that matches `from` is not checked. A file that matches no `from` pattern is not listed. A symlink is not followed, including when an ancestor directory is the link. The walk stops at that component and does not read the target. A file over 1 MiB is not parsed. A conflict stage in the index is not read as a clean deletion.
6. Comparison uses the importer path (the pre-rename path when the file was renamed), the specifier and the kind. The same specifier on a new line is the same edge. Statuses are `violated`, `removed`, `unresolved`, `not-checked`, `incomplete`, `exception` and `compliant`. Comparisons include `uncertain`: a baseline violation whose current copies were not all read, or not all confirmed absent. That row is `incomplete`. It is not a confirmed removal and it is not a pass. A removal is `removed` only when every copy was read or confirmed absent and the edge is gone from both. The report status is the first of `violated`, `unresolved`, `not-checked`, `incomplete` and `compliant` that applies. `compliant` is not proof the software is correct or secure, and it is not proof that every import was checked.
7. `tracemark guard`, `tracemark review`, the Markdown comment, the JSON report, the desktop review screen and `tracemark_guard` read this one result. Review copies an introduced violation at the rule's severity. It copies an existing violation as info so an unrelated edit is not described as the cause. It also copies an `uncertain` row. The architecture report still shows the rule's severity. `uncertain` does not block. Only an introduced violation can, and only when enforcement is applied.
8. Listing the baseline tree uses `git ls-tree`, with the same argument list and environment as ADR 0004. The index schema stays 5. Import kinds live on the in-memory `Import`. The `imports` table still stores the specifier and the line.

## Why

- One policy file keeps the trust decision in one place. A second file would be a second blob to pin.
- Reusing the path resolver means a relative import architecture guard accepts is the same import the index already calls resolved. The tool does not claim a stronger resolver than it has.
- Separating introduced from existing means a one-line edit is not blamed for every historical import that already broke a rule. The old violation stays visible.
- Refusing unknown architecture syntax means a broken rule is not read as "no rules", which would look like a pass.

## Consequences

- Package imports and path aliases are unresolved. A project that imports its database through a package name will see `unresolved`, not a violation and not a pass. `require()` is `not-checked`, not a resolved relationship and not a silent pass. A backslash, a leading `/`, or a `:` in a specifier is `incomplete`.
- Reading the index and the working tree separately means a staged violation is still reported when the working tree was restored, and a working-tree violation is still reported when the index is clean. A permitted import that remains only in the index, after the working tree has replaced it, is not listed as compliant.
- A copy that cannot be read (not UTF-8, larger than 1 MiB, a symlink, a parser failure, a conflict stage, permission denied, or another I/O error from `symlink_metadata`) does not prove the baseline edge was removed. Only `NotFound` is confirmed absence. A Git path that is not valid UTF-8 is skipped and the check is not complete, including when every representable file was compliant. Change guard still classifies a non-UTF-8 diff path as unsafe.
- Rust and Python boundaries are not checked. A rule whose `from` pattern matches those files says so.
- The comparison can call a violation `existing` when the specifier text did not change, even if the line moved. A rename of the target file that breaks resolution becomes `removed` plus `unresolved`, not a silent pass.
- Parsing every matching script file on both sides is extra work. A policy with no architecture rules does not do that work.
- Repeated identical specifiers in one file are reported once.
- Output is cut short at 500 relationships. The report says so.
- Passing a rule is not a security finding and not a test result.

## When to revisit

- When a TypeScript path alias or package export has to be a verified relationship, that needs a documented resolver, not a guess, and tests for the paths it still cannot see.
- When Rust or Python imports become resolvable, a matching file should move from `not-checked` to a real result in the same change.
- If a project needs more than 100 rules or more than 500 listed rows, raise the limit in the same change as the tests.
