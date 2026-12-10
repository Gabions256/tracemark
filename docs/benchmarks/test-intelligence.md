# Test recommendation benchmark

This corpus is synthetic. It does not establish real-world recommendation accuracy. No open-source JavaScript or TypeScript project was scored. No test in the corpus was executed.

The expected relevant tests are written in `labeled()` inside `crates/tracemark-index/src/recommend.rs`. They were chosen as the tests a person would want considered for that fixture. The engine is then run on the same fixture. `benchmark_measures_precision_recall_and_f1` counts:

- a true positive: a recommended path that is in the expected set
- a false positive: a recommended path that is not in the expected set
- a false negative: an expected path that was not recommended

Scenarios whose expected set is empty, and which recommend nothing, do not change those three counts.

## Score locked by the test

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
| `deleted-test` | `src/checkout.test.ts` | yes |
| `dynamic-unknown` | `src/billing.test.ts` | no |
| `unreadable` | `src/billing.test.ts` | no |

`misleading` also contains `src/checkoutHelper.test.ts`. That file is not in the expected set and is not recommended. `similar-name`, `name-collision` and `basename-trap` are the same kind of rejection.

The machine-readable copy of this table is `test-intelligence.json` in this directory. The fixture source is the Rust in `labeled()`, not a second copy that could drift.
