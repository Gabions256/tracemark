# Test recommendation benchmark

This corpus is synthetic. It does not establish real-world recommendation accuracy. No test in the corpus was executed. One separate read-only inspection of a public project is recorded below. It is not a labelled score, and that project's tests were not executed.

The expected relevant tests are written in `labeled()` inside `crates/tracemark-index/src/recommend.rs`. They were chosen as the tests a person would want considered for that fixture. The engine is then run on the same fixture. `benchmark_measures_precision_recall_and_f1` counts:

- a true positive: a recommended path that is in the expected set
- a false positive: a recommended path that is not in the expected set
- a false negative: an expected path that was not recommended

Scenarios whose expected set is empty, and which recommend nothing, do not change those three counts.

## Attention score locked by the test

This is the original path score. A recommended path counts whether or not that file can still be run. The labels were not edited.

| Measure | Value |
| --- | --- |
| Scenarios | 25 |
| True positives | 18 |
| False positives | 0 |
| False negatives | 5 |
| Precision | 1 (18/18) |
| Recall | 18/23 |
| F1 | 36/41 |
| True positives by strength | linked 15, inferred 2, heuristic 1 |

## Runnable subset

`tests_recommended` counts rows whose `availability` is `present`. A deleted or unreadable test stays in `recommendations` and is a verification gap. Scoring only present rows against the same labels, without changing them, gives a second result. `deleted-test` is the extra false negative: the path is still listed, and it cannot be run.

| Measure | Value |
| --- | --- |
| True positives | 17 |
| False positives | 0 |
| False negatives | 6 |
| Precision | 1 (17/17) |
| Recall | 17/23 |
| F1 | 34/40 |
| True positives by strength | linked 14, inferred 2, heuristic 1 |

The five original misses stay misses. They are listed below. The sixth runnable miss is `deleted-test`.

Precision is 1 because a similar name, a shared basename in another directory, and a bare function name are rejected rather than recommended. Recall is below 1 because five expected tests use a relationship this build does not resolve, or a file it refuses to read. The labels were not edited to raise the score. Raising recall by treating an alias or `require()` as a link would claim a relationship the tool cannot see.

The five false negatives are:

| Scenario | Expected test | Why it is not recommended |
| --- | --- | --- |
| `alias` | `src/billing.test.ts` | The import is `@/checkout`. Package names and aliases are not resolved. |
| `depth` | `src/top.test.ts` | The chain is 4 hops. Traversal stops at 3. |
| `require` | `src/billing.test.ts` | `require("./checkout")` is not resolved. The file name does not share a convention key, so the heuristic does not hide the miss. |
| `dynamic-unknown` | `src/billing.test.ts` | `import(name)` has no string. It is not resolved. |
| `unreadable` | `src/billing.test.ts` | The current copies are a gap (a symlink that was not followed). The file is discovered and not read. |

## Scenarios

`recommended` is locked by the counts above. A scenario with one expected path is recommended exactly when it is not one of the five misses. A scenario with two expected paths is fully recommended, because a single miss would change the false-negative count. A scenario with no expected path recommends nothing, because a recommendation would be a false positive.

| Scenario | Expected tests | Recommended |
| --- | --- | --- |
| `direct` | `src/checkout.test.ts` | yes |
| `indirect` | `src/checkout.test.ts` | yes |
| `two-modules` | `src/checkout.test.ts`, `src/discount.test.ts` | yes |
| `unrelated-name` | `src/billing.test.ts` | yes |
| `similar-name` | none | no |
| `shared-util` | `src/a.test.ts`, `src/b.test.ts` | yes |
| `deleted` | `src/billing.test.ts` | yes |
| `renamed` | `src/pay.test.ts` | yes |
| `dynamic` | `src/billing.test.ts` | yes |
| `alias` | `src/billing.test.ts` | no |
| `cycle` | `src/a.test.ts` | yes |
| `changed-test` | `src/checkout.test.ts` | yes |
| `no-tests` | none | no |
| `depth` | `src/top.test.ts` | no |
| `require` | `src/billing.test.ts` | no |
| `misleading` | `src/checkout.test.ts` | yes |
| `added` | `src/billing.test.ts` | yes |
| `name-collision` | none | no |
| `basename-trap` | none | no |
| `staged` | `src/billing.test.ts` | yes |
| `worktree` | `src/billing.test.ts` | yes |
| `heuristic` | `src/checkout.test.ts` | yes |
| `deleted-test` | `src/checkout.test.ts` | yes, availability `deleted` |
| `dynamic-unknown` | `src/billing.test.ts` | no |
| `unreadable` | `src/billing.test.ts` | no |

`misleading` also contains `src/checkoutHelper.test.ts`. That file is not in the expected set and is not recommended. `similar-name`, `name-collision` and `basename-trap` are the same kind of rejection.

`deleted` and `renamed` stay true positives on both scores. The test file is present. The import reason is `historical-import` with resolution `historical`, because the specifier names a path that is not in the current copy. That is not a current import. The expected paths were not changed to improve either score.

The machine-readable copy of this table is `test-intelligence.json` in this directory. The fixture source is the Rust in `labeled()`, not a second copy that could drift.

## Read-only inspection

`sindresorhus/is` at `cb4ee0e92cd3bff8353bb6738bd1f54db87dc293` was compared with its parent `54fc09406a5e8edf44726fdea02ed4658d6b3db2`. That commit changes `source/index.ts` and `test/test.ts`. Tracemark discovered 1 test file, recommended 1 present file (`test/test.ts`, linked), and executed 0 tests. The reasons were the changed test file, a current relative import of `source/index.ts`, and a name match for `assertPropertyKey`. The name match is inferred. It is not a verified call. `complete` is false because `node:` specifiers and package names were not resolved. That is not a pass, and it is not part of the 25-scenario score.
