# ADR 0013: Test recommendations reuse the script resolver and do not run tests

Status: accepted (Milestone B3, package 0.5.0)

## Context

A developer, or an agent, changes JavaScript or TypeScript and needs to know which existing tests to run. Guessing from the file name produces false confidence. Running the tests from an analysis command would execute project code without a permission model.

The index already resolves relative script imports with `relative_script_candidates`. Change analysis already lists added, modified, deleted, renamed and copied paths, and it already keeps the Git index separate from the working tree. Architecture guard already refuses `require()`, package names, aliases, unsupported path forms and symbolic links.

## Decision

1. `Index::tests` recommends existing tests. It does not execute them, install dependencies, evaluate configuration, or read a test result. `tests_executed` is 0. Test results are `not available`. Runtime coverage is `not measured`. A recommendation is not coverage, a pass, or proof the change is correct.
2. The result is computed when asked. It is not stored. The index schema stays 5. There is no new crate and no new dependency. Git commands are the ones ADR 0004 already lists: `rev-parse`, `diff`, `ls-files`, `ls-tree` and `cat-file`. No new git command is added.
3. A test file is a filename convention: `*.test.*` and `*.spec.*` for `.js`, `.jsx`, `.ts` and `.tsx`, or a path under `__tests__`, `tests`, `test` or `spec`. Jest, Vitest and Node's test runner are not detected. A case title is the string literal passed to `it` or `test`. `describe` is a suite title. The recommendation's `test_name` is null. A title is not invented when the argument is not a plain string.
4. Recommendation strength is separate from domain evidence. `linked` is a one-hop relative import of a changed module, including a historical path match, or the test file itself is in the diff. That import is `StaticAnalysis`. `inferred` is a chain of at most 3 imports from the test file, still `StaticAnalysis`, or a name-matched call (`Inferred`) added only when that same copy already has an import that reaches the file. An import found only in the other copy does not qualify the name. `heuristic` is an equal convention key. Its domain evidence is `Inferred`. A similar name with a different key is a rejection, not a recommendation. `unknown` is the report outcome when no present test was recommended. It does not mean no tests are necessary.
5. The convention key drops one of `__tests__`, `tests`, `test` or `spec`, a trailing `.test` or `.spec`, and a leading `src/`. Ordering is present files, then verification gaps, then `linked`, `inferred`, `heuristic`, then the path. One test is one row. Extra reasons stay on that row. The index copy and the working-tree copy are not collapsed. `source` is `both`, `index` or `working-tree`.
6. `resolution` is `current` when the import target is in that copy, `historical` when the specifier names a deleted path or the old path of a rename, and `not-applicable` for a filename, a changed test file, or a name match. A historical row uses relationship `historical-import`. The message does not call that target a current import. A historical import on the same copy can still qualify a name match on that copy. The chain ends at the path the specifier names.
7. `availability` is `present` when the index or the working tree still has the file's text, `deleted` when the change removed the file and no current copy has text, and `unavailable` when the current copies are gaps. `tests_recommended` counts `present` rows. `tests_gaps` counts the others. A deleted or unavailable row stays in `recommendations` and is not a test that can be run. The outcome is `unknown` when no present test was recommended, including when the only rows are gaps.
8. `require()`, a non-relative specifier, a backslash, a leading `/`, a `:` in a specifier, and `import()` without a string are not resolved. They set `complete` to false. They are not a recommendation and not a pass. A symbolic link is not followed, including an ancestor directory. A file over 1 MiB and a non-UTF-8 path are skipped. Gitignored files are not listed. A chain longer than 3 hops is not a recommendation, and the report says the walk stopped.
9. `tracemark tests`, `tracemark review` (text, JSON and Markdown), the desktop review screen and `tracemark_tests` call this one function. Review findings and the review exit code ignore the test rows. `no-test-calls` stays as it is. Printed text, Markdown and the desktop pill name a deleted or unavailable row so it is not read as a test to execute.
10. Quality is measured on a hand-labelled corpus in the engine tests. The labels are the expected test paths. They were not edited to raise the score. The attention score counts every recommendation path, including a deleted test file that stays visible. That score is true positives 18, false positives 0, false negatives 5, precision 18/18, recall 18/23 and F1 36/41. The runnable score counts only `availability: present`. That score is 17, 0 and 6, precision 17/17, recall 17/23 and F1 34/40, because `deleted-test` is a gap. Both are asserted in `benchmark_measures_precision_recall_and_f1`. The corpus is synthetic. It is not real-world accuracy. A read-only inspection of `sindresorhus/is` is recorded beside the corpus. It is not a labelled score, and that project's tests were not executed.

## Why

- Reusing the path resolver means a test import this command calls linked is the same import the index already calls resolved. A filename match is not promoted to that class.
- Not running tests keeps analysis read-only. Authorised execution needs its own permission model, which is a later milestone.
- Keeping schema 5 means a recommendation does not force every existing index to rebuild. The files are parsed when the command runs.
- Publishing a score below 1 for recall makes the unsupported cases visible. Widening the heuristic to catch aliases and `require()` would count guesses as links.

## Consequences

- Package imports and path aliases are not recommendations, even when a person knows which file they mean. That miss is a false negative on the corpus, on purpose.
- `require("./file")` is not a link. A test that uses only `require` and does not share a convention key is not recommended.
- A chain of 4 hops is not recommended. The depth is 3, counting the test file as hop 0.
- A changed test file is recommended because it is in the diff. That does not mean the test passes.
- A deleted module, or the old path of a rename, can still be named by a specifier. That reason is `historical-import` with resolution `historical`. It is evidence the test deserves attention. It is not a current import, and the message does not say the specifier names the new path.
- A deleted test file stays visible with availability `deleted`. It is not counted in `tests_recommended`. An unreadable changed test is `unavailable`. Neither is a test that can be run.
- Case titles are listed and are not used as the recommendation name. One file can contain many cases, and the tool cannot see which case runs the change.
- Parsing up to 400 script files on the baseline, the index and the working tree is extra work. The report says when the list was cut.
- The desktop screen shows the same rows. It does not add a second ranking.
- The synthetic benchmark must not be quoted as production accuracy.

## When to revisit

- When a documented resolver for `tsconfig` paths or package exports exists, aliases can move from unsupported to a stated evidence class. They must not become `linked` before that.
- When `require()` is resolved for architecture guard, test recommendations should use that same result in the same change.
- Authorised test execution is a later milestone. It is not an extension of this command.
- If a real review needs a chain longer than 3, or more than the listed caps, raise the limit in the same change as the tests, and say what was truncated before.
